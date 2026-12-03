mod approvals;
mod governance;
mod messaging;
mod onebot_bridge;
mod p2p_sync;
pub mod updater;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result, anyhow};
use serde_json::json;
use tokio::sync::{Mutex, broadcast};
use vela_onebot::{LocalMediaProxy, OneBotGateway, OneBotHttpWsServer};
use vela_protocol::{
    AppCommand, AppSettings, BotConfig, BotConnectionState, ChatMessage, Contact, Conversation,
    GroupAnnouncement, GroupMember, IdentityBackup, LocalKeypair, MessageReaction, MessageSegment,
    MessageStatus, OneBotServerConfig, UiEvent, UserProfile,
};
use vela_storage::{BlobMeta, Storage};
use vela_transport::{ImTransport, IrohTransport, LocalTransport};

use crate::onebot_bridge::CoreOneBotBridge;

pub use vela_transport::{IrohConfig, IrohRelayConfig};

#[derive(Debug, Clone)]
pub enum TransportMode {
    LocalOnly,
    Iroh(IrohConfig),
}

#[derive(Debug, Clone)]
pub struct CoreConfig {
    pub data_dir: PathBuf,
    pub default_nickname: String,
    pub create_default_group: bool,
    pub transport: TransportMode,
}

impl CoreConfig {
    pub fn default_desktop() -> Self {
        let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
        Self {
            data_dir: base.join("VelaChat"),
            default_nickname: String::new(),
            create_default_group: true,
            transport: TransportMode::Iroh(IrohConfig::default()),
        }
    }
}

struct ActiveStream {
    message_id: String,
    numeric_id: i32,
    conversation_id: String,
    accumulated_text: String,
}

struct CoreInner {
    storage: Storage,
    transport: Arc<dyn ImTransport>,
    keypair: LocalKeypair,
    profile: RwLock<UserProfile>,
    bot_states: RwLock<HashMap<String, BotConnectionState>>,
    active_streams: Mutex<HashMap<String, ActiveStream>>,
    events_tx: broadcast::Sender<UiEvent>,
    gateway: RwLock<Option<OneBotGateway>>,
    onebot_server: Mutex<Option<OneBotHttpWsServer>>,
    media_proxy: Mutex<Option<LocalMediaProxy>>,
    media_base_url: String,
}

#[derive(Clone)]
pub struct VelaCore {
    inner: Arc<CoreInner>,
}

impl VelaCore {
    pub async fn start(config: CoreConfig) -> Result<Self> {
        let storage = Storage::open(&config.data_dir)
            .with_context(|| format!("failed to open storage at {:?}", config.data_dir))?;
        let initial_nick = if config.default_nickname.trim().is_empty() {
            None
        } else {
            Some(config.default_nickname.as_str())
        };
        let (keypair, profile) = storage.load_or_create_identity(initial_nick)?;

        let transport: Arc<dyn ImTransport> = match &config.transport {
            TransportMode::LocalOnly => Arc::new(LocalTransport::new()),
            TransportMode::Iroh(iroh_cfg) => {
                let mut effective_cfg = iroh_cfg.clone();
                if matches!(effective_cfg.relay_mode, IrohRelayConfig::Default)
                    && let Ok(saved) = storage.load_settings() {
                        let custom = saved.custom_relay_url.trim();
                        if !custom.is_empty() {
                            effective_cfg.relay_mode = IrohRelayConfig::Custom(custom.to_string());
                        }
                    }
                match IrohTransport::start(keypair.clone(), storage.clone(), effective_cfg).await {
                    Ok(t) => Arc::new(t),
                    Err(err) => {
                        tracing::error!(
                            "failed to start IrohTransport ({err}); falling back to LocalTransport"
                        );
                        Arc::new(LocalTransport::new())
                    }
                }
            }
        };

        Self::start_initialized(config, storage, keypair, profile, transport).await
    }

    pub async fn start_with_transport(
        config: CoreConfig,
        transport: Arc<dyn ImTransport>,
    ) -> Result<Self> {
        let storage = Storage::open(&config.data_dir)
            .with_context(|| format!("failed to open storage at {:?}", config.data_dir))?;
        let initial_nick = if config.default_nickname.trim().is_empty() {
            None
        } else {
            Some(config.default_nickname.as_str())
        };
        let (keypair, profile) = storage.load_or_create_identity(initial_nick)?;
        Self::start_initialized(config, storage, keypair, profile, transport).await
    }

