use base64::Engine;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::{
    AccessRequestKind, AccessRequestStatus, ChatMessage, GroupMember, GroupSyncGovernance,
};

pub const TICKET_PREFIX: &str = "vela1:";
pub const CONTACT_TICKET_PREFIX: &str = "vela-peer1:";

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
    /// Empty when `requires_approval == true` so the gossip channel key is never leaked before approval.
    #[serde(default)]
    pub topic_hex: String,
    /// Serialized transport-specific bootstrap peer addresses (e.g. JSON `iroh::EndpointAddr`).
    pub bootstrap_peers: Vec<String>,
    /// When true, joining requires approval from an owner/admin via direct `VELA_SYNC_ALPN` handshake.
    #[serde(default)]
    pub requires_approval: bool,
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
        if !ticket.requires_approval {
            let _ = ticket.topic_bytes()?;
        }
        Ok(ticket)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactInviteTicket {
    pub peer_id: String,
    pub numeric_id: i64,
    pub nickname: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub avatar_blob: Option<String>,
    pub peer_addr: String,
}

impl ContactInviteTicket {
    /// Deterministic, symmetric 1v1 P2P DM conversation ID shared by both peers.
    pub fn canonical_dm_conv_id(peer_a: &str, peer_b: &str) -> String {
        let (first, second) = if peer_a <= peer_b {
            (peer_a, peer_b)
        } else {
            (peer_b, peer_a)
        };
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"velachat:dm-conv:v1:");
        hasher.update(first.as_bytes());
        hasher.update(b":");
        hasher.update(second.as_bytes());
        let hex_hash = hasher.finalize().to_hex().to_string();
        format!("peer-{}", &hex_hash[..24])
    }

    /// Deterministic 32-byte Iroh Gossip topic for a 1v1 P2P DM channel.
    pub fn canonical_dm_topic_bytes(peer_a: &str, peer_b: &str) -> [u8; 32] {
        let (first, second) = if peer_a <= peer_b {
            (peer_a, peer_b)
        } else {
            (peer_b, peer_a)
        };
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"velachat:dm-topic:v1:");
        hasher.update(first.as_bytes());
        hasher.update(b":");
        hasher.update(second.as_bytes());
        *hasher.finalize().as_bytes()
    }

    pub fn encode(&self) -> Result<String, TicketError> {
        let json = serde_json::to_vec(self)
            .map_err(|e| TicketError::InvalidPayload(e.to_string()))?;
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
        Ok(format!("{CONTACT_TICKET_PREFIX}{encoded}"))
    }

    pub fn decode(raw: &str) -> Result<Self, TicketError> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix(CONTACT_TICKET_PREFIX)
            .ok_or(TicketError::InvalidPrefix)?;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|e| TicketError::InvalidEncoding(e.to_string()))?;
        let ticket: Self = serde_json::from_slice(&bytes)
            .map_err(|e| TicketError::InvalidPayload(e.to_string()))?;
        if ticket.peer_id.trim().is_empty() || ticket.peer_addr.trim().is_empty() {
            return Err(TicketError::InvalidPayload(
                "contact ticket missing peer_id or peer_addr".into(),
            ));
        }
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
    RequestGroupJoin {
        request_id: String,
        group_id: String,
        requester_id: String,
        requester_numeric_id: i64,
        requester_name: String,
        #[serde(default)]
        requester_bio: String,
        #[serde(default)]
        requester_avatar: Option<String>,
        requester_peer_addr: String,
        #[serde(default)]
        reason: String,
    },
    RequestFriend {
        request_id: String,
        requester_id: String,
        requester_numeric_id: i64,
        requester_name: String,
        #[serde(default)]
        requester_bio: String,
        #[serde(default)]
        requester_avatar: Option<String>,
        requester_peer_addr: String,
        #[serde(default)]
        reason: String,
    },
    DeliverApproval {
        request_id: String,
        kind: AccessRequestKind,
        target_id: String,
        target_title: String,
        approved: bool,
        #[serde(default)]
        reject_reason: String,
        #[serde(default)]
        granted_topic_hex: Option<String>,
        #[serde(default)]
        bootstrap_peers: Vec<String>,
        responder_id: String,
        responder_numeric_id: i64,
        responder_name: String,
        #[serde(default)]
        responder_bio: String,
        #[serde(default)]
        responder_avatar: Option<String>,
        responder_peer_addr: String,
    },
    PollRequestStatus {
        request_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SyncResponseHeader {
    History {
        messages: Vec<ChatMessage>,
        members: Vec<GroupMember>,
        #[serde(default)]
        governance: Option<GroupSyncGovernance>,
    },
    BlobFound {
        hash: String,
        filename: Option<String>,
        mime: Option<String>,
        size: u64,
    },
    RequestAccepted {
        request_id: String,
        status: AccessRequestStatus,
        #[serde(default)]
        reject_reason: String,
        #[serde(default)]
        granted_topic_hex: Option<String>,
        #[serde(default)]
        bootstrap_peers: Vec<String>,
        #[serde(default)]
        target_title: String,
        #[serde(default)]
        responder_id: String,
        #[serde(default)]
        responder_numeric_id: i64,
        #[serde(default)]
        responder_name: String,
        #[serde(default)]
        responder_bio: String,
        #[serde(default)]
        responder_avatar: Option<String>,
        #[serde(default)]
        responder_peer_addr: String,
    },
    Forbidden {
        message: String,
    },
    NotFound,
    Error {
        message: String,
    },
}
