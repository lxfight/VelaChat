use anyhow::{Result, anyhow};
use chrono::Utc;
use serde_json::json;
use uuid::Uuid;
use vela_protocol::{
    ActorProfileSync, AvatarPatch, BotConfig, BotConnectionState, Conversation, ConversationKind,
    GovernanceAction, GroupAnnouncement, GroupInviteTicket, GroupJoinPolicy, GroupMember,
    GroupMode, GroupModerationState, MemberRole, SenderKind, UiEvent, UserPresence, UserProfile,
    WireEnvelope,
};
use vela_storage::GroupP2pMeta;

use crate::VelaCore;

impl VelaCore {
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

    pub async fn complete_onboarding(
        &self,
        nickname: String,
        bio: String,
        avatar_blob: Option<String>,
    ) -> Result<UserProfile> {
        let trimmed = nickname.trim();
        if trimmed.is_empty() {
            return Err(anyhow!("请填写您的用户昵称"));
        }
        if trimmed.chars().count() > 32 {
            return Err(anyhow!("用户昵称长度不能超过 32 个字符"));
        }
        let updated = self
            .update_profile(
                trimmed.to_string(),
                bio.trim().to_string(),
                UserPresence::Online,
                avatar_blob,
            )
            .await?;
        Ok(updated)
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

    pub(crate) async fn apply_governance_inner(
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
            GovernanceAction::SetJoinPolicy { policy } => {
                if let Some(updated_conv) =
                    self.inner.storage.set_group_join_policy(group_id, policy)?
                {
                    self.emit(UiEvent::ConversationUpdated(updated_conv.clone()));
                    if updated_conv.group_mode == GroupMode::P2p
                        && let Some(meta) = self.inner.storage.get_group_p2p_meta(group_id)?
                    {
                        let requires_approval = policy == GroupJoinPolicy::ApprovalRequired;
                        let new_ticket = GroupInviteTicket {
                            group_id: updated_conv.id.clone(),
                            title: updated_conv.title.clone(),
                            topic_hex: if requires_approval {
                                String::new()
                            } else {
                                meta.topic_hex.clone()
                            },
                            bootstrap_peers: meta.bootstrap_peers.clone(),
                            requires_approval,
                        }
                        .encode()?;
                        self.inner.storage.upsert_group_p2p_meta(&GroupP2pMeta {
                            group_id: meta.group_id,
                            topic_hex: meta.topic_hex,
                            bootstrap_peers: meta.bootstrap_peers,
                            latest_ticket: new_ticket.clone(),
                        })?;
                        self.emit(UiEvent::GroupTicketGenerated {
                            group_id: group_id.to_string(),
                            ticket: new_ticket,
                        });
                    }
                }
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
            join_policy: GroupJoinPolicy::Open,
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
            nickname: me.nickname,
            card: String::new(),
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
            join_policy: GroupJoinPolicy::Open,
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
            nickname: bot.name,
            card: String::new(),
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
        bot.name = bot.name.trim().to_string();
        bot.ws_url = bot.ws_url.trim().to_string();
        if bot.name.is_empty() {
            return Err(anyhow!("端点名称不能为空"));
        }
        if bot.ws_url.is_empty() {
            return Err(anyhow!("端点连接/监听地址不能为空"));
        }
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
        if needs_reconnect
            && let Some(gw) = self.gateway() {
                gw.start_or_restart_bot(bot.clone()).await;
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

}
