use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;
use vela_core::{CoreConfig, IrohConfig, IrohRelayConfig, TransportMode, VelaCore};
use vela_protocol::{BotConfig, BotConnectionState, MessageSegment, SenderKind, UiEvent};

/// BB-02: Pure black-box two-node Iroh P2P + AstrBot integration test.
/// Verifies: invite ticket generation/join, offline catch-up history & BLAKE3 blob sync,
/// live P2P message broadcast, remote friend triggering host-mounted AstrBot, and Bot reply + image syncing back to friend.
#[tokio::test]
async fn blackbox_p2p_two_nodes_catchup_and_astrbot_roundtrip() {
    let dir_a = std::env::temp_dir().join(format!("velachat-p2p-a-{}", Uuid::new_v4()));
    let dir_b = std::env::temp_dir().join(format!("velachat-p2p-b-{}", Uuid::new_v4()));

    // 1. Start mock external AstrBot Reverse WS server (attached to Node A).
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}/ws", listener.local_addr().unwrap());

    let bot_server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let ws = accept_async(stream).await.map_err(|e| e.to_string())?;
        let (mut sink, mut rx) = ws.split();

        // Wait for friend's message forwarded by Host Node A.
        let friend_evt = loop {
            let frame = next_json(&mut rx).await?;
            if frame["post_type"] == "message"
                && frame["message_type"] == "group"
                && frame["raw_message"]
                    .as_str()
                    .unwrap_or("")
                    .contains("你好，我是远端群友")
            {
                break frame;
            }
        };

        let group_id = friend_evt["group_id"]
            .as_i64()
            .ok_or_else(|| "missing group_id".to_string())?;

        // Reply with text + 1x1 PNG image via OneBot send_group_msg.
        let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        sink.send(WsMessage::Text(
            json!({
                "action": "send_group_msg",
                "params": {
                    "group_id": group_id,
                    "message": [
                        { "type": "text", "data": { "text": "欢迎远端群友来到 P2P 群！" } },
                        { "type": "image", "data": { "file": format!("base64://{tiny_png_b64}") } }
                    ]
                },
                "echo": "p2p-bot-reply"
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| e.to_string())?;

        let resp = next_json(&mut rx).await?;
        if resp["retcode"] != 0 {
            return Err(format!("send_group_msg failed: {resp}"));
        }
        Ok::<(), String>(())
    });

    // 2. Start Node A (Host with Iroh + AstrBot).
    let node_a = VelaCore::start(CoreConfig {
        data_dir: dir_a.clone(),
        default_nickname: "群主小A".into(),
        create_default_group: false,
        transport: TransportMode::Iroh(IrohConfig {
            relay_mode: IrohRelayConfig::Disabled,
            bind_port: 0,
        }),
    })
    .await
    .unwrap();
    assert_eq!(node_a.transport_kind(), "iroh");
    let mut events_a = node_a.subscribe_events();

    let bot = node_a
        .upsert_bot(BotConfig::new_astrbot_default(
            "astrbot-host",
            0,
            "AstrBot",
            ws_url,
            None,
        ))
        .await
        .unwrap();

    let group = node_a
        .create_group("P2P Bot 互动群".into(), vec![bot.id.clone()])
        .await
        .unwrap();

    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(UiEvent::BotStatusChanged { bot_id, state }) = events_a.recv().await
                && bot_id == bot.id && matches!(state, BotConnectionState::Connected) {
                    break;
                }
        }
    })
    .await
    .expect("Node A bot should connect");

    // Upgrade group to P2P, switch to Open join policy for direct-ticket catch-up test, and export ticket.
    let _ = node_a.upgrade_group_to_p2p(&group.id).await.unwrap();
    node_a
        .apply_governance(
            &group.id,
            vela_protocol::GovernanceAction::SetJoinPolicy {
                policy: vela_protocol::GroupJoinPolicy::Open,
            },
        )
        .await
        .unwrap();
    let ticket = node_a.upgrade_group_to_p2p(&group.id).await.unwrap();
    assert!(ticket.starts_with("vela1:"));

    // 3. Before Node B joins, Node A sends a message containing a PNG blob (tests offline catch-up sync).
    let sample_png: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52,
    ];
    let blob_meta = node_a
        .import_blob_bytes(&sample_png, Some("welcome.png".into()), Some("image/png".into()))
        .unwrap();

    node_a
        .send_user_message(
            &group.id,
            vec![
                MessageSegment::text("这是建群时的历史消息"),
                MessageSegment::Image {
                    blob_hash: Some(blob_meta.hash.clone()),
                    url: None,
                    filename: Some("welcome.png".into()),
                    mime: Some("image/png".into()),
                },
            ],
        )
        .await
        .unwrap();

    // 4. Start Node B (Remote Friend) and join using ONLY the invite ticket string.
    let node_b = VelaCore::start(CoreConfig {
        data_dir: dir_b.clone(),
        default_nickname: "群友小B".into(),
        create_default_group: false,
        transport: TransportMode::Iroh(IrohConfig {
            relay_mode: IrohRelayConfig::Disabled,
            bind_port: 0,
        }),
    })
    .await
    .unwrap();
    let mut events_b = node_b.subscribe_events();

    let joined_conv = node_b.join_group_by_ticket(&ticket).await.unwrap();
    assert_eq!(joined_conv.id, group.id);

    // Verify catch-up history + BLAKE3 blob synced to Node B automatically.
    let synced_msgs = node_b.list_messages(&group.id, 20).unwrap();
    assert!(
        synced_msgs.iter().any(|m| {
            m.segments
                .iter()
                .any(|s| matches!(s, MessageSegment::Text { text } if text.contains("历史消息")))
        }),
        "Node B should have synced Node A's historical message"
    );
    let synced_bytes = node_b.read_blob_bytes(&blob_meta.hash).unwrap();
    assert_eq!(synced_bytes, sample_png);

    let synced_members = node_b.list_group_members(&group.id).unwrap();
    assert!(
        synced_members.iter().any(|m| m.kind == SenderKind::Bot && m.nickname == "AstrBot"),
        "Node B should see host's AstrBot in group members"
    );

    // 5. Node B sends a live P2P message mentioning AstrBot -> triggers Host Node A's AstrBot -> reply arrives on Node B.
    node_b
        .send_user_message(
            &group.id,
            vec![
                MessageSegment::At {
                    target_id: bot.id.clone(),
                    target_numeric_id: Some(bot.numeric_id),
                    display: Some("AstrBot".into()),
                    is_all: false,
                },
                MessageSegment::text("你好，我是远端群友"),
            ],
        )
        .await
        .unwrap();

    let bot_reply_on_b = timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(UiEvent::MessageAppended(msg)) = events_b.recv().await
                && msg.conversation_id == group.id && msg.sender_kind == SenderKind::Bot {
                    break msg;
                }
        }
    })
    .await
    .expect("Node B should receive AstrBot's live reply over Iroh P2P");

    assert!(bot_reply_on_b.segments.iter().any(|s| matches!(
        s,
        MessageSegment::Text { text } if text.contains("欢迎远端群友")
    )));
    let reply_img_hash = bot_reply_on_b
        .segments
        .iter()
        .find_map(|s| match s {
            MessageSegment::Image {
                blob_hash: Some(h), ..
            } => Some(h.clone()),
            _ => None,
        })
        .expect("AstrBot reply should include image blob hash");

    // Verify Node B also downloaded AstrBot's reply PNG image via P2P blob sync.
    let reply_png_bytes = node_b.read_blob_bytes(&reply_img_hash).unwrap();
    assert!(reply_png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));

    let bot_res = bot_server.await.unwrap();
    assert!(bot_res.is_ok(), "mock AstrBot server failed: {bot_res:?}");

    node_b.shutdown().await;
    node_a.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

async fn next_json<S, E>(rx: &mut S) -> Result<Value, String>
where
    S: futures_util::Stream<Item = Result<WsMessage, E>> + Unpin,
    E: std::fmt::Display,
{
    let item = timeout(Duration::from_secs(10), rx.next())
        .await
        .map_err(|_| "timeout waiting for ws frame".to_string())?
        .ok_or_else(|| "ws stream closed".to_string())?
        .map_err(|e| e.to_string())?;
    match item {
        WsMessage::Text(txt) => serde_json::from_str(&txt).map_err(|e| e.to_string()),
        other => Err(format!("expected text frame, got {other:?}")),
    }
}
