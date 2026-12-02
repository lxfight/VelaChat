use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::StreamExt;
use iroh::address_lookup::memory::MemoryLookup;
use iroh::endpoint::{Connection, presets};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey};
use iroh_gossip::{Event as GossipEvent, Gossip, GossipSender, TopicId};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;
use vela_protocol::{
    ConversationKind, GroupSyncGovernance, LocalKeypair, SyncRequest, SyncResponseHeader,
    WireEnvelope,
};
use vela_storage::{DEFAULT_MAX_BLOB_BYTES, Storage};

use crate::{HistorySyncResult, ImTransport, InboundPacket, TransportError};

pub const VELA_SYNC_ALPN: &[u8] = b"velachat/sync/1";
const MAX_RPC_HEADER_BYTES: usize = 4 * 1024 * 1024; // 4 MiB for history sync headers

#[derive(Debug, Clone)]
pub enum IrohRelayConfig {
    Default,
    Custom(String),
    Disabled,
}

#[derive(Debug, Clone)]
pub struct IrohConfig {
    pub relay_mode: IrohRelayConfig,
    pub bind_port: u16,
}

impl Default for IrohConfig {
    fn default() -> Self {
        Self {
            relay_mode: IrohRelayConfig::Default,
            bind_port: 0,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SignedGossipFrame {
    signer_pub_hex: String,
    signature_hex: String,
    nonce: u64,
    payload_json: String,
}

struct GroupGossipHandle {
    sender: GossipSender,
    recv_task: JoinHandle<()>,
}

impl Drop for GroupGossipHandle {
    fn drop(&mut self) {
        self.recv_task.abort();
    }
}

#[derive(Clone)]
struct VelaSyncHandler {
    storage: Storage,
}

impl std::fmt::Debug for VelaSyncHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VelaSyncHandler").finish()
    }
}

impl ProtocolHandler for VelaSyncHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let storage = self.storage.clone();
        loop {
            let (mut send, mut recv) = match connection.accept_bi().await {
                Ok(pair) => pair,
                Err(_) => break,
            };
            let storage = storage.clone();
            tokio::spawn(async move {
                if let Err(err) = handle_sync_stream(&storage, &mut send, &mut recv).await {
                    tracing::debug!("sync stream ended: {err}");
                }
            });
        }
        Ok(())
    }
}

async fn handle_sync_stream(
    storage: &Storage,
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
) -> Result<(), String> {
    let req_bytes = read_length_prefixed(recv, 64 * 1024).await?;
    let req: SyncRequest = serde_json::from_slice(&req_bytes).map_err(|e| e.to_string())?;

    match req {
        SyncRequest::FetchHistory {
            group_id,
            since_timestamp,
            limit,
        } => {
            let capped = limit.clamp(1, 500);
            let messages = storage
                .list_messages_since(&group_id, since_timestamp, capped)
                .map_err(|e| e.to_string())?;
            let members = storage
                .list_group_members(&group_id)
                .map_err(|e| e.to_string())?;
            let governance = match storage.get_conversation(&group_id).ok().flatten() {
                Some(conv) if conv.kind == ConversationKind::Group => {
                    let announcements = storage
                        .list_group_announcements(&group_id)
                        .unwrap_or_default();
                    let essence_message_ids = storage
                        .list_essence_message_ids(&group_id)
                        .unwrap_or_default();
                    let whole_banned = storage
                        .is_group_whole_banned(&group_id)
                        .unwrap_or(false);
                    Some(GroupSyncGovernance {
                        title: Some(conv.title),
                        description: Some(conv.description),
                        avatar_blob: conv.avatar_blob,
                        announcements,
                        essence_message_ids,
                        whole_banned,
                    })
                }
                _ => None,
            };
            let header = SyncResponseHeader::History {
                messages,
                members,
                governance,
            };
            write_length_prefixed(send, &header).await?;
            send.finish().map_err(|e| e.to_string())?;
        }
        SyncRequest::FetchBlob { hash } => match storage.get_blob_bytes(&hash) {
            Ok(bytes) => {
                let meta = storage.get_blob_meta(&hash).ok().flatten();
                let header = SyncResponseHeader::BlobFound {
                    hash,
                    filename: meta.as_ref().and_then(|m| m.filename.clone()),
                    mime: meta.as_ref().and_then(|m| m.mime.clone()),
                    size: bytes.len() as u64,
                };
                write_length_prefixed(send, &header).await?;
                send.write_all(&bytes).await.map_err(|e| e.to_string())?;
                send.finish().map_err(|e| e.to_string())?;
            }
            Err(_) => {
                write_length_prefixed(send, &SyncResponseHeader::NotFound).await?;
                send.finish().map_err(|e| e.to_string())?;
            }
        },
    }
    Ok(())
}

