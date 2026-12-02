use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;
use vela_core::{CoreConfig, TransportMode, VelaCore};
use vela_protocol::{
    BotConfig, BotProtocolMode, GovernanceAction, MemberRole, MessageSegment, MessageStatus,
    OneBotServerConfig, UiEvent,
};

struct TestHarness {
    core: VelaCore,
    bot: BotConfig,
    bot_bind: String,
    token: String,
    mock_addr: std::net::SocketAddr,
    webhook_rx: mpsc::UnboundedReceiver<(HeaderMap, Value)>,
    mock_task: tokio::task::JoinHandle<()>,
    data_dir: std::path::PathBuf,
    client: reqwest::Client,
}

impl TestHarness {
    async fn start(tag: &str) -> Self {
        let data_dir = std::env::temp_dir().join(format!("velachat-{tag}-{}", Uuid::new_v4()));
        let (webhook_tx, webhook_rx) = mpsc::unbounded_channel::<(HeaderMap, Value)>();
        let webhook_tx = Arc::new(webhook_tx);

        let mock_png: Arc<Vec<u8>> = Arc::new(vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE,
        ]);
        let mock_audio: Arc<Vec<u8>> = Arc::new(b"ID3-fake-mp3-audio-payload".to_vec());
        let mock_video: Arc<Vec<u8>> = Arc::new(b"ftypmp42-fake-video-payload".to_vec());

        let mock_app = Router::new()
            .route(
                "/remote/pic.png",
                get({
                    let b = Arc::clone(&mock_png);
                    move || {
                        let b = Arc::clone(&b);
                        async move { ([("content-type", "image/png")], (*b).clone()) }
                    }
                }),
            )
            .route(
                "/remote/voice.mp3",
                get({
                    let b = Arc::clone(&mock_audio);
                    move || {
                        let b = Arc::clone(&b);
                        async move { ([("content-type", "audio/mpeg")], (*b).clone()) }
                    }
                }),
            )
            .route(
                "/remote/clip.mp4",
                get({
                    let b = Arc::clone(&mock_video);
                    move || {
                        let b = Arc::clone(&b);
                        async move { ([("content-type", "video/mp4")], (*b).clone()) }
                    }
                }),
            )
            .route(
                "/webhook",
                post({
                    let tx = Arc::clone(&webhook_tx);
                    move |headers: HeaderMap, body: Bytes| {
                        let tx = Arc::clone(&tx);
                        async move {
                            if let Ok(val) = serde_json::from_slice::<Value>(&body) {
                                let _ = tx.send((headers, val));
                            }
                            StatusCode::NO_CONTENT
                        }
                    }
                }),
            );

        let mock_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = mock_listener.local_addr().unwrap();
        let mock_task = tokio::spawn(async move {
            let _ = axum::serve(mock_listener, mock_app).await;
        });

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bot_port = probe.local_addr().unwrap().port();
        drop(probe);
        let bot_bind = format!("127.0.0.1:{bot_port}");

        let core = VelaCore::start(CoreConfig {
            data_dir: data_dir.clone(),
            default_nickname: "协议测试员".into(),
            create_default_group: false,
            transport: TransportMode::LocalOnly,
        })
        .await
        .unwrap();

        let token = format!("tok-{tag}");
        let mut bot = BotConfig::new_onebot_default(
            format!("bot-{tag}"),
            288001122,
            "NapCat兼容Bot",
            &bot_bind,
            Some(token.clone()),
        );
        bot.protocol_mode = BotProtocolMode::HttpApi;
        bot.http_post_url = Some(format!("http://{mock_addr}/webhook"));
        core.upsert_bot(bot.clone()).await.unwrap();

