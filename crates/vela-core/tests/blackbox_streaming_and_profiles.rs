use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;
use vela_core::{CoreConfig, TransportMode, VelaCore};
use vela_protocol::{
    AppSettings, BotConfig, BotConnectionState, BotProtocolMode, GovernanceAction, MessageSegment,
    MessageStatus, UiEvent, UserPresence,
};

/// BB-04: Pure black-box integration test for Sprint U1 backend capabilities:
/// 1. Bot streaming output (`send_msg_stream` chunks + `edit_msg` update + FTS5 indexing)
/// 2. Pure standard OneBot v11 group delivery (other Bots receive messages without IM-side trigger filtering; no self-echo)
/// 3. Full profile, Bot profile, Group info, and AppSettings persistence across restarts.
#[tokio::test]
async fn blackbox_streaming_pure_onebot_and_profile_persistence() {
    let temp_dir = std::env::temp_dir().join(format!("velachat-bb04-{}", Uuid::new_v4()));

    // Start two mock Reverse WS servers (Bot A streams reply; Bot B observes all group messages per OneBot v11).
    let listener_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url_a = format!("ws://{}/ws", listener_a.local_addr().unwrap());

    let listener_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url_b = format!("ws://{}/ws", listener_b.local_addr().unwrap());

    let server_a = tokio::spawn(async move {
        let (stream, _) = listener_a.accept().await.map_err(|e| e.to_string())?;
        let ws = accept_async(stream).await.map_err(|e| e.to_string())?;
        let (mut sink, mut rx) = ws.split();

        // Wait for user message in group.
        let group_evt = loop {
            let v = next_json(&mut rx).await?;
            if v["post_type"] == "message" && v["message_type"] == "group" {
                break v;
            }
        };
        let group_id = group_evt["group_id"].as_i64().unwrap();

        // 1) Stream chunk 1 (`done: false`)
        sink.send(WsMessage::Text(
            json!({
                "action": "send_msg_stream",
                "params": {
                    "group_id": group_id,
                    "stream_id": "stream-001",
                    "delta": "流式第一段 ",
                    "done": false
                },
                "echo": "s1"
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| e.to_string())?;
        let r1 = next_json(&mut rx).await?;
        let msg_num_id = r1["data"]["message_id"].as_i64().unwrap_or(0);
        if r1["retcode"] != 0 || msg_num_id <= 0 {
            return Err(format!("chunk 1 failed: {r1}"));
        }

        // 2) Stream chunk 2 (`done: true`)
        sink.send(WsMessage::Text(
            json!({
                "action": "send_msg_stream",
                "params": {
                    "group_id": group_id,
                    "stream_id": "stream-001",
                    "delta": "流式终结段！",
                    "done": true
                },
                "echo": "s2"
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| e.to_string())?;
        let r2 = next_json(&mut rx).await?;
        if r2["retcode"] != 0 || r2["data"]["message_id"].as_i64() != Some(msg_num_id) {
            return Err(format!("chunk 2 failed: {r2}"));
        }

        // 3) Also verify `edit_msg` in-place update on the same message.
        sink.send(WsMessage::Text(
            json!({
                "action": "edit_msg",
                "params": {
                    "message_id": msg_num_id,
                    "message": "流式第一段 流式终结段！（已精修）"
                },
                "echo": "e1"
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| e.to_string())?;
        let r3 = next_json(&mut rx).await?;
        if r3["retcode"] != 0 {
            return Err(format!("edit_msg failed: {r3}"));
        }

        Ok::<(), String>(())
    });

    let server_b = tokio::spawn(async move {
        let (stream, _) = listener_b.accept().await.map_err(|e| e.to_string())?;
        let ws = accept_async(stream).await.map_err(|e| e.to_string())?;
        let (_sink, mut rx) = ws.split();

        let mut saw_human = false;
        let mut saw_other_bot = false;
        while !(saw_human && saw_other_bot) {
            let v = next_json(&mut rx).await?;
            if v["post_type"] == "message" && v["message_type"] == "group" {
                let raw = v["raw_message"].as_str().unwrap_or("");
                if raw.contains("普通群消息无需@") {
                    saw_human = true;
                }
                if raw.contains("流式终结段") {
                    saw_other_bot = true;
                }
            }
        }
        Ok::<(), String>(())
    });

    let core = VelaCore::start(CoreConfig {
        data_dir: temp_dir.clone(),
        default_nickname: "初始用户".into(),
        create_default_group: false,
        transport: TransportMode::LocalOnly,
    })
    .await
    .unwrap();
    let mut events = core.subscribe_events();

    let mut bot_a_cfg = BotConfig::new_onebot_default("bot-a", 0, "流式助手", url_a, None);
    bot_a_cfg.bio = "支持流式 Markdown 输出".into();
    let bot_a = core.upsert_bot(bot_a_cfg).await.unwrap();

    let bot_b = core
        .upsert_bot(BotConfig::new_onebot_default("bot-b", 0, "观察者Bot", url_b, None))
        .await
        .unwrap();

    let group = core
        .create_group("纯 OneBot 测试群".into(), vec![bot_a.id.clone(), bot_b.id.clone()])
        .await
        .unwrap();

    // Wait for both bots to connect.
    let mut connected_a = false;
    let mut connected_b = false;
    timeout(Duration::from_secs(5), async {
        while !(connected_a && connected_b) {
            if let Ok(UiEvent::BotStatusChanged { bot_id, state }) = events.recv().await
                && matches!(state, BotConnectionState::Connected) {
                    if bot_id == bot_a.id {
                        connected_a = true;
                    }
                    if bot_id == bot_b.id {
                        connected_b = true;
                    }
                }
        }
    })
    .await
    .expect("both bots should connect");

    // Send a plain message without @mention: both Bot A and Bot B must receive it per standard OneBot v11.
    core.send_user_message(&group.id, vec![MessageSegment::text("普通群消息无需@")])
        .await
        .unwrap();

    // Verify we observe a Streaming message followed by Sent edited finalization.
    let mut saw_streaming = false;
    let mut saw_final_edited = false;
    timeout(Duration::from_secs(5), async {
        while !(saw_streaming && saw_final_edited) {
            match events.recv().await {
                Ok(UiEvent::MessageAppended(m)) if m.status == MessageStatus::Streaming => {
                    saw_streaming = true;
                }
                Ok(UiEvent::MessageUpdated(m)) if m.status == MessageStatus::Sent => {
                    let txt = MessageSegment::plain_preview(&m.segments);
                    if txt.contains("已精修") {
                        saw_final_edited = true;
                    }
                }
                _ => {}
            }
        }
    })
    .await
    .expect("should observe streaming and edited completion");

    assert!(server_a.await.unwrap().is_ok());
    assert!(server_b.await.unwrap().is_ok());

    // Verify FTS5 indexes the updated final message.
    let hits = core.search_messages("已精修", Some(&group.id), 10).unwrap();
    assert_eq!(hits.len(), 1);

    // Verify full Profile, Group Info, Bot Info, and AppSettings updates & persistence across restart.
    core.update_profile(
        "李想".into(),
        "Rust + GPUI 开发者".into(),
        UserPresence::Busy,
        None,
    )
    .await
    .unwrap();

    core.apply_governance(
        &group.id,
        GovernanceAction::UpdateGroupInfo {
            title: Some("Vela 核心联调群".into()),
            description: Some("纯 OneBot v11 联调群简介".into()),
            announcement: Some("全量标准上报".into()),
            avatar_blob: None,
        },
    )
    .await
    .unwrap();

    // Open DM chat with Bot A first, then update Bot A's name, bio, avatar, and self_id
    // to verify full entity profile synchronization across DM, group_members, messages, and FTS5.
    let dm_before = core.open_private_bot_chat(&bot_a.id).await.unwrap();
    assert_eq!(dm_before.title, "流式助手");

    let avatar_meta = core
        .import_blob_bytes(b"fake-avatar-png", Some("bot_av.png".into()), Some("image/png".into()))
        .unwrap();

    let mut updated_bot_a = bot_a.clone();
    updated_bot_a.name = "通用助手 Pro".into();
    updated_bot_a.bio = "更新后的 Bot 简介".into();
    updated_bot_a.avatar_blob = Some(avatar_meta.hash.clone());
    updated_bot_a.numeric_id = 987654321;
    updated_bot_a.protocol_mode = BotProtocolMode::ReverseWs;
    updated_bot_a.enabled = false;
    core.upsert_bot(updated_bot_a.clone()).await.unwrap();

    // Verify immediate cross-entity sync (group_members, DM conversation, historical messages + FTS5)
    let grp_members = core.list_group_members(&group.id).unwrap();
    let bot_member = grp_members.iter().find(|m| m.user_id == bot_a.id).unwrap();
    assert_eq!(bot_member.nickname, "通用助手 Pro");
    assert_eq!(bot_member.card, "通用助手 Pro");
    assert_eq!(bot_member.numeric_id, 987654321);
    assert_eq!(bot_member.avatar_blob.as_deref(), Some(avatar_meta.hash.as_str()));

    let dm_after = core
        .list_conversations()
        .unwrap()
        .into_iter()
        .find(|c| c.id == dm_before.id)
        .unwrap();
    assert_eq!(dm_after.title, "通用助手 Pro");
    assert_eq!(dm_after.description, "更新后的 Bot 简介");
    assert_eq!(dm_after.numeric_id, 987654321);
    assert_eq!(dm_after.avatar_blob.as_deref(), Some(avatar_meta.hash.as_str()));

    let grp_msgs = core.list_messages(&group.id, 50).unwrap();
    assert!(grp_msgs
        .iter()
        .any(|m| m.sender_id == bot_a.id && m.sender_name == "通用助手 Pro"));
    let fts_by_new_name = core.search_messages("通用助手", Some(&group.id), 10).unwrap();
    assert!(!fts_by_new_name.is_empty());

    // Also verify clearing Bot avatar syncs cleanly back to None everywhere
    updated_bot_a.avatar_blob = None;
    core.upsert_bot(updated_bot_a).await.unwrap();
    let cleared_member = core
        .list_group_members(&group.id)
        .unwrap()
        .into_iter()
        .find(|m| m.user_id == bot_a.id)
        .unwrap();
    assert_eq!(cleared_member.avatar_blob, None);
    let cleared_dm = core
        .list_conversations()
        .unwrap()
        .into_iter()
        .find(|c| c.id == dm_before.id)
        .unwrap();
    assert_eq!(cleared_dm.avatar_blob, None);

    // Verify legacy 5-field AppSettings JSON cleanly migrates defaults for M1 fields
    let legacy_parsed: AppSettings = serde_json::from_str(
        r#"{"theme_mode":"light","notifications_enabled":true,"close_to_tray":true,"custom_relay_url":"","max_blob_cache_mb":1024}"#,
    )
    .unwrap();
    assert!(!legacy_parsed.auto_launch);
    assert!(!legacy_parsed.start_minimized);
    assert!(legacy_parsed.sound_enabled);
    assert!(legacy_parsed.auto_check_updates);
    assert_eq!(legacy_parsed.ignored_update_version, "");
    assert!(legacy_parsed.friend_approval_required);
    assert_eq!(legacy_parsed.update_mode, vela_protocol::UpdateMode::AutoSilent);
    assert!(legacy_parsed.apply_update_on_exit);
    assert_eq!(legacy_parsed.accepted_terms_version, "");

    let settings = AppSettings {
        theme_mode: "dark".into(),
        notifications_enabled: false,
        close_to_tray: false,
        custom_relay_url: "https://relay.example.com".into(),
        max_blob_cache_mb: 512,
        auto_launch: true,
        start_minimized: true,
        sound_enabled: false,
        auto_check_updates: false,
        ignored_update_version: "0.2.0".into(),
        friend_approval_required: false,
        update_mode: vela_protocol::UpdateMode::NotifyOnly,
        apply_update_on_exit: false,
        accepted_terms_version: "1.0".into(),
    };
    core.save_settings(settings.clone()).unwrap();
    core.shutdown().await;

    // Reopen fresh VelaCore on same directory and assert every field persisted.
    let reopened = VelaCore::start(CoreConfig {
        data_dir: temp_dir.clone(),
        default_nickname: "ignored".into(),
        create_default_group: false,
        transport: TransportMode::LocalOnly,
    })
    .await
    .unwrap();

    let prof = reopened.profile();
    assert_eq!(prof.nickname, "李想");
    assert_eq!(prof.bio, "Rust + GPUI 开发者");
    assert_eq!(prof.presence, UserPresence::Busy);

    let convs = reopened.list_conversations().unwrap();
    let grp = convs.iter().find(|c| c.id == group.id).unwrap();
    assert_eq!(grp.title, "Vela 核心联调群");
    assert_eq!(grp.description, "纯 OneBot v11 联调群简介");
    assert_eq!(grp.announcement, "全量标准上报");

    let bots = reopened.list_bots().unwrap();
    let (ba, _) = bots.iter().find(|(b, _)| b.id == bot_a.id).unwrap();
    assert_eq!(ba.name, "通用助手 Pro");
    assert_eq!(ba.bio, "更新后的 Bot 简介");

    assert_eq!(reopened.load_settings().unwrap(), settings);

    reopened.shutdown().await;
    let _ = std::fs::remove_dir_all(&temp_dir);
}

async fn next_json<S, E>(rx: &mut S) -> Result<Value, String>
where
    S: futures_util::Stream<Item = Result<WsMessage, E>> + Unpin,
    E: std::fmt::Display,
{
    let item = timeout(Duration::from_secs(5), rx.next())
        .await
        .map_err(|_| "timeout waiting for ws frame".to_string())?
        .ok_or_else(|| "ws stream closed".to_string())?
        .map_err(|e| e.to_string())?;
    match item {
        WsMessage::Text(txt) => serde_json::from_str(&txt).map_err(|e| e.to_string()),
        other => Err(format!("expected text frame, got {other:?}")),
    }
}
