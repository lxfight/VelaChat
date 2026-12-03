//! P2P group join approval and mutual friend verification workflows built on
//! cryptographically authenticated Iroh direct streams (`VELA_SYNC_ALPN`).

use anyhow::{Result, anyhow};
use chrono::Utc;
use tokio::sync::broadcast;
use uuid::Uuid;
use vela_protocol::{
    AccessRequest, AccessRequestDirection, AccessRequestKind, AccessRequestStatus,
    ContactInviteTicket, Conversation, ConversationKind, GroupInviteTicket, GroupJoinPolicy,
    GroupMember, GroupMode, MemberRole, SenderKind, SyncRequest, SyncResponseHeader, UiEvent,
    WireEnvelope,
};
use vela_storage::GroupP2pMeta;
use vela_transport::SyncEvent;

use crate::VelaCore;

impl VelaCore {
    pub fn list_access_requests(&self) -> Result<Vec<AccessRequest>> {
        Ok(self.inner.storage.list_access_requests()?)
    }

    /// Submits a group join request from a `vela1:...` invite ticket.
    /// Open tickets join immediately; approval-required tickets perform a direct QUIC handshake
    /// with the group's bootstrap owner/admin peer without ever exposing the gossip topic key.
    pub async fn request_join_group_by_ticket(
        &self,
        ticket_str: &str,
        reason: &str,
    ) -> Result<AccessRequestStatus> {
        let ticket = GroupInviteTicket::decode(ticket_str)?;
        if !ticket.requires_approval && !ticket.topic_hex.is_empty() {
            let _ = self.join_group_by_ticket(ticket_str).await?;
            return Ok(AccessRequestStatus::Approved);
        }

        let self_addr = self
            .inner
            .transport
            .export_self_addr()?
            .ok_or_else(|| anyhow!("当前传输模式不支持 P2P 入群申请"))?;
        let me = self.profile();
        let request_id = format!("req-{}", Uuid::now_v7());

        let sync_req = SyncRequest::RequestGroupJoin {
            request_id: request_id.clone(),
            group_id: ticket.group_id.clone(),
            requester_id: me.id.clone(),
            requester_numeric_id: me.numeric_id,
            requester_name: me.nickname.clone(),
            requester_bio: me.bio.clone(),
            requester_avatar: me.avatar_blob.clone(),
            requester_peer_addr: self_addr.clone(),
            reason: reason.trim().to_string(),
        };

        let mut last_err = String::from("未能连接到群主或管理员节点，请确认对方在线");
        for peer_addr in &ticket.bootstrap_peers {
            match self
                .inner
                .transport
                .send_sync_request(peer_addr, sync_req.clone())
                .await
            {
                Ok(SyncResponseHeader::RequestAccepted {
                    request_id: effective_id,
                    status,
                    reject_reason,
                    granted_topic_hex,
                    bootstrap_peers,
                    target_title,
                    ..
                }) => {
                    let now = Utc::now().timestamp_millis();
                    let title = if target_title.trim().is_empty() {
                        ticket.title.clone()
                    } else {
                        target_title
                    };
                    let outgoing = AccessRequest {
                        id: effective_id.clone(),
                        kind: AccessRequestKind::GroupJoin,
                        direction: AccessRequestDirection::Outgoing,
                        target_id: ticket.group_id.clone(),
                        target_title: title.clone(),
                        requester_id: me.id.clone(),
                        requester_numeric_id: me.numeric_id,
                        requester_name: me.nickname.clone(),
                        requester_bio: me.bio.clone(),
                        requester_avatar: me.avatar_blob.clone(),
                        requester_peer_addr: self_addr,
                        reason: reason.trim().to_string(),
                        status,
                        reject_reason,
                        responder_peer_addrs: ticket.bootstrap_peers.clone(),
                        granted_topic_hex: granted_topic_hex.clone(),
                        created_at: now,
                        updated_at: now,
                    };
                    self.inner.storage.upsert_access_request(&outgoing)?;
                    self.emit(UiEvent::AccessRequestUpdated(outgoing));

                    if status == AccessRequestStatus::Approved
                        && let Some(topic_hex) = granted_topic_hex
                    {
                        let peers = if bootstrap_peers.is_empty() {
                            ticket.bootstrap_peers.clone()
                        } else {
                            bootstrap_peers
                        };
                        self.join_approved_p2p_group(
                            &ticket.group_id,
                            &title,
                            &topic_hex,
                            peers,
                            GroupJoinPolicy::ApprovalRequired,
                        )
                        .await?;
                    }
                    return Ok(status);
                }
                Ok(SyncResponseHeader::Forbidden { message }) => {
                    return Err(anyhow!(message));
                }
                Ok(SyncResponseHeader::NotFound) => {
                    last_err = "目标群聊不存在或未开启 P2P 联机".to_string();
                }
                Ok(SyncResponseHeader::Error { message }) => {
                    last_err = message;
                }
                Ok(_) => {
                    last_err = "对方节点返回了意外的响应类型".to_string();
                }
                Err(err) => {
                    last_err = err.to_string();
                }
            }
        }
        Err(anyhow!(last_err))
    }