pub struct IrohTransport {
    endpoint: Endpoint,
    router: Mutex<Option<Router>>,
    gossip: Gossip,
    memory_lookup: MemoryLookup,
    keypair: LocalKeypair,
    groups: Arc<Mutex<HashMap<String, GroupGossipHandle>>>,
    inbound_tx: broadcast::Sender<InboundPacket>,
}

impl IrohTransport {
    pub async fn start(
        keypair: LocalKeypair,
        storage: Storage,
        config: IrohConfig,
    ) -> Result<Self, TransportError> {
        let secret_bytes = hex::decode(&keypair.secret_hex)
            .map_err(|e| TransportError::Io(format!("invalid secret key hex: {e}")))?;
        let secret_arr: [u8; 32] = secret_bytes
            .try_into()
            .map_err(|_| TransportError::Io("secret key must be 32 bytes".into()))?;
        let secret_key = SecretKey::from_bytes(&secret_arr);

        let relay_mode = match config.relay_mode {
            IrohRelayConfig::Default => RelayMode::Default,
            IrohRelayConfig::Disabled => RelayMode::Disabled,
            IrohRelayConfig::Custom(url_str) => {
                let url: RelayUrl = url_str
                    .parse()
                    .map_err(|e| TransportError::Io(format!("invalid relay url: {e}")))?;
                RelayMode::Custom(url.into())
            }
        };

        let memory_lookup = MemoryLookup::new();
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(secret_key)
            .address_lookup(memory_lookup.clone())
            .relay_mode(relay_mode.clone())
            .bind_addr(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, config.bind_port))
            .map_err(|e| TransportError::Io(e.to_string()))?
            .bind()
            .await
            .map_err(|e| TransportError::Io(e.to_string()))?;

        if !matches!(relay_mode, RelayMode::Disabled) {
            let _ = tokio::time::timeout(Duration::from_secs(4), endpoint.online()).await;
        }

        let gossip = Gossip::builder().spawn(endpoint.clone());
        let sync_handler = VelaSyncHandler { storage };
        let router = Router::builder(endpoint.clone())
            .accept(iroh_gossip::ALPN, gossip.clone())
            .accept(VELA_SYNC_ALPN, sync_handler)
            .spawn();

        let (inbound_tx, _) = broadcast::channel(512);
        tracing::info!(node_id = %endpoint.id(), "IrohTransport started");

        Ok(Self {
            endpoint,
            router: Mutex::new(Some(router)),
            gossip,
            memory_lookup,
            keypair,
            groups: Arc::new(Mutex::new(HashMap::new())),
            inbound_tx,
        })
    }

    fn register_peer_addr(&self, addr_json: &str) -> Result<EndpointAddr, TransportError> {
        let addr: EndpointAddr = serde_json::from_str(addr_json)
            .map_err(|e| TransportError::Io(format!("invalid peer endpoint addr: {e}")))?;
        self.memory_lookup.add_endpoint_info(addr.clone());
        Ok(addr)
    }
}