        let mut h = Self {
            core,
            bot,
            bot_bind,
            token,
            mock_addr,
            webhook_rx,
            mock_task,
            data_dir,
            client: reqwest::Client::new(),
        };
        // Wait for initial lifecycle.enable webhook so HTTP/WS server is guaranteed bound & ready.
        let (headers, body) = h.next_webhook().await;
        assert_eq!(body["post_type"], "meta_event");
        assert_eq!(body["meta_event_type"], "lifecycle");
        assert_eq!(
            headers.get("x-self-id").and_then(|v| v.to_str().ok()),
            Some("288001122")
        );
        assert_eq!(
            headers.get("authorization").and_then(|v| v.to_str().ok()),
            Some(format!("Bearer tok-{tag}").as_str())
        );
        h
    }

    async fn call(&self, action: &str, params: Value) -> Value {
        let resp = self
            .client
            .post(format!("http://{}/{action}", self.bot_bind))
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&params)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "action {action} HTTP status");
        resp.json::<Value>().await.unwrap()
    }

    async fn next_webhook(&mut self) -> (HeaderMap, Value) {
        timeout(Duration::from_secs(4), self.webhook_rx.recv())
            .await
            .expect("webhook timeout")
            .expect("webhook closed")
    }

    async fn wait_webhook_matching(&mut self, pred: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some((_, val))) = timeout(Duration::from_millis(400), self.webhook_rx.recv()).await {
                if pred(&val) {
                    return val;
                }
            }
        }
        panic!("did not receive expected webhook event before timeout");
    }

    async fn teardown(self) {
        self.core.shutdown().await;
        self.mock_task.abort();
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

/// BB-05.1: System & account APIs, auth rejection, HTTP JSON / Form / GET, Forward WS (`/`, `/ws`, `/api`, `/event`),
/// `_async` & `_rate_limited` action suffix handling, and unsupported action error response.
#[tokio::test]
async fn bb_onebot_01_system_auth_and_transports() {
    let mut h = TestHarness::start("bb05-01").await;
    let grp = h
        .core
        .create_group("传输测试群".into(), vec![h.bot.id.clone()])
        .await
        .unwrap();

    // 1. Auth rejection on HTTP POST & GET & WS upgrade
    let unauth_post = h
        .client
        .post(format!("http://{}/get_login_info", h.bot_bind))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_post.status(), StatusCode::UNAUTHORIZED);

    let unauth_get = h
        .client
        .get(format!("http://{}/get_status", h.bot_bind))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_get.status(), StatusCode::UNAUTHORIZED);

    let ws_unauth = connect_async(format!("ws://{}/ws", h.bot_bind)).await;
    assert!(ws_unauth.is_err(), "unauthenticated WS must be rejected");

    // 2. All system & capability actions
    let login = h.call("get_login_info", json!({})).await;
    assert_eq!(login["retcode"], 0);
    assert_eq!(login["data"]["user_id"], 288001122);
    assert_eq!(login["data"]["nickname"], "NapCat兼容Bot");

    let status = h.call("get_status", json!({})).await;
    assert_eq!(status["data"]["online"], true);
    assert_eq!(status["data"]["good"], true);

    let ver = h.call("get_version_info", json!({})).await;
    assert_eq!(ver["data"]["app_name"], "VelaChat");
    assert_eq!(ver["data"]["protocol_version"], "v11");

    assert_eq!(h.call("can_send_image", json!({})).await["data"]["yes"], true);
    assert_eq!(h.call("can_send_record", json!({})).await["data"]["yes"], true);
    assert_eq!(h.call("get_cookies", json!({})).await["data"]["cookies"], "");
    assert_eq!(h.call("get_csrf_token", json!({})).await["data"]["token"], 0);
    assert_eq!(h.call("get_credentials", json!({})).await["data"]["csrf_token"], 0);
    assert_eq!(h.call("clean_cache", json!({})).await["retcode"], 0);

    // 3. HTTP GET query-param call & HTTP application/x-www-form-urlencoded POST
    let get_resp = h
        .client
        .get(format!(
            "http://{}/get_group_info?group_id={}&access_token={}",
            h.bot_bind, grp.numeric_id, h.token
        ))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(get_resp["retcode"], 0);
    assert_eq!(get_resp["data"]["group_name"], "传输测试群");

    let form_resp = h
        .client
        .post(format!("http://{}/send_group_msg", h.bot_bind))
        .header("Authorization", format!("Token {}", h.token))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(format!("group_id={}&message=form+urlencoded+ok", grp.numeric_id))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(form_resp["retcode"], 0);

    // 4. `_async` and `_rate_limited` suffix stripping + unknown action retcode 1400
    assert_eq!(
        h.call(
            "send_group_msg_async",
            json!({ "group_id": grp.numeric_id, "message": "async suffix ok" })
        )
        .await["retcode"],
        0
    );
    assert_eq!(
        h.call(
            "send_private_msg_rate_limited",
            json!({ "user_id": h.core.profile().numeric_id, "message": "rate_limited ok" })
        )
        .await["retcode"],
        0
    );
    let bad = h.call("nonexistent_action_xyz", json!({})).await;
    assert_eq!(bad["status"], "failed");
    assert_eq!(bad["retcode"], 1400);

    // 5. Forward WS `/`, `/api`, and `/event` roles
    let (ws_root, _) = connect_async(format!("ws://{}/?access_token={}", h.bot_bind, h.token))
        .await
        .unwrap();
    let (_, mut root_rx) = ws_root.split();
    let root_lc: Value =
        serde_json::from_str(&timeout(Duration::from_secs(3), root_rx.next()).await.unwrap().unwrap().unwrap().into_text().unwrap()).unwrap();
    assert_eq!(root_lc["meta_event_type"], "lifecycle");

    let (ws_api, _) = connect_async(format!("ws://{}/api?access_token={}", h.bot_bind, h.token))
        .await
        .unwrap();
    let (mut api_tx, mut api_rx) = ws_api.split();
    api_tx
        .send(WsMessage::Text(
            json!({ "action": "get_version_info", "params": {}, "echo": "api-echo-1" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let api_reply: Value =
        serde_json::from_str(&timeout(Duration::from_secs(3), api_rx.next()).await.unwrap().unwrap().unwrap().into_text().unwrap()).unwrap();
    assert_eq!(api_reply["echo"], "api-echo-1");
    assert_eq!(api_reply["data"]["protocol_version"], "v11");

    let (ws_ev, _) = connect_async(format!("ws://{}/event?access_token={}", h.bot_bind, h.token))
        .await
        .unwrap();
    let (_, mut ev_rx) = ws_ev.split();
    let ev_lc: Value =
        serde_json::from_str(&timeout(Duration::from_secs(3), ev_rx.next()).await.unwrap().unwrap().unwrap().into_text().unwrap()).unwrap();
    assert_eq!(ev_lc["meta_event_type"], "lifecycle");

    // Trigger user message and verify BOTH `/event` WS and HTTP POST webhook receive it
    let sent = h
        .core
        .send_user_message(&grp.id, vec![MessageSegment::text("双通道事件验证")])
        .await
        .unwrap();
    let ws_msg: Value =
        serde_json::from_str(&timeout(Duration::from_secs(3), ev_rx.next()).await.unwrap().unwrap().unwrap().into_text().unwrap()).unwrap();
    assert_eq!(ws_msg["post_type"], "message");
    assert_eq!(ws_msg["message_id"], sent.numeric_id);

    let wh_msg = h
        .wait_webhook_matching(|v| v["post_type"] == "message" && v["message_id"] == sent.numeric_id)
        .await;
    assert_eq!(wh_msg["group_id"], grp.numeric_id);

    h.teardown().await;
}

/// BB-05.2: Messaging, all segment types, auto_escape, get_msg, delete_msg (group_recall + friend_recall),
/// get_group_msg_history, get_friend_msg_history, and mark_*_read APIs.
#[tokio::test]
async fn bb_onebot_02_messaging_segments_and_history() {
    let mut h = TestHarness::start("bb05-02").await;
    let grp = h
        .core
        .create_group("消息段与历史群".into(), vec![h.bot.id.clone()])
        .await
        .unwrap();
    let me_num = h.core.profile().numeric_id;

    // 1. User message for reply reference
    let u1 = h
        .core
        .send_user_message(&grp.id, vec![MessageSegment::text("原始消息1")])
        .await
        .unwrap();

    // 2. `send_group_msg` with ALL segment types (text, at, at all, reply, remote image, data-url image,
    //    remote record, remote video, inbound file, face, poke, markdown, share, json, xml, music, location)
    let rich_resp = h
        .call(
            "send_group_msg",
            json!({
                "group_id": grp.numeric_id,
                "message": [
                    { "type": "reply", "data": { "id": u1.numeric_id.to_string() } },
                    { "type": "at", "data": { "qq": me_num.to_string() } },
                    { "type": "at", "data": { "qq": "all" } },
                    { "type": "text", "data": { "text": "富媒体全覆盖 " } },
                    { "type": "image", "data": { "file": format!("http://{}/remote/pic.png", h.mock_addr) } },
                    { "type": "image", "data": { "file": "data:image/png;base64,iVBORw0KGgo=" } },
                    { "type": "record", "data": { "file": format!("http://{}/remote/voice.mp3", h.mock_addr), "duration": 6 } },
                    { "type": "video", "data": { "file": format!("http://{}/remote/clip.mp4", h.mock_addr) } },
                    { "type": "file", "data": { "file": "base64://ZmlsZS1kYXRh", "name": "inline.txt" } },
                    { "type": "face", "data": { "id": "178" } },
                    { "type": "poke", "data": { "qq": me_num.to_string() } },
                    { "type": "markdown", "data": { "content": "**粗体Markdown**" } },
                    { "type": "share", "data": { "title": "分享卡片", "content": "简介", "url": "https://example.com" } },
                    { "type": "json", "data": { "data": "{\"prompt\":\"JSON提示\",\"meta\":{\"detail\":{\"title\":\"JSON卡片\",\"desc\":\"内容\"}}}" } },
                    { "type": "xml", "data": { "data": "<msg>xml内容</msg>" } },
                    { "type": "music", "data": { "type": "custom", "title": "晴天", "singer": "周杰伦", "url": "https://music.example.com" } },
                    { "type": "location", "data": { "lat": "31.23", "lon": "121.47", "title": "上海" } }
                ]
            }),
        )
        .await;
    assert_eq!(rich_resp["retcode"], 0);
    let rich_mid = rich_resp["data"]["message_id"].as_i64().unwrap() as i32;

    let stored = h.core.list_messages(&grp.id, 50).unwrap();
    let rich_msg = stored.iter().find(|m| m.numeric_id == rich_mid).unwrap();
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::Reply { numeric_id: Some(n), .. } if *n == u1.numeric_id)));
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::At { is_all: true, .. })));
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::At { is_all: false, display: Some(d), .. } if d == "协议测试员")));
    assert_eq!(rich_msg.segments.iter().filter(|s| matches!(s, MessageSegment::Image { blob_hash: Some(_), .. })).count(), 2);
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::Record { blob_hash: Some(_), duration_secs: Some(6), .. })));
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::Video { blob_hash: Some(_), .. })));
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::File { blob_hash: Some(_), filename, .. } if filename == "inline.txt")));
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::Face { id } if id == "178")));
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::Poke { .. })));
    assert!(rich_msg.segments.iter().any(|s| matches!(s, MessageSegment::Text { text } if text == "**粗体Markdown**")));
    assert_eq!(rich_msg.segments.iter().filter(|s| matches!(s, MessageSegment::Card { .. })).count(), 5);

    // 3. `auto_escape: true` keeps raw `[CQ:face,id=1]` literal text instead of parsing CQ code
    let esc_resp = h
        .call(
            "send_group_msg",
            json!({
                "group_id": grp.numeric_id,
                "message": "[CQ:face,id=1] literal",
                "auto_escape": true
            }),
        )
        .await;
    assert_eq!(esc_resp["retcode"], 0);
    let esc_mid = esc_resp["data"]["message_id"].as_i64().unwrap() as i32;
    let esc_msg = h.core.list_messages(&grp.id, 50).unwrap().into_iter().find(|m| m.numeric_id == esc_mid).unwrap();
    assert_eq!(esc_msg.segments, vec![MessageSegment::text("[CQ:face,id=1] literal")]);

    // 4. `send_msg` (both group & private) + `send_private_msg` + `get_msg`
    let sm_grp = h
        .call("send_msg", json!({ "message_type": "group", "group_id": grp.numeric_id, "message": "via send_msg group" }))
        .await;
    assert_eq!(sm_grp["retcode"], 0);
    let sm_grp_id = sm_grp["data"]["message_id"].as_i64().unwrap() as i32;

    let gm_grp = h.call("get_msg", json!({ "message_id": sm_grp_id })).await;
    assert_eq!(gm_grp["retcode"], 0);
    assert_eq!(gm_grp["data"]["message_type"], "group");
    assert_eq!(gm_grp["data"]["group_id"], grp.numeric_id);

    let sm_priv = h
        .call("send_msg", json!({ "message_type": "private", "user_id": me_num, "message": "via send_msg private" }))
        .await;
    assert_eq!(sm_priv["retcode"], 0);
    let priv_id_1 = sm_priv["data"]["message_id"].as_i64().unwrap() as i32;

    let sp_resp = h
        .call("send_private_msg", json!({ "user_id": me_num, "message": "via send_private_msg" }))
        .await;
    assert_eq!(sp_resp["retcode"], 0);
    let priv_id_2 = sp_resp["data"]["message_id"].as_i64().unwrap() as i32;

    let gm_priv = h.call("get_msg", json!({ "message_id": priv_id_2 })).await;
    assert_eq!(gm_priv["data"]["message_type"], "private");

    // 5. `get_group_msg_history` (latest + before seq + reverseOrder) & `get_friend_msg_history`
    let gh_latest = h
        .call("get_group_msg_history", json!({ "group_id": grp.numeric_id, "message_seq": 0, "count": 10 }))
        .await;
    let gh_arr = gh_latest["data"]["messages"].as_array().unwrap();
    assert_eq!(gh_arr.len(), 4);
    assert!(gh_arr[0]["message_id"].as_i64().unwrap() < gh_arr[3]["message_id"].as_i64().unwrap());

    let gh_rev = h
        .call("get_group_msg_history", json!({ "group_id": grp.numeric_id, "message_seq": 0, "count": 10, "reverseOrder": true }))
        .await;
    let gh_rev_arr = gh_rev["data"]["messages"].as_array().unwrap();
    assert!(gh_rev_arr[0]["message_id"].as_i64().unwrap() > gh_rev_arr[3]["message_id"].as_i64().unwrap());

    let gh_page = h
        .call("get_group_msg_history", json!({ "group_id": grp.numeric_id, "message_seq": esc_mid, "count": 10 }))
        .await;
    assert!(gh_page["data"]["messages"].as_array().unwrap().iter().all(|m| m["message_id"].as_i64().unwrap() < esc_mid as i64));

    let fh = h
        .call("get_friend_msg_history", json!({ "user_id": me_num, "message_seq": 0, "count": 10 }))
        .await;
    assert_eq!(fh["data"]["messages"].as_array().unwrap().len(), 2);

    // 6. `mark_group_msg_as_read`, `mark_private_msg_as_read`, `mark_msg_as_read`
    assert_eq!(h.call("mark_group_msg_as_read", json!({ "group_id": grp.numeric_id })).await["retcode"], 0);
    assert_eq!(h.call("mark_private_msg_as_read", json!({ "user_id": me_num })).await["retcode"], 0);
    assert_eq!(h.call("mark_msg_as_read", json!({ "message_id": sm_grp_id })).await["retcode"], 0);

    // 7. `delete_msg` emits `group_recall` for group messages AND `friend_recall` for private messages!
    assert_eq!(h.call("delete_msg", json!({ "message_id": sm_grp_id })).await["retcode"], 0);
    h.wait_webhook_matching(|v| v["notice_type"] == "group_recall" && v["message_id"] == sm_grp_id)
        .await;

    assert_eq!(h.call("delete_msg", json!({ "message_id": priv_id_1 })).await["retcode"], 0);
    h.wait_webhook_matching(|v| v["notice_type"] == "friend_recall" && v["message_id"] == priv_id_1)
        .await;

    h.teardown().await;
}

