use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;
use vela_core::{CoreConfig, IrohConfig, IrohRelayConfig, TransportMode, VelaCore};
use vela_protocol::{GovernanceAction, MessageSegment, OneBotServerConfig, UiEvent};

/// BB-03: Pure black-box integration test for Phase 3 features:
/// OneBot v11 HTTP API + Forward WS server auth/events, FTS5 search (EN + CJK),
/// P2P group governance (announcement + ban enforcement), reactions, poke, Markdown export,
/// Blob LRU eviction, and Ed25519 identity backup/restore.
#[tokio::test]
async fn blackbox_phase3_http_ws_governance_search_and_ops() {
    let dir_a = std::env::temp_dir().join(format!("velachat-p3-a-{}", Uuid::new_v4()));
    let dir_b = std::env::temp_dir().join(format!("velachat-p3-b-{}", Uuid::new_v4()));
    let dir_restore = std::env::temp_dir().join(format!("velachat-p3-restore-{}", Uuid::new_v4()));
    let token = "srv-secret-token";

    let node_a = VelaCore::start(CoreConfig {
        data_dir: dir_a.clone(),
        default_nickname: "群主Alpha".into(),
        create_default_group: false,
        transport: TransportMode::Iroh(IrohConfig {
            relay_mode: IrohRelayConfig::Disabled,
            bind_port: 0,
        }),
    })
    .await
    .unwrap();

    // 1. Start OneBot v11 HTTP + Forward WS server on an ephemeral loopback port.
    let bound = node_a
        .configure_onebot_server(OneBotServerConfig {
            enabled: true,
            bind_addr: "127.0.0.1:0".into(),
            access_token: Some(token.into()),
            self_bot_id: None,
        })
        .await
        .unwrap()
        .expect("server should bind");

    // Unauthorized HTTP call must be rejected with 401.
    let (unauth_status, _) = http_post_json(&bound, "/get_login_info", None, &json!({})).await;
    assert_eq!(unauth_status, 401);

    // Authorized HTTP call returns valid OneBot v11 login info.
    let (ok_status, login_body) =
        http_post_json(&bound, "/get_login_info", Some(token), &json!({})).await;
    assert_eq!(ok_status, 200);
    assert_eq!(login_body["retcode"], 0);
    assert_eq!(login_body["data"]["user_id"], node_a.profile().numeric_id);

    // Connect a Forward WebSocket client and verify lifecycle connect event.
    let (ws_stream, _) = connect_async(format!("ws://{bound}/ws?access_token={token}"))
        .await
        .unwrap();
    let (_ws_sink, mut ws_rx) = ws_stream.split();
    let lifecycle = next_ws_json(&mut ws_rx).await;
    assert_eq!(lifecycle["post_type"], "meta_event");
    assert_eq!(lifecycle["meta_event_type"], "lifecycle");

    // 2. Create P2P group & send messages via HTTP API (including forward message).
    let group = node_a
        .create_group("Phase3 治理测试群".into(), vec![])
        .await
        .unwrap();
    let _ = node_a.upgrade_group_to_p2p(&group.id).await.unwrap();
    node_a
        .apply_governance(
            &group.id,
            GovernanceAction::SetJoinPolicy {
                policy: vela_protocol::GroupJoinPolicy::Open,
            },
        )
        .await
        .unwrap();
    let ticket = node_a.upgrade_group_to_p2p(&group.id).await.unwrap();

    let (st1, send_resp) = http_post_json(
        &bound,
        "/send_group_msg",
        Some(token),
        &json!({
            "group_id": group.numeric_id,
            "message": "Rust GPUI 架构设计指南：支持全中文检索"
        }),
    )
    .await;
    assert_eq!(st1, 200);
    assert_eq!(send_resp["retcode"], 0);

    let (st2, fwd_resp) = http_post_json(
        &bound,
        "/send_group_forward_msg",
        Some(token),
        &json!({
            "group_id": group.numeric_id,
            "messages": [
                {
                    "type": "node",
                    "data": { "name": "Alice", "uin": 10001, "content": "第一条合并消息" }
                },
                {
                    "type": "node",
                    "data": { "name": "Bob", "uin": 10002, "content": "第二条合并消息" }
                }
            ]
        }),
    )
    .await;
    assert_eq!(st2, 200);
    assert_eq!(fwd_resp["retcode"], 0);

    // 3. Verify SQLite FTS5 search works for both English tokens and Chinese substrings.
    let en_hits = node_a.search_messages("GPUI", Some(&group.id), 10).unwrap();
    assert_eq!(en_hits.len(), 1);
    let zh_hits = node_a
        .search_messages("全中文检索", Some(&group.id), 10)
        .unwrap();
    assert_eq!(zh_hits.len(), 1);

    // 4. Start Node B, join P2P group, verify governance propagation + reactions + poke + mute drop.
    let node_b = VelaCore::start(CoreConfig {
        data_dir: dir_b.clone(),
        default_nickname: "成员Beta".into(),
        create_default_group: false,
        transport: TransportMode::Iroh(IrohConfig {
            relay_mode: IrohRelayConfig::Disabled,
            bind_port: 0,
        }),
    })
    .await
    .unwrap();
    let mut events_b = node_b.subscribe_events();

    node_b.join_group_by_ticket(&ticket).await.unwrap();

    // Wait briefly for MemberAnnounce so Node A knows Node B's numeric/raw user_id.
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Owner updates group announcement via Governance -> Node B receives it over P2P.
    node_a
        .apply_governance(
            &group.id,
            GovernanceAction::UpdateGroupInfo {
                title: None,
                description: None,
                announcement: Some("欢迎来到 VelaChat Phase 3".into()),
                avatar_blob: None,
            },
        )
        .await
        .unwrap();

    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(UiEvent::ConversationUpdated(c)) = events_b.recv().await
                && c.id == group.id && c.announcement.contains("Phase 3") {
                    break;
                }
        }
    })
    .await
    .expect("Node B should receive updated group announcement");

    // Reaction sync + Poke OneBot notice event on Forward WS.
    let first_msg_id = en_hits[0].id.clone();
    node_a.toggle_reaction(&group.id, &first_msg_id, "🔥").await.unwrap();
    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(UiEvent::ReactionUpdated { message_id, reactions, .. }) = events_b.recv().await
                && message_id == first_msg_id && reactions.iter().any(|r| r.emoji == "🔥") {
                    break;
                }
        }
    })
    .await
    .expect("Node B should receive synced message reaction");

    node_a.send_poke(&group.id, &node_b.profile().id).await.unwrap();
    timeout(Duration::from_secs(5), async {
        loop {
            let ev = next_ws_json(&mut ws_rx).await;
            if ev["post_type"] == "notice" && ev["sub_type"] == "poke" {
                break;
            }
        }
    })
    .await
    .expect("Forward WS client should receive poke notice event");

    // Owner mutes Node B via OneBot HTTP `set_group_ban` -> Node B's message must be dropped on Node A.
    let _ = node_a.resolve_numeric_id("user", &node_b.profile().id);
    let (ban_st, ban_resp) = http_post_json(
        &bound,
        "/set_group_ban",
        Some(token),
        &json!({
            "group_id": group.numeric_id,
            "user_id": node_b.profile().numeric_id,
            "duration": 60
        }),
    )
    .await;
    assert_eq!(ban_st, 200);
    assert_eq!(ban_resp["retcode"], 0);

    let count_before = node_a.list_messages(&group.id, 50).unwrap().len();
    node_b
        .send_user_message(&group.id, vec![MessageSegment::text("禁言期间尝试发言")])
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    let count_after = node_a.list_messages(&group.id, 50).unwrap().len();
    assert_eq!(
        count_before, count_after,
        "muted peer's message must be dropped by Node A"
    );

    // 5. Verify Markdown export, Blob LRU eviction, and Identity backup/restore.
    let md = node_a.export_conversation_markdown(&group.id).unwrap();
    assert!(md.contains("Phase3 治理测试群"));
    assert!(md.contains("欢迎来到 VelaChat Phase 3"));
    assert!(md.contains("全中文检索"));

    let b1 = node_a
        .import_blob_bytes(&vec![1u8; 1024], Some("a.bin".into()), None)
        .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    let b2 = node_a
        .import_blob_bytes(&vec![2u8; 1024], Some("b.bin".into()), None)
        .unwrap();
    let evicted = node_a.prune_blobs_lru(1200).unwrap();
    assert_eq!(evicted, 1);
    assert!(node_a.read_blob_bytes(&b1.hash).is_err());
    assert!(node_a.read_blob_bytes(&b2.hash).is_ok());

    let backup_json = node_a.export_identity_backup().unwrap();
    let restored_node = VelaCore::start(CoreConfig {
        data_dir: dir_restore.clone(),
        default_nickname: "临时".into(),
        create_default_group: false,
        transport: TransportMode::LocalOnly,
    })
    .await
    .unwrap();
    let restored_profile = restored_node.import_identity_backup(&backup_json).unwrap();
    assert_eq!(restored_profile.id, node_a.profile().id);
    assert_eq!(restored_profile.numeric_id, node_a.profile().numeric_id);

    restored_node.shutdown().await;
    node_b.shutdown().await;
    node_a.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
    let _ = std::fs::remove_dir_all(&dir_restore);
}

async fn http_post_json(
    addr: &str,
    path: &str,
    token: Option<&str>,
    body: &Value,
) -> (u16, Value) {
    let payload = body.to_string();
    let auth_hdr = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{auth_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw);
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body_str = text.split("\r\n\r\n").nth(1).unwrap_or("{}");
    let json = serde_json::from_str(body_str).unwrap_or(Value::Null);
    (status, json)
}

async fn next_ws_json<S, E>(rx: &mut S) -> Value
where
    S: futures_util::Stream<Item = Result<WsMessage, E>> + Unpin,
    E: std::fmt::Debug,
{
    let item = timeout(Duration::from_secs(5), rx.next())
        .await
        .expect("ws frame timeout")
        .expect("ws closed")
        .unwrap();
    match item {
        WsMessage::Text(txt) => serde_json::from_str(&txt).unwrap(),
        other => panic!("expected text ws frame, got {other:?}"),
    }
}
