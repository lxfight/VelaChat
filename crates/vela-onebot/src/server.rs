use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{Message as AxumWsMsg, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use vela_protocol::{OneBotServerConfig, ProtocolDirection, ProtocolLogEntry};

use crate::client::{OneBotApiRequest, OneBotCallbacks};

#[derive(Clone, Copy, PartialEq, Eq)]
enum WsRole {
    Universal,
    ApiOnly,
    EventOnly,
}

#[derive(Clone)]
struct ServerState {
    bot_id: String,
    self_numeric_id: i64,
    heartbeat_interval_ms: u64,
    access_token: Option<String>,
    callbacks: Arc<dyn OneBotCallbacks>,
    events_tx: broadcast::Sender<String>,
}

/// OneBot v11 HTTP API + Forward WebSocket server supporting Universal (`/`, `/ws`),
/// API-only (`/api`), Event-only (`/event`), JSON & form-urlencoded POST, and GET query actions.
pub struct OneBotHttpWsServer {
    addr: SocketAddr,
    events_tx: broadcast::Sender<String>,
    task: JoinHandle<()>,
}

impl OneBotHttpWsServer {
    pub async fn start(
        config: &OneBotServerConfig,
        bot_id: String,
        self_numeric_id: i64,
        heartbeat_interval_ms: u64,
        callbacks: Arc<dyn OneBotCallbacks>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(&config.bind_addr).await?;
        let addr = listener.local_addr()?;
        let (events_tx, _) = broadcast::channel(512);

        let state = ServerState {
            bot_id,
            self_numeric_id,
            heartbeat_interval_ms: heartbeat_interval_ms.max(3000),
            access_token: config
                .access_token
                .clone()
                .filter(|t| !t.trim().is_empty()),
            callbacks,
            events_tx: events_tx.clone(),
        };

        let app = Router::new()
            .route("/", get(ws_upgrade_universal))
            .route("/ws", get(ws_upgrade_universal))
            .route("/api", get(ws_upgrade_api))
            .route("/event", get(ws_upgrade_event))
            .route("/{action}", post(http_action_post).get(http_action_get))
            .with_state(state);

        let task = tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, app).await {
                tracing::warn!("OneBot HTTP/WS server stopped: {err}");
            }
        });

        tracing::info!("OneBot v11 HTTP/Forward-WS server listening on http://{addr}");
        Ok(Self {
            addr,
            events_tx,
            task,
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn push_event(&self, payload: String) {
        let _ = self.events_tx.send(payload);
    }

    pub fn shutdown(self) {
        self.task.abort();
    }
}

impl Drop for OneBotHttpWsServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn check_auth(
    expected: Option<&str>,
    headers: &HeaderMap,
    query: &HashMap<String, String>,
) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if let Some(tok) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("Token "))
        {
            if tok.trim() == expected {
                return true;
            }
        }
    }
    if let Some(tok) = query.get("access_token") {
        if tok.trim() == expected {
            return true;
        }
    }
    false
}

fn parse_form_urlencoded(body: &[u8]) -> Value {
    let mut map = serde_json::Map::new();
    let s = String::from_utf8_lossy(body);
    for pair in s.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_form_component(k);
        if key == "access_token" {
            continue;
        }
        let val = decode_form_component(v);
        map.insert(key, coerce_query_value(val));
    }
    Value::Object(map)
}

fn coerce_query_value(val: String) -> Value {
    if val == "true" {
        return Value::Bool(true);
    }
    if val == "false" {
        return Value::Bool(false);
    }
    if (val.starts_with('[') && val.ends_with(']'))
        || (val.starts_with('{') && val.ends_with('}'))
    {
        if let Ok(parsed) = serde_json::from_str::<Value>(&val) {
            return parsed;
        }
    }
    Value::String(val)
}

fn decode_form_component(raw: &str) -> String {
    let replaced = raw.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or(replaced)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

async fn http_action_post(
    State(state): State<ServerState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    if !check_auth(state.access_token.as_deref(), &headers, &query) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "status": "failed", "retcode": 1403 })),
        )
            .into_response();
    }

    let content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    let params = if body.is_empty() {
        let mut map = serde_json::Map::new();
        for (k, v) in query {
            if k != "access_token" {
                map.insert(k, coerce_query_value(v));
            }
        }
        Value::Object(map)
    } else if content_type.contains("application/x-www-form-urlencoded") {
        parse_form_urlencoded(&body)
    } else {
        serde_json::from_slice::<Value>(&body).unwrap_or_else(|_| parse_form_urlencoded(&body))
    };

    let req = OneBotApiRequest {
        action: action.clone(),
        params: params.clone(),
        echo: None,
    };
    state.callbacks.on_protocol_log(ProtocolLogEntry {
        timestamp: Utc::now().timestamp_millis(),
        bot_id: state.bot_id.clone(),
        direction: ProtocolDirection::Inbound,
        payload: json!({ "action": action, "params": params }).to_string(),
    });
    let resp = state
        .callbacks
        .on_api_request(state.bot_id.clone(), req)
        .await;
    state.callbacks.on_protocol_log(ProtocolLogEntry {
        timestamp: Utc::now().timestamp_millis(),
        bot_id: state.bot_id.clone(),
        direction: ProtocolDirection::Outbound,
        payload: resp.to_string(),
    });
    Json(resp).into_response()
}