    /// Sends a friend verification request from a `vela-peer1:...` contact code.
    /// If the target peer has friend verification disabled, both sides activate the 1v1 DM immediately.
    pub async fn request_contact_by_ticket(
        &self,
        ticket_str: &str,
        reason: &str,
    ) -> Result<AccessRequestStatus> {
        let ticket = ContactInviteTicket::decode(ticket_str)?;
        let me = self.profile();
        if ticket.peer_id == me.id {
            return Err(anyhow!("不能添加自己为好友"));
        }

        let self_addr = self
            .inner
            .transport
            .export_self_addr()?
            .ok_or_else(|| anyhow!("当前传输模式不支持 P2P 好友申请"))?;
        let request_id = format!("req-{}", Uuid::now_v7());

        let sync_req = SyncRequest::RequestFriend {
            request_id: request_id.clone(),
            requester_id: me.id.clone(),
            requester_numeric_id: me.numeric_id,
            requester_name: me.nickname.clone(),
            requester_bio: me.bio.clone(),
            requester_avatar: me.avatar_blob.clone(),
            requester_peer_addr: self_addr.clone(),
            reason: reason.trim().to_string(),
        };

        let resp = self
            .inner
            .transport
            .send_sync_request(&ticket.peer_addr, sync_req)
            .await
            .map_err(|e| anyhow!("{e}"))?;

        match resp {
            SyncResponseHeader::RequestAccepted {
                request_id: effective_id,
                status,
                reject_reason,
                responder_id,
                responder_numeric_id,
                responder_name,
                responder_bio,
                responder_avatar,
                responder_peer_addr,
                ..
            } => {
                let now = Utc::now().timestamp_millis();
                let target_title = if responder_name.trim().is_empty() {
                    ticket.nickname.clone()
                } else {
                    responder_name.clone()
                };
                let outgoing = AccessRequest {
                    id: effective_id,
                    kind: AccessRequestKind::Friend,
                    direction: AccessRequestDirection::Outgoing,
                    target_id: ticket.peer_id.clone(),
                    target_title,
                    requester_id: me.id,
                    requester_numeric_id: me.numeric_id,
                    requester_name: me.nickname,
                    requester_bio: me.bio,
                    requester_avatar: me.avatar_blob,
                    requester_peer_addr: self_addr,
                    reason: reason.trim().to_string(),
                    status,
                    reject_reason,
                    responder_peer_addrs: vec![ticket.peer_addr.clone()],
                    granted_topic_hex: None,
                    created_at: now,
                    updated_at: now,
                };
                self.inner.storage.upsert_access_request(&outgoing)?;
                self.emit(UiEvent::AccessRequestUpdated(outgoing));

                if status == AccessRequestStatus::Approved {
                    let final_ticket = ContactInviteTicket {
                        peer_id: if responder_id.is_empty() {
                            ticket.peer_id
                        } else {
                            responder_id
                        },
                        numeric_id: if responder_numeric_id > 0 {
                            responder_numeric_id
                        } else {
                            ticket.numeric_id
                        },
                        nickname: if responder_name.is_empty() {
                            ticket.nickname
                        } else {
                            responder_name
                        },
                        bio: if responder_bio.is_empty() {
                            ticket.bio
                        } else {
                            responder_bio
                        },
                        avatar_blob: responder_avatar.or(ticket.avatar_blob),
                        peer_addr: if responder_peer_addr.is_empty() {
                            ticket.peer_addr
                        } else {
                            responder_peer_addr
                        },
                    };
                    let encoded = final_ticket.encode().unwrap_or_else(|_| ticket_str.to_string());
                    let _ = self.add_contact_by_ticket(&encoded).await?;
                }
                Ok(status)
            }
            SyncResponseHeader::Forbidden { message } => Err(anyhow!(message)),
            SyncResponseHeader::Error { message } => Err(anyhow!(message)),
            _ => Err(anyhow!("对方节点未能处理该好友申请")),
        }
    }

