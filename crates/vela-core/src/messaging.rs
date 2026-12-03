use anyhow::{Result, anyhow};
use chrono::Utc;
use serde_json::json;
use uuid::Uuid;
use vela_onebot::{to_onebot_segments, unicode_to_onebot_emoji_id};
use vela_protocol::{
    BotConfig, ChatMessage, Conversation, ConversationKind, ForwardNode, MemberRole,
    MessageReaction, MessageSegment, MessageStatus, SenderKind, UiEvent, WireEnvelope,
};

use crate::VelaCore;

impl VelaCore {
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
        )
            && conv.kind == ConversationKind::Group {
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

    pub async fn send_typing(&self, conversation_id: &str, is_typing: bool) -> Result<()> {
        let me = self.profile();
        let now = Utc::now().timestamp_millis();
        let _ = self
            .inner
            .transport
            .publish(
                conversation_id,
                WireEnvelope::Typing {
                    conversation_id: conversation_id.to_string(),
                    user_id: me.id,
                    user_name: me.nickname,
                    is_typing,
                    timestamp: now,
                },
            )
            .await;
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
                    && mod_state.muted_until > now {
                        return Err(anyhow!("您正在被禁言中，暂无法发言"));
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
            edited_at: None,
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

    pub async fn edit_user_message(
        &self,
        conversation_id: &str,
        message_id: &str,
        segments: Vec<MessageSegment>,
    ) -> Result<ChatMessage> {
        let existing = self
            .inner
            .storage
            .get_message(message_id)?
            .ok_or_else(|| anyhow!("message {message_id} not found"))?;
        if existing.conversation_id != conversation_id {
            return Err(anyhow!("message does not belong to conversation {conversation_id}"));
        }
        let me = self.profile();
        if existing.sender_id != me.id {
            return Err(anyhow!("只能编辑自己发送的消息"));
        }
        if matches!(
            existing.status,
            MessageStatus::Recalled | MessageStatus::Streaming
        ) {
            return Err(anyhow!("当前状态的消息不可编辑"));
        }
        if segments.is_empty() || MessageSegment::plain_preview(&segments).trim().is_empty() {
            return Err(anyhow!("编辑后的消息内容不能为空"));
        }

        let now = Utc::now().timestamp_millis();
        let updated = self
            .inner
            .storage
            .update_message_edited(message_id, &segments, now)?
            .ok_or_else(|| anyhow!("message {message_id} not found"))?;

        self.emit(UiEvent::MessageUpdated(updated.clone()));
        if let Some(conv) = self.inner.storage.get_conversation(conversation_id)? {
            self.emit(UiEvent::ConversationUpdated(conv));
        }

        let _ = self
            .inner
            .transport
            .publish(
                conversation_id,
                WireEnvelope::MessageEdit {
                    conversation_id: conversation_id.to_string(),
                    message_id: message_id.to_string(),
                    segments,
                    edited_at: now,
                },
            )
            .await;

        Ok(updated)
    }

    pub async fn retry_failed_message(
        &self,
        conversation_id: &str,
        message_id: &str,
    ) -> Result<ChatMessage> {
        let conv = self
            .inner
            .storage
            .get_conversation(conversation_id)?
            .ok_or_else(|| anyhow!("conversation {conversation_id} not found"))?;
        let mut msg = self
            .inner
            .storage
            .get_message(message_id)?
            .ok_or_else(|| anyhow!("message {message_id} not found"))?;
        let me = self.profile();
        if msg.sender_id != me.id {
            return Err(anyhow!("只能重发自己发送的消息"));
        }
        if msg.status != MessageStatus::Failed {
            return Ok(msg);
        }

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
                    && mod_state.muted_until > now {
                        return Err(anyhow!("您正在被禁言中，暂无法发言"));
                    }
            }
        }

        msg.status = MessageStatus::Sent;
        self.inner
            .transport
            .publish(conversation_id, WireEnvelope::Message(msg.clone()))
            .await
            .map_err(|e| anyhow!("重发失败: {e}"))?;

        self.inner
            .storage
            .update_message_status(&msg.id, MessageStatus::Sent)?;
        self.emit(UiEvent::MessageStatusUpdated {
            conversation_id: conversation_id.to_string(),
            message_id: msg.id.clone(),
            status: MessageStatus::Sent,
        });
        self.route_message_to_bots(&conv, &msg).await;
        Ok(msg)
    }

    pub async fn forward_messages(
        &self,
        source_conv_id: &str,
        target_conv_id: &str,
        message_ids: Vec<String>,
        merged: bool,
        comment: Option<String>,
    ) -> Result<Vec<ChatMessage>> {
        let mut selected = Vec::new();
        for mid in message_ids {
            if let Some(m) = self.inner.storage.get_message(&mid)?
                && m.conversation_id == source_conv_id
                    && !matches!(m.status, MessageStatus::Recalled | MessageStatus::Streaming)
                {
                    selected.push(m);
                }
        }
        if selected.is_empty() {
            return Err(anyhow!("没有可转发的有效消息"));
        }
        selected.sort_by_key(|m| (m.timestamp, m.numeric_id));

        let mut sent = Vec::new();
        if merged {
            let nodes: Vec<ForwardNode> = selected
                .into_iter()
                .map(|m| {
                    let clean_content: Vec<MessageSegment> = m
                        .segments
                        .into_iter()
                        .filter(|s| !matches!(s, MessageSegment::Reply { .. }))
                        .collect();
                    ForwardNode {
                        sender_name: m.sender_name,
                        sender_numeric_id: m.sender_numeric_id,
                        content: if clean_content.is_empty() {
                            vec![MessageSegment::text("[消息]")]
                        } else {
                            clean_content
                        },
                    }
                })
                .collect();
            let fw_msg = self
                .send_user_message(target_conv_id, vec![MessageSegment::Forward { nodes }])
                .await?;
            sent.push(fw_msg);
        } else {
            for m in selected {
                let clean_segs: Vec<MessageSegment> = m
                    .segments
                    .into_iter()
                    .filter(|s| !matches!(s, MessageSegment::Reply { .. }))
                    .collect();
                if !clean_segs.is_empty() {
                    let fwd = self.send_user_message(target_conv_id, clean_segs).await?;
                    sent.push(fwd);
                }
            }
        }

        if let Some(note) = comment.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let note_msg = self
                .send_user_message(target_conv_id, vec![MessageSegment::text(note)])
                .await?;
            sent.push(note_msg);
        }

        Ok(sent)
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


    pub(crate) async fn route_message_to_bots(&self, conv: &Conversation, msg: &ChatMessage) {
        let Some(gw) = self.gateway() else {
            return;
        };

        let (sender_role, sender_card) = if conv.kind == ConversationKind::Group {
            self.inner
                .storage
                .list_group_members(&conv.id)
                .ok()
                .and_then(|ms| ms.into_iter().find(|m| m.user_id == msg.sender_id))
                .map(|m| (m.role, m.card))
                .unwrap_or((MemberRole::Member, String::new()))
        } else {
            (MemberRole::Member, String::new())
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

            gw.push_message_event(&bot, conv, msg, Some(sender_card.as_str()), sender_role)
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
                            "card": sender_card,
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

}