/// BB-05.3: Streaming (`send_msg_stream`) and message editing (`edit_msg`, `update_msg`).
#[tokio::test]
async fn bb_onebot_03_streaming_and_message_editing() {
    let h = TestHarness::start("bb05-03").await;
    let grp = h
        .core
        .create_group("流式编辑群".into(), vec![h.bot.id.clone()])
        .await
        .unwrap();

    // 1. Multi-chunk `send_msg_stream` -> delta append -> done: true
    let s1 = h
        .call(
            "send_msg_stream",
            json!({ "group_id": grp.numeric_id, "stream_id": "st-1", "delta": "Hello ", "done": false }),
        )
        .await;
    assert_eq!(s1["retcode"], 0);
    let mid = s1["data"]["message_id"].as_i64().unwrap() as i32;

    let msg_mid = h.core.list_messages(&grp.id, 10).unwrap().into_iter().find(|m| m.numeric_id == mid).unwrap();
    assert_eq!(msg_mid.status, MessageStatus::Streaming);

    let s2 = h
        .call(
            "send_msg_stream",
            json!({ "group_id": grp.numeric_id, "stream_id": "st-1", "delta": "World!", "done": true }),
        )
        .await;
    assert_eq!(s2["data"]["message_id"], mid);
    let msg_done = h.core.list_messages(&grp.id, 10).unwrap().into_iter().find(|m| m.numeric_id == mid).unwrap();
    assert_eq!(msg_done.status, MessageStatus::Sent);
    assert_eq!(MessageSegment::plain_preview(&msg_done.segments), "Hello World!");

    // 2. `edit_msg` (streaming -> sent) & `update_msg` alias
    let e1 = h
        .call("edit_msg", json!({ "message_id": mid, "message": "Edited v1", "done": false }))
        .await;
    assert_eq!(e1["retcode"], 0);
    let m_e1 = h.core.list_messages(&grp.id, 10).unwrap().into_iter().find(|m| m.numeric_id == mid).unwrap();
    assert_eq!(m_e1.status, MessageStatus::Streaming);
    assert_eq!(MessageSegment::plain_preview(&m_e1.segments), "Edited v1");

    let e2 = h
        .call("update_msg", json!({ "message_id": mid, "message": "Updated v2", "done": true }))
        .await;
    assert_eq!(e2["retcode"], 0);
    let m_e2 = h.core.list_messages(&grp.id, 10).unwrap().into_iter().find(|m| m.numeric_id == mid).unwrap();
    assert_eq!(m_e2.status, MessageStatus::Sent);
    assert_eq!(MessageSegment::plain_preview(&m_e2.segments), "Updated v2");

    // 3. Disabling stream_enabled rejects `send_msg_stream`
    let mut disabled = h.bot.clone();
    disabled.stream_enabled = false;
    h.core.upsert_bot(disabled).await.unwrap();
    let rejected = h
        .call("send_msg_stream", json!({ "group_id": grp.numeric_id, "delta": "nope", "done": true }))
        .await;
    assert_eq!(rejected["retcode"], 1400);

    h.teardown().await;
}

