use async_trait::async_trait;
use thiserror::Error;
use tokio::sync::broadcast;
use vela_protocol::WireEnvelope;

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

    async fn join_group(&self, group_id: &str) -> Result<(), TransportError>;

    async fn leave_group(&self, group_id: &str) -> Result<(), TransportError>;

    async fn publish(
        &self,
        conversation_id: &str,
        envelope: WireEnvelope,
    ) -> Result<(), TransportError>;

    fn subscribe_inbound(&self) -> broadcast::Receiver<InboundPacket>;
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
        // Messages in local mode are already persisted & dispatched inside VelaCore.
        Ok(())
    }

    fn subscribe_inbound(&self) -> broadcast::Receiver<InboundPacket> {
        self.tx.subscribe()
    }
}
