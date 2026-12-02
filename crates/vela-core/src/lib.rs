use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use uuid::Uuid;
use vela_onebot::{
    LocalMediaProxy, OneBotApiRequest, OneBotCallbacks, OneBotGateway, OneBotHttpWsServer,
    format_onebot_message_event, ingest_media_source_async, onebot_emoji_id_to_unicode,
    parse_forward_nodes_async, parse_onebot_message_async, to_onebot_segments,
    unicode_to_onebot_emoji_id,
};
use vela_protocol::{
    ActorProfileSync, AppCommand, AppSettings, AvatarPatch, BotConfig, BotConnectionState,
    ChatMessage, Conversation, ConversationKind, GovernanceAction, GroupAnnouncement,
    GroupInviteTicket, GroupMember, GroupMode, GroupModerationState, IdentityBackup, LocalKeypair,
    MemberRole, MessageReaction, MessageSegment, MessageStatus, OneBotServerConfig,
    ProtocolLogEntry, SenderKind, UiEvent, UserPresence, UserProfile, WireEnvelope,
};
use vela_storage::{BlobMeta, GroupP2pMeta, Storage};
use vela_transport::{ImTransport, IrohTransport, LocalTransport};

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
            default_nickname: "Vela 用户".to_string(),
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
        let (keypair, profile) = storage.load_or_create_identity(&config.default_nickname)?;

        let transport: Arc<dyn ImTransport> = match &config.transport {
            TransportMode::LocalOnly => Arc::new(LocalTransport::new()),
            TransportMode::Iroh(iroh_cfg) => {
                let mut effective_cfg = iroh_cfg.clone();
                if matches!(effective_cfg.relay_mode, IrohRelayConfig::Default) {
                    if let Ok(saved) = storage.load_settings() {
                        let custom = saved.custom_relay_url.trim();
                        if !custom.is_empty() {
                            effective_cfg.relay_mode = IrohRelayConfig::Custom(custom.to_string());
                        }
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
        let (keypair, profile) = storage.load_or_create_identity(&config.default_nickname)?;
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

        if config.create_default_group && core.inner.storage.list_conversations()?.is_empty() {
            core.create_group("Vela 本地实验群".to_string(), vec![])
                .await?;
        }

        for bot in bots {
            if bot.enabled {
                gateway.start_or_restart_bot(bot).await;
            }
        }

        core.spawn_inbound_transport_loop();

        // Automatically rejoin persisted P2P groups on boot and trigger catch-up sync.
        if let Ok(p2p_metas) = core.inner.storage.list_group_p2p_metas() {
            for meta in p2p_metas {
                if let Ok(raw) = hex::decode(&meta.topic_hex) {
                    if let Ok(topic_bytes) = <[u8; 32]>::try_from(raw) {
                        if core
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

    async fn broadcast_actor_sync(&self, sync: &ActorProfileSync) {
        if let Ok(report) = self.inner.storage.sync_actor_profile(sync) {
            let self_addr = self.inner.transport.export_self_addr().ok().flatten();
            for gid in report.affected_group_ids {
                if let Ok(members) = self.inner.storage.list_group_members(&gid) {
                    if let Some(member) =
                        members.iter().find(|m| m.user_id == sync.actor_id).cloned()
                    {
                        let _ = self
                            .inner
                            .transport
                            .publish(
                                &gid,
                                WireEnvelope::MemberAnnounce {
                                    group_id: gid.clone(),
                                    member,
                                    peer_addr: self_addr.clone(),
                                },
                            )
                            .await;
                    }
                    self.emit(UiEvent::GroupMembersUpdated {
                        group_id: gid,
                        members,
                    });
                }
            }
            if let Some(dm) = report.updated_dm_conversation {
                self.emit(UiEvent::ConversationUpdated(dm));
            }
        }
    }

    pub async fn update_profile(
        &self,
        nickname: String,
        bio: String,
        presence: UserPresence,
        avatar_blob: Option<String>,
    ) -> Result<UserProfile> {
        let previous_name = Some(self.profile().nickname);
        let avatar_patch = AvatarPatch::from_wire(avatar_blob.clone());
        let updated = self.inner.storage.update_profile(
            &nickname,
            &bio,
            presence,
            avatar_blob.as_deref(),
        )?;
        {
            let mut guard = self.inner.profile.write().expect("profile lock poisoned");
            *guard = updated.clone();
        }
        self.emit(UiEvent::ProfileUpdated(updated.clone()));

        let sync = ActorProfileSync::from_user(&updated, previous_name, avatar_patch);
        self.broadcast_actor_sync(&sync).await;
        Ok(updated)
    }

    pub fn delete_message_local(&self, conversation_id: &str, message_id: &str) -> Result<()> {
        self.inner.storage.delete_message_local(message_id)?;
        self.emit(UiEvent::MessageDeleted {
            conversation_id: conversation_id.to_string(),
            message_id: message_id.to_string(),
        });
        Ok(())
    }

    pub async fn toggle_reaction(
        &self,
        conversation_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<Vec<MessageReaction>> {
        let me = self.profile();
        let (added, reactions) =
            self.inner
                .storage
                .set_reaction(message_id, &me.id, emoji, None)?;
        self.emit(UiEvent::ReactionUpdated {
            conversation_id: conversation_id.to_string(),
            message_id: message_id.to_string(),
            reactions: reactions.clone(),
        });
        let now = Utc::now().timestamp_millis();
        let _ = self
            .inner
            .transport
            .publish(
                conversation_id,
                WireEnvelope::Reaction {
                    conversation_id: conversation_id.to_string(),
                    message_id: message_id.to_string(),
                    user_id: me.id.clone(),
                    emoji: emoji.to_string(),
                    add: added,
                    timestamp: now,
                },
            )
            .await;

        if let (Ok(Some(conv)), Ok(Some(msg))) = (
            self.inner.storage.get_conversation(conversation_id),
            self.inner.storage.get_message(message_id),
        ) {
            if conv.kind == ConversationKind::Group {
                let count = reactions.iter().filter(|r| r.emoji == emoji).count();
                self.broadcast_onebot_notice(json!({
                    "time": now / 1000,
                    "self_id": me.numeric_id,
                    "post_type": "notice",
                    "notice_type": "group_msg_emoji_like",
                    "group_id": conv.numeric_id,
                    "user_id": me.numeric_id,
                    "message_id": msg.numeric_id,
                    "is_add": added,
                    "likes": [{
                        "emoji_id": unicode_to_onebot_emoji_id(emoji),
                        "count": count,
                    }],
                }))
                .await;
            }
        }
        Ok(reactions)
    }

    pub async fn send_poke(&self, conversation_id: &str, target_id: &str) -> Result<()> {
        let conv = self
            .inner
            .storage
            .get_conversation(conversation_id)?
            .ok_or_else(|| anyhow!("conversation {conversation_id} not found"))?;
        let me = self.profile();
        let members = self.inner.storage.list_group_members(conversation_id)?;
        let (target_num, target_name) = members
            .into_iter()
            .find(|m| m.user_id == target_id)
            .map(|m| (m.numeric_id, m.nickname))
            .unwrap_or_else(|| {
                let num = self
                    .inner
                    .storage
                    .resolve_numeric_id("user", target_id)
                    .unwrap_or(0);
                (num, target_id.to_string())
            });

        let now = Utc::now().timestamp_millis();
        self.emit(UiEvent::PokeReceived {
            conversation_id: conversation_id.to_string(),
            sender_name: me.nickname.clone(),
            target_name: target_name.clone(),
        });

        let _ = self
            .inner
            .transport
            .publish(
                conversation_id,
                WireEnvelope::Poke {
                    conversation_id: conversation_id.to_string(),
                    sender_id: me.id,
                    sender_numeric_id: me.numeric_id,
                    sender_name: me.nickname,
                    target_id: target_id.to_string(),
                    target_numeric_id: target_num,
                    target_name,
                    timestamp: now,
                },
            )
            .await;

        self.broadcast_onebot_notice(json!({
            "time": now / 1000,
            "self_id": me.numeric_id,
            "post_type": "notice",
            "notice_type": "notify",
            "sub_type": "poke",
            "group_id": conv.numeric_id,
            "user_id": me.numeric_id,
            "target_id": target_num,
        }))
        .await;
        Ok(())
    }

    pub async fn apply_governance(
        &self,
        group_id: &str,
        action: GovernanceAction,
    ) -> Result<()> {
        let me = self.profile();
        let action = match action {
            GovernanceAction::CreateAnnouncement {
                id,
                content,
                pinned,
            } => GovernanceAction::CreateAnnouncement {
                id: Some(id.unwrap_or_else(|| Uuid::now_v7().to_string())),
                content,
                pinned,
            },
            other => other,
        };
        self.apply_governance_inner(group_id, &me.id, action.clone(), true)
            .await?;
        let _ = self
            .inner
            .transport
            .publish(
                group_id,
                WireEnvelope::Governance {
                    group_id: group_id.to_string(),
                    operator_id: me.id,
                    action,
                    timestamp: Utc::now().timestamp_millis(),
                },
            )
            .await;
        Ok(())
    }

    async fn apply_governance_inner(
        &self,
        group_id: &str,
        operator_id: &str,
        action: GovernanceAction,
        allow_bot_operator: bool,
    ) -> Result<()> {
        let members = self.inner.storage.list_group_members(group_id)?;
        let op_role = members
            .iter()
            .find(|m| m.user_id == operator_id)
            .map(|m| m.role);

        let is_self_card_edit = matches!(
            &action,
            GovernanceAction::SetMemberCard { target_user_id, .. } if target_user_id == operator_id
        );
        let authorized = match op_role {
            Some(MemberRole::Owner) | Some(MemberRole::Admin) => true,
            _ => is_self_card_edit || (allow_bot_operator && operator_id == "__onebot_server__"),
        };
        if !authorized {
            return Err(anyhow!("operator {operator_id} lacks governance permissions"));
        }

        let conv = self
            .inner
            .storage
            .get_conversation(group_id)?
            .ok_or_else(|| anyhow!("group {group_id} not found"))?;
        let now = Utc::now().timestamp_millis();

        match action {
            GovernanceAction::UpdateGroupInfo {
                title,
                description,
                announcement,
                avatar_blob,
            } => {
                if let Some(updated) = self.inner.storage.update_group_info(
                    group_id,
                    title.as_deref(),
                    description.as_deref(),
                    announcement.as_deref(),
                    avatar_blob.as_deref(),
                )? {
                    self.emit(UiEvent::ConversationUpdated(updated));
                }
            }
            GovernanceAction::SetMemberRole {
                target_user_id,
                role,
            } => {
                if op_role != Some(MemberRole::Owner) && operator_id != "__onebot_server__" {
                    return Err(anyhow!("only group owner can change member roles"));
                }
                if let Some(mut m) = members.into_iter().find(|m| m.user_id == target_user_id) {
                    m.role = role;
                    self.inner.storage.upsert_group_member(&m)?;
                    let updated = self.inner.storage.list_group_members(group_id)?;
                    self.emit(UiEvent::GroupMembersUpdated {
                        group_id: group_id.to_string(),
                        members: updated,
                    });
                    self.broadcast_onebot_notice(json!({
                        "time": now / 1000,
                        "self_id": self.profile().numeric_id,
                        "post_type": "notice",
                        "notice_type": "group_admin",
                        "sub_type": if role == MemberRole::Admin { "set" } else { "unset" },
                        "group_id": conv.numeric_id,
                        "user_id": m.numeric_id,
                    }))
                    .await;
                }
            }
            GovernanceAction::SetMemberCard {
                target_user_id,
                card,
            } => {
                if let Some(mut m) = members.into_iter().find(|m| m.user_id == target_user_id) {
                    let old_card = m.card.clone();
                    m.card = card.clone();
                    self.inner.storage.upsert_group_member(&m)?;
                    let updated = self.inner.storage.list_group_members(group_id)?;
                    self.emit(UiEvent::GroupMembersUpdated {
                        group_id: group_id.to_string(),
                        members: updated,
                    });
                    self.broadcast_onebot_notice(json!({
                        "time": now / 1000,
                        "self_id": self.profile().numeric_id,
                        "post_type": "notice",
                        "notice_type": "group_card",
                        "group_id": conv.numeric_id,
                        "user_id": m.numeric_id,
                        "card_new": card,
                        "card_old": old_card,
                    }))
                    .await;
                }
            }
            GovernanceAction::BanMember {
                target_user_id,
                duration_secs,
            } => {
                let muted_until = if duration_secs == 0 {
                    0
                } else {
                    now + (duration_secs as i64) * 1000
                };
                let existing_kicked = self
                    .inner
                    .storage
                    .get_moderation(group_id, &target_user_id)?
                    .map(|m| m.kicked)
                    .unwrap_or(false);
                self.inner.storage.upsert_moderation(&GroupModerationState {
                    group_id: group_id.to_string(),
                    user_id: target_user_id.clone(),
                    muted_until,
                    kicked: existing_kicked,
                })?;

                let target_num = self
                    .inner
                    .storage
                    .resolve_numeric_id("user", &target_user_id)
                    .unwrap_or(0);
                self.broadcast_onebot_notice(json!({
                    "time": now / 1000,
                    "self_id": self.profile().numeric_id,
                    "post_type": "notice",
                    "notice_type": "group_ban",
                    "sub_type": if duration_secs > 0 { "ban" } else { "lift_ban" },
                    "group_id": conv.numeric_id,
                    "operator_id": self.profile().numeric_id,
                    "user_id": target_num,
                    "duration": duration_secs,
                }))
                .await;
            }
            GovernanceAction::KickMember { target_user_id } => {
                self.inner
                    .storage
                    .remove_group_member(group_id, &target_user_id)?;
                self.inner.storage.upsert_moderation(&GroupModerationState {
                    group_id: group_id.to_string(),
                    user_id: target_user_id.clone(),
                    muted_until: 0,
                    kicked: true,
                })?;
                let updated = self.inner.storage.list_group_members(group_id)?;
                self.emit(UiEvent::GroupMembersUpdated {
                    group_id: group_id.to_string(),
                    members: updated,
                });

                let target_num = self
                    .inner
                    .storage
                    .resolve_numeric_id("user", &target_user_id)
                    .unwrap_or(0);
                self.broadcast_onebot_notice(json!({
                    "time": now / 1000,
                    "self_id": self.profile().numeric_id,
                    "post_type": "notice",
                    "notice_type": "group_decrease",
                    "sub_type": "kick",
                    "group_id": conv.numeric_id,
                    "operator_id": self.profile().numeric_id,
                    "user_id": target_num,
                }))
                .await;
            }
            GovernanceAction::CreateAnnouncement {
                id,
                content,
                pinned,
            } => {
                let trimmed = content.trim().to_string();
                if trimmed.is_empty() {
                    return Err(anyhow!("群公告内容不能为空"));
                }
                let author_name = members
                    .iter()
                    .find(|m| m.user_id == operator_id)
                    .map(|m| {
                        if !m.card.trim().is_empty() {
                            m.card.clone()
                        } else {
                            m.nickname.clone()
                        }
                    })
                    .or_else(|| {
                        self.inner
                            .storage
                            .get_bot(operator_id)
                            .ok()
                            .flatten()
                            .map(|b| b.name)
                    })
                    .unwrap_or_else(|| {
                        let me = self.profile();
                        if me.id == operator_id {
                            me.nickname
                        } else {
                            "管理员".to_string()
                        }
                    });
                let ann = GroupAnnouncement {
                    id: id.unwrap_or_else(|| Uuid::now_v7().to_string()),
                    group_id: group_id.to_string(),
                    content: trimmed,
                    author_id: operator_id.to_string(),
                    author_name,
                    pinned,
                    created_at: now,
                    updated_at: now,
                };
                let (announcements, updated_conv) =
                    self.inner.storage.create_group_announcement(&ann)?;
                self.emit(UiEvent::GroupAnnouncementsUpdated {
                    group_id: group_id.to_string(),
                    announcements,
                });
                if let Some(updated_conv) = updated_conv {
                    self.emit(UiEvent::ConversationUpdated(updated_conv));
                }
            }
            GovernanceAction::UpdateAnnouncement { id, content } => {
                let trimmed = content.trim();
                if trimmed.is_empty() {
                    return Err(anyhow!("群公告内容不能为空"));
                }
                let (announcements, updated_conv) = self
                    .inner
                    .storage
                    .update_group_announcement(group_id, &id, trimmed)?;
                self.emit(UiEvent::GroupAnnouncementsUpdated {
                    group_id: group_id.to_string(),
                    announcements,
                });
                if let Some(updated_conv) = updated_conv {
                    self.emit(UiEvent::ConversationUpdated(updated_conv));
                }
            }
            GovernanceAction::PinAnnouncement { id, pinned } => {
                let (announcements, updated_conv) = self
                    .inner
                    .storage
                    .pin_group_announcement(group_id, &id, pinned)?;
                self.emit(UiEvent::GroupAnnouncementsUpdated {
                    group_id: group_id.to_string(),
                    announcements,
                });
                if let Some(updated_conv) = updated_conv {
                    self.emit(UiEvent::ConversationUpdated(updated_conv));
                }
            }
            GovernanceAction::DeleteAnnouncement { id } => {
                let (announcements, updated_conv) = self
                    .inner
                    .storage
                    .delete_group_announcement(group_id, &id)?;
                self.emit(UiEvent::GroupAnnouncementsUpdated {
                    group_id: group_id.to_string(),
                    announcements,
                });
                if let Some(updated_conv) = updated_conv {
                    self.emit(UiEvent::ConversationUpdated(updated_conv));
                }
            }
            GovernanceAction::SetWholeBan { enabled } => {
                let muted_until = if enabled { i64::MAX / 2 } else { 0 };
                self.inner.storage.upsert_moderation(&GroupModerationState {
                    group_id: group_id.to_string(),
                    user_id: "__all__".to_string(),
                    muted_until,
                    kicked: false,
                })?;
                self.emit(UiEvent::GroupWholeBanUpdated {
                    group_id: group_id.to_string(),
                    enabled,
                });
                let op_num = self
                    .inner
                    .storage
                    .resolve_numeric_id("user", operator_id)
                    .unwrap_or_else(|_| self.profile().numeric_id);
                self.broadcast_onebot_notice(json!({
                    "time": now / 1000,
                    "self_id": self.profile().numeric_id,
                    "post_type": "notice",
                    "notice_type": "group_ban",
                    "sub_type": if enabled { "ban" } else { "lift_ban" },
                    "group_id": conv.numeric_id,
                    "operator_id": op_num,
                    "user_id": 0,
                    "duration": if enabled { -1 } else { 0 },
                }))
                .await;
            }
            GovernanceAction::SetEssenceMessage { message_id, add } => {
                self.inner
                    .storage
                    .set_essence_message(group_id, &message_id, operator_id, add)?;
                let message_ids = self.inner.storage.list_essence_message_ids(group_id)?;
                self.emit(UiEvent::GroupEssencesUpdated {
                    group_id: group_id.to_string(),
                    message_ids,
                });
            }
        }
        Ok(())
    }

    pub async fn create_group(
        &self,
        title: String,
        bot_ids: Vec<String>,
    ) -> Result<Conversation> {
        let now = Utc::now().timestamp_millis();
        let group_id = format!("grp-{}", Uuid::now_v7());
        let numeric_id = self.inner.storage.resolve_numeric_id("group", &group_id)?;
        let conv = Conversation {
            id: group_id.clone(),
            numeric_id,
            kind: ConversationKind::Group,
            title,
            description: String::new(),
            announcement: String::new(),
            avatar_blob: None,
            group_mode: GroupMode::Local,
            pinned: false,
            muted: false,
            unread_count: 0,
            has_mention: false,
            last_message_preview: String::new(),
            last_message_at: now,
            created_at: now,
        };
        self.inner.storage.upsert_conversation(&conv)?;

        let me = self.profile();
        self.inner.storage.upsert_group_member(&GroupMember {
            group_id: group_id.clone(),
            user_id: me.id,
            numeric_id: me.numeric_id,
            nickname: me.nickname.clone(),
            card: me.nickname,
            avatar_blob: me.avatar_blob,
            kind: SenderKind::Human,
            role: MemberRole::Owner,
            online: true,
        })?;

        for bot_id in bot_ids {
            let _ = self.add_bot_to_group(&group_id, &bot_id).await;
        }

        self.inner.transport.join_group(&group_id).await?;
        self.emit(UiEvent::ConversationUpdated(conv.clone()));
        let members = self.inner.storage.list_group_members(&group_id)?;
        self.emit(UiEvent::GroupMembersUpdated { group_id, members });
        Ok(conv)
    }

    /// Upgrades a local group to a P2P gossip group and returns its shareable `vela1:...` invite ticket.
    pub async fn upgrade_group_to_p2p(&self, group_id: &str) -> Result<String> {
        let mut conv = self
            .inner
            .storage
            .get_conversation(group_id)?
            .ok_or_else(|| anyhow!("group {group_id} not found"))?;
        if conv.kind != ConversationKind::Group {
            return Err(anyhow!("only group conversations can be upgraded to P2P"));
        }

        let self_addr = self
            .inner
            .transport
            .export_self_addr()?
            .ok_or_else(|| anyhow!("current transport does not support P2P"))?;

        let existing_meta = self.inner.storage.get_group_p2p_meta(group_id)?;
        let topic_bytes = match &existing_meta {
            Some(m) => {
                let raw = hex::decode(&m.topic_hex)?;
                <[u8; 32]>::try_from(raw)
                    .unwrap_or_else(|_| GroupInviteTicket::topic_bytes_for_group(group_id))
            }
            None => GroupInviteTicket::topic_bytes_for_group(group_id),
        };
        let topic_hex = hex::encode(topic_bytes);

        let mut bootstrap_peers = existing_meta
            .map(|m| m.bootstrap_peers)
            .unwrap_or_default();
        if !bootstrap_peers.iter().any(|p| p == &self_addr) {
            bootstrap_peers.insert(0, self_addr.clone());
        }

        self.inner
            .transport
            .join_p2p_group(group_id, topic_bytes, bootstrap_peers.clone())
            .await?;

        let ticket_obj = GroupInviteTicket {
            group_id: conv.id.clone(),
            title: conv.title.clone(),
            topic_hex: topic_hex.clone(),
            bootstrap_peers: bootstrap_peers.clone(),
        };
        let ticket = ticket_obj.encode()?;

        conv.group_mode = GroupMode::P2p;
        self.inner.storage.upsert_conversation(&conv)?;
        self.inner.storage.upsert_group_p2p_meta(&GroupP2pMeta {
            group_id: conv.id.clone(),
            topic_hex,
            bootstrap_peers,
            latest_ticket: ticket.clone(),
        })?;

        self.emit(UiEvent::ConversationUpdated(conv));
        self.emit(UiEvent::GroupTicketGenerated {
            group_id: group_id.to_string(),
            ticket: ticket.clone(),
        });
        Ok(ticket)
    }

    /// Joins an existing P2P group using a `vela1:...` invite ticket, triggers catch-up history sync,
    /// and announces this node's presence to the group.
    pub async fn join_group_by_ticket(&self, ticket_str: &str) -> Result<Conversation> {
        let ticket = GroupInviteTicket::decode(ticket_str)?;
        let topic_bytes = ticket.topic_bytes()?;
        let now = Utc::now().timestamp_millis();

        let conv = match self.inner.storage.get_conversation(&ticket.group_id)? {
            Some(mut existing) => {
                existing.group_mode = GroupMode::P2p;
                self.inner.storage.upsert_conversation(&existing)?;
                existing
            }
            None => {
                let numeric_id = self
                    .inner
                    .storage
                    .resolve_numeric_id("group", &ticket.group_id)?;
                let conv = Conversation {
                    id: ticket.group_id.clone(),
                    numeric_id,
                    kind: ConversationKind::Group,
                    title: ticket.title.clone(),
                    description: String::new(),
                    announcement: String::new(),
                    avatar_blob: None,
                    group_mode: GroupMode::P2p,
                    pinned: false,
                    muted: false,
                    unread_count: 0,
                    has_mention: false,
                    last_message_preview: String::new(),
                    last_message_at: now,
                    created_at: now,
                };
                self.inner.storage.upsert_conversation(&conv)?;
                conv
            }
        };

        let me = self.profile();
        let my_member = GroupMember {
            group_id: conv.id.clone(),
            user_id: me.id,
            numeric_id: me.numeric_id,
            nickname: me.nickname.clone(),
            card: me.nickname,
            avatar_blob: me.avatar_blob,
            kind: SenderKind::Human,
            role: MemberRole::Member,
            online: true,
        };
        self.inner.storage.upsert_group_member(&my_member)?;

        self.inner.storage.upsert_group_p2p_meta(&GroupP2pMeta {
            group_id: conv.id.clone(),
            topic_hex: ticket.topic_hex.clone(),
            bootstrap_peers: ticket.bootstrap_peers.clone(),
            latest_ticket: ticket_str.trim().to_string(),
        })?;

        self.inner
            .transport
            .join_p2p_group(&conv.id, topic_bytes, ticket.bootstrap_peers.clone())
            .await?;

        // Pull missing history, members, and referenced media blobs from bootstrap peers.
        let _ = self.sync_group_history(&conv.id).await;

        // Announce ourselves (and our peer address) to the group so others can see us and fetch our blobs.
        let self_addr = self.inner.transport.export_self_addr().ok().flatten();
        let _ = self
            .inner
            .transport
            .publish(
                &conv.id,
                WireEnvelope::MemberAnnounce {
                    group_id: conv.id.clone(),
                    member: my_member,
                    peer_addr: self_addr,
                },
            )
            .await;

        let latest_conv = self
            .inner
            .storage
            .get_conversation(&conv.id)?
            .unwrap_or(conv);
        self.emit(UiEvent::ConversationUpdated(latest_conv.clone()));
        let members = self.inner.storage.list_group_members(&latest_conv.id)?;
        self.emit(UiEvent::GroupMembersUpdated {
            group_id: latest_conv.id.clone(),
            members,
        });
        Ok(latest_conv)
    }

    /// Performs incremental catch-up history sync from known group bootstrap peers.
    pub async fn sync_group_history(&self, group_id: &str) -> Result<usize> {
        let Some(meta) = self.inner.storage.get_group_p2p_meta(group_id)? else {
            return Ok(0);
        };
        let since_ts = self
            .inner
            .storage
            .list_messages(group_id, 1)?
            .last()
            .map(|m| m.timestamp)
            .unwrap_or(0);

        let mut synced_count = 0usize;
        for peer_addr in &meta.bootstrap_peers {
            match self
                .inner
                .transport
                .fetch_history(peer_addr, group_id, since_ts, 200)
                .await
            {
                Ok(Some((messages, members))) => {
                    for member in members {
                        let _ = self.inner.storage.upsert_group_member(&member);
                    }
                    let all_members = self.inner.storage.list_group_members(group_id)?;
                    self.emit(UiEvent::GroupMembersUpdated {
                        group_id: group_id.to_string(),
                        members: all_members,
                    });

                    for mut msg in messages {
                        // Ensure local numeric_id assignment doesn't collide across nodes.
                        msg.numeric_id = 0;
                        let (inserted, numeric_id) =
                            self.inner.storage.insert_message(&msg, false, false)?;
                        if inserted {
                            msg.numeric_id = numeric_id;
                            synced_count += 1;
                            self.ensure_message_blobs_from_peers(&msg, &[peer_addr.clone()])
                                .await;
                            self.emit(UiEvent::MessageAppended(msg));
                        }
                    }

                    if let Some(updated_conv) = self.inner.storage.get_conversation(group_id)? {
                        self.emit(UiEvent::ConversationUpdated(updated_conv));
                    }
                    break;
                }
                Ok(None) => continue,
                Err(err) => {
                    tracing::debug!(group_id, "catch-up sync with peer failed: {err}");
                }
            }
        }
        Ok(synced_count)
    }

    pub async fn open_private_bot_chat(&self, bot_id: &str) -> Result<Conversation> {
        let bot = self
            .inner
            .storage
            .get_bot(bot_id)?
            .ok_or_else(|| anyhow!("bot {bot_id} not found"))?;
        let conv_id = format!("dm:{bot_id}");
        if let Some(existing) = self.inner.storage.get_conversation(&conv_id)? {
            let drifted = existing.title != bot.name
                || existing.description != bot.bio
                || existing.avatar_blob != bot.avatar_blob
                || existing.numeric_id != bot.numeric_id;
            if drifted {
                let sync = ActorProfileSync::from_bot(&bot, Some(existing.title.clone()));
                self.broadcast_actor_sync(&sync).await;
                if let Some(fresh) = self.inner.storage.get_conversation(&conv_id)? {
                    return Ok(fresh);
                }
            }
            return Ok(existing);
        }
        let now = Utc::now().timestamp_millis();
        let conv = Conversation {
            id: conv_id,
            numeric_id: bot.numeric_id,
            kind: ConversationKind::Private,
            title: bot.name.clone(),
            description: bot.bio.clone(),
            announcement: String::new(),
            avatar_blob: bot.avatar_blob.clone(),
            group_mode: GroupMode::Local,
            pinned: false,
            muted: false,
            unread_count: 0,
            has_mention: false,
            last_message_preview: String::new(),
            last_message_at: now,
            created_at: now,
        };
        self.inner.storage.upsert_conversation(&conv)?;
        self.emit(UiEvent::ConversationUpdated(conv.clone()));
        Ok(conv)
    }

    pub async fn add_bot_to_group(&self, group_id: &str, bot_id: &str) -> Result<()> {
        let bot = self
            .inner
            .storage
            .get_bot(bot_id)?
            .ok_or_else(|| anyhow!("bot {bot_id} not found"))?;
        let online = matches!(self.bot_state(bot_id), BotConnectionState::Connected);
        let member = GroupMember {
            group_id: group_id.to_string(),
            user_id: bot.id,
            numeric_id: bot.numeric_id,
            nickname: bot.name.clone(),
            card: bot.name,
            avatar_blob: bot.avatar_blob,
            kind: SenderKind::Bot,
            role: MemberRole::Member,
            online,
        };
        self.inner.storage.upsert_group_member(&member)?;
        let members = self.inner.storage.list_group_members(group_id)?;
        self.emit(UiEvent::GroupMembersUpdated {
            group_id: group_id.to_string(),
            members,
        });

        // Announce hosted bot to P2P peers if this group is already online.
        let self_addr = self.inner.transport.export_self_addr().ok().flatten();
        let _ = self
            .inner
            .transport
            .publish(
                group_id,
                WireEnvelope::MemberAnnounce {
                    group_id: group_id.to_string(),
                    member,
                    peer_addr: self_addr,
                },
            )
            .await;
        Ok(())
    }

    pub async fn remove_bot_from_group(&self, group_id: &str, bot_id: &str) -> Result<()> {
        self.inner.storage.remove_group_member(group_id, bot_id)?;
        let members = self.inner.storage.list_group_members(group_id)?;
        self.emit(UiEvent::GroupMembersUpdated {
            group_id: group_id.to_string(),
            members,
        });
        Ok(())
    }

    pub async fn upsert_bot(&self, mut bot: BotConfig) -> Result<BotConfig> {
        if bot.id.trim().is_empty() {
            bot.id = format!("bot-{}", Uuid::now_v7());
        }
        let prev_bot = self.inner.storage.get_bot(&bot.id)?;
        if bot.numeric_id <= 0 {
            bot.numeric_id = self.inner.storage.resolve_numeric_id("user", &bot.id)?;
        } else {
            let bots = self.inner.storage.list_bots()?;
            if let Some(other) = bots
                .iter()
                .find(|b| b.id != bot.id && b.numeric_id == bot.numeric_id)
            {
                return Err(anyhow!(
                    "OneBot self_id {} 已被端点「{}」占用，请使用不同的数字 ID",
                    bot.numeric_id,
                    other.name
                ));
            }
        }
        if bot.avatar_blob.as_deref().map(|s| s.trim().is_empty()).unwrap_or(false) {
            bot.avatar_blob = None;
        }
        self.inner.storage.upsert_bot(&bot)?;
        {
            let mut states = self.inner.bot_states.write().expect("bot_states lock poisoned");
            states
                .entry(bot.id.clone())
                .or_insert(BotConnectionState::Disconnected);
        }

        // Atomically sync Bot's profile (name, bio, avatar, numeric_id) across group members,
        // DM conversations, id_mappings, historical messages + FTS5, and P2P peers.
        let sync = ActorProfileSync::from_bot(&bot, prev_bot.as_ref().map(|p| p.name.clone()));
        self.broadcast_actor_sync(&sync).await;

        self.emit(UiEvent::BotConfigUpdated(bot.clone()));

        // Only restart the OneBot socket session when transport/connection parameters actually changed.
        let needs_reconnect = prev_bot
            .as_ref()
            .map(|prev| prev.connection_changed(&bot))
            .unwrap_or(true);
        if needs_reconnect {
            if let Some(gw) = self.gateway() {
                gw.start_or_restart_bot(bot.clone()).await;
            }
        }
        Ok(bot)
    }

    pub async fn delete_bot(&self, bot_id: &str) -> Result<()> {
        if let Some(gw) = self.gateway() {
            gw.stop_bot(bot_id).await;
        }
        self.inner.storage.delete_bot(bot_id)?;
        {
            let mut states = self.inner.bot_states.write().expect("bot_states lock poisoned");
            states.remove(bot_id);
        }
        self.emit(UiEvent::BotDeleted {
            bot_id: bot_id.to_string(),
        });
        Ok(())
    }

    pub async fn send_user_message(
        &self,
        conversation_id: &str,
        segments: Vec<MessageSegment>,
    ) -> Result<ChatMessage> {
        let conv = self
            .inner
            .storage
            .get_conversation(conversation_id)?
            .ok_or_else(|| anyhow!("conversation {conversation_id} not found"))?;
        let me = self.profile();
        let now = Utc::now().timestamp_millis();

        if conv.kind == ConversationKind::Group {
            let my_role = self
                .inner
                .storage
                .list_group_members(conversation_id)?
                .into_iter()
                .find(|m| m.user_id == me.id)
                .map(|m| m.role)
                .unwrap_or(MemberRole::Member);
            if !matches!(my_role, MemberRole::Owner | MemberRole::Admin) {
                if self.inner.storage.is_group_whole_banned(conversation_id)? {
                    return Err(anyhow!("本群已开启全员禁言，仅群主与管理员可发言"));
                }
                if let Some(mod_state) = self
                    .inner
                    .storage
                    .get_moderation(conversation_id, &me.id)?
                {
                    if mod_state.muted_until > now {
                        return Err(anyhow!("您正在被禁言中，暂无法发言"));
                    }
                }
            }
        }

        let msg_id = Uuid::now_v7().to_string();

        let sign_payload = format!("{msg_id}:{conversation_id}:{}:{now}", me.id);
        let signature = self.inner.keypair.sign(sign_payload.as_bytes()).ok();

        let mut msg = ChatMessage {
            id: msg_id,
            numeric_id: 0,
            conversation_id: conversation_id.to_string(),
            sender_id: me.id,
            sender_numeric_id: me.numeric_id,
            sender_name: me.nickname,
            sender_kind: SenderKind::Human,
            segments,
            status: MessageStatus::Sent,
            hop_count: 0,
            origin_bot_id: None,
            timestamp: now,
            signature,
        };

        let (_, numeric_id) = self.inner.storage.insert_message(&msg, false, false)?;
        msg.numeric_id = numeric_id;

        self.emit(UiEvent::MessageAppended(msg.clone()));
        if let Some(updated_conv) = self.inner.storage.get_conversation(conversation_id)? {
            self.emit(UiEvent::ConversationUpdated(updated_conv));
        }

        if let Err(err) = self
            .inner
            .transport
            .publish(conversation_id, WireEnvelope::Message(msg.clone()))
            .await
        {
            tracing::warn!("transport publish failed: {err}");
            let _ = self
                .inner
                .storage
                .update_message_status(&msg.id, MessageStatus::Failed);
            msg.status = MessageStatus::Failed;
            self.emit(UiEvent::MessageStatusUpdated {
                conversation_id: conversation_id.to_string(),
                message_id: msg.id.clone(),
                status: MessageStatus::Failed,
            });
        }

        self.route_message_to_bots(&conv, &msg).await;
        Ok(msg)
    }

    pub async fn recall_message(&self, conversation_id: &str, message_id: &str) -> Result<()> {
        let recalled_msg = self.inner.storage.get_message(message_id)?;
        self.inner
            .storage
            .update_message_status(message_id, MessageStatus::Recalled)?;
        self.emit(UiEvent::MessageStatusUpdated {
            conversation_id: conversation_id.to_string(),
            message_id: message_id.to_string(),
            status: MessageStatus::Recalled,
        });
        let me = self.profile();
        let now = Utc::now().timestamp_millis();
        let _ = self
            .inner
            .transport
            .publish(
                conversation_id,
                WireEnvelope::Recall {
                    conversation_id: conversation_id.to_string(),
                    message_id: message_id.to_string(),
                    operator_id: me.id,
                    timestamp: now,
                },
            )
            .await;

        if let (Ok(Some(conv)), Some(msg)) = (
            self.inner.storage.get_conversation(conversation_id),
            recalled_msg,
        ) {
            if conv.kind == ConversationKind::Group {
                self.broadcast_onebot_notice(json!({
                    "time": now / 1000,
                    "self_id": me.numeric_id,
                    "post_type": "notice",
                    "notice_type": "group_recall",
                    "group_id": conv.numeric_id,
                    "user_id": msg.sender_numeric_id,
                    "operator_id": me.numeric_id,
                    "message_id": msg.numeric_id,
                }))
                .await;
            } else {
                self.broadcast_onebot_notice(json!({
                    "time": now / 1000,
                    "self_id": me.numeric_id,
                    "post_type": "notice",
                    "notice_type": "friend_recall",
                    "user_id": msg.sender_numeric_id,
                    "message_id": msg.numeric_id,
                }))
                .await;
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

    async fn broadcast_onebot_notice(&self, event: Value) {
        if let Some(gw) = self.gateway() {
            gw.broadcast_raw_event(&event).await;
        }
        let srv = self.inner.onebot_server.lock().await;
        if let Some(s) = srv.as_ref() {
            s.push_event(event.to_string());
        }
    }

    async fn ensure_message_blobs_from_peers(&self, msg: &ChatMessage, peer_addrs: &[String]) {
        let hashes: Vec<String> = msg
            .segments
            .iter()
            .filter_map(|seg| match seg {
                MessageSegment::Image {
                    blob_hash: Some(h), ..
                }
                | MessageSegment::File {
                    blob_hash: Some(h), ..
                } => Some(h.clone()),
                _ => None,
            })
            .collect();

        for hash in hashes {
            if self.inner.storage.has_blob(&hash) {
                continue;
            }
            for addr in peer_addrs {
                if let Ok(Some((bytes, filename, mime))) =
                    self.inner.transport.fetch_blob(addr, &hash).await
                {
                    if self
                        .inner
                        .storage
                        .put_blob_bytes(&bytes, filename, mime)
                        .is_ok()
                    {
                        self.emit(UiEvent::MediaReady {
                            conversation_id: msg.conversation_id.clone(),
                            blob_hash: hash.clone(),
                        });
                        break;
                    }
                }
            }
        }
    }

    async fn route_message_to_bots(&self, conv: &Conversation, msg: &ChatMessage) {
        let Some(gw) = self.gateway() else {
            return;
        };

        let sender_role = if conv.kind == ConversationKind::Group {
            self.inner
                .storage
                .list_group_members(&conv.id)
                .ok()
                .and_then(|ms| ms.into_iter().find(|m| m.user_id == msg.sender_id))
                .map(|m| m.role)
                .unwrap_or(MemberRole::Member)
        } else {
            MemberRole::Member
        };

        let target_bots: Vec<BotConfig> = match conv.kind {
            ConversationKind::Private => {
                if let Some(bot_id) = conv.id.strip_prefix("dm:") {
                    self.inner
                        .storage
                        .get_bot(bot_id)
                        .ok()
                        .flatten()
                        .into_iter()
                        .collect()
                } else {
                    Vec::new()
                }
            }
            ConversationKind::Group => {
                // Only locally hosted bots present in `storage.bots` are triggered (single-host rule).
                let members = self
                    .inner
                    .storage
                    .list_group_members(&conv.id)
                    .unwrap_or_default();
                members
                    .into_iter()
                    .filter(|m| m.kind == SenderKind::Bot)
                    .filter_map(|m| self.inner.storage.get_bot(&m.user_id).ok().flatten())
                    .collect()
            }
        };

        // Pure OneBot v11 delivery: forward every message in the group/DM to every enabled
        // Bot member (skipping only self-echo). Trigger filtering & multi-bot policies belong
        // exclusively to the external Bot platform (e.g., AstrBot / NoneBot / Koishi).
        for bot in target_bots {
            if !bot.enabled {
                continue;
            }
            if msg.origin_bot_id.as_deref() == Some(bot.id.as_str()) {
                continue;
            }

            gw.push_message_event(&bot, conv, msg, Some(&msg.sender_name), sender_role)
                .await;
        }

        // Also forward message event to optional Forward WebSocket server (skip self-echo from server bot).
        if msg.origin_bot_id.as_deref() != Some("__onebot_server__") {
            let srv = self.inner.onebot_server.lock().await;
            if let Some(s) = srv.as_ref() {
                let (ob_segs, raw) =
                    to_onebot_segments(&msg.segments, Some(&self.inner.media_base_url));
                let self_num = self.profile().numeric_id;
                let event = match conv.kind {
                    ConversationKind::Group => json!({
                        "time": msg.timestamp / 1000,
                        "self_id": self_num,
                        "post_type": "message",
                        "message_type": "group",
                        "sub_type": "normal",
                        "message_id": msg.numeric_id,
                        "group_id": conv.numeric_id,
                        "user_id": msg.sender_numeric_id,
                        "message": ob_segs,
                        "raw_message": raw,
                        "font": 0,
                        "sender": {
                            "user_id": msg.sender_numeric_id,
                            "nickname": msg.sender_name,
                            "card": msg.sender_name,
                            "role": sender_role.as_onebot_str(),
                        }
                    }),
                    ConversationKind::Private => json!({
                        "time": msg.timestamp / 1000,
                        "self_id": self_num,
                        "post_type": "message",
                        "message_type": "private",
                        "sub_type": "friend",
                        "message_id": msg.numeric_id,
                        "user_id": msg.sender_numeric_id,
                        "message": ob_segs,
                        "raw_message": raw,
                        "font": 0,
                        "sender": {
                            "user_id": msg.sender_numeric_id,
                            "nickname": msg.sender_name,
                        }
                    }),
                };
                s.push_event(event.to_string());
            }
        }
    }

    async fn handle_bot_api(&self, bot_id: &str, req: OneBotApiRequest) -> Value {
        let echo = req.echo.clone();
        let result = self
            .dispatch_onebot_action(bot_id, &req.action, &req.params)
            .await;
        match result {
            Ok(data) => {
                let mut resp = json!({
                    "status": "ok",
                    "retcode": 0,
                    "data": data,
                });
                if let Some(e) = echo {
                    resp["echo"] = e;
                }
                resp
            }
            Err(err) => {
                let mut resp = json!({
                    "status": "failed",
                    "retcode": 1400,
                    "msg": err.to_string(),
                    "data": Value::Null,
                });
                if let Some(e) = echo {
                    resp["echo"] = e;
                }
                resp
            }
        }
    }

    async fn dispatch_onebot_action(
        &self,
        bot_id: &str,
        action: &str,
        params: &Value,
    ) -> Result<Value> {
        let bot = match self.inner.storage.get_bot(bot_id)? {
            Some(b) => b,
            None if bot_id == "__onebot_server__" => {
                let me = self.profile();
                BotConfig::new_astrbot_default(
                    "__onebot_server__",
                    me.numeric_id,
                    "VelaBot",
                    "",
                    None,
                )
            }
            None => return Err(anyhow!("unknown bot {bot_id}")),
        };

        // Strip standard OneBot v11 `_async` / `_rate_limited` action suffixes automatically.
        let normalized_action = action
            .strip_suffix("_async")
            .or_else(|| action.strip_suffix("_rate_limited"))
            .unwrap_or(action);

        match normalized_action {
            "get_login_info" => Ok(json!({
                "user_id": bot.numeric_id,
                "nickname": bot.name,
            })),
            "get_status" => Ok(json!({
                "online": true,
                "good": true,
            })),
            "get_version_info" => Ok(json!({
                "app_name": "VelaChat",
                "app_version": env!("CARGO_PKG_VERSION"),
                "protocol_version": "v11",
            })),
            "can_send_image" | "can_send_record" => Ok(json!({ "yes": true })),
            "get_cookies" => Ok(json!({ "cookies": "" })),
            "get_csrf_token" => Ok(json!({ "token": 0 })),
            "get_credentials" => Ok(json!({ "cookies": "", "csrf_token": 0 })),
            "clean_cache" => {
                let settings = self.load_settings().unwrap_or_default();
                let max_bytes = settings.max_blob_cache_mb.saturating_mul(1024 * 1024);
                let _ = self.inner.storage.prune_blobs_lru(max_bytes);
                Ok(Value::Null)
            }
            "send_group_msg" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let msg_val = params
                    .get("message")
                    .ok_or_else(|| anyhow!("missing message"))?;
                let auto_escape = params
                    .get("auto_escape")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let msg = self
                    .ingest_bot_outbound(&bot, &conv, msg_val, auto_escape)
                    .await?;
                Ok(json!({ "message_id": msg.numeric_id }))
            }
            "send_private_msg" => {
                let conv = self.open_private_bot_chat(&bot.id).await?;
                let msg_val = params
                    .get("message")
                    .ok_or_else(|| anyhow!("missing message"))?;
                let auto_escape = params
                    .get("auto_escape")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let msg = self
                    .ingest_bot_outbound(&bot, &conv, msg_val, auto_escape)
                    .await?;
                Ok(json!({ "message_id": msg.numeric_id }))
            }
            "send_msg" => {
                let msg_type = params
                    .get("message_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if msg_type == "group" || params.get("group_id").is_some() {
                    Box::pin(self.dispatch_onebot_action(bot_id, "send_group_msg", params)).await
                } else {
                    Box::pin(self.dispatch_onebot_action(bot_id, "send_private_msg", params)).await
                }
            }
            "send_msg_stream" => {
                if !bot.stream_enabled {
                    return Err(anyhow!("streaming output disabled for bot {}", bot.id));
                }
                let conv = if let Some(group_num) = params.get("group_id").and_then(value_as_i64) {
                    self.inner
                        .storage
                        .get_conversation_by_numeric_id(group_num)?
                        .ok_or_else(|| anyhow!("group {group_num} not found"))?
                } else {
                    self.open_private_bot_chat(&bot.id).await?
                };
                let stream_id = params
                    .get("stream_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| Uuid::now_v7().to_string());
                let delta = params
                    .get("delta")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let full_override = params.get("content").and_then(|v| v.as_str());
                let done = params
                    .get("done")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);

                let stream_key = format!("{}:{stream_id}", bot.id);
                let existing = {
                    let mut streams = self.inner.active_streams.lock().await;
                    if let Some(st) = streams.get_mut(&stream_key) {
                        if let Some(full) = full_override {
                            st.accumulated_text = full.to_string();
                        } else {
                            st.accumulated_text.push_str(delta);
                        }
                        let info = (
                            st.message_id.clone(),
                            st.numeric_id,
                            st.conversation_id.clone(),
                            st.accumulated_text.clone(),
                        );
                        if done {
                            streams.remove(&stream_key);
                        }
                        Some(info)
                    } else {
                        None
                    }
                };

                if let Some((msg_id, numeric_id, conv_id, full_text)) = existing {
                    let new_status = if done {
                        MessageStatus::Sent
                    } else {
                        MessageStatus::Streaming
                    };
                    let segs = vec![MessageSegment::text(full_text)];
                    if let Some(updated_msg) = self
                        .inner
                        .storage
                        .update_message_content(&msg_id, &segs, new_status)?
                    {
                        self.emit(UiEvent::MessageUpdated(updated_msg.clone()));
                        if let Some(updated_conv) = self.inner.storage.get_conversation(&conv_id)? {
                            self.emit(UiEvent::ConversationUpdated(updated_conv.clone()));
                            if done {
                                let _ = self
                                    .inner
                                    .transport
                                    .publish(&conv_id, WireEnvelope::Message(updated_msg.clone()))
                                    .await;
                                self.route_message_to_bots(&updated_conv, &updated_msg).await;
                            }
                        }
                    }
                    Ok(json!({ "message_id": numeric_id, "stream_id": stream_id }))
                } else {
                    let initial_text = full_override.unwrap_or(delta).to_string();
                    let status = if done {
                        MessageStatus::Sent
                    } else {
                        MessageStatus::Streaming
                    };
                    let now = Utc::now().timestamp_millis();
                    let msg_id = Uuid::now_v7().to_string();
                    let sign_payload = format!("{msg_id}:{}:{}:{now}", conv.id, bot.id);
                    let signature = self.inner.keypair.sign(sign_payload.as_bytes()).ok();

                    let mut msg = ChatMessage {
                        id: msg_id.clone(),
                        numeric_id: 0,
                        conversation_id: conv.id.clone(),
                        sender_id: bot.id.clone(),
                        sender_numeric_id: bot.numeric_id,
                        sender_name: bot.name.clone(),
                        sender_kind: SenderKind::Bot,
                        segments: vec![MessageSegment::text(initial_text.clone())],
                        status,
                        hop_count: 1,
                        origin_bot_id: Some(bot.id.clone()),
                        timestamp: now,
                        signature,
                    };
                    let (_, numeric_id) = self.inner.storage.insert_message(&msg, true, false)?;
                    msg.numeric_id = numeric_id;

                    if !done {
                        let mut streams = self.inner.active_streams.lock().await;
                        streams.insert(
                            stream_key,
                            ActiveStream {
                                message_id: msg_id,
                                numeric_id,
                                conversation_id: conv.id.clone(),
                                accumulated_text: initial_text,
                            },
                        );
                    }

                    self.emit(UiEvent::MessageAppended(msg.clone()));
                    if let Some(updated_conv) = self.inner.storage.get_conversation(&conv.id)? {
                        self.emit(UiEvent::ConversationUpdated(updated_conv.clone()));
                        if done {
                            let _ = self
                                .inner
                                .transport
                                .publish(&conv.id, WireEnvelope::Message(msg.clone()))
                                .await;
                            self.route_message_to_bots(&updated_conv, &msg).await;
                        }
                    }
                    Ok(json!({ "message_id": numeric_id, "stream_id": stream_id }))
                }
            }
            "edit_msg" | "update_msg" => {
                let msg_num = params
                    .get("message_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing message_id"))? as i32;
                let msg_val = params
                    .get("message")
                    .ok_or_else(|| anyhow!("missing message"))?;
                let done = params
                    .get("done")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let existing = self
                    .inner
                    .storage
                    .get_message_by_numeric_id(msg_num)?
                    .ok_or_else(|| anyhow!("message {msg_num} not found"))?;
                let segments = parse_onebot_message_async(
                    msg_val,
                    &self.inner.storage,
                    Some(&self.inner.media_base_url),
                    false,
                )
                .await;
                let status = if done {
                    MessageStatus::Sent
                } else {
                    MessageStatus::Streaming
                };
                if let Some(updated) = self
                    .inner
                    .storage
                    .update_message_content(&existing.id, &segments, status)?
                {
                    self.emit(UiEvent::MessageUpdated(updated.clone()));
                    if let Some(updated_conv) =
                        self.inner.storage.get_conversation(&existing.conversation_id)?
                    {
                        self.emit(UiEvent::ConversationUpdated(updated_conv));
                    }
                }
                Ok(json!({ "message_id": msg_num }))
            }
            "delete_msg" => {
                let msg_num = params
                    .get("message_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing message_id"))? as i32;
                if let Some(msg) = self.inner.storage.get_message_by_numeric_id(msg_num)? {
                    self.recall_message(&msg.conversation_id, &msg.id).await?;
                }
                Ok(Value::Null)
            }
            "get_msg" => {
                let msg_num = params
                    .get("message_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing message_id"))? as i32;
                let msg = self
                    .inner
                    .storage
                    .get_message_by_numeric_id(msg_num)?
                    .ok_or_else(|| anyhow!("message {msg_num} not found"))?;
                let conv = self.inner.storage.get_conversation(&msg.conversation_id)?;
                let (segs, raw) =
                    to_onebot_segments(&msg.segments, Some(&self.inner.media_base_url));
                let mut obj = json!({
                    "time": msg.timestamp / 1000,
                    "message_type": match conv.as_ref().map(|c| c.kind) {
                        Some(ConversationKind::Group) => "group",
                        _ => "private",
                    },
                    "message_id": msg.numeric_id,
                    "message_seq": msg.numeric_id,
                    "real_id": msg.numeric_id,
                    "user_id": msg.sender_numeric_id,
                    "sender": {
                        "user_id": msg.sender_numeric_id,
                        "nickname": msg.sender_name,
                    },
                    "message": segs,
                    "raw_message": raw,
                });
                if let Some(c) = conv.filter(|c| c.kind == ConversationKind::Group) {
                    obj["group_id"] = json!(c.numeric_id);
                }
                Ok(obj)
            }
            "get_group_msg_history" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let before_seq = params
                    .get("message_seq")
                    .and_then(value_as_i64)
                    .filter(|&v| v > 0)
                    .map(|v| v as i32);
                let count = params
                    .get("count")
                    .and_then(value_as_i64)
                    .unwrap_or(20)
                    .clamp(1, 200) as usize;
                let reverse_order = params
                    .get("reverseOrder")
                    .or_else(|| params.get("reverse_order"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let members = self.inner.storage.list_group_members(&conv.id)?;
                let mut msgs = self.inner.storage.list_messages_before_numeric_id(
                    &conv.id,
                    before_seq,
                    count,
                )?;
                if reverse_order {
                    msgs.reverse();
                }
                let formatted: Vec<Value> = msgs
                    .iter()
                    .map(|m| {
                        let mem = members.iter().find(|gm| gm.user_id == m.sender_id);
                        let card = mem.map(|gm| gm.card.as_str()).filter(|s| !s.is_empty());
                        let role = mem.map(|gm| gm.role).unwrap_or(MemberRole::Member);
                        format_onebot_message_event(
                            bot.numeric_id,
                            &conv,
                            m,
                            card,
                            role,
                            Some(&self.inner.media_base_url),
                        )
                    })
                    .collect();
                Ok(json!({ "messages": formatted }))
            }
            "get_friend_msg_history" => {
                let conv = self.open_private_bot_chat(&bot.id).await?;
                let before_seq = params
                    .get("message_seq")
                    .and_then(value_as_i64)
                    .filter(|&v| v > 0)
                    .map(|v| v as i32);
                let count = params
                    .get("count")
                    .and_then(value_as_i64)
                    .unwrap_or(20)
                    .clamp(1, 200) as usize;
                let reverse_order = params
                    .get("reverseOrder")
                    .or_else(|| params.get("reverse_order"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let mut msgs = self.inner.storage.list_messages_before_numeric_id(
                    &conv.id,
                    before_seq,
                    count,
                )?;
                if reverse_order {
                    msgs.reverse();
                }
                let formatted: Vec<Value> = msgs
                    .iter()
                    .map(|m| {
                        format_onebot_message_event(
                            bot.numeric_id,
                            &conv,
                            m,
                            None,
                            MemberRole::Member,
                            Some(&self.inner.media_base_url),
                        )
                    })
                    .collect();
                Ok(json!({ "messages": formatted }))
            }
            "mark_msg_as_read" | "mark_group_msg_as_read" | "mark_private_msg_as_read" => {
                let target_conv_id = if let Some(group_num) = params.get("group_id").and_then(value_as_i64) {
                    self.inner
                        .storage
                        .get_conversation_by_numeric_id(group_num)?
                        .map(|c| c.id)
                } else if let Some(msg_num) = params.get("message_id").and_then(value_as_i64) {
                    self.inner
                        .storage
                        .get_message_by_numeric_id(msg_num as i32)?
                        .map(|m| m.conversation_id)
                } else {
                    Some(self.open_private_bot_chat(&bot.id).await?.id)
                };
                if let Some(cid) = target_conv_id {
                    if let Ok(Some(updated)) = self.inner.storage.mark_conversation_read(&cid) {
                        self.emit(UiEvent::ConversationUpdated(updated));
                    }
                }
                Ok(Value::Null)
            }
            "set_msg_emoji_like" => {
                let msg_num = params
                    .get("message_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing message_id"))? as i32;
                let raw_emoji_id = params
                    .get("emoji_id")
                    .and_then(|v| {
                        v.as_str()
                            .map(|s| s.to_string())
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                    })
                    .ok_or_else(|| anyhow!("missing emoji_id"))?;
                let is_set = params
                    .get("set")
                    .or_else(|| params.get("is_set"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let msg = self
                    .inner
                    .storage
                    .get_message_by_numeric_id(msg_num)?
                    .ok_or_else(|| anyhow!("message {msg_num} not found"))?;
                let emoji = onebot_emoji_id_to_unicode(&raw_emoji_id);
                let (added, reactions) =
                    self.inner
                        .storage
                        .set_reaction(&msg.id, &bot.id, &emoji, Some(is_set))?;
                self.emit(UiEvent::ReactionUpdated {
                    conversation_id: msg.conversation_id.clone(),
                    message_id: msg.id.clone(),
                    reactions: reactions.clone(),
                });
                let _ = self
                    .inner
                    .transport
                    .publish(
                        &msg.conversation_id,
                        WireEnvelope::Reaction {
                            conversation_id: msg.conversation_id.clone(),
                            message_id: msg.id.clone(),
                            user_id: bot.id.clone(),
                            emoji,
                            add: added,
                            timestamp: Utc::now().timestamp_millis(),
                        },
                    )
                    .await;
                Ok(Value::Null)
            }
            "fetch_emoji_like" => {
                let msg_num = params
                    .get("message_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing message_id"))? as i32;
                let emoji_filter = params
                    .get("emojiId")
                    .or_else(|| params.get("emoji_id"))
                    .and_then(|v| {
                        v.as_str()
                            .map(|s| s.to_string())
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                    })
                    .map(|id| onebot_emoji_id_to_unicode(&id));
                let msg = self
                    .inner
                    .storage
                    .get_message_by_numeric_id(msg_num)?
                    .ok_or_else(|| anyhow!("message {msg_num} not found"))?;
                let rxns = self.inner.storage.list_reactions_for_message(&msg.id)?;
                let mut list = Vec::new();
                for r in rxns {
                    if let Some(ref want) = emoji_filter {
                        if &r.emoji != want {
                            continue;
                        }
                    }
                    let num_id = self
                        .inner
                        .storage
                        .resolve_numeric_id("user", &r.user_id)
                        .unwrap_or(0);
                    let nick = self
                        .inner
                        .storage
                        .find_actor_display_by_numeric_id(num_id)?
                        .map(|(_, n)| n)
                        .unwrap_or_else(|| r.user_id.clone());
                    list.push(json!({
                        "tinyId": num_id.to_string(),
                        "nickName": nick,
                        "emoji": r.emoji,
                    }));
                }
                Ok(json!({
                    "emojiLikesList": list,
                    "cookie": "",
                    "isLastPage": true,
                    "isFirstPage": true,
                }))
            }
            "send_poke" | "group_poke" | "friend_poke" => {
                let target_num = params
                    .get("user_id")
                    .or_else(|| params.get("target_id"))
                    .and_then(value_as_i64)
                    .unwrap_or_else(|| self.profile().numeric_id);
                let target_name = self
                    .inner
                    .storage
                    .find_actor_display_by_numeric_id(target_num)?
                    .map(|(_, n)| n)
                    .unwrap_or_else(|| format!("User-{target_num}"));
                let conv = if let Some(group_num) = params.get("group_id").and_then(value_as_i64) {
                    self.inner
                        .storage
                        .get_conversation_by_numeric_id(group_num)?
                        .ok_or_else(|| anyhow!("group {group_num} not found"))?
                } else {
                    self.open_private_bot_chat(&bot.id).await?
                };
                let now = Utc::now().timestamp_millis();
                self.emit(UiEvent::PokeReceived {
                    conversation_id: conv.id.clone(),
                    sender_name: bot.name.clone(),
                    target_name,
                });
                let mut notice = json!({
                    "time": now / 1000,
                    "self_id": bot.numeric_id,
                    "post_type": "notice",
                    "notice_type": "notify",
                    "sub_type": "poke",
                    "user_id": bot.numeric_id,
                    "target_id": target_num,
                });
                if conv.kind == ConversationKind::Group {
                    notice["group_id"] = json!(conv.numeric_id);
                }
                self.broadcast_onebot_notice(notice).await;
                Ok(Value::Null)
            }
            "get_group_list" => {
                let allowed_group_ids: Option<std::collections::HashSet<String>> =
                    if bot.id == "__onebot_server__" {
                        None
                    } else {
                        Some(
                            self.inner
                                .storage
                                .list_group_ids_for_member(&bot.id)?
                                .into_iter()
                                .collect(),
                        )
                    };
                let groups: Vec<Value> = self
                    .inner
                    .storage
                    .list_conversations()?
                    .into_iter()
                    .filter(|c| c.kind == ConversationKind::Group)
                    .filter(|c| {
                        allowed_group_ids
                            .as_ref()
                            .map(|set| set.contains(&c.id))
                            .unwrap_or(true)
                    })
                    .map(|c| {
                        let member_count = self
                            .inner
                            .storage
                            .list_group_members(&c.id)
                            .map(|m| m.len())
                            .unwrap_or(1);
                        json!({
                            "group_id": c.numeric_id,
                            "group_name": c.title,
                            "member_count": member_count,
                            "max_member_count": 500,
                        })
                    })
                    .collect();
                Ok(Value::Array(groups))
            }
            "get_group_info" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let c = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let member_count = self.inner.storage.list_group_members(&c.id)?.len();
                Ok(json!({
                    "group_id": c.numeric_id,
                    "group_name": c.title,
                    "group_memo": c.description,
                    "member_count": member_count,
                    "max_member_count": 500,
                }))
            }
            "get_group_member_list" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let c = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let members: Vec<Value> = self
                    .inner
                    .storage
                    .list_group_members(&c.id)?
                    .into_iter()
                    .map(|m| group_member_json(c.numeric_id, &m))
                    .collect();
                Ok(Value::Array(members))
            }
            "get_group_member_info" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let user_num = params
                    .get("user_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing user_id"))?;
                let c = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let member = self
                    .inner
                    .storage
                    .list_group_members(&c.id)?
                    .into_iter()
                    .find(|m| m.numeric_id == user_num)
                    .ok_or_else(|| anyhow!("member {user_num} not found"))?;
                Ok(group_member_json(c.numeric_id, &member))
            }
            "get_group_honor_info" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                Ok(json!({
                    "group_id": group_num,
                    "current_talkative": Value::Null,
                    "talkative_list": [],
                    "performer_list": [],
                    "legend_list": [],
                    "strong_newbie_list": [],
                    "emotion_list": [],
                }))
            }
            "get_friend_list" => {
                let me = self.profile();
                let mut friends = vec![json!({
                    "user_id": me.numeric_id,
                    "nickname": me.nickname,
                    "remark": me.nickname,
                })];
                let mut seen = std::collections::HashSet::new();
                seen.insert(me.numeric_id);
                if let Ok(all_bots) = self.inner.storage.list_bots() {
                    for b in all_bots {
                        if b.id != bot.id && seen.insert(b.numeric_id) {
                            friends.push(json!({
                                "user_id": b.numeric_id,
                                "nickname": b.name,
                                "remark": b.name,
                            }));
                        }
                    }
                }
                Ok(Value::Array(friends))
            }
            "get_stranger_info" => {
                let user_num = params.get("user_id").and_then(value_as_i64).unwrap_or(0);
                let nickname = self
                    .inner
                    .storage
                    .find_actor_display_by_numeric_id(user_num)?
                    .map(|(_, n)| n)
                    .unwrap_or_else(|| format!("User-{user_num}"));
                Ok(json!({
                    "user_id": user_num,
                    "nickname": nickname,
                    "sex": "unknown",
                    "age": 0,
                }))
            }
            "get_image" | "get_record" | "get_file" => {
                let file_ref = params
                    .get("file_id")
                    .or_else(|| params.get("file"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let hash = extract_blob_hash_from_ref(file_ref, &self.inner.media_base_url);
                if let Ok(Some(meta)) = self.inner.storage.get_blob_meta(hash) {
                    if let Ok(path) = self.blob_path(&meta.hash) {
                        if path.exists() {
                            return Ok(json!({
                                "file": path.to_string_lossy(),
                                "url": format!("{}/media/{}", self.inner.media_base_url, meta.hash),
                                "file_name": meta.filename.unwrap_or_else(|| meta.hash.clone()),
                                "file_size": meta.size.to_string(),
                                "size": meta.size,
                            }));
                        }
                    }
                }
                Ok(json!({
                    "file": file_ref,
                    "url": file_ref,
                    "file_name": file_ref,
                    "file_size": "0",
                }))
            }
            "upload_group_file" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let file_ref = params
                    .get("file")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("missing file"))?;
                let name = params
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("upload.bin")
                    .to_string();
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let ingested = ingest_media_source_async(
                    file_ref,
                    &name,
                    None,
                    &self.inner.storage,
                    Some(&self.inner.media_base_url),
                )
                .await
                .ok_or_else(|| anyhow!("failed to ingest file {file_ref}"))?;

                let seg = MessageSegment::File {
                    blob_hash: Some(ingested.hash.clone()),
                    filename: name.clone(),
                    size: ingested.size,
                };
                let msg = self.ingest_bot_segments(&bot, &conv, vec![seg]).await?;
                self.broadcast_onebot_notice(json!({
                    "time": Utc::now().timestamp(),
                    "self_id": bot.numeric_id,
                    "post_type": "notice",
                    "notice_type": "group_upload",
                    "group_id": conv.numeric_id,
                    "user_id": bot.numeric_id,
                    "file": {
                        "id": ingested.hash,
                        "name": name,
                        "size": ingested.size,
                        "busid": 102,
                    },
                }))
                .await;
                Ok(json!({
                    "file_id": ingested.hash,
                    "message_id": msg.numeric_id,
                }))
            }
            "upload_private_file" => {
                let file_ref = params
                    .get("file")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("missing file"))?;
                let name = params
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("upload.bin")
                    .to_string();
                let conv = self.open_private_bot_chat(&bot.id).await?;
                let ingested = ingest_media_source_async(
                    file_ref,
                    &name,
                    None,
                    &self.inner.storage,
                    Some(&self.inner.media_base_url),
                )
                .await
                .ok_or_else(|| anyhow!("failed to ingest file {file_ref}"))?;

                let seg = MessageSegment::File {
                    blob_hash: Some(ingested.hash.clone()),
                    filename: name,
                    size: ingested.size,
                };
                let msg = self.ingest_bot_segments(&bot, &conv, vec![seg]).await?;
                Ok(json!({
                    "file_id": ingested.hash,
                    "message_id": msg.numeric_id,
                }))
            }
            "get_group_file_system_info" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let msgs = self.inner.storage.list_messages(&conv.id, 500)?;
                let mut file_count = 0usize;
                let mut used_space = 0u64;
                for m in &msgs {
                    for s in &m.segments {
                        if let MessageSegment::File { size, .. } = s {
                            file_count += 1;
                            used_space = used_space.saturating_add(*size);
                        }
                    }
                }
                Ok(json!({
                    "file_count": file_count,
                    "limit_count": 10000,
                    "used_space": used_space,
                    "total_space": 10_737_418_240u64,
                }))
            }
            "get_group_root_files" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let msgs = self.inner.storage.list_messages(&conv.id, 500)?;
                let mut files = Vec::new();
                for m in msgs.into_iter().rev() {
                    for s in m.segments {
                        if let MessageSegment::File {
                            blob_hash,
                            filename,
                            size,
                        } = s
                        {
                            let fid = blob_hash.unwrap_or_else(|| m.id.clone());
                            files.push(json!({
                                "group_id": conv.numeric_id,
                                "file_id": fid,
                                "file_name": filename,
                                "busid": 102,
                                "file_size": size,
                                "upload_time": m.timestamp / 1000,
                                "dead_time": 0,
                                "modify_time": m.timestamp / 1000,
                                "download_times": 0,
                                "uploader": m.sender_numeric_id,
                                "uploader_name": m.sender_name,
                            }));
                        }
                    }
                }
                Ok(json!({ "files": files, "folders": [] }))
            }
            "get_group_file_url" => {
                let file_id = params
                    .get("file_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("missing file_id"))?;
                let url = format!("{}/media/{file_id}", self.inner.media_base_url);
                Ok(json!({ "url": url }))
            }
            "set_group_ban" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let user_num = params
                    .get("user_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing user_id"))?;
                let duration = params
                    .get("duration")
                    .and_then(value_as_i64)
                    .unwrap_or(1800)
                    .max(0) as u64;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let target_user_id = self
                    .inner
                    .storage
                    .resolve_raw_id_by_numeric("user", user_num)?
                    .unwrap_or_else(|| user_num.to_string());
                self.apply_governance_inner(
                    &conv.id,
                    &bot.id,
                    GovernanceAction::BanMember {
                        target_user_id,
                        duration_secs: duration,
                    },
                    true,
                )
                .await?;
                Ok(Value::Null)
            }
            "set_group_whole_ban" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let enable = params
                    .get("enable")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let muted_until = if enable { i64::MAX / 2 } else { 0 };
                self.inner.storage.upsert_moderation(&GroupModerationState {
                    group_id: conv.id.clone(),
                    user_id: "__all__".to_string(),
                    muted_until,
                    kicked: false,
                })?;
                self.emit(UiEvent::GroupWholeBanUpdated {
                    group_id: conv.id.clone(),
                    enabled: enable,
                });
                self.broadcast_onebot_notice(json!({
                    "time": Utc::now().timestamp(),
                    "self_id": bot.numeric_id,
                    "post_type": "notice",
                    "notice_type": "group_ban",
                    "sub_type": if enable { "ban" } else { "lift_ban" },
                    "group_id": conv.numeric_id,
                    "operator_id": bot.numeric_id,
                    "user_id": 0,
                    "duration": if enable { -1 } else { 0 },
                }))
                .await;
                Ok(Value::Null)
            }
            "set_group_kick" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let user_num = params
                    .get("user_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing user_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let target_user_id = self
                    .inner
                    .storage
                    .resolve_raw_id_by_numeric("user", user_num)?
                    .unwrap_or_else(|| user_num.to_string());
                self.apply_governance_inner(
                    &conv.id,
                    &bot.id,
                    GovernanceAction::KickMember { target_user_id },
                    true,
                )
                .await?;
                Ok(Value::Null)
            }
            "set_group_admin" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let user_num = params
                    .get("user_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing user_id"))?;
                let enable = params
                    .get("enable")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let target_user_id = self
                    .inner
                    .storage
                    .resolve_raw_id_by_numeric("user", user_num)?
                    .unwrap_or_else(|| user_num.to_string());
                self.apply_governance_inner(
                    &conv.id,
                    &bot.id,
                    GovernanceAction::SetMemberRole {
                        target_user_id,
                        role: if enable {
                            MemberRole::Admin
                        } else {
                            MemberRole::Member
                        },
                    },
                    true,
                )
                .await?;
                Ok(Value::Null)
            }
            "set_group_card" | "set_group_special_title" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let user_num = params
                    .get("user_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing user_id"))?;
                let card = params
                    .get("card")
                    .or_else(|| params.get("special_title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let target_user_id = self
                    .inner
                    .storage
                    .resolve_raw_id_by_numeric("user", user_num)?
                    .unwrap_or_else(|| user_num.to_string());
                self.apply_governance_inner(
                    &conv.id,
                    &bot.id,
                    GovernanceAction::SetMemberCard {
                        target_user_id,
                        card,
                    },
                    true,
                )
                .await?;
                Ok(Value::Null)
            }
            "set_group_name" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let group_name = params
                    .get("group_name")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("missing group_name"))?
                    .to_string();
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                self.apply_governance_inner(
                    &conv.id,
                    &bot.id,
                    GovernanceAction::UpdateGroupInfo {
                        title: Some(group_name),
                        description: None,
                        announcement: None,
                        avatar_blob: None,
                    },
                    true,
                )
                .await?;
                Ok(Value::Null)
            }
            "set_group_leave" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                self.inner.storage.remove_group_member(&conv.id, &bot.id)?;
                let updated = self.inner.storage.list_group_members(&conv.id)?;
                self.emit(UiEvent::GroupMembersUpdated {
                    group_id: conv.id.clone(),
                    members: updated,
                });
                self.broadcast_onebot_notice(json!({
                    "time": Utc::now().timestamp(),
                    "self_id": bot.numeric_id,
                    "post_type": "notice",
                    "notice_type": "group_decrease",
                    "sub_type": "leave",
                    "group_id": conv.numeric_id,
                    "operator_id": bot.numeric_id,
                    "user_id": bot.numeric_id,
                }))
                .await;
                Ok(Value::Null)
            }
            "_send_group_notice" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let content = params
                    .get("content")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("missing content"))?
                    .to_string();
                let pinned = params
                    .get("pinned")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                self.apply_governance_inner(
                    &conv.id,
                    &bot.id,
                    GovernanceAction::CreateAnnouncement {
                        id: None,
                        content,
                        pinned,
                    },
                    true,
                )
                .await?;
                Ok(Value::Null)
            }
            "_get_group_notice" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let list = self.inner.storage.list_group_announcements(&conv.id)?;
                if !list.is_empty() {
                    let out: Vec<Value> = list
                        .into_iter()
                        .map(|ann| {
                            let sender_num = self
                                .inner
                                .storage
                                .resolve_numeric_id("user", &ann.author_id)
                                .unwrap_or_else(|_| self.profile().numeric_id);
                            json!({
                                "notice_id": ann.id,
                                "sender_id": sender_num,
                                "publish_time": ann.created_at / 1000,
                                "pinned": ann.pinned,
                                "message": {
                                    "text": ann.content,
                                    "images": [],
                                },
                            })
                        })
                        .collect();
                    Ok(Value::Array(out))
                } else if conv.announcement.trim().is_empty() {
                    Ok(json!([]))
                } else {
                    Ok(json!([{
                        "notice_id": format!("notice-{}", conv.numeric_id),
                        "sender_id": self.profile().numeric_id,
                        "publish_time": conv.last_message_at / 1000,
                        "pinned": true,
                        "message": {
                            "text": conv.announcement,
                            "images": [],
                        },
                    }]))
                }
            }
            "set_essence_msg" => {
                let msg_num = params
                    .get("message_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing message_id"))? as i32;
                let msg = self
                    .inner
                    .storage
                    .get_message_by_numeric_id(msg_num)?
                    .ok_or_else(|| anyhow!("message {msg_num} not found"))?;
                self.inner
                    .storage
                    .set_essence_message(&msg.conversation_id, &msg.id, &bot.id, true)?;
                let message_ids = self
                    .inner
                    .storage
                    .list_essence_message_ids(&msg.conversation_id)?;
                self.emit(UiEvent::GroupEssencesUpdated {
                    group_id: msg.conversation_id.clone(),
                    message_ids,
                });
                Ok(Value::Null)
            }
            "delete_essence_msg" => {
                let msg_num = params
                    .get("message_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing message_id"))? as i32;
                if let Some(msg) = self.inner.storage.get_message_by_numeric_id(msg_num)? {
                    self.inner
                        .storage
                        .set_essence_message(&msg.conversation_id, &msg.id, &bot.id, false)?;
                    let message_ids = self
                        .inner
                        .storage
                        .list_essence_message_ids(&msg.conversation_id)?;
                    self.emit(UiEvent::GroupEssencesUpdated {
                        group_id: msg.conversation_id.clone(),
                        message_ids,
                    });
                }
                Ok(Value::Null)
            }
            "get_essence_msg_list" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let list = self.inner.storage.list_essence_messages(&conv.id)?;
                let out: Vec<Value> = list
                    .into_iter()
                    .map(|(m, op_id, created_at)| {
                        let (segs, _) =
                            to_onebot_segments(&m.segments, Some(&self.inner.media_base_url));
                        let op_num = self
                            .inner
                            .storage
                            .resolve_numeric_id("user", &op_id)
                            .unwrap_or(bot.numeric_id);
                        json!({
                            "sender_id": m.sender_numeric_id,
                            "sender_nick": m.sender_name,
                            "sender_time": m.timestamp / 1000,
                            "operator_id": op_num,
                            "operator_nick": bot.name,
                            "operator_time": created_at / 1000,
                            "message_id": m.numeric_id,
                            "content": segs,
                        })
                    })
                    .collect();
                Ok(Value::Array(out))
            }
            "send_group_forward_msg" => {
                let group_num = params
                    .get("group_id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing group_id"))?;
                let conv = self
                    .inner
                    .storage
                    .get_conversation_by_numeric_id(group_num)?
                    .ok_or_else(|| anyhow!("group {group_num} not found"))?;
                let nodes_val = params
                    .get("messages")
                    .ok_or_else(|| anyhow!("missing messages"))?;
                let nodes = parse_forward_nodes_async(
                    nodes_val,
                    &self.inner.storage,
                    Some(&self.inner.media_base_url),
                )
                .await;
                let msg = self
                    .ingest_bot_segments(&bot, &conv, vec![MessageSegment::Forward { nodes }])
                    .await?;
                Ok(json!({ "message_id": msg.numeric_id, "res_id": msg.numeric_id.to_string() }))
            }
            "send_private_forward_msg" => {
                let conv = self.open_private_bot_chat(&bot.id).await?;
                let nodes_val = params
                    .get("messages")
                    .ok_or_else(|| anyhow!("missing messages"))?;
                let nodes = parse_forward_nodes_async(
                    nodes_val,
                    &self.inner.storage,
                    Some(&self.inner.media_base_url),
                )
                .await;
                let msg = self
                    .ingest_bot_segments(&bot, &conv, vec![MessageSegment::Forward { nodes }])
                    .await?;
                Ok(json!({ "message_id": msg.numeric_id, "res_id": msg.numeric_id.to_string() }))
            }
            "send_forward_msg" => {
                if params.get("group_id").is_some() {
                    Box::pin(self.dispatch_onebot_action(
                        bot_id,
                        "send_group_forward_msg",
                        params,
                    ))
                    .await
                } else {
                    Box::pin(self.dispatch_onebot_action(
                        bot_id,
                        "send_private_forward_msg",
                        params,
                    ))
                    .await
                }
            }
            "get_forward_msg" => {
                let id_num = params
                    .get("id")
                    .or_else(|| params.get("message_id"))
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("missing id"))? as i32;
                let msg = self
                    .inner
                    .storage
                    .get_message_by_numeric_id(id_num)?
                    .ok_or_else(|| anyhow!("forward message {id_num} not found"))?;
                let mut nodes_json = Vec::new();
                for seg in &msg.segments {
                    if let MessageSegment::Forward { nodes } = seg {
                        for n in nodes {
                            let (segs, _) =
                                to_onebot_segments(&n.content, Some(&self.inner.media_base_url));
                            nodes_json.push(json!({
                                "type": "node",
                                "data": {
                                    "name": n.sender_name,
                                    "uin": n.sender_numeric_id.to_string(),
                                    "content": segs,
                                }
                            }));
                        }
                    }
                }
                Ok(json!({ "messages": nodes_json }))
            }
            unsupported => Err(anyhow!("unsupported OneBot action: {unsupported}")),
        }
    }

    async fn ingest_bot_outbound(
        &self,
        bot: &BotConfig,
        conv: &Conversation,
        msg_val: &Value,
        auto_escape: bool,
    ) -> Result<ChatMessage> {
        let segments = parse_onebot_message_async(
            msg_val,
            &self.inner.storage,
            Some(&self.inner.media_base_url),
            auto_escape,
        )
        .await;
        self.ingest_bot_segments(bot, conv, segments).await
    }

    async fn ingest_bot_segments(
        &self,
        bot: &BotConfig,
        conv: &Conversation,
        segments: Vec<MessageSegment>,
    ) -> Result<ChatMessage> {
        let now = Utc::now().timestamp_millis();
        let msg_id = Uuid::now_v7().to_string();

        let last_hop = self
            .inner
            .storage
            .list_messages(&conv.id, 1)?
            .last()
            .filter(|m| {
                m.sender_kind == SenderKind::Bot && m.origin_bot_id.as_deref() != Some(&bot.id)
            })
            .map(|m| m.hop_count.saturating_add(1))
            .unwrap_or(1);

        let sign_payload = format!("{msg_id}:{}:{}:{now}", conv.id, bot.id);
        let signature = self.inner.keypair.sign(sign_payload.as_bytes()).ok();

        let mut msg = ChatMessage {
            id: msg_id,
            numeric_id: 0,
            conversation_id: conv.id.clone(),
            sender_id: bot.id.clone(),
            sender_numeric_id: bot.numeric_id,
            sender_name: bot.name.clone(),
            sender_kind: SenderKind::Bot,
            segments,
            status: MessageStatus::Sent,
            hop_count: last_hop,
            origin_bot_id: Some(bot.id.clone()),
            timestamp: now,
            signature,
        };

        let (_, numeric_id) = self.inner.storage.insert_message(&msg, true, false)?;
        msg.numeric_id = numeric_id;

        self.emit(UiEvent::MessageAppended(msg.clone()));
        if let Some(updated_conv) = self.inner.storage.get_conversation(&conv.id)? {
            self.emit(UiEvent::ConversationUpdated(updated_conv));
        }

        let _ = self
            .inner
            .transport
            .publish(&conv.id, WireEnvelope::Message(msg.clone()))
            .await;

        self.route_message_to_bots(conv, &msg).await;
        Ok(msg)
    }

    fn spawn_inbound_transport_loop(&self) {
        let core = self.clone();
        let mut rx = self.inner.transport.subscribe_inbound();
        tokio::spawn(async move {
            loop {
                let packet = match rx.recv().await {
                    Ok(p) => p,
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "P2P inbound broadcast lagged; continuing");
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                match packet.envelope {
                    WireEnvelope::Message(mut msg) => {
                        // Enforce group moderation (drop messages from kicked or currently muted members).
                        if let Ok(Some(mod_state)) = core
                            .inner
                            .storage
                            .get_moderation(&msg.conversation_id, &msg.sender_id)
                        {
                            let now_ms = Utc::now().timestamp_millis();
                            if mod_state.kicked || mod_state.muted_until > now_ms {
                                tracing::info!(
                                    group_id = %msg.conversation_id,
                                    sender = %msg.sender_id,
                                    "dropped P2P message from moderated member"
                                );
                                continue;
                            }
                        }

                        let me = core.profile();
                        let mentions_me = msg.segments.iter().any(|seg| match seg {
                            MessageSegment::At {
                                target_id,
                                target_numeric_id,
                                is_all,
                                ..
                            } => {
                                *is_all
                                    || target_id == &me.id
                                    || *target_numeric_id == Some(me.numeric_id)
                            }
                            _ => false,
                        });

                        // Assign a fresh local sequential numeric_id on this node.
                        msg.numeric_id = 0;

                        if let Ok((inserted, numeric_id)) =
                            core.inner.storage.insert_message(&msg, true, mentions_me)
                        {
                            if inserted {
                                msg.numeric_id = numeric_id;

                                // Fetch missing image/file blobs from known group peers before forwarding to local Bots.
                                if let Ok(Some(meta)) =
                                    core.inner.storage.get_group_p2p_meta(&msg.conversation_id)
                                {
                                    core.ensure_message_blobs_from_peers(
                                        &msg,
                                        &meta.bootstrap_peers,
                                    )
                                    .await;
                                }

                                core.emit(UiEvent::MessageAppended(msg.clone()));
                                if let Ok(Some(conv)) =
                                    core.inner.storage.get_conversation(&msg.conversation_id)
                                {
                                    core.emit(UiEvent::ConversationUpdated(conv.clone()));
                                    core.route_message_to_bots(&conv, &msg).await;
                                }
                            }
                        }
                    }
                    WireEnvelope::Recall {
                        conversation_id,
                        message_id,
                        ..
                    } => {
                        if core
                            .inner
                            .storage
                            .update_message_status(&message_id, MessageStatus::Recalled)
                            .is_ok()
                        {
                            core.emit(UiEvent::MessageStatusUpdated {
                                conversation_id,
                                message_id,
                                status: MessageStatus::Recalled,
                            });
                        }
                    }
                    WireEnvelope::MemberAnnounce {
                        group_id,
                        member,
                        peer_addr,
                    } => {
                        if let Some(ref addr) = peer_addr {
                            let _ = core
                                .inner
                                .storage
                                .add_group_bootstrap_peer(&group_id, addr);
                        }
                        // Fetch announced member's custom avatar blob if we don't have it yet.
                        if let Some(ref av_hash) = member.avatar_blob {
                            if !core.inner.storage.has_blob(av_hash) {
                                let mut addrs: Vec<String> = peer_addr.into_iter().collect();
                                if let Ok(Some(meta)) =
                                    core.inner.storage.get_group_p2p_meta(&group_id)
                                {
                                    for p in meta.bootstrap_peers {
                                        if !addrs.contains(&p) {
                                            addrs.push(p);
                                        }
                                    }
                                }
                                for addr in &addrs {
                                    if let Ok(Some((bytes, fname, mime))) =
                                        core.inner.transport.fetch_blob(addr, av_hash).await
                                    {
                                        let _ = core
                                            .inner
                                            .storage
                                            .put_blob_bytes(&bytes, fname, mime);
                                        break;
                                    }
                                }
                            }
                        }
                        let is_new = core
                            .inner
                            .storage
                            .list_group_members(&group_id)
                            .map(|ms| !ms.iter().any(|m| m.user_id == member.user_id))
                            .unwrap_or(false);
                        if core.inner.storage.upsert_group_member(&member).is_ok() {
                            if let Ok(members) = core.inner.storage.list_group_members(&group_id) {
                                core.emit(UiEvent::GroupMembersUpdated {
                                    group_id: group_id.clone(),
                                    members,
                                });
                            }
                            if is_new {
                                if let Ok(Some(conv)) =
                                    core.inner.storage.get_conversation(&group_id)
                                {
                                    core.broadcast_onebot_notice(json!({
                                        "time": Utc::now().timestamp(),
                                        "self_id": core.profile().numeric_id,
                                        "post_type": "notice",
                                        "notice_type": "group_increase",
                                        "sub_type": "approve",
                                        "group_id": conv.numeric_id,
                                        "operator_id": member.numeric_id,
                                        "user_id": member.numeric_id,
                                    }))
                                    .await;
                                }
                            }
                        }
                    }
                    WireEnvelope::Governance {
                        group_id,
                        operator_id,
                        action,
                        ..
                    } => {
                        // Verify operator matches the cryptographically authenticated P2P packet sender.
                        if operator_id == packet.peer_id {
                            if let GovernanceAction::UpdateGroupInfo {
                                avatar_blob: Some(ref av_hash),
                                ..
                            } = action
                            {
                                if !av_hash.is_empty() && !core.inner.storage.has_blob(av_hash) {
                                    if let Ok(Some(meta)) =
                                        core.inner.storage.get_group_p2p_meta(&group_id)
                                    {
                                        for addr in &meta.bootstrap_peers {
                                            if let Ok(Some((bytes, fname, mime))) =
                                                core.inner.transport.fetch_blob(addr, av_hash).await
                                            {
                                                let _ = core.inner.storage.put_blob_bytes(
                                                    &bytes, fname, mime,
                                                );
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                            let _ = core
                                .apply_governance_inner(&group_id, &operator_id, action, false)
                                .await;
                        }
                    }
                    WireEnvelope::Reaction {
                        conversation_id,
                        message_id,
                        user_id,
                        emoji,
                        add,
                        ..
                    } => {
                        if let Ok((_, reactions)) = core.inner.storage.set_reaction(
                            &message_id,
                            &user_id,
                            &emoji,
                            Some(add),
                        ) {
                            core.emit(UiEvent::ReactionUpdated {
                                conversation_id,
                                message_id,
                                reactions,
                            });
                        }
                    }
                    WireEnvelope::Poke {
                        conversation_id,
                        sender_numeric_id,
                        sender_name,
                        target_numeric_id,
                        target_name,
                        timestamp,
                        ..
                    } => {
                        core.emit(UiEvent::PokeReceived {
                            conversation_id: conversation_id.clone(),
                            sender_name,
                            target_name,
                        });
                        if let Ok(Some(conv)) =
                            core.inner.storage.get_conversation(&conversation_id)
                        {
                            core.broadcast_onebot_notice(json!({
                                "time": timestamp / 1000,
                                "self_id": core.profile().numeric_id,
                                "post_type": "notice",
                                "notice_type": "notify",
                                "sub_type": "poke",
                                "group_id": conv.numeric_id,
                                "user_id": sender_numeric_id,
                                "target_id": target_numeric_id,
                            }))
                            .await;
                        }
                    }
                }
            }
        });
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

struct CoreOneBotBridge {
    core: VelaCore,
}

impl OneBotCallbacks for CoreOneBotBridge {
    fn on_status_changed(&self, bot_id: String, state: BotConnectionState) {
        {
            let mut guard = self
                .core
                .inner
                .bot_states
                .write()
                .expect("bot_states lock poisoned");
            guard.insert(bot_id.clone(), state.clone());
        }
        self.core
            .emit(UiEvent::BotStatusChanged { bot_id, state });
    }

    fn on_protocol_log(&self, entry: ProtocolLogEntry) {
        self.core.emit(UiEvent::ProtocolLog(entry));
    }

    fn on_api_request(
        &self,
        bot_id: String,
        req: OneBotApiRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + Send>> {
        let core = self.core.clone();
        Box::pin(async move { core.handle_bot_api(&bot_id, req).await })
    }
}

fn value_as_i64(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
}

fn extract_blob_hash_from_ref<'a>(file_ref: &'a str, media_base_url: &str) -> &'a str {
    let trimmed = file_ref.trim();
    if let Some(rest) = trimmed.strip_prefix(&format!("{media_base_url}/media/")) {
        return rest.split(['?', '#']).next().unwrap_or(rest);
    }
    if let Some((_, tail)) = trimmed.rsplit_once("/media/") {
        return tail.split(['?', '#']).next().unwrap_or(tail);
    }
    trimmed
}

fn group_member_json(group_numeric_id: i64, m: &GroupMember) -> Value {
    json!({
        "group_id": group_numeric_id,
        "user_id": m.numeric_id,
        "nickname": m.nickname,
        "card": m.card,
        "sex": "unknown",
        "age": 0,
        "area": "",
        "join_time": 0,
        "last_sent_time": 0,
        "level": "1",
        "role": m.role.as_onebot_str(),
        "unfriendly": false,
        "title": "",
        "card_changeable": true,
    })
}
