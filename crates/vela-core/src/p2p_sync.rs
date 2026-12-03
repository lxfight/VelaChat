use anyhow::{Result, anyhow};
use chrono::Utc;
use serde_json::json;
use tokio::sync::broadcast;
use vela_protocol::{
    ChatMessage, Contact, ContactInviteTicket, Conversation, ConversationKind, GovernanceAction,
    GroupInviteTicket, GroupJoinPolicy, GroupMember, GroupMode, MemberRole, MessageSegment,
    MessageStatus, SenderKind, UiEvent, WireEnvelope,
};
use vela_storage::GroupP2pMeta;
use vela_transport::HistorySyncResult;

use crate::VelaCore;

impl VelaCore {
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
        let is_initial_upgrade = existing_meta.is_none();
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

        if is_initial_upgrade {
            conv.join_policy = GroupJoinPolicy::ApprovalRequired;
        }
        let requires_approval = conv.join_policy == GroupJoinPolicy::ApprovalRequired;

        let ticket_obj = GroupInviteTicket {
            group_id: conv.id.clone(),
            title: conv.title.clone(),
            topic_hex: if requires_approval {
                String::new()
            } else {
                topic_hex.clone()
            },
            bootstrap_peers: bootstrap_peers.clone(),
            requires_approval,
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
        if ticket.requires_approval {
            return Err(anyhow!("该群聊已开启入群审批，请通过入群申请加入"));
        }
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
                Ok(Some(HistorySyncResult {
                    messages,
                    members,
                    governance,
                })) => {
                    for member in members {
                        let _ = self.inner.storage.upsert_group_member(&member);
                    }
                    let all_members = self.inner.storage.list_group_members(group_id)?;
                    if !all_members.is_empty() {
                        self.emit(UiEvent::GroupMembersUpdated {
                            group_id: group_id.to_string(),
                            members: all_members,
                        });
                    }

                    for mut msg in messages {
                        // Ensure local numeric_id assignment doesn't collide across nodes.
                        msg.numeric_id = 0;
                        let (inserted, numeric_id) =
                            self.inner.storage.insert_message(&msg, false, false)?;
                        if inserted {
                            msg.numeric_id = numeric_id;
                            synced_count += 1;
                            self.ensure_message_blobs_from_peers(&msg, std::slice::from_ref(peer_addr))
                                .await;
                            self.emit(UiEvent::MessageAppended(msg));
                        }
                    }

                    if let Some(gov) = governance {
                        if let Some(ref av_hash) = gov.avatar_blob
                            && !av_hash.is_empty() && !self.inner.storage.has_blob(av_hash)
                                && let Ok(Some((bytes, fname, mime))) =
                                    self.inner.transport.fetch_blob(peer_addr, av_hash).await
                                {
                                    let _ = self
                                        .inner
                                        .storage
                                        .put_blob_bytes(&bytes, fname, mime);
                                }
                        if let Ok(updated_opt) = self
                            .inner
                            .storage
                            .apply_p2p_governance_snapshot(group_id, &gov)
                        {
                            if let Ok(anns) = self.inner.storage.list_group_announcements(group_id) {
                                self.emit(UiEvent::GroupAnnouncementsUpdated {
                                    group_id: group_id.to_string(),
                                    announcements: anns,
                                });
                            }
                            if let Ok(ess) = self.inner.storage.list_essence_message_ids(group_id) {
                                self.emit(UiEvent::GroupEssencesUpdated {
                                    group_id: group_id.to_string(),
                                    message_ids: ess,
                                });
                            }
                            if let Ok(banned) = self.inner.storage.is_group_whole_banned(group_id) {
                                self.emit(UiEvent::GroupWholeBanUpdated {
                                    group_id: group_id.to_string(),
                                    enabled: banned,
                                });
                            }
                            if let Some(updated_conv) = updated_opt {
                                self.emit(UiEvent::ConversationUpdated(updated_conv));
                            }
                        }
                    } else if let Some(updated_conv) = self.inner.storage.get_conversation(group_id)?
                    {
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


    /// Exports this user's shareable `vela-peer1:...` contact code for 1v1 P2P direct messaging.
    pub fn export_contact_ticket(&self) -> Result<String> {
        let self_addr = self
            .inner
            .transport
            .export_self_addr()?
            .ok_or_else(|| anyhow!("当前传输模式不支持生成好友码（需要 P2P 传输）"))?;
        let me = self.profile();
        let ticket = ContactInviteTicket {
            peer_id: me.id,
            numeric_id: me.numeric_id,
            nickname: me.nickname,
            bio: me.bio,
            avatar_blob: me.avatar_blob,
            peer_addr: self_addr,
        };
        Ok(ticket.encode()?)
    }

    /// Adds a human contact from their `vela-peer1:...` contact code, joins the symmetric
    /// 1v1 P2P Gossip channel, fetches their avatar & any missed messages, and opens the DM.
    pub async fn add_contact_by_ticket(&self, ticket_str: &str) -> Result<(Contact, Conversation)> {
        let ticket = ContactInviteTicket::decode(ticket_str)?;
        let me = self.profile();
        if ticket.peer_id == me.id {
            return Err(anyhow!("不能添加自己为联系人"));
        }

        let now = Utc::now().timestamp_millis();
        let conv_id = ContactInviteTicket::canonical_dm_conv_id(&me.id, &ticket.peer_id);
        let topic_bytes = ContactInviteTicket::canonical_dm_topic_bytes(&me.id, &ticket.peer_id);
        let topic_hex = hex::encode(topic_bytes);

        let contact_numeric_id = if ticket.numeric_id > 0 {
            ticket.numeric_id
        } else {
            self.inner
                .storage
                .resolve_numeric_id("user", &ticket.peer_id)?
        };

        let existing_contact = self.inner.storage.get_contact(&ticket.peer_id)?;
        let contact = Contact {
            peer_id: ticket.peer_id.clone(),
            numeric_id: contact_numeric_id,
            conversation_id: conv_id.clone(),
            nickname: ticket.nickname.clone(),
            bio: ticket.bio.clone(),
            avatar_blob: ticket.avatar_blob.clone(),
            peer_addr: ticket.peer_addr.clone(),
            remark: existing_contact
                .as_ref()
                .map(|c| c.remark.clone())
                .unwrap_or_default(),
            created_at: existing_contact.as_ref().map(|c| c.created_at).unwrap_or(now),
            updated_at: now,
        };
        self.inner.storage.upsert_contact(&contact)?;

        let display_title = if contact.remark.trim().is_empty() {
            contact.nickname.clone()
        } else {
            contact.remark.clone()
        };

        let conv = match self.inner.storage.get_conversation(&conv_id)? {
            Some(mut existing) => {
                existing.title = display_title;
                existing.description = contact.bio.clone();
                existing.avatar_blob = contact.avatar_blob.clone();
                existing.group_mode = GroupMode::P2p;
                self.inner.storage.upsert_conversation(&existing)?;
                existing
            }
            None => {
                let c = Conversation {
                    id: conv_id.clone(),
                    numeric_id: contact_numeric_id,
                    kind: ConversationKind::Private,
                    title: display_title,
                    description: contact.bio.clone(),
                    announcement: String::new(),
                    avatar_blob: contact.avatar_blob.clone(),
                    group_mode: GroupMode::P2p,
                    join_policy: GroupJoinPolicy::Open,
                    pinned: false,
                    muted: false,
                    unread_count: 0,
                    has_mention: false,
                    last_message_preview: String::new(),
                    last_message_at: now,
                    created_at: now,
                };
                self.inner.storage.upsert_conversation(&c)?;
                c
            }
        };

        let mut bootstrap_peers = vec![ticket.peer_addr.clone()];
        if let Ok(Some(self_addr)) = self.inner.transport.export_self_addr()
            && !bootstrap_peers.contains(&self_addr) {
                bootstrap_peers.push(self_addr);
            }

        self.inner.storage.upsert_group_p2p_meta(&GroupP2pMeta {
            group_id: conv_id.clone(),
            topic_hex,
            bootstrap_peers: bootstrap_peers.clone(),
            latest_ticket: ticket_str.trim().to_string(),
        })?;

        self.inner
            .transport
            .join_p2p_group(&conv_id, topic_bytes, bootstrap_peers)
            .await?;

        // Fetch contact's custom avatar blob if needed
        if let Some(ref av_hash) = contact.avatar_blob
            && !av_hash.is_empty() && !self.inner.storage.has_blob(av_hash)
                && let Ok(Some((bytes, fname, mime))) =
                    self.inner.transport.fetch_blob(&contact.peer_addr, av_hash).await
                {
                    let _ = self.inner.storage.put_blob_bytes(&bytes, fname, mime);
                }

        // Catch up any messages sent while offline
        let _ = self.sync_group_history(&conv_id).await;

        let latest_conv = self
            .inner
            .storage
            .get_conversation(&conv_id)?
            .unwrap_or(conv);
        self.emit(UiEvent::ContactUpdated(contact.clone()));
        self.emit(UiEvent::ConversationUpdated(latest_conv.clone()));
        Ok((contact, latest_conv))
    }

    pub async fn open_contact_chat(&self, peer_id: &str) -> Result<Conversation> {
        let contact = self
            .inner
            .storage
            .get_contact(peer_id)?
            .ok_or_else(|| anyhow!("contact {peer_id} not found"))?;
        let conv = self
            .inner
            .storage
            .get_conversation(&contact.conversation_id)?
            .ok_or_else(|| anyhow!("contact conversation not found"))?;
        self.emit(UiEvent::ConversationUpdated(conv.clone()));
        Ok(conv)
    }

    pub fn update_contact_remark(&self, peer_id: &str, remark: &str) -> Result<Contact> {
        let updated = self
            .inner
            .storage
            .update_contact_remark(peer_id, remark.trim())?
            .ok_or_else(|| anyhow!("contact {peer_id} not found"))?;
        let display_title = if updated.remark.trim().is_empty() {
            updated.nickname.clone()
        } else {
            updated.remark.clone()
        };
        if let Some(mut conv) = self.inner.storage.get_conversation(&updated.conversation_id)? {
            conv.title = display_title;
            self.inner.storage.upsert_conversation(&conv)?;
            self.emit(UiEvent::ConversationUpdated(conv));
        }
        self.emit(UiEvent::ContactUpdated(updated.clone()));
        Ok(updated)
    }

    pub fn delete_contact(&self, peer_id: &str) -> Result<()> {
        self.inner.storage.delete_contact(peer_id)?;
        self.emit(UiEvent::ContactDeleted {
            peer_id: peer_id.to_string(),
        });
        Ok(())
    }

    pub(crate) async fn ensure_message_blobs_from_peers(&self, msg: &ChatMessage, peer_addrs: &[String]) {
        let hashes: Vec<String> = msg
            .segments
            .iter()
            .filter_map(|seg| match seg {
                MessageSegment::Image {
                    blob_hash: Some(h), ..
                }
                | MessageSegment::File {
                    blob_hash: Some(h), ..
                }
                | MessageSegment::Video {
                    blob_hash: Some(h), ..
                }
                | MessageSegment::Record {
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
                    && self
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


    pub(crate) fn spawn_inbound_transport_loop(&self) {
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
                        // Enforce P2P membership & friend-verification boundaries against unauthorized peers.
                        if let Ok(Some(conv)) =
                            core.inner.storage.get_conversation(&msg.conversation_id)
                        {
                            if conv.kind == ConversationKind::Group
                                && conv.join_policy == GroupJoinPolicy::ApprovalRequired
                                && msg.sender_kind == SenderKind::Human
                            {
                                let is_member = core
                                    .inner
                                    .storage
                                    .list_group_members(&conv.id)
                                    .map(|ms| {
                                        ms.iter()
                                            .any(|m| m.user_id.eq_ignore_ascii_case(&msg.sender_id))
                                    })
                                    .unwrap_or(false);
                                if !is_member {
                                    tracing::warn!(
                                        group_id = %msg.conversation_id,
                                        sender = %msg.sender_id,
                                        "dropped P2P message from unapproved peer"
                                    );
                                    continue;
                                }
                            } else if conv.kind == ConversationKind::Private
                                && conv.id.starts_with("peer-")
                                && core
                                    .inner
                                    .storage
                                    .load_settings()
                                    .map(|s| s.friend_approval_required)
                                    .unwrap_or(true)
                            {
                                let is_contact = core
                                    .inner
                                    .storage
                                    .get_contact(&msg.sender_id)
                                    .ok()
                                    .flatten()
                                    .is_some();
                                if !is_contact {
                                    tracing::warn!(
                                        conv_id = %msg.conversation_id,
                                        sender = %msg.sender_id,
                                        "dropped unsolicited P2P DM from non-contact"
                                    );
                                    continue;
                                }
                            }
                        }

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
                            && inserted {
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
                    WireEnvelope::MessageEdit {
                        conversation_id,
                        message_id,
                        segments,
                        edited_at,
                    } => {
                        if let Ok(Some(existing)) = core.inner.storage.get_message(&message_id)
                            && existing.sender_id == packet.peer_id
                                && existing.conversation_id == conversation_id
                                && let Ok(Some(updated)) = core.inner.storage.update_message_edited(
                                    &message_id,
                                    &segments,
                                    edited_at,
                                ) {
                                    core.emit(UiEvent::MessageUpdated(updated));
                                    if let Ok(Some(conv)) =
                                        core.inner.storage.get_conversation(&conversation_id)
                                    {
                                        core.emit(UiEvent::ConversationUpdated(conv));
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
                        if let Some(ref av_hash) = member.avatar_blob
                            && !core.inner.storage.has_blob(av_hash) {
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
                            if is_new
                                && let Ok(Some(conv)) =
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
                                && !av_hash.is_empty() && !core.inner.storage.has_blob(av_hash)
                                    && let Ok(Some(meta)) =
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
                    WireEnvelope::Typing {
                        conversation_id,
                        user_id,
                        user_name,
                        is_typing,
                        ..
                    } => {
                        if user_id != core.profile().id {
                            core.emit(UiEvent::TypingUpdated {
                                conversation_id,
                                user_id,
                                user_name,
                                is_typing,
                            });
                        }
                    }
                }
            }
        });
    }

}
