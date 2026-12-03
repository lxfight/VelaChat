use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use vela_protocol::{
    BotConfig, BotConnectionState, BotProtocolMode, ChatMessage, Conversation, ConversationKind,
    MemberRole, OneBotServerConfig, ProtocolDirection, ProtocolLogEntry,
};

use crate::codec::to_onebot_segments;
use crate::server::OneBotHttpWsServer;

#[derive(Debug, Deserialize)]
pub struct OneBotApiRequest {
    pub action: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub echo: Option<Value>,
}

pub trait OneBotCallbacks: Send + Sync + 'static {
    fn on_status_changed(&self, bot_id: String, state: BotConnectionState);
    fn on_protocol_log(&self, entry: ProtocolLogEntry);
    fn on_api_request(
        &self,
        bot_id: String,
        req: OneBotApiRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + Send>>;
}

struct BotSessionHandle {
    outbound_tx: mpsc::UnboundedSender<String>,
    task: JoinHandle<()>,
}

impl Drop for BotSessionHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Formats a `ChatMessage` into a canonical OneBot v11 `message` event JSON object.
pub fn format_onebot_message_event(
    self_numeric_id: i64,
    conversation: &Conversation,
    msg: &ChatMessage,
    sender_card: Option<&str>,
    sender_role: MemberRole,
    media_base_url: Option<&str>,
) -> Value {
    let (ob_segments, raw_message) = to_onebot_segments(&msg.segments, media_base_url);
    let time_secs = msg.timestamp / 1000;

    match conversation.kind {
        ConversationKind::Private => json!({
            "time": time_secs,
            "self_id": self_numeric_id,
            "post_type": "message",
            "message_type": "private",
            "sub_type": "friend",
            "message_id": msg.numeric_id,
            "message_seq": msg.numeric_id,
            "real_id": msg.numeric_id,
            "user_id": msg.sender_numeric_id,
            "message": ob_segments,
            "raw_message": raw_message,
            "font": 0,
            "sender": {
                "user_id": msg.sender_numeric_id,
                "nickname": msg.sender_name,
                "sex": "unknown",
                "age": 0
            }
        }),
        ConversationKind::Group => json!({
            "time": time_secs,
            "self_id": self_numeric_id,
            "post_type": "message",
            "message_type": "group",
            "sub_type": "normal",
            "message_id": msg.numeric_id,
            "message_seq": msg.numeric_id,
            "real_id": msg.numeric_id,
            "group_id": conversation.numeric_id,
            "user_id": msg.sender_numeric_id,
            "anonymous": Value::Null,
            "message": ob_segments,
            "raw_message": raw_message,
            "font": 0,
            "sender": {
                "user_id": msg.sender_numeric_id,
                "nickname": msg.sender_name,
                "card": sender_card.unwrap_or(""),
                "sex": "unknown",
                "age": 0,
                "area": "",
                "level": "1",
                "role": sender_role.as_onebot_str(),
                "title": ""
            }
        }),
    }
}

/// Manages Reverse WS, Forward WS, and HTTP API + HTTP POST sessions for multiple OneBot v11 endpoints.
#[derive(Clone)]
pub struct OneBotGateway {
    sessions: Arc<Mutex<HashMap<String, BotSessionHandle>>>,
    callbacks: Arc<dyn OneBotCallbacks>,
    media_base_url: Option<String>,
}

impl OneBotGateway {
    pub fn new(callbacks: Arc<dyn OneBotCallbacks>, media_base_url: Option<String>) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            callbacks,
            media_base_url,
        }
    }

    pub fn media_base_url(&self) -> Option<&str> {
        self.media_base_url.as_deref()
    }

    pub async fn start_or_restart_bot(&self, config: BotConfig) {
        self.stop_bot(&config.id).await;
        if !config.enabled {
            self.callbacks
                .on_status_changed(config.id.clone(), BotConnectionState::Disconnected);
            return;
        }

        let (tx, rx) = mpsc::unbounded_channel::<String>();
        let callbacks = Arc::clone(&self.callbacks);
        let bot_id = config.id.clone();

        let task = tokio::spawn(async move {
            match config.protocol_mode {
                BotProtocolMode::ReverseWs => {
                    run_reverse_ws_loop(config, rx, callbacks).await;
                }
                BotProtocolMode::ForwardWs | BotProtocolMode::HttpApi => {
                    run_server_bot_loop(config, rx, callbacks).await;
                }
            }
        });

        let mut guard = self.sessions.lock().await;
        guard.insert(
            bot_id,
            BotSessionHandle {
                outbound_tx: tx,
                task,
            },
        );
    }

    pub async fn stop_bot(&self, bot_id: &str) {
        let mut guard = self.sessions.lock().await;
        if let Some(handle) = guard.remove(bot_id) {
            handle.task.abort();
        }
        self.callbacks
            .on_status_changed(bot_id.to_string(), BotConnectionState::Disconnected);
    }

    pub async fn stop_all(&self) {
        let mut guard = self.sessions.lock().await;
        for (_, handle) in guard.drain() {
            handle.task.abort();
        }
    }

    pub async fn push_message_event(
        &self,
        bot: &BotConfig,
        conversation: &Conversation,
        msg: &ChatMessage,
        sender_card: Option<&str>,
        sender_role: MemberRole,
    ) {
        let event = format_onebot_message_event(
            bot.numeric_id,
            conversation,
            msg,
            sender_card,
            sender_role,
            self.media_base_url.as_deref(),
        );
        let payload = event.to_string();
        let guard = self.sessions.lock().await;
        if let Some(handle) = guard.get(&bot.id) {
            let _ = handle.outbound_tx.send(payload);
        }
    }

    pub async fn push_raw_event(&self, bot_id: &str, event: Value) {
        let payload = event.to_string();
        let guard = self.sessions.lock().await;
        if let Some(handle) = guard.get(bot_id) {
            let _ = handle.outbound_tx.send(payload);
        }
    }

    pub async fn broadcast_raw_event(&self, event: &Value) {
        let payload = event.to_string();
        let guard = self.sessions.lock().await;
        for handle in guard.values() {
            let _ = handle.outbound_tx.send(payload.clone());
        }
    }
}

