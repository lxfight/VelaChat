pub mod iroh_transport;

use async_trait::async_trait;
use thiserror::Error;
use tokio::sync::broadcast;
use vela_protocol::{ChatMessage, GroupMember, GroupSyncGovernance, WireEnvelope};

pub use iroh_transport::{IrohConfig, IrohRelayConfig, IrohTransport, VELA_SYNC_ALPN};

#[derive(Debug, Clone)]
pub struct HistorySyncResult {
    pub messages: Vec<ChatMessage>,
    pub members: Vec<GroupMember>,
    pub governance: Option<GroupSyncGovernance>,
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