/// BB-05.4: Forward messages (`send_group_forward_msg`, `send_private_forward_msg`, `send_forward_msg`, `get_forward_msg`).
#[tokio::test]
async fn bb_onebot_04_forward_messages_roundtrip() {
    let h = TestHarness::start("bb05-04").await;
    let grp = h
        .core
        .create_group("合并转发群".into(), vec![h.bot.id.clone()])
        .await
        .unwrap();
    let orig = h
        .core
        .send_user_message(&grp.id, vec![MessageSegment::text("被引用转发的历史消息")])
        .await
        .unwrap();

    // 1. `send_group_forward_msg` with BOTH ID-referenced node and custom node
    let gf = h
        .call(
            "send_group_forward_msg",
            json!({
                "group_id": grp.numeric_id,
                "messages": [
                    { "type": "node", "data": { "id": orig.numeric_id.to_string() } },
                    { "type": "node", "data": { "name": "自定义作者", "uin": "10086", "content": "自定义转发正文" } }
                ]
            }),
        )
        .await;
    assert_eq!(gf["retcode"], 0);
    let gf_id = gf["data"]["message_id"].as_i64().unwrap();

    // 2. `get_forward_msg` reconstructs both nodes accurately
    let got = h.call("get_forward_msg", json!({ "id": gf_id })).await;
    assert_eq!(got["retcode"], 0);
    let nodes = got["data"]["messages"].as_array().unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0]["data"]["name"], "协议测试员");
    assert_eq!(nodes[0]["data"]["content"][0]["data"]["text"], "被引用转发的历史消息");
    assert_eq!(nodes[1]["data"]["name"], "自定义作者");
    assert_eq!(nodes[1]["data"]["uin"], "10086");

    // 3. `send_private_forward_msg` & `send_forward_msg` (group + private auto-routing)
    let pf = h
        .call(
            "send_private_forward_msg",
            json!({
                "user_id": h.core.profile().numeric_id,
                "messages": [
                    { "type": "node", "data": { "name": "私聊转发", "uin": "999", "content": "私聊节点" } }
                ]
            }),
        )
        .await;
    assert_eq!(pf["retcode"], 0);
    assert_eq!(
        h.call("get_forward_msg", json!({ "id": pf["data"]["message_id"] })).await["data"]["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    assert_eq!(
        h.call(
            "send_forward_msg",
            json!({
                "group_id": grp.numeric_id,
                "messages": [{ "type": "node", "data": { "name": "A", "uin": "1", "content": "群路由" } }]
            })
        )
        .await["retcode"],
        0
    );
    assert_eq!(
        h.call(
            "send_forward_msg",
            json!({
                "user_id": h.core.profile().numeric_id,
                "messages": [{ "type": "node", "data": { "name": "B", "uin": "2", "content": "私聊路由" } }]
            })
        )
        .await["retcode"],
        0
    );

    h.teardown().await;
}