    async fn start_initialized(
        config: CoreConfig,
        storage: Storage,
        keypair: LocalKeypair,
        profile: UserProfile,
        transport: Arc<dyn ImTransport>,
    ) -> Result<Self> {
        let media_proxy = LocalMediaProxy::start(storage.clone())
            .await
            .context("failed to start local loopback media proxy")?;
        let media_base_url = media_proxy.base_url();

        let (events_tx, _) = broadcast::channel(512);
        let bots = storage.list_bots()?;
        let mut initial_states = HashMap::new();
        for bot in &bots {
            initial_states.insert(bot.id.clone(), BotConnectionState::Disconnected);
        }

        let inner = Arc::new(CoreInner {
            storage,
            transport,
            keypair,
            profile: RwLock::new(profile),
            bot_states: RwLock::new(initial_states),
            active_streams: Mutex::new(HashMap::new()),
            events_tx,
            gateway: RwLock::new(None),
            onebot_server: Mutex::new(None),
            media_proxy: Mutex::new(Some(media_proxy)),
            media_base_url: media_base_url.clone(),
        });

        let core = Self {
            inner: Arc::clone(&inner),
        };

        let callbacks = Arc::new(CoreOneBotBridge { core: core.clone() });
        let gateway = OneBotGateway::new(callbacks, Some(media_base_url));
        {
            let mut gw_guard = inner.gateway.write().expect("gateway lock poisoned");
            *gw_guard = Some(gateway.clone());
        }

        if config.create_default_group
            && core.profile().profile_initialized
            && core.inner.storage.list_conversations()?.is_empty()
        {
            core.create_group("Vela 本地群聊".to_string(), vec![])
                .await?;
        }

        for bot in bots {
            if bot.enabled {
                gateway.start_or_restart_bot(bot).await;
            }
        }

        core.spawn_inbound_transport_loop();
        core.spawn_sync_events_loop();

        // Automatically rejoin persisted P2P groups on boot and trigger catch-up sync.
        if let Ok(p2p_metas) = core.inner.storage.list_group_p2p_metas() {
            for meta in p2p_metas {
                if let Ok(raw) = hex::decode(&meta.topic_hex)
                    && let Ok(topic_bytes) = <[u8; 32]>::try_from(raw)
                        && core
                            .inner
                            .transport
                            .join_p2p_group(&meta.group_id, topic_bytes, meta.bootstrap_peers)
                            .await
                            .is_ok()
                        {
                            let sync_core = core.clone();
                            let gid = meta.group_id.clone();
                            tokio::spawn(async move {
                                let _ = sync_core.sync_group_history(&gid).await;
                            });
                        }
            }
        }

        Ok(core)
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<UiEvent> {
        self.inner.events_tx.subscribe()
    }

    pub fn media_base_url(&self) -> &str {
        &self.inner.media_base_url
    }

    pub fn transport_kind(&self) -> &'static str {
        self.inner.transport.kind_name()
    }

    pub fn node_id(&self) -> Option<String> {
        self.inner.transport.node_id()
    }

    pub fn profile(&self) -> UserProfile {
        self.inner
            .profile
            .read()
            .expect("profile lock poisoned")
            .clone()
    }

    pub fn list_conversations(&self) -> Result<Vec<Conversation>> {
        Ok(self.inner.storage.list_conversations()?)
    }

    pub fn list_messages(&self, conversation_id: &str, limit: usize) -> Result<Vec<ChatMessage>> {
        Ok(self.inner.storage.list_messages(conversation_id, limit)?)
    }

    pub fn list_messages_before(
        &self,
        conversation_id: &str,
        before_timestamp: i64,
        before_numeric_id: i32,
        limit: usize,
    ) -> Result<Vec<ChatMessage>> {
        Ok(self.inner.storage.list_messages_before(
            conversation_id,
            before_timestamp,
            before_numeric_id,
            limit,
        )?)
    }

