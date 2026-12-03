pub mod iroh_transport;

use async_trait::async_trait;
use thiserror::Error;
use tokio::sync::broadcast;
use vela_protocol::{
    AccessRequest, AccessRequestKind, ChatMessage, GroupMember, GroupSyncGovernance, SyncRequest,
    SyncResponseHeader, WireEnvelope,
};

pub use iroh_transport::{IrohConfig, IrohRelayConfig, IrohTransport, VELA_SYNC_ALPN};

#[derive(Debug, Clone)]
pub struct HistorySyncResult {
    pub messages: Vec<ChatMessage>,
    pub members: Vec<GroupMember>,
    pub governance: Option<GroupSyncGovernance>,
}

#[derive(Debug, Clone)]
pub enum SyncEvent {
    AccessRequestReceived(AccessRequest),
    AutoApprovedFriend(AccessRequest),
    ApprovalDelivered {
        request_id: String,
        kind: AccessRequestKind,
        target_id: String,
        target_title: String,
        approved: bool,
        reject_reason: String,
        granted_topic_hex: Option<String>,
        bootstrap_peers: Vec<String>,
        responder_id: String,
        responder_numeric_id: i64,
        responder_name: String,
        responder_bio: String,
        responder_avatar: Option<String>,
        responder_peer_addr: String,
    },
}

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("transport is not connected")]
    NotConnected,
    #[error("group {0} not joined")]
    GroupNotJoined(String),
    #[error("transport io error: {0}")]
    Io(String),
}

#[derive(Debug, Clone)]
pub struct InboundPacket {
    pub conversation_id: String,
    pub peer_id: String,
    pub envelope: WireEnvelope,
}

#[async_trait]
pub trait ImTransport: Send + Sync {
    fn kind_name(&self) -> &'static str;

    fn node_id(&self) -> Option<String> {
        None
    }

    fn export_self_addr(&self) -> Result<Option<String>, TransportError> {
        Ok(None)
    }

    async fn join_group(&self, group_id: &str) -> Result<(), TransportError>;

    async fn join_p2p_group(
        &self,
        _group_id: &str,
        _topic_bytes: [u8; 32],
        _bootstrap_peer_addrs: Vec<String>,
    ) -> Result<(), TransportError> {
        Err(TransportError::Io(
            "current transport does not support P2P groups".into(),
        ))
    }

    async fn leave_group(&self, group_id: &str) -> Result<(), TransportError>;

    async fn publish(
        &self,
        conversation_id: &str,
        envelope: WireEnvelope,
    ) -> Result<(), TransportError>;

    fn subscribe_inbound(&self) -> broadcast::Receiver<InboundPacket>;

    fn subscribe_sync_events(&self) -> broadcast::Receiver<SyncEvent> {
        let (_tx, rx) = broadcast::channel(16);
        rx
    }

    async fn send_sync_request(
        &self,
        _peer_addr_json: &str,
        _req: SyncRequest,
    ) -> Result<SyncResponseHeader, TransportError> {
        Err(TransportError::Io(
            "current transport does not support direct peer sync requests".into(),
        ))
    }

    async fn fetch_history(
        &self,
        _peer_addr_json: &str,
        _group_id: &str,
        _since_timestamp: i64,
        _limit: usize,
    ) -> Result<Option<HistorySyncResult>, TransportError> {
        Ok(None)
    }

    async fn fetch_blob(
        &self,
        _peer_addr_json: &str,
        _hash: &str,
    ) -> Result<Option<(Vec<u8>, Option<String>, Option<String>)>, TransportError> {
        Ok(None)
    }

    async fn shutdown(&self) {}
}

/// Zero-network local transport for single-node multi-Bot virtual groups.
pub struct LocalTransport {
    tx: broadcast::Sender<InboundPacket>,
}

impl Default for LocalTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalTransport {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self { tx }
    }
}

#[async_trait]
impl ImTransport for LocalTransport {
    fn kind_name(&self) -> &'static str {
        "local"
    }

    async fn join_group(&self, _group_id: &str) -> Result<(), TransportError> {
        Ok(())
    }

    async fn leave_group(&self, _group_id: &str) -> Result<(), TransportError> {
        Ok(())
    }

    async fn publish(
        &self,
        _conversation_id: &str,
        _envelope: WireEnvelope,
    ) -> Result<(), TransportError> {
        Ok(())
    }

    fn subscribe_inbound(&self) -> broadcast::Receiver<InboundPacket> {
        self.tx.subscribe()
    }
}