/// BB-05.5: Reactions (`set_msg_emoji_like`, `fetch_emoji_like`, user reaction -> `group_msg_emoji_like` notice)
/// and Pokes (`send_poke`, `group_poke`, `friend_poke`).
#[tokio::test]
async fn bb_onebot_05_emoji_reactions_and_pokes() {
    let mut h = TestHarness::start("bb05-05").await;
    let grp = h
        .core
        .create_group("互动表情群".into(), vec![h.bot.id.clone()])
        .await
        .unwrap();
    let me_num = h.core.profile().numeric_id;
    let msg = h
        .core
        .send_user_message(&grp.id, vec![MessageSegment::text("给我贴个表情")])
        .await
        .unwrap();

    // 1. `set_msg_emoji_like` with QQ face ID ("76" -> 👍), Unicode codepoint ("128293" -> 🔥), and removal (`set: false`)
    assert_eq!(
        h.call("set_msg_emoji_like", json!({ "message_id": msg.numeric_id, "emoji_id": "76", "set": true }))
            .await["retcode"],
        0
    );
    assert_eq!(
        h.call("set_msg_emoji_like", json!({ "message_id": msg.numeric_id, "emoji_id": "128293", "set": true }))
            .await["retcode"],
        0
    );

    let all_likes = h.call("fetch_emoji_like", json!({ "message_id": msg.numeric_id })).await;
    assert_eq!(all_likes["data"]["emojiLikesList"].as_array().unwrap().len(), 2);

    let fire_only = h
        .call("fetch_emoji_like", json!({ "message_id": msg.numeric_id, "emoji_id": "128293" }))
        .await;
    assert_eq!(fire_only["data"]["emojiLikesList"].as_array().unwrap().len(), 1);
    assert_eq!(fire_only["data"]["emojiLikesList"][0]["emoji"], "🔥");

    assert_eq!(
        h.call("set_msg_emoji_like", json!({ "message_id": msg.numeric_id, "emoji_id": "76", "set": false }))
            .await["retcode"],
        0
    );
    assert_eq!(
        h.call("fetch_emoji_like", json!({ "message_id": msg.numeric_id })).await["data"]["emojiLikesList"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // 2. Human user reacts in UI -> emits `notice.group_msg_emoji_like` webhook to Bot!
    h.core.toggle_reaction(&grp.id, &msg.id, "❤️").await.unwrap();
    let rxn_notice = h
        .wait_webhook_matching(|v| v["notice_type"] == "group_msg_emoji_like" && v["message_id"] == msg.numeric_id)
        .await;
    assert_eq!(rxn_notice["is_add"], true);
    assert_eq!(rxn_notice["likes"][0]["emoji_id"], "66");

    // 3. `send_poke`, `group_poke`, `friend_poke` all fire UiEvent::PokeReceived + `notify.poke` notice
    let mut ui_rx = h.core.subscribe_events();
    assert_eq!(
        h.call("send_poke", json!({ "group_id": grp.numeric_id, "user_id": me_num })).await["retcode"],
        0
    );
    assert_eq!(
        h.call("group_poke", json!({ "group_id": grp.numeric_id, "user_id": me_num })).await["retcode"],
        0
    );
    assert_eq!(
        h.call("friend_poke", json!({ "user_id": me_num })).await["retcode"],
        0
    );

    let mut poke_count = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while poke_count < 3 && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(UiEvent::PokeReceived { sender_name, .. })) =
            timeout(Duration::from_millis(300), ui_rx.recv()).await
        {
            if sender_name == "NapCat兼容Bot" {
                poke_count += 1;
            }
        }
    }
    assert_eq!(poke_count, 3, "all 3 poke APIs must emit UiEvent::PokeReceived");

    h.teardown().await;
}

/// BB-05.6: Media & Files (`upload_group_file`, `upload_private_file`, `get_group_file_system_info`,
/// `get_group_root_files`, `get_group_file_url`, `get_file`, `get_image`, `get_record`, `group_upload` notice).
#[tokio::test]
async fn bb_onebot_06_media_and_group_files() {
    let mut h = TestHarness::start("bb05-06").await;
    let grp = h
        .core
        .create_group("文件媒体群".into(), vec![h.bot.id.clone()])
        .await
        .unwrap();

    // 1. `upload_group_file` + `group_upload` notice
    let up_grp = h
        .call(
            "upload_group_file",
            json!({
                "group_id": grp.numeric_id,
                "file": "base64://aGVsbG8gZ3JvdXAgZmlsZQ==",
                "name": "spec.md"
            }),
        )
        .await;
    assert_eq!(up_grp["retcode"], 0);
    let grp_fid = up_grp["data"]["file_id"].as_str().unwrap().to_string();
    let upload_notice = h
        .wait_webhook_matching(|v| v["notice_type"] == "group_upload" && v["file"]["id"] == grp_fid)
        .await;
    assert_eq!(upload_notice["file"]["name"], "spec.md");

    // 2. `upload_private_file`
    let up_priv = h
        .call(
            "upload_private_file",
            json!({
                "user_id": h.core.profile().numeric_id,
                "file": "base64://cHJpdmF0ZSBmaWxl",
                "name": "secret.txt"
            }),
        )
        .await;
    assert_eq!(up_priv["retcode"], 0);
    let priv_fid = up_priv["data"]["file_id"].as_str().unwrap().to_string();

    // 3. `get_group_file_system_info`, `get_group_root_files`, `get_group_file_url`, `get_file`
    let fs_info = h
        .call("get_group_file_system_info", json!({ "group_id": grp.numeric_id }))
        .await;
    assert_eq!(fs_info["data"]["file_count"], 1);
    assert!(fs_info["data"]["used_space"].as_u64().unwrap() > 0);

    let root_files = h
        .call("get_group_root_files", json!({ "group_id": grp.numeric_id }))
        .await;
    assert_eq!(root_files["data"]["files"][0]["file_id"], grp_fid);
    assert_eq!(root_files["data"]["files"][0]["file_name"], "spec.md");

    let file_url = h
        .call("get_group_file_url", json!({ "group_id": grp.numeric_id, "file_id": grp_fid }))
        .await;
    let url_str = file_url["data"]["url"].as_str().unwrap();
    let fetched_bytes = h.client.get(url_str).send().await.unwrap().bytes().await.unwrap();
    assert_eq!(&fetched_bytes[..], b"hello group file");

    let file_meta = h.call("get_file", json!({ "file_id": priv_fid })).await;
    assert_eq!(file_meta["retcode"], 0);
    assert_eq!(file_meta["data"]["file_name"], "secret.txt");

    // 4. `get_image` & `get_record` resolve cached local blobs
    let media_resp = h
        .call(
            "send_group_msg",
            json!({
                "group_id": grp.numeric_id,
                "message": [
                    { "type": "image", "data": { "file": format!("http://{}/remote/pic.png", h.mock_addr) } },
                    { "type": "record", "data": { "file": format!("http://{}/remote/voice.mp3", h.mock_addr) } }
                ]
            }),
        )
        .await;
    let mid = media_resp["data"]["message_id"].as_i64().unwrap() as i32;
    let m = h.core.list_messages(&grp.id, 20).unwrap().into_iter().find(|x| x.numeric_id == mid).unwrap();
    let img_hash = m.segments.iter().find_map(|s| match s {
        MessageSegment::Image { blob_hash, .. } => blob_hash.clone(),
        _ => None,
    }).unwrap();
    let rec_hash = m.segments.iter().find_map(|s| match s {
        MessageSegment::Record { blob_hash, .. } => blob_hash.clone(),
        _ => None,
    }).unwrap();

    let gi = h.call("get_image", json!({ "file": img_hash })).await;
    assert!(gi["data"]["url"].as_str().unwrap().contains(&img_hash));
    assert!(std::path::Path::new(gi["data"]["file"].as_str().unwrap()).exists());

    let gr = h.call("get_record", json!({ "file": rec_hash })).await;
    assert!(gr["data"]["url"].as_str().unwrap().contains(&rec_hash));
    assert!(std::path::Path::new(gr["data"]["file"].as_str().unwrap()).exists());

    h.teardown().await;
}

