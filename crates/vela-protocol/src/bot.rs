use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotTriggerMode {
    MentionOnly,
    AllMessages,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum BotConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotConfig {
    pub id: String,
    pub numeric_id: i64,
    pub name: String,
    pub ws_url: String,
    pub access_token: Option<String>,
    pub enabled: bool,
    pub trigger_mode: BotTriggerMode,
    pub respond_to_other_bots: bool,
    pub max_bot_hops: u8,
    pub heartbeat_interval_ms: u64,
}

impl BotConfig {
    pub fn new_astrbot_default(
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
            ws_url: ws_url.into(),
            access_token,
            enabled: true,
            trigger_mode: BotTriggerMode::AllMessages,
            respond_to_other_bots: false,
            max_bot_hops: 2,
            heartbeat_interval_ms: 15_000,
        }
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
