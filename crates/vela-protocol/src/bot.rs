use serde::{Deserialize, Serialize};

fn default_stream_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotProtocolMode {
    #[default]
    ReverseWs,
    ForwardWs,
    HttpApi,
}

impl BotProtocolMode {
    pub fn display_label(self) -> &'static str {
        match self {
            Self::ReverseWs => "反向 WebSocket 客户端",
            Self::ForwardWs => "正向 WebSocket 服务端",
            Self::HttpApi => "HTTP API + Post 上报",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::ReverseWs => "反向 WS",
            Self::ForwardWs => "正向 WS",
            Self::HttpApi => "HTTP API",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum BotConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

/// Protocol-neutral OneBot v11 endpoint configuration.
/// VelaChat faithfully forwards all group/private events per OneBot v11;
/// reply triggers and multi-bot filtering belong strictly to the external Bot framework.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotConfig {
    pub id: String,
    pub numeric_id: i64,
    pub name: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub avatar_blob: Option<String>,
    #[serde(default)]
    pub protocol_mode: BotProtocolMode,
    /// Endpoint URL (`ws://127.0.0.1:6199/ws`) or local bind address (`127.0.0.1:5701`).
    pub ws_url: String,
    /// Optional HTTP POST webhook target for `HttpApi` mode (e.g. `http://127.0.0.1:8080/onebot/v11/http`).
    #[serde(default)]
    pub http_post_url: Option<String>,
    pub access_token: Option<String>,
    pub enabled: bool,
    #[serde(default = "default_stream_enabled")]
    pub stream_enabled: bool,
    pub heartbeat_interval_ms: u64,
}

impl BotConfig {
    pub fn new_onebot_default(
        id: impl Into<String>,
        numeric_id: i64,
        name: impl Into<String>,
        ws_url: impl Into<String>,
        access_token: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            numeric_id,
            name: name.into(),
            bio: String::new(),
            avatar_blob: None,
            protocol_mode: BotProtocolMode::ReverseWs,
            ws_url: ws_url.into(),
            http_post_url: None,
            access_token,
            enabled: true,
            stream_enabled: true,
            heartbeat_interval_ms: 15_000,
        }
    }

    /// Backwards-compatible alias for `new_onebot_default`.
    pub fn new_astrbot_default(
        id: impl Into<String>,
        numeric_id: i64,
        name: impl Into<String>,
        ws_url: impl Into<String>,
        access_token: Option<String>,
    ) -> Self {
        Self::new_onebot_default(id, numeric_id, name, ws_url, access_token)
    }

    /// Returns `true` if transport/session parameters changed and require restarting
    /// the OneBot connection. Profile-only edits (`name`, `bio`, `avatar_blob`,
    /// `stream_enabled`) return `false` so they hot-sync without dropping the socket.
    pub fn connection_changed(&self, other: &Self) -> bool {
        self.numeric_id != other.numeric_id
            || self.protocol_mode != other.protocol_mode
            || self.ws_url != other.ws_url
            || self.http_post_url != other.http_post_url
            || self.access_token != other.access_token
            || self.enabled != other.enabled
            || self.heartbeat_interval_ms != other.heartbeat_interval_ms
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolDirection {
    Outbound,
    Inbound,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtocolLogEntry {
    pub timestamp: i64,
    pub bot_id: String,
    pub direction: ProtocolDirection,
    pub payload: String,
}

/// Configuration for the optional local OneBot v11 HTTP API + Forward WebSocket server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OneBotServerConfig {
    pub enabled: bool,
    /// Bind address (defaults to loopback `127.0.0.1:5700` for security).
    pub bind_addr: String,
    pub access_token: Option<String>,
    /// Optional bot identity ID this server represents; falls back to first bot or local profile.
    pub self_bot_id: Option<String>,
}

impl Default for OneBotServerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_addr: "127.0.0.1:5700".to_string(),
            access_token: None,
            self_bot_id: None,
        }
    }
}
