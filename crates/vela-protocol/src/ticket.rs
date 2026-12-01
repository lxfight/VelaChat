use base64::Engine;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::{ChatMessage, GroupMember};

pub const TICKET_PREFIX: &str = "vela1:";

#[derive(Debug, Error)]
pub enum TicketError {
    #[error("invalid ticket prefix (expected '{TICKET_PREFIX}')")]
    InvalidPrefix,
    #[error("invalid base64 ticket encoding: {0}")]
    InvalidEncoding(String),
    #[error("invalid ticket json payload: {0}")]
    InvalidPayload(String),
    #[error("invalid topic hex: {0}")]
    InvalidTopic(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupInviteTicket {
    pub group_id: String,
    pub title: String,
    /// 32-byte topic identifier encoded as 64 hex chars.
    pub topic_hex: String,
    /// Serialized transport-specific bootstrap peer addresses (e.g. JSON `iroh::EndpointAddr`).
    pub bootstrap_peers: Vec<String>,
}

impl GroupInviteTicket {
    pub fn topic_bytes_for_group(group_id: &str) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"velachat:group-topic:v1:");
        hasher.update(group_id.as_bytes());
        *hasher.finalize().as_bytes()
    }

    pub fn topic_bytes(&self) -> Result<[u8; 32], TicketError> {
        let raw = hex::decode(&self.topic_hex)
            .map_err(|e| TicketError::InvalidTopic(e.to_string()))?;
        raw.try_into()
            .map_err(|_| TicketError::InvalidTopic("topic must be 32 bytes".into()))
    }

    pub fn encode(&self) -> Result<String, TicketError> {
        let json = serde_json::to_vec(self)
            .map_err(|e| TicketError::InvalidPayload(e.to_string()))?;
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
        Ok(format!("{TICKET_PREFIX}{encoded}"))
    }

    pub fn decode(raw: &str) -> Result<Self, TicketError> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix(TICKET_PREFIX)
            .ok_or(TicketError::InvalidPrefix)?;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|e| TicketError::InvalidEncoding(e.to_string()))?;
        let ticket: Self = serde_json::from_slice(&bytes)
            .map_err(|e| TicketError::InvalidPayload(e.to_string()))?;
        let _ = ticket.topic_bytes()?;
        Ok(ticket)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SyncRequest {
    FetchHistory {
        group_id: String,
        since_timestamp: i64,
        limit: usize,
    },
    FetchBlob {
        hash: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SyncResponseHeader {
    History {
        messages: Vec<ChatMessage>,
        members: Vec<GroupMember>,
    },
    BlobFound {
        hash: String,
        filename: Option<String>,
        mime: Option<String>,
        size: u64,
    },
    NotFound,
    Error {
        message: String,
    },
}