    /// Approves or rejects an incoming group-join or friend request, persists the decision,
    /// activates local membership/contact on approval, and pushes `DeliverApproval` to the applicant.
    pub async fn review_access_request(
        &self,
        request_id: &str,
        approve: bool,
        reject_reason: &str,
    ) -> Result<AccessRequest> {
        let req = self
            .inner
            .storage
            .get_access_request(request_id)?
            .ok_or_else(|| anyhow!("未找到该验证申请"))?;
        if req.direction != AccessRequestDirection::Incoming {
            return Err(anyhow!("只能审批收到的验证申请"));
        }

        let me = self.profile();
        let self_addr = self
            .inner
            .transport
            .export_self_addr()
            .ok()
            .flatten()
            .unwrap_or_default();

        let status = if approve {
            AccessRequestStatus::Approved
        } else {
            AccessRequestStatus::Rejected
        };

        let mut granted_topic_hex: Option<String> = None;
        let mut bootstrap_peers: Vec<String> = Vec::new();

        if approve {
            match req.kind {
                AccessRequestKind::GroupJoin => {
                    let members = self.inner.storage.list_group_members(&req.target_id)?;
                    let my_role = members
                        .iter()
                        .find(|m| m.user_id == me.id)
                        .map(|m| m.role);
                    if !matches!(my_role, Some(MemberRole::Owner) | Some(MemberRole::Admin)) {
                        return Err(anyhow!("仅群主或管理员可审批入群申请"));
                    }

                    let meta = self
                        .inner
                        .storage
                        .get_group_p2p_meta(&req.target_id)?
                        .ok_or_else(|| anyhow!("该群聊尚未开启 P2P 联机"))?;

                    let new_member = GroupMember {
                        group_id: req.target_id.clone(),
                        user_id: req.requester_id.clone(),
                        numeric_id: if req.requester_numeric_id > 0 {
                            req.requester_numeric_id
                        } else {
                            self.inner
                                .storage
                                .resolve_numeric_id("user", &req.requester_id)?
                        },
                        nickname: req.requester_name.clone(),
                        card: req.requester_name.clone(),
                        avatar_blob: req.requester_avatar.clone(),
                        kind: SenderKind::Human,
                        role: MemberRole::Member,
                        online: true,
                    };
                    self.inner.storage.upsert_group_member(&new_member)?;
                    let _ = self
                        .inner
                        .storage
                        .add_group_bootstrap_peer(&req.target_id, &req.requester_peer_addr);

                    let updated_members = self.inner.storage.list_group_members(&req.target_id)?;
                    self.emit(UiEvent::GroupMembersUpdated {
                        group_id: req.target_id.clone(),
                        members: updated_members,
                    });

                    let _ = self
                        .inner
                        .transport
                        .publish(
                            &req.target_id,
                            WireEnvelope::MemberAnnounce {
                                group_id: req.target_id.clone(),
                                member: new_member,
                                peer_addr: Some(req.requester_peer_addr.clone()),
                            },
                        )
                        .await;

                    granted_topic_hex = Some(meta.topic_hex);
                    bootstrap_peers = meta.bootstrap_peers;
                    if !self_addr.is_empty() && !bootstrap_peers.iter().any(|p| p == &self_addr) {
                        bootstrap_peers.insert(0, self_addr.clone());
                    }
                }
                AccessRequestKind::Friend => {
                    let contact_ticket = ContactInviteTicket {
                        peer_id: req.requester_id.clone(),
                        numeric_id: req.requester_numeric_id,
                        nickname: req.requester_name.clone(),
                        bio: req.requester_bio.clone(),
                        avatar_blob: req.requester_avatar.clone(),
                        peer_addr: req.requester_peer_addr.clone(),
                    };
                    if let Ok(encoded) = contact_ticket.encode() {
                        let _ = self.add_contact_by_ticket(&encoded).await?;
                    }
                    if !self_addr.is_empty() {
                        bootstrap_peers.push(self_addr.clone());
                    }
                }
            }
        }

        let updated = self
            .inner
            .storage
            .update_access_request_decision(
                request_id,
                status,
                reject_reason.trim(),
                granted_topic_hex.as_deref(),
            )?
            .ok_or_else(|| anyhow!("更新审批状态失败"))?;
        self.emit(UiEvent::AccessRequestUpdated(updated.clone()));

        // Best-effort real-time callback to applicant. If offline, applicant recovers via PollRequestStatus.
        if !req.requester_peer_addr.trim().is_empty() {
            let deliver = SyncRequest::DeliverApproval {
                request_id: req.id.clone(),
                kind: req.kind,
                target_id: req.target_id.clone(),
                target_title: req.target_title.clone(),
                approved: approve,
                reject_reason: reject_reason.trim().to_string(),
                granted_topic_hex,
                bootstrap_peers,
                responder_id: me.id,
                responder_numeric_id: me.numeric_id,
                responder_name: me.nickname,
                responder_bio: me.bio,
                responder_avatar: me.avatar_blob,
                responder_peer_addr: self_addr,
            };
            let _ = self
                .inner
                .transport
                .send_sync_request(&req.requester_peer_addr, deliver)
                .await;
        }

        Ok(updated)
    }