    pub fn delete_conversation(&self, conversation_id: &str) -> Result<()> {
        self.inner.storage.delete_conversation(conversation_id)?;
        self.emit(UiEvent::ConversationDeleted {
            conversation_id: conversation_id.to_string(),
        });
        Ok(())
    }

    pub fn list_group_members(&self, group_id: &str) -> Result<Vec<GroupMember>> {
        Ok(self.inner.storage.list_group_members(group_id)?)
    }

    pub fn list_group_announcements(&self, group_id: &str) -> Result<Vec<GroupAnnouncement>> {
        Ok(self.inner.storage.list_group_announcements(group_id)?)
    }

    pub fn list_essence_message_ids(&self, group_id: &str) -> Result<Vec<String>> {
        Ok(self.inner.storage.list_essence_message_ids(group_id)?)
    }

    pub fn is_group_whole_banned(&self, group_id: &str) -> Result<bool> {
        Ok(self.inner.storage.is_group_whole_banned(group_id)?)
    }

    pub fn list_contacts(&self) -> Result<Vec<Contact>> {
        Ok(self.inner.storage.list_contacts()?)
    }

    pub fn list_bots(&self) -> Result<Vec<(BotConfig, BotConnectionState)>> {
        let bots = self.inner.storage.list_bots()?;
        let states = self.inner.bot_states.read().expect("bot_states lock poisoned");
        Ok(bots
            .into_iter()
            .map(|b| {
                let st = states
                    .get(&b.id)
                    .cloned()
                    .unwrap_or(BotConnectionState::Disconnected);
                (b, st)
            })
            .collect())
    }

    pub fn get_group_ticket(&self, group_id: &str) -> Result<Option<String>> {
        Ok(self
            .inner
            .storage
            .get_group_p2p_meta(group_id)?
            .map(|m| m.latest_ticket)
            .filter(|t| !t.is_empty()))
    }

    pub fn import_blob_file(&self, path: impl AsRef<Path>) -> Result<BlobMeta> {
        Ok(self.inner.storage.put_blob_file(path)?)
    }

    pub fn import_blob_bytes(
        &self,
        bytes: &[u8],
        filename: Option<String>,
        mime: Option<String>,
    ) -> Result<BlobMeta> {
        Ok(self.inner.storage.put_blob_bytes(bytes, filename, mime)?)
    }

    pub fn read_blob_bytes(&self, hash: &str) -> Result<Vec<u8>> {
        Ok(self.inner.storage.get_blob_bytes(hash)?)
    }

    pub fn blob_path(&self, hash: &str) -> Result<PathBuf> {
        Ok(self.inner.storage.blob_store().blob_path(hash)?)
    }

    pub fn resolve_numeric_id(&self, namespace: &str, raw_id: &str) -> Result<i64> {
        Ok(self.inner.storage.resolve_numeric_id(namespace, raw_id)?)
    }

