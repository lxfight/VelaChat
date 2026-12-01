use std::path::PathBuf;

use anyhow::Result;
use tokio::sync::mpsc;
use vela_core::{CoreConfig, VelaCore};
use vela_protocol::{
    AppCommand, BotConfig, BotConnectionState, ChatMessage, Conversation, GroupMember,
    MessageReaction, UiEvent, UserProfile,
};

#[derive(Clone)]
pub struct CoreBridge {
    cmd_tx: mpsc::UnboundedSender<AppCommand>,
    core: VelaCore,
    event_rx: async_channel::Receiver<UiEvent>,
}

pub struct InitialSnapshot {
    pub profile: UserProfile,
    pub conversations: Vec<Conversation>,
    pub bots: Vec<(BotConfig, BotConnectionState)>,
    pub messages_by_conv: std::collections::HashMap<String, Vec<ChatMessage>>,
    pub members_by_group: std::collections::HashMap<String, Vec<GroupMember>>,
}

impl CoreBridge {
    /// Spawns a dedicated multi-threaded Tokio runtime off the GPUI UI thread.
    pub fn start(config: CoreConfig) -> Result<(Self, InitialSnapshot)> {
        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(Self, InitialSnapshot)>>();

        std::thread::Builder::new()
            .name("vela-tokio-runtime".to_string())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = init_tx.send(Err(e.into()));
                        return;
                    }
                };

                rt.block_on(async move {
                    let core = match VelaCore::start(config).await {
                        Ok(c) => c,
                        Err(e) => {
                            let _ = init_tx.send(Err(e));
                            return;
                        }
                    };

                    let profile = core.profile();
                    let conversations = core.list_conversations().unwrap_or_default();
                    let bots = core.list_bots().unwrap_or_default();
                    let mut messages_by_conv = std::collections::HashMap::new();
                    let mut members_by_group = std::collections::HashMap::new();
                    for conv in &conversations {
                        if let Ok(msgs) = core.list_messages(&conv.id, 100) {
                            messages_by_conv.insert(conv.id.clone(), msgs);
                        }
                        if let Ok(members) = core.list_group_members(&conv.id) {
                            members_by_group.insert(conv.id.clone(), members);
                        }
                    }

                    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<AppCommand>();
                    let (ev_tx, ev_rx) = async_channel::unbounded::<UiEvent>();

                    let mut broadcast_rx = core.subscribe_events();
                    tokio::spawn(async move {
                        loop {
                            match broadcast_rx.recv().await {
                                Ok(ev) => {
                                    if ev_tx.send(ev).await.is_err() {
                                        break;
                                    }
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                    continue;
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    });

                    let bridge = Self {
                        cmd_tx,
                        core: core.clone(),
                        event_rx: ev_rx,
                    };
                    let snapshot = InitialSnapshot {
                        profile,
                        conversations,
                        bots,
                        messages_by_conv,
                        members_by_group,
                    };

                    if init_tx.send(Ok((bridge, snapshot))).is_err() {
                        return;
                    }

                    while let Some(cmd) = cmd_rx.recv().await {
                        if let Err(err) = core.dispatch(cmd).await {
                            tracing::error!("command dispatch error: {err}");
                        }
                    }
                });
            })?;

        init_rx.recv()?
    }

    pub fn send(&self, cmd: AppCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn events(&self) -> async_channel::Receiver<UiEvent> {
        self.event_rx.clone()
    }

    pub fn list_messages(&self, conv_id: &str, limit: usize) -> Vec<ChatMessage> {
        self.core.list_messages(conv_id, limit).unwrap_or_default()
    }

    pub fn list_group_members(&self, group_id: &str) -> Vec<GroupMember> {
        self.core.list_group_members(group_id).unwrap_or_default()
    }

    pub fn media_base_url(&self) -> String {
        self.core.media_base_url().to_string()
    }

    pub fn transport_kind(&self) -> &'static str {
        self.core.transport_kind()
    }

    pub fn node_id(&self) -> Option<String> {
        self.core.node_id()
    }

    pub fn get_group_ticket(&self, group_id: &str) -> Option<String> {
        self.core.get_group_ticket(group_id).ok().flatten()
    }

    pub fn search_messages(
        &self,
        query: &str,
        conversation_id: Option<&str>,
        limit: usize,
    ) -> Vec<ChatMessage> {
        self.core
            .search_messages(query, conversation_id, limit)
            .unwrap_or_default()
    }

    pub fn list_reactions(
        &self,
        conversation_id: &str,
    ) -> std::collections::HashMap<String, Vec<MessageReaction>> {
        self.core
            .list_reactions(conversation_id)
            .unwrap_or_default()
    }

    pub fn blob_path(&self, hash: &str) -> Option<PathBuf> {
        self.core.blob_path(hash).ok().filter(|p| p.is_file())
    }

    pub fn export_conversation_markdown(&self, conv_id: &str) -> Option<String> {
        self.core.export_conversation_markdown(conv_id).ok()
    }

    pub fn export_identity_backup(&self) -> Option<String> {
        self.core.export_identity_backup().ok()
    }
}