    /// Polls all pending outgoing group-join and friend requests for offline-resilient delivery.
    pub async fn poll_outgoing_requests(&self) -> Result<usize> {
        let requests = self.inner.storage.list_access_requests()?;
        let mut resolved = 0usize;

        for req in requests {
            if req.direction != AccessRequestDirection::Outgoing
                || req.status != AccessRequestStatus::Pending
            {
                continue;
            }
            for peer_addr in &req.responder_peer_addrs {
                let Ok(SyncResponseHeader::RequestAccepted {
                    status,
                    reject_reason,
                    granted_topic_hex,
                    bootstrap_peers,
                    target_title,
                    responder_id,
                    responder_numeric_id,
                    responder_name,
                    responder_bio,
                    responder_avatar,
                    responder_peer_addr,
                    ..
                }) = self
                    .inner
                    .transport
                    .send_sync_request(
                        peer_addr,
                        SyncRequest::PollRequestStatus {
                            request_id: req.id.clone(),
                        },
                    )
                    .await
                else {
                    continue;
                };

                if status == AccessRequestStatus::Pending {
                    break;
                }

                if let Ok(Some(updated)) = self.inner.storage.update_access_request_decision(
                    &req.id,
                    status,
                    &reject_reason,
                    granted_topic_hex.as_deref(),
                ) {
                    self.emit(UiEvent::AccessRequestUpdated(updated));
                }

                if status == AccessRequestStatus::Approved {
                    let peers = if bootstrap_peers.is_empty() {
                        req.responder_peer_addrs.clone()
                    } else {
                        bootstrap_peers
                    };
                    let title = if target_title.trim().is_empty() {
                        req.target_title.clone()
                    } else {
                        target_title
                    };
                    self.finalize_approved_outgoing(
                        req.kind,
                        &req.target_id,
                        &title,
                        granted_topic_hex,
                        peers,
                        responder_id,
                        responder_numeric_id,
                        responder_name,
                        responder_bio,
                        responder_avatar,
                        if responder_peer_addr.is_empty() {
                            peer_addr.clone()
                        } else {
                            responder_peer_addr
                        },
                    )
                    .await;
                }
                resolved += 1;
                break;
            }
        }
        Ok(resolved)
    }

