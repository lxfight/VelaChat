use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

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

#[derive(Clone)]
struct ServerState {
    bot_id: String,
    self_numeric_id: i64,
    access_token: Option<String>,
    callbacks: Arc<dyn OneBotCallbacks>,
    events_tx: broadcast::Sender<String>,
}

/// Optional OneBot v11 HTTP API + Forward WebSocket server (for NoneBot2, Koishi, AstrBot HTTP/WS, scripts).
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
        callbacks: Arc<dyn OneBotCallbacks>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(&config.bind_addr).await?;
        let addr = listener.local_addr()?;
        let (events_tx, _) = broadcast::channel(512);

        let state = ServerState {
            bot_id,
            self_numeric_id,
            access_token: config
                .access_token
                .clone()
                .filter(|t| !t.trim().is_empty()),
            callbacks,
            events_tx: events_tx.clone(),
        };

        let app = Router::new()
            .route("/", get(ws_upgrade))
            .route("/ws", get(ws_upgrade))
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
        if let Some(tok) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("Token ")) {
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

async fn http_action_post(
    State(state): State<ServerState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    body: Option<Json<Value>>,
) -> Response {
    if !check_auth(state.access_token.as_deref(), &headers, &query) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "status": "failed", "retcode": 1403 }))).into_response();
    }
    let params = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let req = OneBotApiRequest {
        action,
        params,
        echo: None,
    };
    let resp = state.callbacks.on_api_request(state.bot_id.clone(), req).await;
    Json(resp).into_response()
}

async fn http_action_get(
    State(state): State<ServerState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !check_auth(state.access_token.as_deref(), &headers, &query) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "status": "failed", "retcode": 1403 }))).into_response();
    }
    let mut map = serde_json::Map::new();
    for (k, v) in query {
        if k == "access_token" {
            continue;
        }
        map.insert(k, Value::String(v));
    }
    let req = OneBotApiRequest {
        action,
        params: Value::Object(map),
        echo: None,
    };
    let resp = state.callbacks.on_api_request(state.bot_id.clone(), req).await;
    Json(resp).into_response()
}

async fn ws_upgrade(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> Response {
    if !check_auth(state.access_token.as_deref(), &headers, &query) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ws.on_upgrade(move |socket| handle_forward_ws(socket, state))
}

async fn handle_forward_ws(socket: WebSocket, state: ServerState) {
    let (mut sink, mut stream) = socket.split();
    let mut rx = state.events_tx.subscribe();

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

    loop {
        tokio::select! {
            ev = rx.recv() => {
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
            msg = stream.next() => {
                match msg {
                    Some(Ok(AxumWsMsg::Text(text))) => {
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
                    Some(Ok(AxumWsMsg::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}