#[async_trait]
impl ImTransport for IrohTransport {
    fn kind_name(&self) -> &'static str {
        "iroh"
    }

    fn node_id(&self) -> Option<String> {
        Some(self.endpoint.id().to_string())
    }

    fn export_self_addr(&self) -> Result<Option<String>, TransportError> {
        let addr = self.endpoint.addr();
        let json =
            serde_json::to_string(&addr).map_err(|e| TransportError::Io(e.to_string()))?;
        Ok(Some(json))
    }

    async fn join_group(&self, _group_id: &str) -> Result<(), TransportError> {
        // Local-only groups do not subscribe to Iroh gossip until upgraded via `join_p2p_group`.
        Ok(())
    }

    async fn join_p2p_group(
        &self,
        group_id: &str,
        topic_bytes: [u8; 32],
        bootstrap_peer_addrs: Vec<String>,
    ) -> Result<(), TransportError> {
        let my_id = self.endpoint.id();
        let mut peer_ids: Vec<EndpointId> = Vec::new();
        for addr_json in &bootstrap_peer_addrs {
            if let Ok(addr) = self.register_peer_addr(addr_json)
                && addr.id != my_id && !peer_ids.contains(&addr.id) {
                    peer_ids.push(addr.id);
                }
        }

        let mut guard = self.groups.lock().await;
        if let Some(existing) = guard.get(group_id) {
            if !peer_ids.is_empty() {
                let _ = existing.sender.join_peers(peer_ids).await;
            }
            return Ok(());
        }

        let topic = TopicId::from_bytes(topic_bytes);
        let mut subscription = self
            .gossip
            .subscribe(topic, peer_ids.clone())
            .await
            .map_err(|e| TransportError::Io(e.to_string()))?;

        if !peer_ids.is_empty() {
            let _ = tokio::time::timeout(Duration::from_secs(4), subscription.joined()).await;
        }

        let (sender, mut receiver) = subscription.split();
        let inbound_tx = self.inbound_tx.clone();
        let conv_id = group_id.to_string();

        let recv_task = tokio::spawn(async move {
            while let Some(event) = receiver.next().await {
                match event {
                    Ok(GossipEvent::Received(msg)) => {
                        let Ok(frame) = serde_json::from_slice::<SignedGossipFrame>(&msg.content)
                        else {
                            tracing::warn!(group_id = %conv_id, "dropped malformed gossip frame");
                            continue;
                        };
                        let sign_input = format!("{}:{}", frame.nonce, frame.payload_json);
                        let valid = LocalKeypair::verify(
                            &frame.signer_pub_hex,
                            sign_input.as_bytes(),
                            &frame.signature_hex,
                        )
                        .unwrap_or(false);
                        if !valid {
                            tracing::warn!(
                                group_id = %conv_id,
                                signer = %frame.signer_pub_hex,
                                "dropped gossip frame with invalid Ed25519 signature"
                            );
                            continue;
                        }
                        if let Ok(envelope) =
                            serde_json::from_str::<WireEnvelope>(&frame.payload_json)
                        {
                            let _ = inbound_tx.send(InboundPacket {
                                conversation_id: conv_id.clone(),
                                peer_id: frame.signer_pub_hex,
                                envelope,
                            });
                        }
                    }
                    Ok(GossipEvent::NeighborUp(peer)) => {
                        tracing::debug!(group_id = %conv_id, %peer, "gossip neighbor connected");
                    }
                    Ok(GossipEvent::NeighborDown(peer)) => {
                        tracing::debug!(group_id = %conv_id, %peer, "gossip neighbor disconnected");
                    }
                    Ok(GossipEvent::Lagged) => {
                        tracing::warn!(group_id = %conv_id, "gossip receiver lagged");
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::warn!(group_id = %conv_id, "gossip receive error: {err}");
                        break;
                    }
                }
            }
        });

        guard.insert(
            group_id.to_string(),
            GroupGossipHandle { sender, recv_task },
        );
        Ok(())
    }

    async fn leave_group(&self, group_id: &str) -> Result<(), TransportError> {
        let mut guard = self.groups.lock().await;
        if let Some(handle) = guard.remove(group_id) {
            handle.recv_task.abort();
        }
        Ok(())
    }

    async fn publish(
        &self,
        conversation_id: &str,
        envelope: WireEnvelope,
    ) -> Result<(), TransportError> {
        let sender = {
            let guard = self.groups.lock().await;
            guard.get(conversation_id).map(|h| h.sender.clone())
        };
        let Some(sender) = sender else {
            // Conversation is local-only (not joined on P2P gossip); succeed silently.
            return Ok(());
        };

        let payload_json =
            serde_json::to_string(&envelope).map_err(|e| TransportError::Io(e.to_string()))?;
        let nonce: u64 = rand::random();
        let sign_input = format!("{nonce}:{payload_json}");
        let signature_hex = self
            .keypair
            .sign(sign_input.as_bytes())
            .map_err(|e| TransportError::Io(e.to_string()))?;

        let frame = SignedGossipFrame {
            signer_pub_hex: self.keypair.public_hex.clone(),
            signature_hex,
            nonce,
            payload_json,
        };
        let bytes =
            serde_json::to_vec(&frame).map_err(|e| TransportError::Io(e.to_string()))?;
        sender
            .broadcast(Bytes::from(bytes))
            .await
            .map_err(|e| TransportError::Io(e.to_string()))?;
        Ok(())
    }

    fn subscribe_inbound(&self) -> broadcast::Receiver<InboundPacket> {
        self.inbound_tx.subscribe()
    }

    async fn fetch_history(
        &self,
        peer_addr_json: &str,
        group_id: &str,
        since_timestamp: i64,
        limit: usize,
    ) -> Result<Option<HistorySyncResult>, TransportError> {
        let addr = self.register_peer_addr(peer_addr_json)?;
        if addr.id == self.endpoint.id() {
            return Ok(None);
        }

        let conn = tokio::time::timeout(
            Duration::from_secs(5),
            self.endpoint.connect(addr, VELA_SYNC_ALPN),
        )
        .await
        .map_err(|_| TransportError::Io("connect timeout".into()))?
        .map_err(|e| TransportError::Io(e.to_string()))?;

        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| TransportError::Io(e.to_string()))?;

        let req = SyncRequest::FetchHistory {
            group_id: group_id.to_string(),
            since_timestamp,
            limit,
        };
        write_length_prefixed(&mut send, &req)
            .await
            .map_err(TransportError::Io)?;
        send.finish()
            .map_err(|e| TransportError::Io(e.to_string()))?;

        let header_bytes = read_length_prefixed(&mut recv, MAX_RPC_HEADER_BYTES)
            .await
            .map_err(TransportError::Io)?;
        let header: SyncResponseHeader =
            serde_json::from_slice(&header_bytes).map_err(|e| TransportError::Io(e.to_string()))?;
        match header {
            SyncResponseHeader::History {
                messages,
                members,
                governance,
            } => Ok(Some(HistorySyncResult {
                messages,
                members,
                governance,
            })),
            _ => Ok(None),
        }
    }

    async fn fetch_blob(
        &self,
        peer_addr_json: &str,
        hash: &str,
    ) -> Result<Option<(Vec<u8>, Option<String>, Option<String>)>, TransportError> {
        let addr = self.register_peer_addr(peer_addr_json)?;
        if addr.id == self.endpoint.id() {
            return Ok(None);
        }

        let conn = tokio::time::timeout(
            Duration::from_secs(5),
            self.endpoint.connect(addr, VELA_SYNC_ALPN),
        )
        .await
        .map_err(|_| TransportError::Io("connect timeout".into()))?
        .map_err(|e| TransportError::Io(e.to_string()))?;

        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| TransportError::Io(e.to_string()))?;

        let req = SyncRequest::FetchBlob {
            hash: hash.to_string(),
        };
        write_length_prefixed(&mut send, &req)
            .await
            .map_err(TransportError::Io)?;
        send.finish()
            .map_err(|e| TransportError::Io(e.to_string()))?;

        let header_bytes = read_length_prefixed(&mut recv, 64 * 1024)
            .await
            .map_err(TransportError::Io)?;
        let header: SyncResponseHeader =
            serde_json::from_slice(&header_bytes).map_err(|e| TransportError::Io(e.to_string()))?;

        match header {
            SyncResponseHeader::BlobFound {
                hash: resp_hash,
                filename,
                mime,
                size,
            } => {
                if size as usize > DEFAULT_MAX_BLOB_BYTES {
                    return Err(TransportError::Io(format!(
                        "remote blob size {size} exceeds safety cap"
                    )));
                }
                let data = recv
                    .read_to_end(DEFAULT_MAX_BLOB_BYTES)
                    .await
                    .map_err(|e| TransportError::Io(e.to_string()))?;
                let actual = blake3::hash(&data).to_hex().to_string();
                if actual != hash || actual != resp_hash {
                    return Err(TransportError::Io(format!(
                        "blob integrity check failed: expected {hash}, got {actual}"
                    )));
                }
                Ok(Some((data, filename, mime)))
            }
            _ => Ok(None),
        }
    }

    async fn shutdown(&self) {
        {
            let mut groups = self.groups.lock().await;
            for (_, h) in groups.drain() {
                h.recv_task.abort();
            }
        }
        let mut router = self.router.lock().await;
        if let Some(r) = router.take() {
            let _ = r.shutdown().await;
        }
    }
}

async fn write_length_prefixed<T: Serialize>(
    send: &mut iroh::endpoint::SendStream,
    value: &T,
) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let len = (bytes.len() as u32).to_be_bytes();
    send.write_all(&len).await.map_err(|e| e.to_string())?;
    send.write_all(&bytes).await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn read_length_prefixed(
    recv: &mut iroh::endpoint::RecvStream,
    max_len: usize,
) -> Result<Vec<u8>, String> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > max_len {
        return Err(format!("frame length {len} exceeds max {max_len}"));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
    Ok(buf)
}