    pub(crate) fn spawn_sync_events_loop(&self) {
        let core = self.clone();
        let mut rx = self.inner.transport.subscribe_sync_events();
        tokio::spawn(async move {
            loop {
                let ev = match rx.recv().await {
                    Ok(e) => e,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                match ev {
                    SyncEvent::AccessRequestReceived(req) => {
                        core.emit(UiEvent::AccessRequestUpdated(req));
                    }
                    SyncEvent::AutoApprovedFriend(req) => {
                        let contact_ticket = ContactInviteTicket {
                            peer_id: req.requester_id.clone(),
                            numeric_id: req.requester_numeric_id,
                            nickname: req.requester_name.clone(),
                            bio: req.requester_bio.clone(),
                            avatar_blob: req.requester_avatar.clone(),
                            peer_addr: req.requester_peer_addr.clone(),
                        };
                        if let Ok(encoded) = contact_ticket.encode() {
                            let _ = core.add_contact_by_ticket(&encoded).await;
                        }
                    }
                    SyncEvent::ApprovalDelivered {
                        request_id,
                        kind,
                        target_id,
                        target_title,
                        approved,
                        granted_topic_hex,
                        bootstrap_peers,
                        responder_id,
                        responder_numeric_id,
                        responder_name,
                        responder_bio,
                        responder_avatar,
                        responder_peer_addr,
                        ..
                    } => {
                        if let Ok(Some(updated)) =
                            core.inner.storage.get_access_request(&request_id)
                        {
                            core.emit(UiEvent::AccessRequestUpdated(updated));
                        }
                        if approved {
                            core.finalize_approved_outgoing(
                                kind,
                                &target_id,
                                &target_title,
                                granted_topic_hex,
                                bootstrap_peers,
                                responder_id,
                                responder_numeric_id,
                                responder_name,
                                responder_bio,
                                responder_avatar,
                                responder_peer_addr,
                            )
                            .await;
                        }
                    }
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    async fn finalize_approved_outgoing(
        &self,
        kind: AccessRequestKind,
        target_id: &str,
        target_title: &str,
        granted_topic_hex: Option<String>,
        bootstrap_peers: Vec<String>,
        responder_id: String,
        responder_numeric_id: i64,
        responder_name: String,
        responder_bio: String,
        responder_avatar: Option<String>,
        responder_peer_addr: String,
    ) {
        match kind {
            AccessRequestKind::GroupJoin => {
                if let Some(topic_hex) = granted_topic_hex {
                    let _ = self
                        .join_approved_p2p_group(
                            target_id,
                            target_title,
                            &topic_hex,
                            bootstrap_peers,
                            GroupJoinPolicy::ApprovalRequired,
                        )
                        .await;
                }
            }
            AccessRequestKind::Friend => {
                let peer_id = if responder_id.is_empty() {
                    target_id.to_string()
                } else {
                    responder_id
                };
                let nickname = if responder_name.is_empty() {
                    target_title.to_string()
                } else {
                    responder_name
                };
                let contact_ticket = ContactInviteTicket {
                    peer_id,
                    numeric_id: responder_numeric_id,
                    nickname,
                    bio: responder_bio,
                    avatar_blob: responder_avatar,
                    peer_addr: responder_peer_addr,
                };
                if let Ok(encoded) = contact_ticket.encode() {
                    let _ = self.add_contact_by_ticket(&encoded).await;
                }
            }
        }
    }

    pub(crate) async fn join_approved_p2p_group(
        &self,
        group_id: &str,
        title: &str,
        topic_hex: &str,
        bootstrap_peers: Vec<String>,
        join_policy: GroupJoinPolicy,
    ) -> Result<Conversation> {
        let raw = hex::decode(topic_hex).map_err(|e| anyhow!("无效的群频道密钥: {e}"))?;
        let topic_bytes: [u8; 32] = raw
            .try_into()
            .map_err(|_| anyhow!("群频道密钥长度必须为 32 字节"))?;
        let now = Utc::now().timestamp_millis();

        let conv = match self.inner.storage.get_conversation(group_id)? {
            Some(mut existing) => {
                existing.group_mode = GroupMode::P2p;
                existing.join_policy = join_policy;
                self.inner.storage.upsert_conversation(&existing)?;
                existing
            }
            None => {
                let numeric_id = self.inner.storage.resolve_numeric_id("group", group_id)?;
                let conv = Conversation {
                    id: group_id.to_string(),
                    numeric_id,
                    kind: ConversationKind::Group,
                    title: title.to_string(),
                    description: String::new(),
                    announcement: String::new(),
                    avatar_blob: None,
                    group_mode: GroupMode::P2p,
                    join_policy,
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

        let share_ticket = GroupInviteTicket {
            group_id: conv.id.clone(),
            title: conv.title.clone(),
            topic_hex: if join_policy == GroupJoinPolicy::ApprovalRequired {
                String::new()
            } else {
                topic_hex.to_string()
            },
            bootstrap_peers: bootstrap_peers.clone(),
            requires_approval: join_policy == GroupJoinPolicy::ApprovalRequired,
        }
        .encode()
        .unwrap_or_default();

        self.inner.storage.upsert_group_p2p_meta(&GroupP2pMeta {
            group_id: conv.id.clone(),
            topic_hex: topic_hex.to_string(),
            bootstrap_peers: bootstrap_peers.clone(),
            latest_ticket: share_ticket,
        })?;

        self.inner
            .transport
            .join_p2p_group(&conv.id, topic_bytes, bootstrap_peers)
            .await?;

        let _ = self.sync_group_history(&conv.id).await;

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
}