async fn run_reverse_ws_loop(
    config: BotConfig,
    mut outbound_rx: mpsc::UnboundedReceiver<String>,
    callbacks: Arc<dyn OneBotCallbacks>,
) {
    let mut backoff_ms: u64 = 1000;

    loop {
        callbacks.on_status_changed(config.id.clone(), BotConnectionState::Connecting);

        let req = match build_ws_request(&config) {
            Ok(r) => r,
            Err(err) => {
                callbacks.on_status_changed(config.id.clone(), BotConnectionState::Error(err));
                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms * 2).min(30_000);
                continue;
            }
        };

        match tokio_tungstenite::connect_async(req).await {
            Ok((ws_stream, _)) => {
                backoff_ms = 1000;
                callbacks.on_status_changed(config.id.clone(), BotConnectionState::Connected);
                tracing::info!(bot_id = %config.id, url = %config.ws_url, "OneBot reverse WS connected");

                let (mut sink, mut stream) = ws_stream.split();

                // Send OneBot v11 lifecycle connect event immediately.
                let lifecycle = json!({
                    "time": Utc::now().timestamp(),
                    "self_id": config.numeric_id,
                    "post_type": "meta_event",
                    "meta_event_type": "lifecycle",
                    "sub_type": "connect"
                })
                .to_string();
                log_frame(&callbacks, &config.id, ProtocolDirection::Outbound, &lifecycle);
                if sink.send(WsMessage::Text(lifecycle.into())).await.is_err() {
                    continue;
                }

                let hb_ms = config.heartbeat_interval_ms.max(3000);
                let mut heartbeat = tokio::time::interval(Duration::from_millis(hb_ms));
                heartbeat.tick().await; // skip immediate first tick

                loop {
                    tokio::select! {
                        maybe_out = outbound_rx.recv() => {
                            match maybe_out {
                                Some(payload) => {
                                    log_frame(&callbacks, &config.id, ProtocolDirection::Outbound, &payload);
                                    if sink.send(WsMessage::Text(payload.into())).await.is_err() {
                                        break;
                                    }
                                }
                                None => return,
                            }
                        }
                        _ = heartbeat.tick() => {
                            let hb = json!({
                                "time": Utc::now().timestamp(),
                                "self_id": config.numeric_id,
                                "post_type": "meta_event",
                                "meta_event_type": "heartbeat",
                                "status": { "online": true, "good": true },
                                "interval": hb_ms
                            }).to_string();
                            if sink.send(WsMessage::Text(hb.into())).await.is_err() {
                                break;
                            }
                        }
                        maybe_in = stream.next() => {
                            match maybe_in {
                                Some(Ok(WsMessage::Text(text))) => {
                                    let raw = text.to_string();
                                    log_frame(&callbacks, &config.id, ProtocolDirection::Inbound, &raw);
                                    match serde_json::from_str::<OneBotApiRequest>(&raw) {
                                        Ok(api_req) => {
                                            let response = callbacks.on_api_request(config.id.clone(), api_req).await;
                                            let resp_text = response.to_string();
                                            log_frame(&callbacks, &config.id, ProtocolDirection::Outbound, &resp_text);
                                            if sink.send(WsMessage::Text(resp_text.into())).await.is_err() {
                                                break;
                                            }
                                        }
                                        Err(err) => {
                                            tracing::warn!(bot_id = %config.id, "invalid OneBot API request: {err}");
                                        }
                                    }
                                }
                                Some(Ok(WsMessage::Ping(payload))) => {
                                    if sink.send(WsMessage::Pong(payload)).await.is_err() {
                                        break;
                                    }
                                }
                                Some(Ok(WsMessage::Close(_))) | None => break,
                                Some(Err(err)) => {
                                    tracing::warn!(bot_id = %config.id, "OneBot WS error: {err}");
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                }

                callbacks.on_status_changed(config.id.clone(), BotConnectionState::Disconnected);
            }
            Err(err) => {
                callbacks.on_status_changed(
                    config.id.clone(),
                    BotConnectionState::Error(err.to_string()),
                );
            }
        }

        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
        backoff_ms = (backoff_ms * 2).min(30_000);
    }
}

fn build_ws_request(
    config: &BotConfig,
) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, String> {
    let mut req = config
        .ws_url
        .as_str()
        .into_client_request()
        .map_err(|e| format!("invalid ws url: {e}"))?;
    let headers = req.headers_mut();
    headers.insert(
        "X-Self-ID",
        HeaderValue::from_str(&config.numeric_id.to_string())
            .map_err(|e| format!("invalid self id header: {e}"))?,
    );
    headers.insert("X-Client-Role", HeaderValue::from_static("Universal"));
    if let Some(token) = config
        .access_token
        .as_deref()
        .filter(|t| !t.trim().is_empty())
    {
        let auth = format!("Bearer {}", token.trim());
        headers.insert(
            "Authorization",
            HeaderValue::from_str(&auth).map_err(|e| format!("invalid token header: {e}"))?,
        );
    }
    Ok(req)
}

fn normalize_bind_addr(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .or_else(|| trimmed.strip_prefix("ws://"))
        .or_else(|| trimmed.strip_prefix("wss://"))
        .unwrap_or(trimmed);
    let host_port = stripped.split('/').next().unwrap_or("").trim();
    if host_port.is_empty() {
        None
    } else {
        Some(host_port.to_string())
    }
}

async fn run_server_bot_loop(
    config: BotConfig,
    mut outbound_rx: mpsc::UnboundedReceiver<String>,
    callbacks: Arc<dyn OneBotCallbacks>,
) {
    callbacks.on_status_changed(config.id.clone(), BotConnectionState::Connecting);
    let Some(bind_addr) = normalize_bind_addr(&config.ws_url) else {
        callbacks.on_status_changed(
            config.id.clone(),
            BotConnectionState::Error("未配置有效的本地监听地址".to_string()),
        );
        return;
    };
    let srv_cfg = OneBotServerConfig {
        enabled: true,
        bind_addr: bind_addr.clone(),
        access_token: config.access_token.clone(),
        self_bot_id: Some(config.id.clone()),
    };
    let server = match OneBotHttpWsServer::start(
        &srv_cfg,
        config.id.clone(),
        config.numeric_id,
        config.heartbeat_interval_ms,
        Arc::clone(&callbacks),
    )
    .await
    {
        Ok(s) => s,
        Err(err) => {
            callbacks.on_status_changed(
                config.id.clone(),
                BotConnectionState::Error(format!("bind {bind_addr} failed: {err}")),
            );
            return;
        }
    };

    let post_url = config
        .http_post_url
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let post_client = post_url.as_ref().map(|_| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("VelaChat-OneBot/11")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    });

    callbacks.on_status_changed(config.id.clone(), BotConnectionState::Connected);
    let lifecycle = json!({
        "time": Utc::now().timestamp(),
        "self_id": config.numeric_id,
        "post_type": "meta_event",
        "meta_event_type": "lifecycle",
        "sub_type": "enable",
        "bind_addr": server.addr().to_string(),
    })
    .to_string();
    log_frame(&callbacks, &config.id, ProtocolDirection::Outbound, &lifecycle);
    if let (Some(url), Some(client)) = (&post_url, &post_client) {
        spawn_http_post_delivery(
            client.clone(),
            url.clone(),
            config.numeric_id,
            config.access_token.clone(),
            lifecycle,
        );
    }

    while let Some(payload) = outbound_rx.recv().await {
        log_frame(&callbacks, &config.id, ProtocolDirection::Outbound, &payload);
        server.push_event(payload.clone());
        if let (Some(url), Some(client)) = (&post_url, &post_client) {
            spawn_http_post_delivery(
                client.clone(),
                url.clone(),
                config.numeric_id,
                config.access_token.clone(),
                payload,
            );
        }
    }

    server.shutdown();
    callbacks.on_status_changed(config.id.clone(), BotConnectionState::Disconnected);
}

fn spawn_http_post_delivery(
    client: reqwest::Client,
    url: String,
    self_numeric_id: i64,
    access_token: Option<String>,
    payload: String,
) {
    tokio::spawn(async move {
        let mut req = client
            .post(&url)
            .header("Content-Type", "application/json")
            .header("X-Self-ID", self_numeric_id.to_string())
            .body(payload);
        if let Some(tok) = access_token.as_deref().filter(|t| !t.trim().is_empty()) {
            req = req.header("Authorization", format!("Bearer {}", tok.trim()));
        }
        if let Err(err) = req.send().await {
            tracing::warn!(url = %url, "OneBot HTTP POST event delivery failed: {err}");
        }
    });
}

fn log_frame(
    callbacks: &Arc<dyn OneBotCallbacks>,
    bot_id: &str,
    direction: ProtocolDirection,
    payload: &str,
) {
    callbacks.on_protocol_log(ProtocolLogEntry {
        timestamp: Utc::now().timestamp_millis(),
        bot_id: bot_id.to_string(),
        direction,
        payload: payload.to_string(),
    });
}