/// BB-05.7: Group & user queries (`get_group_list`, `get_group_info`, `get_group_member_list`,
/// `get_group_member_info`, `get_group_honor_info`, `get_friend_list`, `get_stranger_info`).
#[tokio::test]
async fn bb_onebot_07_group_and_user_queries() {
    let h = TestHarness::start("bb05-07").await;
    let mut sibling_bot = BotConfig::new_onebot_default(
        "bot-sibling",
        299887766,
        "协作伙伴Bot",
        "ws://127.0.0.1:19999/ws",
        None,
    );
    sibling_bot.enabled = false;
    h.core.upsert_bot(sibling_bot.clone()).await.unwrap();

    let grp_a = h
        .core
        .create_group("已加入群A".into(), vec![h.bot.id.clone(), sibling_bot.id.clone()])
        .await
        .unwrap();
    let _grp_b = h.core.create_group("未加入群B".into(), vec![]).await.unwrap();

    // `get_group_list` returns ONLY grp_a (membership-scoped)
    let gl = h.call("get_group_list", json!({})).await;
    let list = gl["data"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["group_id"], grp_a.numeric_id);

    // `get_group_info`
    let gi = h.call("get_group_info", json!({ "group_id": grp_a.numeric_id })).await;
    assert_eq!(gi["data"]["group_name"], "已加入群A");
    assert_eq!(gi["data"]["member_count"], 3);

    // `get_group_member_list` & `get_group_member_info`
    let ml = h.call("get_group_member_list", json!({ "group_id": grp_a.numeric_id })).await;
    assert_eq!(ml["data"].as_array().unwrap().len(), 3);

    let mi = h
        .call(
            "get_group_member_info",
            json!({ "group_id": grp_a.numeric_id, "user_id": sibling_bot.numeric_id }),
        )
        .await;
    assert_eq!(mi["data"]["nickname"], "协作伙伴Bot");

    // `get_group_honor_info`
    let honor = h
        .call("get_group_honor_info", json!({ "group_id": grp_a.numeric_id, "type": "all" }))
        .await;
    assert_eq!(honor["data"]["group_id"], grp_a.numeric_id);

    // `get_friend_list` includes local user AND sibling bot
    let fl = h.call("get_friend_list", json!({})).await;
    let friends = fl["data"].as_array().unwrap();
    assert!(friends.iter().any(|f| f["user_id"] == h.core.profile().numeric_id && f["nickname"] == "协议测试员"));
    assert!(friends.iter().any(|f| f["user_id"] == sibling_bot.numeric_id && f["nickname"] == "协作伙伴Bot"));

    // `get_stranger_info` resolves real nicknames for user & bot, and gracefully formats unknown IDs
    assert_eq!(
        h.call("get_stranger_info", json!({ "user_id": h.core.profile().numeric_id })).await["data"]["nickname"],
        "协议测试员"
    );
    assert_eq!(
        h.call("get_stranger_info", json!({ "user_id": sibling_bot.numeric_id })).await["data"]["nickname"],
        "协作伙伴Bot"
    );
    assert_eq!(
        h.call("get_stranger_info", json!({ "user_id": 123456789 })).await["data"]["nickname"],
        "User-123456789"
    );

    h.teardown().await;
}