async fn http_action_get(
    State(state): State<ServerState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !check_auth(state.access_token.as_deref(), &headers, &query) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "status": "failed", "retcode": 1403 })),
        )
            .into_response();
    }
    let mut map = serde_json::Map::new();
    for (k, v) in query {
        if k == "access_token" {
            continue;
        }
        map.insert(k, coerce_query_value(v));
    }
    let params = Value::Object(map);
    let req = OneBotApiRequest {
        action: action.clone(),
        params: params.clone(),
        echo: None,
    };
    state.callbacks.on_protocol_log(ProtocolLogEntry {
        timestamp: Utc::now().timestamp_millis(),
        bot_id: state.bot_id.clone(),
        direction: ProtocolDirection::Inbound,
        payload: json!({ "action": action, "params": params }).to_string(),
    });
    let resp = state
        .callbacks
        .on_api_request(state.bot_id.clone(), req)
        .await;
    Json(resp).into_response()
}

async fn ws_upgrade_universal(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> Response {
    ws_upgrade_with_role(state, headers, query, ws, WsRole::Universal)
}

async fn ws_upgrade_api(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> Response {
    ws_upgrade_with_role(state, headers, query, ws, WsRole::ApiOnly)
}

async fn ws_upgrade_event(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> Response {
    ws_upgrade_with_role(state, headers, query, ws, WsRole::EventOnly)
}

fn ws_upgrade_with_role(
    state: ServerState,
    headers: HeaderMap,
    query: HashMap<String, String>,
    ws: WebSocketUpgrade,
    role: WsRole,
) -> Response {
    if !check_auth(state.access_token.as_deref(), &headers, &query) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ws.on_upgrade(move |socket| handle_forward_ws(socket, state, role))
}

async fn handle_forward_ws(socket: WebSocket, state: ServerState, role: WsRole) {
    let (mut sink, mut stream) = socket.split();
    let mut rx = state.events_tx.subscribe();
    let send_events = role != WsRole::ApiOnly;
    let accept_api = role != WsRole::EventOnly;

    if send_events {
        let lifecycle = json!({
            "time": Utc::now().timestamp(),
            "self_id": state.self_numeric_id,
            "post_type": "meta_event",
            "meta_event_type": "lifecycle",
            "sub_type": "connect"
        })
        .to_string();
        if sink.send(AxumWsMsg::Text(lifecycle.into())).await.is_err() {
            return;
        }
    }

    let hb_ms = state.heartbeat_interval_ms.max(3000);
    let mut heartbeat = tokio::time::interval(Duration::from_millis(hb_ms));
    heartbeat.tick().await;

    loop {
        tokio::select! {
            ev = rx.recv(), if send_events => {
                match ev {
                    Ok(payload) => {
                        if sink.send(AxumWsMsg::Text(payload.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = heartbeat.tick(), if send_events => {
                let hb = json!({
                    "time": Utc::now().timestamp(),
                    "self_id": state.self_numeric_id,
                    "post_type": "meta_event",
                    "meta_event_type": "heartbeat",
                    "status": { "online": true, "good": true },
                    "interval": hb_ms
                }).to_string();
                if sink.send(AxumWsMsg::Text(hb.into())).await.is_err() {
                    break;
                }
            }
            msg = stream.next() => {
                match msg {
                    Some(Ok(AxumWsMsg::Text(text))) if accept_api => {
                        let raw = text.to_string();
                        state.callbacks.on_protocol_log(ProtocolLogEntry {
                            timestamp: Utc::now().timestamp_millis(),
                            bot_id: state.bot_id.clone(),
                            direction: ProtocolDirection::Inbound,
                            payload: raw.clone(),
                        });
                        if let Ok(req) = serde_json::from_str::<OneBotApiRequest>(&raw) {
                            let resp = state.callbacks.on_api_request(state.bot_id.clone(), req).await;
                            let resp_str = resp.to_string();
                            state.callbacks.on_protocol_log(ProtocolLogEntry {
                                timestamp: Utc::now().timestamp_millis(),
                                bot_id: state.bot_id.clone(),
                                direction: ProtocolDirection::Outbound,
                                payload: resp_str.clone(),
                            });
                            if sink.send(AxumWsMsg::Text(resp_str.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some(Ok(AxumWsMsg::Ping(payload))) => {
                        if sink.send(AxumWsMsg::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(AxumWsMsg::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}
