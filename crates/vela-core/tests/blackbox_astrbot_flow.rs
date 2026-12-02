use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use uuid::Uuid;
use vela_core::{CoreConfig, TransportMode, VelaCore};
use vela_protocol::{BotConfig, MessageSegment, SenderKind, UiEvent};

/// BB-01: Pure black-box end-to-end test simulating an external AstrBot (aiocqhttp)
/// reverse WebSocket server interacting with VelaCore.
#[tokio::test]
async fn blackbox_astrbot_group_roundtrip_and_persistence() {
    let temp_dir = std::env::temp_dir().join(format!("velachat-bb-{}", Uuid::new_v4()));
    let expected_token = "vela-secret-token";

    // 1. Start a mock external AstrBot Reverse WS server on an ephemeral loopback port.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_addr = listener.local_addr().unwrap();
    let ws_url = format!("ws://{ws_addr}/ws");

    let (server_done_tx, server_done_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
    let server_task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut saw_auth = false;
        let mut saw_self_id = false;
        let mut saw_role = false;

        #[allow(clippy::result_large_err)]
        let ws = accept_hdr_async(stream, |req: &Request, resp: Response| {
            let headers = req.headers();
            if headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                == Some(&format!("Bearer {expected_token}"))
            {
                saw_auth = true;
            }
            if headers.get("x-self-id").is_some() {
                saw_self_id = true;
            }
            if headers
                .get("x-client-role")
                .and_then(|v| v.to_str().ok())
                == Some("Universal")
            {
                saw_role = true;
            }
            Ok(resp)
        })
        .await
        .map_err(|e| e.to_string())?;

        if !(saw_auth && saw_self_id && saw_role) {
            return Err(format!(
                "missing expected OneBot headers: auth={saw_auth}, self_id={saw_self_id}, role={saw_role}"
            ));
        }

        let (mut sink, mut rx) = ws.split();

        // Expect lifecycle connect meta_event first.
        let first = next_json(&mut rx).await?;
        if first["post_type"] != "meta_event" || first["meta_event_type"] != "lifecycle" {
            return Err(format!("expected lifecycle event, got {first}"));
        }

        // Probe OneBot API: get_login_info.
        sink.send(WsMessage::Text(
            json!({
                "action": "get_login_info",
                "params": {},
                "echo": "probe-login"
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| e.to_string())?;

        let mut buffered_group_evt: Option<Value> = None;
        let login_resp = loop {
            let frame = next_json(&mut rx).await?;
            if frame.get("echo").and_then(|v| v.as_str()) == Some("probe-login") {
                break frame;
            }
            if frame["post_type"] == "message" && frame["message_type"] == "group" {
                buffered_group_evt = Some(frame);
            }
        };
        if login_resp["retcode"] != 0 || login_resp["echo"] != "probe-login" {
            return Err(format!("unexpected get_login_info response: {login_resp}"));
        }

        // Wait for the user's group message event.
        let group_evt = if let Some(evt) = buffered_group_evt {
            evt
        } else {
            loop {
                let frame = next_json(&mut rx).await?;
                if frame["post_type"] == "message" && frame["message_type"] == "group" {
                    break frame;
                }
            }
        };

        let group_id = group_evt["group_id"]
            .as_i64()
            .ok_or_else(|| "missing group_id".to_string())?;
        let raw_msg = group_evt["raw_message"].as_str().unwrap_or("");
        if !raw_msg.contains("hello astrbot") {
            return Err(format!("unexpected raw_message: {raw_msg}"));
        }

        // Reply with text + 1x1 PNG base64 image via OneBot send_group_msg API.
        let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        sink.send(WsMessage::Text(
            json!({
                "action": "send_group_msg",
                "params": {
                    "group_id": group_id,
                    "message": [
                        { "type": "text", "data": { "text": "收到！这是 AstrBot 的回复" } },
                        { "type": "image", "data": { "file": format!("base64://{tiny_png_b64}") } }
                    ]
                },
                "echo": "reply-1"
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| e.to_string())?;

        let send_resp = next_json(&mut rx).await?;
        if send_resp["retcode"] != 0 || send_resp["data"]["message_id"].as_i64().unwrap_or(0) <= 0 {
            return Err(format!("unexpected send_group_msg response: {send_resp}"));
        }

        // Anti-loop check: ensure the bot does NOT receive its own message echoed back.
        let maybe_echo = timeout(Duration::from_millis(250), rx.next()).await;
        if let Ok(Some(Ok(WsMessage::Text(txt)))) = maybe_echo {
            let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
            if v["post_type"] == "message" {
                return Err(format!("bot received self-echo message: {v}"));
            }
        }

        Ok::<(), String>(())
    });

    // 2. Start VelaCore and connect AstrBot into a local group.
    let core = VelaCore::start(CoreConfig {
        data_dir: temp_dir.clone(),
        default_nickname: "测试用户".into(),
        create_default_group: false,
        transport: TransportMode::LocalOnly,
    })
    .await
    .unwrap();
    let initial_numeric_id = core.profile().numeric_id;
    let mut events = core.subscribe_events();

    let bot = core
        .upsert_bot(BotConfig::new_astrbot_default(
            "astrbot-main",
            0,
            "AstrBot",
            ws_url,
            Some(expected_token.into()),
        ))
        .await
        .unwrap();

    let group = core
        .create_group("AstrBot 联调群".into(), vec![bot.id.clone()])
        .await
        .unwrap();

    // Wait until Bot reaches Connected state.
    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(UiEvent::BotStatusChanged { bot_id, state }) = events.recv().await
                && bot_id == bot.id && matches!(state, vela_protocol::BotConnectionState::Connected)
                {
                    break;
                }
        }
    })
    .await
    .expect("bot should connect to mock AstrBot server");

    // 3. Send a user message mentioning the bot.
    core.send_user_message(
        &group.id,
        vec![
            MessageSegment::At {
                target_id: bot.id.clone(),
                target_numeric_id: Some(bot.numeric_id),
                display: Some(bot.name.clone()),
                is_all: false,
            },
            MessageSegment::text("hello astrbot"),
        ],
    )
    .await
    .unwrap();

    // Wait for Bot's reply event to arrive in VelaCore.
    let bot_reply = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(UiEvent::MessageAppended(msg)) = events.recv().await
                && msg.sender_kind == SenderKind::Bot && msg.conversation_id == group.id {
                    break msg;
                }
        }
    })
    .await
    .expect("should receive AstrBot reply");

    assert!(bot_reply.segments.iter().any(|s| matches!(
        s,
        MessageSegment::Text { text } if text.contains("AstrBot 的回复")
    )));
    assert!(bot_reply.segments.iter().any(|s| matches!(
        s,
        MessageSegment::Image { blob_hash: Some(hash), .. } if hash.len() == 64
    )));

    let server_res = server_task.await.unwrap();
    let _ = server_done_tx.send(server_res.clone());
    assert!(server_res.is_ok(), "mock server check failed: {server_res:?}");
    let _ = server_done_rx.await;

    core.shutdown().await;

    // 4. Verify persistence across a fresh restart on the same data directory.
    let reopened = VelaCore::start(CoreConfig {
        data_dir: temp_dir.clone(),
        default_nickname: "另一个名字".into(),
        create_default_group: false,
        transport: TransportMode::LocalOnly,
    })
    .await
    .unwrap();
    assert_eq!(reopened.profile().numeric_id, initial_numeric_id);
    let history = reopened.list_messages(&group.id, 20).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].sender_kind, SenderKind::Human);
    assert_eq!(history[1].sender_kind, SenderKind::Bot);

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