/// BB-05.8: Full group governance, notices, and essence messages (`set_group_ban`, `set_group_whole_ban`,
/// `set_group_kick`, `set_group_admin`, `set_group_card`, `set_group_special_title`, `set_group_name`,
/// `_send_group_notice`, `_get_group_notice`, `set_essence_msg`, `get_essence_msg_list`, `delete_essence_msg`,
/// `set_group_leave`), including RBAC enforcement and notice events.
#[tokio::test]
async fn bb_onebot_08_group_governance_notices_and_essence() {
    let mut h = TestHarness::start("bb05-08").await;
    let mut target_bot = BotConfig::new_onebot_default(
        "bot-member-target",
        277665544,
        "普通成员Bot",
        "ws://127.0.0.1:19998/ws",
        None,
    );
    target_bot.enabled = false;
    h.core.upsert_bot(target_bot.clone()).await.unwrap();

    let grp = h
        .core
        .create_group("群治理测试群".into(), vec![h.bot.id.clone(), target_bot.id.clone()])
        .await
        .unwrap();
    let msg = h
        .core
        .send_user_message(&grp.id, vec![MessageSegment::text("精华候选消息")])
        .await
        .unwrap();

    // 1. RBAC: Non-admin bot cannot modify group notice or rename group
    assert_eq!(
        h.call("_send_group_notice", json!({ "group_id": grp.numeric_id, "content": "越权公告" }))
            .await["retcode"],
        1400
    );

    // Promote bot to Admin (also verify `notice.group_admin` set event!)
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::SetMemberRole {
                target_user_id: h.bot.id.clone(),
                role: MemberRole::Admin,
            },
        )
        .await
        .unwrap();
    let bot_num = h.bot.numeric_id;
    let adm_notice = h
        .wait_webhook_matching(|v| v["notice_type"] == "group_admin" && v["user_id"] == bot_num)
        .await;
    assert_eq!(adm_notice["sub_type"], "set");

    // 2. `_send_group_notice` + `_get_group_notice`
    assert_eq!(
        h.call("_send_group_notice", json!({ "group_id": grp.numeric_id, "content": "新群公告内容" }))
            .await["retcode"],
        0
    );
    let notices = h.call("_get_group_notice", json!({ "group_id": grp.numeric_id })).await;
    assert_eq!(notices["data"][0]["message"]["text"], "新群公告内容");

    // 3. `set_group_name`
    assert_eq!(
        h.call("set_group_name", json!({ "group_id": grp.numeric_id, "group_name": "已改名治理群" }))
            .await["retcode"],
        0
    );
    assert_eq!(
        h.call("get_group_info", json!({ "group_id": grp.numeric_id })).await["data"]["group_name"],
        "已改名治理群"
    );

    // 4. `set_group_card` + `group_card` notice + `set_group_special_title`
    assert_eq!(
        h.call("set_group_card", json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id, "card": "新名片" }))
            .await["retcode"],
        0
    );
    let card_notice = h
        .wait_webhook_matching(|v| v["notice_type"] == "group_card" && v["user_id"] == target_bot.numeric_id)
        .await;
    assert_eq!(card_notice["card_new"], "新名片");

    assert_eq!(
        h.call(
            "set_group_special_title",
            json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id, "special_title": "荣誉头衔" })
        )
        .await["retcode"],
        0
    );
    assert_eq!(
        h.call("get_group_member_info", json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id }))
            .await["data"]["card"],
        "荣誉头衔"
    );

    // 5. `set_group_ban` (ban + lift_ban) & `set_group_whole_ban` (enable + disable)
    assert_eq!(
        h.call("set_group_ban", json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id, "duration": 600 }))
            .await["retcode"],
        0
    );
    let ban_ev = h
        .wait_webhook_matching(|v| v["notice_type"] == "group_ban" && v["user_id"] == target_bot.numeric_id && v["sub_type"] == "ban")
        .await;
    assert_eq!(ban_ev["duration"], 600);

    assert_eq!(
        h.call("set_group_ban", json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id, "duration": 0 }))
            .await["retcode"],
        0
    );
    h.wait_webhook_matching(|v| v["notice_type"] == "group_ban" && v["user_id"] == target_bot.numeric_id && v["sub_type"] == "lift_ban")
        .await;

    assert_eq!(
        h.call("set_group_whole_ban", json!({ "group_id": grp.numeric_id, "enable": true })).await["retcode"],
        0
    );
    h.wait_webhook_matching(|v| v["notice_type"] == "group_ban" && v["user_id"] == 0 && v["sub_type"] == "ban")
        .await;
    assert_eq!(
        h.call("set_group_whole_ban", json!({ "group_id": grp.numeric_id, "enable": false })).await["retcode"],
        0
    );
    h.wait_webhook_matching(|v| v["notice_type"] == "group_ban" && v["user_id"] == 0 && v["sub_type"] == "lift_ban")
        .await;

    // 6. `set_group_admin`: admin bot rejected (owner-only), global `__onebot_server__` succeeds!
    assert_eq!(
        h.call("set_group_admin", json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id, "enable": true }))
            .await["retcode"],
        1400
    );
    let srv_addr = h
        .core
        .configure_onebot_server(OneBotServerConfig {
            enabled: true,
            bind_addr: "127.0.0.1:0".into(),
            access_token: Some("owner-tok".into()),
            self_bot_id: None,
        })
        .await
        .unwrap()
        .unwrap();
    let owner_adm = h
        .client
        .post(format!("http://{srv_addr}/set_group_admin"))
        .header("Authorization", "Bearer owner-tok")
        .json(&json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id, "enable": true }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(owner_adm["retcode"], 0);
    assert_eq!(
        h.call("get_group_member_info", json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id }))
            .await["data"]["role"],
        "admin"
    );

    // 7. `set_essence_msg` + `get_essence_msg_list` + `delete_essence_msg`
    assert_eq!(
        h.call("set_essence_msg", json!({ "message_id": msg.numeric_id })).await["retcode"],
        0
    );
    let ess_list = h
        .call("get_essence_msg_list", json!({ "group_id": grp.numeric_id }))
        .await;
    assert_eq!(ess_list["data"].as_array().unwrap().len(), 1);
    assert_eq!(ess_list["data"][0]["message_id"], msg.numeric_id);

    assert_eq!(
        h.call("delete_essence_msg", json!({ "message_id": msg.numeric_id })).await["retcode"],
        0
    );
    assert_eq!(
        h.call("get_essence_msg_list", json!({ "group_id": grp.numeric_id })).await["data"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // 8. `set_group_kick` + `group_decrease.kick` notice
    assert_eq!(
        h.call("set_group_kick", json!({ "group_id": grp.numeric_id, "user_id": target_bot.numeric_id }))
            .await["retcode"],
        0
    );
    h.wait_webhook_matching(|v| v["notice_type"] == "group_decrease" && v["sub_type"] == "kick" && v["user_id"] == target_bot.numeric_id)
        .await;

    // 9. `set_group_leave` + `group_decrease.leave` notice + bot no longer sees group in `get_group_list`
    assert_eq!(
        h.call("set_group_leave", json!({ "group_id": grp.numeric_id })).await["retcode"],
        0
    );
    h.wait_webhook_matching(|v| v["notice_type"] == "group_decrease" && v["sub_type"] == "leave" && v["user_id"] == bot_num)
        .await;
    assert_eq!(h.call("get_group_list", json!({})).await["data"].as_array().unwrap().len(), 0);

    h.teardown().await;
}

/// BB-05.9: Multi-announcement with transactional single-pin invariant, OneBot notice sync,
/// whole-group ban & personal mute send-enforcement, and essence message UI event closure.
#[tokio::test]
async fn bb_onebot_09_multi_announcements_whole_ban_and_essence() {
    let h = TestHarness::start("bb05-09").await;
    let grp = h
        .core
        .create_group("多公告与禁言验证群".into(), vec![h.bot.id.clone()])
        .await
        .unwrap();

    // Promote bot to Admin so it can also interact with group notices & essences via OneBot
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::SetMemberRole {
                target_user_id: h.bot.id.clone(),
                role: MemberRole::Admin,
            },
        )
        .await
        .unwrap();

    let mut ui_rx = h.core.subscribe_events();

    // 1. Multi-announcement creation & transactional single-pin invariant
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::CreateAnnouncement {
                id: Some("ann-1".into()),
                content: "第一条置顶公告".into(),
                pinned: true,
            },
        )
        .await
        .unwrap();
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::CreateAnnouncement {
                id: Some("ann-2".into()),
                content: "第二条普通公告".into(),
                pinned: false,
            },
        )
        .await
        .unwrap();
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::CreateAnnouncement {
                id: Some("ann-3".into()),
                content: "第三条新置顶公告".into(),
                pinned: true,
            },
        )
        .await
        .unwrap();

    let list = h.core.list_group_announcements(&grp.id).unwrap();
    assert_eq!(list.len(), 3, "group must store multiple announcements");
    assert_eq!(
        list.iter().filter(|a| a.pinned).count(),
        1,
        "at most ONE announcement may be pinned per group"
    );
    assert_eq!(list[0].id, "ann-3", "pinned announcement must be ordered first");
    assert!(list[0].pinned);

    // Pin ann-2 -> atomically unpins ann-3
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::PinAnnouncement {
                id: "ann-2".into(),
                pinned: true,
            },
        )
        .await
        .unwrap();
    let list = h.core.list_group_announcements(&grp.id).unwrap();
    assert_eq!(list.iter().filter(|a| a.pinned).count(), 1);
    assert_eq!(list[0].id, "ann-2");

    // Edit ann-2 & verify content updated
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::UpdateAnnouncement {
                id: "ann-2".into(),
                content: "第二条公告（已修订）".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        h.core.list_group_announcements(&grp.id).unwrap()[0].content,
        "第二条公告（已修订）"
    );

    // Delete ann-1 -> 2 announcements remain
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::DeleteAnnouncement {
                id: "ann-1".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(h.core.list_group_announcements(&grp.id).unwrap().len(), 2);

    // OneBot `_send_group_notice` appends a 3rd announcement (does not wipe older ones)
    assert_eq!(
        h.call(
            "_send_group_notice",
            json!({ "group_id": grp.numeric_id, "content": "来自Bot的新公告", "pinned": false })
        )
        .await["retcode"],
        0
    );
    let notices = h
        .call("_get_group_notice", json!({ "group_id": grp.numeric_id }))
        .await;
    let notice_arr = notices["data"].as_array().unwrap();
    assert_eq!(notice_arr.len(), 3);
    assert_eq!(notice_arr[0]["pinned"], true);
    assert_eq!(notice_arr[0]["message"]["text"], "第二条公告（已修订）");
    assert!(notice_arr
        .iter()
        .any(|n| n["message"]["text"] == "来自Bot的新公告" && n["pinned"] == false));

    // Unpin ann-2 -> 0 pinned announcements remain
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::PinAnnouncement {
                id: "ann-2".into(),
                pinned: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        h.core
            .list_group_announcements(&grp.id)
            .unwrap()
            .iter()
            .filter(|a| a.pinned)
            .count(),
        0
    );

    // 2. Essence message UI governance + OneBot sync
    let msg = h
        .core
        .send_user_message(&grp.id, vec![MessageSegment::text("全群置顶干货总结")])
        .await
        .unwrap();
    h.core
        .apply_governance(
            &grp.id,
            GovernanceAction::SetEssenceMessage {
                message_id: msg.id.clone(),
                add: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(h.core.list_essence_message_ids(&grp.id).unwrap(), vec![msg.id.clone()]);
    assert_eq!(
        h.call("get_essence_msg_list", json!({ "group_id": grp.numeric_id })).await["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // Remove essence via OneBot -> UI event + storage both cleared
    assert_eq!(
        h.call("delete_essence_msg", json!({ "message_id": msg.numeric_id })).await["retcode"],
        0
    );
    assert!(h.core.list_essence_message_ids(&grp.id).unwrap().is_empty());

    // 3. Whole-group ban & personal mute send-enforcement
    h.core
        .apply_governance(&grp.id, GovernanceAction::SetWholeBan { enabled: true })
        .await
        .unwrap();
    assert!(h.core.is_group_whole_banned(&grp.id).unwrap());

    // Owner is exempt from whole-group ban
    h.core
        .send_user_message(&grp.id, vec![MessageSegment::text("群主在全员禁言下仍可发言")])
        .await
        .expect("owner must be exempt from whole-group ban");

    // Start global OneBot HTTP server so we can demote/ban/unban the local user in pure black-box mode
    let srv_addr = h
        .core
        .configure_onebot_server(OneBotServerConfig {
            enabled: true,
            bind_addr: "127.0.0.1:0".into(),
            access_token: Some("gov-tok".into()),
            self_bot_id: None,
        })
        .await
        .unwrap()
        .unwrap();
    let me_num = h.core.profile().numeric_id;

    // Demote local user to regular Member -> whole-group ban now blocks sending!
    let demote = h
        .client
        .post(format!("http://{srv_addr}/set_group_admin"))
        .header("Authorization", "Bearer gov-tok")
        .json(&json!({ "group_id": grp.numeric_id, "user_id": me_num, "enable": false }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(demote["retcode"], 0);

    let err = h
        .core
        .send_user_message(&grp.id, vec![MessageSegment::text("普通成员尝试发言")])
        .await
        .expect_err("regular member must be blocked during whole-group ban");
    assert!(
        err.to_string().contains("全员禁言"),
        "expected whole-ban error message, got: {err}"
    );

    // Lift whole-group ban via OneBot -> regular member can send again!
    assert_eq!(
        h.call("set_group_whole_ban", json!({ "group_id": grp.numeric_id, "enable": false }))
            .await["retcode"],
        0
    );
    assert!(!h.core.is_group_whole_banned(&grp.id).unwrap());
    h.core
        .send_user_message(&grp.id, vec![MessageSegment::text("解禁后恢复发言")])
        .await
        .expect("regular member can send after whole-group ban lifted");

    // Personal mute blocks regular member, lifting personal mute restores sending
    assert_eq!(
        h.call(
            "set_group_ban",
            json!({ "group_id": grp.numeric_id, "user_id": me_num, "duration": 600 })
        )
        .await["retcode"],
        0
    );
    let mute_err = h
        .core
        .send_user_message(&grp.id, vec![MessageSegment::text("个人禁言中尝试发言")])
        .await
        .expect_err("individually muted member must be blocked");
    assert!(
        mute_err.to_string().contains("禁言中"),
        "expected personal mute error message, got: {mute_err}"
    );

    assert_eq!(
        h.call(
            "set_group_ban",
            json!({ "group_id": grp.numeric_id, "user_id": me_num, "duration": 0 })
        )
        .await["retcode"],
        0
    );
    h.core
        .send_user_message(&grp.id, vec![MessageSegment::text("解除个人禁言后发言")])
        .await
        .expect("member can send after personal mute lifted");

    // Verify all 3 new UiEvents were actually emitted over the live broadcast channel
    let mut saw_ann = false;
    let mut saw_ess = false;
    let mut saw_whole_ban = false;
    while let Ok(ev) = ui_rx.try_recv() {
        match ev {
            UiEvent::GroupAnnouncementsUpdated { group_id, .. } if group_id == grp.id => {
                saw_ann = true;
            }
            UiEvent::GroupEssencesUpdated { group_id, .. } if group_id == grp.id => {
                saw_ess = true;
            }
            UiEvent::GroupWholeBanUpdated { group_id, .. } if group_id == grp.id => {
                saw_whole_ban = true;
            }
            _ => {}
        }
    }
    assert!(saw_ann, "must emit UiEvent::GroupAnnouncementsUpdated");
    assert!(saw_ess, "must emit UiEvent::GroupEssencesUpdated");
    assert!(saw_whole_ban, "must emit UiEvent::GroupWholeBanUpdated");

    h.teardown().await;
}
