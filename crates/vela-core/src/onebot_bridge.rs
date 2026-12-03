use anyhow::{Result, anyhow};
use chrono::Utc;
use serde_json::{Value, json};
use uuid::Uuid;
use vela_onebot::{
    OneBotApiRequest, OneBotCallbacks, format_onebot_message_event, ingest_media_source_async,
    onebot_emoji_id_to_unicode, parse_forward_nodes_async, parse_onebot_message_async,
    to_onebot_segments,
};
use vela_protocol::{
    BotConfig, BotConnectionState, ChatMessage, Conversation, ConversationKind, GovernanceAction,
    GroupMember, GroupModerationState, MemberRole, MessageSegment, MessageStatus,
    ProtocolLogEntry, SenderKind, UiEvent, WireEnvelope,
};

use crate::{ActiveStream, VelaCore};

impl VelaCore {
    pub(crate) async fn broadcast_onebot_notice(&self, event: Value) {
        if let Some(gw) = self.gateway() {
            gw.broadcast_raw_event(&event).await;
        }
        let srv = self.inner.onebot_server.lock().await;
        if let Some(s) = srv.as_ref() {
            s.push_event(event.to_string());
        }
    }


    pub(crate) async fn handle_bot_api(&self, bot_id: &str, req: OneBotApiRequest) -> Value {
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
                BotConfig::new_onebot_default(
                    "__onebot_server__",
                    me.numeric_id,
                    me.nickname,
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
                        edited_at: None,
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
                if let Some(cid) = target_conv_id
                    && let Ok(Some(updated)) = self.inner.storage.mark_conversation_read(&cid) {
                        self.emit(UiEvent::ConversationUpdated(updated));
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
                    if let Some(ref want) = emoji_filter
                        && &r.emoji != want {
                            continue;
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
                    "remark": "",
                })];
                let mut seen = std::collections::HashSet::new();
                seen.insert(me.numeric_id);
                if let Ok(contacts) = self.inner.storage.list_contacts() {
                    for c in contacts {
                        if seen.insert(c.numeric_id) {
                            friends.push(json!({
                                "user_id": c.numeric_id,
                                "nickname": c.nickname,
                                "remark": c.remark,
                            }));
                        }
                    }
                }
                if let Ok(all_bots) = self.inner.storage.list_bots() {
                    for b in all_bots {
                        if b.id != bot.id && seen.insert(b.numeric_id) {
                            friends.push(json!({
                                "user_id": b.numeric_id,
                                "nickname": b.name,
                                "remark": "",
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
                if let Ok(Some(meta)) = self.inner.storage.get_blob_meta(hash)
                    && let Ok(path) = self.blob_path(&meta.hash)
                        && path.exists() {
                            return Ok(json!({
                                "file": path.to_string_lossy(),
                                "url": format!("{}/media/{}", self.inner.media_base_url, meta.hash),
                                "file_name": meta.filename.unwrap_or_else(|| meta.hash.clone()),
                                "file_size": meta.size.to_string(),
                                "size": meta.size,
                            }));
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
            edited_at: None,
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

}

pub(crate) struct CoreOneBotBridge {
    pub(crate) core: VelaCore,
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