    pub fn search_messages(
        &self,
        query: &str,
        conversation_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChatMessage>> {
        Ok(self
            .inner
            .storage
            .search_messages(query, conversation_id, limit)?)
    }

    pub fn list_reactions(
        &self,
        conversation_id: &str,
    ) -> Result<HashMap<String, Vec<MessageReaction>>> {
        Ok(self
            .inner
            .storage
            .list_reactions_for_conversation(conversation_id)?)
    }

    pub fn prune_blobs_lru(&self, max_total_bytes: u64) -> Result<usize> {
        Ok(self.inner.storage.prune_blobs_lru(max_total_bytes)?)
    }

    pub fn total_blob_bytes(&self) -> Result<u64> {
        Ok(self.inner.storage.total_blob_bytes()?)
    }

    pub fn load_settings(&self) -> Result<AppSettings> {
        Ok(self.inner.storage.load_settings()?)
    }

    pub fn save_settings(&self, settings: AppSettings) -> Result<()> {
        self.inner.storage.save_settings(&settings)?;
        self.emit(UiEvent::SettingsUpdated(settings));
        Ok(())
    }

    pub fn export_identity_backup(&self) -> Result<String> {
        let backup = IdentityBackup {
            version: 1,
            keypair: self.inner.keypair.clone(),
            nickname: self.profile().nickname,
        };
        Ok(serde_json::to_string_pretty(&backup)?)
    }

    pub fn import_identity_backup(&self, backup_json: &str) -> Result<UserProfile> {
        let backup: IdentityBackup = serde_json::from_str(backup_json)?;
        let profile = self.inner.storage.replace_identity(&backup)?;
        {
            let mut guard = self.inner.profile.write().expect("profile lock poisoned");
            *guard = profile.clone();
        }
        self.emit(UiEvent::ProfileUpdated(profile.clone()));
        Ok(profile)
    }

    pub fn export_conversation_markdown(&self, conversation_id: &str) -> Result<String> {
        let conv = self
            .inner
            .storage
            .get_conversation(conversation_id)?
            .ok_or_else(|| anyhow!("conversation {conversation_id} not found"))?;
        let msgs = self.inner.storage.list_messages(conversation_id, 10_000)?;
        let mut md = format!("# {} ({})\n\n", conv.title, conv.numeric_id);
        if !conv.announcement.is_empty() {
            md.push_str(&format!("> 群公告：{}\n\n", conv.announcement));
        }
        for msg in msgs {
            let ts = chrono::DateTime::from_timestamp_millis(msg.timestamp)
                .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
                .unwrap_or_default();
            let body = if msg.status == MessageStatus::Recalled {
                "*[消息已撤回]*".to_string()
            } else {
                MessageSegment::plain_preview(&msg.segments)
            };
            md.push_str(&format!("- **{}** ({}): {}\n", msg.sender_name, ts, body));
        }
        Ok(md)
    }

    pub fn export_conversation_json(&self, conversation_id: &str) -> Result<String> {
        let conv = self
            .inner
            .storage
            .get_conversation(conversation_id)?
            .ok_or_else(|| anyhow!("conversation {conversation_id} not found"))?;
        let msgs = self.inner.storage.list_messages(conversation_id, 10_000)?;
        Ok(serde_json::to_string_pretty(&json!({
            "conversation": conv,
            "messages": msgs,
        }))?)
    }

    pub async fn configure_onebot_server(
        &self,
        config: OneBotServerConfig,
    ) -> Result<Option<String>> {
        {
            let mut guard = self.inner.onebot_server.lock().await;
            if let Some(prev) = guard.take() {
                prev.shutdown();
            }
        }

        if !config.enabled {
            self.emit(UiEvent::OneBotServerStatus {
                running: false,
                bind_addr: None,
            });
            return Ok(None);
        }

        let (bot_id, self_numeric_id) = match config
            .self_bot_id
            .as_deref()
            .and_then(|id| self.inner.storage.get_bot(id).ok().flatten())
        {
            Some(b) => (b.id, b.numeric_id),
            None => {
                let me = self.profile();
                ("__onebot_server__".to_string(), me.numeric_id)
            }
        };

        let callbacks = Arc::new(CoreOneBotBridge { core: self.clone() });
        let server = OneBotHttpWsServer::start(&config, bot_id, self_numeric_id, 15_000, callbacks)
            .await
            .context("failed to start OneBot HTTP/Forward-WS server")?;
        let bound = server.addr().to_string();
        {
            let mut guard = self.inner.onebot_server.lock().await;
            *guard = Some(server);
        }
        self.emit(UiEvent::OneBotServerStatus {
            running: true,
            bind_addr: Some(bound.clone()),
        });
        Ok(Some(bound))
    }

    pub async fn onebot_server_addr(&self) -> Option<String> {
        let guard = self.inner.onebot_server.lock().await;
        guard.as_ref().map(|s| s.addr().to_string())
    }

    pub async fn dispatch(&self, cmd: AppCommand) -> Result<()> {
        match cmd {
            AppCommand::SendMessage {
                conversation_id,
                segments,
            } => {
                self.send_user_message(&conversation_id, segments).await?;
            }
            AppCommand::EditMessage {
                conversation_id,
                message_id,
                segments,
            } => {
                self.edit_user_message(&conversation_id, &message_id, segments)
                    .await?;
            }
            AppCommand::RetryMessage {
                conversation_id,
                message_id,
            } => {
                self.retry_failed_message(&conversation_id, &message_id)
                    .await?;
            }
            AppCommand::ForwardMessages {
                source_conv_id,
                target_conv_id,
                message_ids,
                merged,
                comment,
            } => {
                self.forward_messages(
                    &source_conv_id,
                    &target_conv_id,
                    message_ids,
                    merged,
                    comment,
                )
                .await?;
            }
            AppCommand::RecallMessage {
                conversation_id,
                message_id,
            } => {
                self.recall_message(&conversation_id, &message_id).await?;
            }
            AppCommand::CreateGroup { title, bot_ids } => {
                self.create_group(title, bot_ids).await?;
            }
            AppCommand::OpenPrivateBotChat { bot_id } => {
                self.open_private_bot_chat(&bot_id).await?;
            }
            AppCommand::AddBotToGroup { group_id, bot_id } => {
                self.add_bot_to_group(&group_id, &bot_id).await?;
            }
            AppCommand::RemoveBotFromGroup { group_id, bot_id } => {
                self.remove_bot_from_group(&group_id, &bot_id).await?;
            }
            AppCommand::UpsertBot(bot) => {
                self.upsert_bot(bot).await?;
            }
            AppCommand::DeleteBot { bot_id } => {
                self.delete_bot(&bot_id).await?;
            }
            AppCommand::SetBotEnabled { bot_id, enabled } => {
                if let Some(mut bot) = self.inner.storage.get_bot(&bot_id)? {
                    bot.enabled = enabled;
                    self.upsert_bot(bot).await?;
                }
            }
            AppCommand::MarkConversationRead { conversation_id } => {
                if let Some(conv) = self.inner.storage.mark_conversation_read(&conversation_id)? {
                    self.emit(UiEvent::ConversationUpdated(conv));
                }
            }
            AppCommand::UpdateProfile {
                nickname,
                bio,
                presence,
                avatar_blob,
            } => {
                self.update_profile(nickname, bio, presence, avatar_blob)
                    .await?;
            }
            AppCommand::CompleteOnboarding {
                nickname,
                bio,
                avatar_blob,
                create_starter_group,
            } => {
                self.complete_onboarding(nickname, bio, avatar_blob, create_starter_group)
                    .await?;
            }
            AppCommand::ImportBlobFile {
                conversation_id,
                path,
            } => {
                let meta = self.import_blob_file(&path)?;
                let url = format!("{}/media/{}", self.inner.media_base_url, meta.hash);
                let is_image = meta
                    .mime
                    .as_deref()
                    .map(|m| m.starts_with("image/"))
                    .unwrap_or(false);
                let seg = if is_image {
                    MessageSegment::Image {
                        blob_hash: Some(meta.hash),
                        url: Some(url),
                        filename: meta.filename,
                        mime: meta.mime,
                    }
                } else {
                    MessageSegment::File {
                        blob_hash: Some(meta.hash),
                        filename: meta.filename.unwrap_or_else(|| "file".into()),
                        size: meta.size,
                    }
                };
                self.send_user_message(&conversation_id, vec![seg]).await?;
            }
            AppCommand::UpgradeGroupToP2p { group_id } => {
                if let Err(err) = self.upgrade_group_to_p2p(&group_id).await {
                    self.emit(UiEvent::ErrorNotice {
                        message: format!("开启群联机失败: {err}"),
                    });
                }
            }
            AppCommand::JoinGroupByTicket { ticket } => {
                if let Err(err) = self.join_group_by_ticket(&ticket).await {
                    self.emit(UiEvent::ErrorNotice {
                        message: format!("通过口令加群失败: {err}"),
                    });
                }
            }
            AppCommand::RequestJoinGroupByTicket { ticket, reason } => {
                self.request_join_group_by_ticket(&ticket, &reason).await?;
            }
            AppCommand::SyncGroupHistory { group_id } => {
                let _ = self.sync_group_history(&group_id).await;
            }
            AppCommand::SetConversationFlags {
                conversation_id,
                pinned,
                muted,
            } => {
                if let Some(conv) = self
                    .inner
                    .storage
                    .set_conversation_flags(&conversation_id, pinned, muted)?
                {
                    self.emit(UiEvent::ConversationUpdated(conv));
                }
            }
            AppCommand::DeleteMessageLocal {
                conversation_id,
                message_id,
            } => {
                self.delete_message_local(&conversation_id, &message_id)?;
            }
            AppCommand::ClearConversationMessages { conversation_id } => {
                self.inner
                    .storage
                    .clear_conversation_messages(&conversation_id)?;
                self.emit(UiEvent::ConversationCleared {
                    conversation_id: conversation_id.clone(),
                });
                if let Some(conv) = self.inner.storage.get_conversation(&conversation_id)? {
                    self.emit(UiEvent::ConversationUpdated(conv));
                }
            }
            AppCommand::DeleteConversation { conversation_id } => {
                self.delete_conversation(&conversation_id)?;
            }
            AppCommand::ToggleReaction {
                conversation_id,
                message_id,
                emoji,
            } => {
                self.toggle_reaction(&conversation_id, &message_id, &emoji)
                    .await?;
            }
            AppCommand::SendPoke {
                conversation_id,
                target_id,
            } => {
                self.send_poke(&conversation_id, &target_id).await?;
            }
            AppCommand::SendTyping {
                conversation_id,
                is_typing,
            } => {
                self.send_typing(&conversation_id, is_typing).await?;
            }
            AppCommand::AddContactByTicket { ticket } => {
                self.add_contact_by_ticket(&ticket).await?;
            }
            AppCommand::RequestContactByTicket { ticket, reason } => {
                self.request_contact_by_ticket(&ticket, &reason).await?;
            }
            AppCommand::ReviewAccessRequest {
                request_id,
                approve,
                reject_reason,
            } => {
                self.review_access_request(&request_id, approve, &reject_reason)
                    .await?;
            }
            AppCommand::PollOutgoingRequests => {
                let _ = self.poll_outgoing_requests().await?;
                if let Ok(list) = self.list_access_requests() {
                    self.emit(UiEvent::AccessRequestsSynced(list));
                }
            }
            AppCommand::OpenContactChat { peer_id } => {
                self.open_contact_chat(&peer_id).await?;
            }
            AppCommand::UpdateContactRemark { peer_id, remark } => {
                self.update_contact_remark(&peer_id, &remark)?;
            }
            AppCommand::DeleteContact { peer_id } => {
                self.delete_contact(&peer_id)?;
            }
            AppCommand::ApplyGovernance { group_id, action } => {
                if let Err(err) = self.apply_governance(&group_id, action).await {
                    self.emit(UiEvent::ErrorNotice {
                        message: format!("群管理操作失败: {err}"),
                    });
                }
            }
            AppCommand::ConfigureOneBotServer(cfg) => {
                if let Err(err) = self.configure_onebot_server(cfg).await {
                    self.emit(UiEvent::ErrorNotice {
                        message: format!("启动 OneBot HTTP/WS 服务失败: {err}"),
                    });
                }
            }
            AppCommand::SaveSettings(settings) => {
                self.save_settings(settings)?;
            }
            AppCommand::PruneBlobsLru { max_mb } => {
                let _ = self.prune_blobs_lru(max_mb.saturating_mul(1024 * 1024))?;
            }
        }
        Ok(())
    }


    pub async fn shutdown(&self) {
        if let Some(gw) = self.gateway() {
            gw.stop_all().await;
        }
        {
            let mut srv = self.inner.onebot_server.lock().await;
            if let Some(s) = srv.take() {
                s.shutdown();
            }
        }
        self.inner.transport.shutdown().await;
        let mut proxy = self.inner.media_proxy.lock().await;
        if let Some(p) = proxy.take() {
            p.shutdown();
        }
    }


    fn gateway(&self) -> Option<OneBotGateway> {
        self.inner
            .gateway
            .read()
            .expect("gateway lock poisoned")
            .clone()
    }

    fn bot_state(&self, bot_id: &str) -> BotConnectionState {
        self.inner
            .bot_states
            .read()
            .expect("bot_states lock poisoned")
            .get(bot_id)
            .cloned()
            .unwrap_or(BotConnectionState::Disconnected)
    }

    fn emit(&self, event: UiEvent) {
        let _ = self.inner.events_tx.send(event);
    }
}

