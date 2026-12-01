use std::collections::{HashMap, VecDeque};

use chrono::{DateTime, Local};
use gpui::{
    ClipboardItem, Context, Entity, FocusHandle, Focusable, MouseButton, MouseDownEvent,
    PathPromptOptions, SharedString, Window, div, img, prelude::*, px, rgb,
};
use vela_protocol::{
    AppCommand, BotConfig, BotConnectionState, BotTriggerMode, ChatMessage, Conversation,
    ConversationKind, GovernanceAction, GroupMember, GroupMode, MemberRole, MessageReaction,
    MessageSegment, MessageStatus, OneBotServerConfig, ProtocolDirection, ProtocolLogEntry,
    SenderKind, UiEvent, UserProfile,
};

use crate::bridge::{CoreBridge, InitialSnapshot};
use crate::text_input::{TextInput, TextInputEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Chat,
    BotHub,
    ProtocolLogs,
}

pub struct VelaApp {
    focus_handle: FocusHandle,
    bridge: CoreBridge,
    active_tab: NavTab,
    show_right_drawer: bool,
    show_disclaimer: bool,
    dark_theme: bool,

    profile: UserProfile,
    conversations: Vec<Conversation>,
    selected_conv_id: Option<String>,
    messages_by_conv: HashMap<String, Vec<ChatMessage>>,
    reactions_by_msg: HashMap<String, Vec<MessageReaction>>,
    members_by_group: HashMap<String, Vec<GroupMember>>,
    bots: Vec<(BotConfig, BotConnectionState)>,
    protocol_logs: VecDeque<ProtocolLogEntry>,
    search_results: Vec<ChatMessage>,

    onebot_server_running: bool,
    onebot_server_addr: Option<String>,

    reply_target: Option<ChatMessage>,
    status_banner: Option<String>,
    group_tickets: HashMap<String, String>,

    // Chat composer, search & quick group creation / P2P ticket join inputs
    composer_input: Entity<TextInput>,
    search_input: Entity<TextInput>,
    new_group_input: Entity<TextInput>,
    join_ticket_input: Entity<TextInput>,
    announcement_input: Entity<TextInput>,

    // Bot Hub form inputs
    bot_name_input: Entity<TextInput>,
    bot_ws_input: Entity<TextInput>,
    bot_token_input: Entity<TextInput>,
    bot_trigger_mode: BotTriggerMode,
}

impl Focusable for VelaApp {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl VelaApp {
    pub fn new(
        bridge: CoreBridge,
        snapshot: InitialSnapshot,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected_conv_id = snapshot.conversations.first().map(|c| c.id.clone());

        let composer_input = cx.new(|cx| TextInput::new(cx, "输入消息，回车发送（支持 @Bot 与 Markdown 回复）..."));
        let search_input = cx.new(|cx| TextInput::new(cx, "全文搜索聊天记录 (FTS5)..."));
        let new_group_input = cx.new(|cx| TextInput::new(cx, "新建本地群名称..."));
        let join_ticket_input = cx.new(|cx| TextInput::new(cx, "粘贴 vela1:... 群口令加入"));
        let announcement_input = cx.new(|cx| TextInput::new(cx, "输入新群公告后回车更新..."));
        let mut group_tickets = HashMap::new();
        let mut reactions_by_msg = HashMap::new();
        for conv in &snapshot.conversations {
            if let Some(t) = bridge.get_group_ticket(&conv.id) {
                group_tickets.insert(conv.id.clone(), t);
            }
            for (mid, rxns) in bridge.list_reactions(&conv.id) {
                reactions_by_msg.insert(mid, rxns);
            }
        }
        let bot_name_input = cx.new(|cx| {
            let mut input = TextInput::new(cx, "Bot 名称（如 AstrBot）");
            input.set_value("AstrBot", cx);
            input
        });
        let bot_ws_input = cx.new(|cx| {
            let mut input = TextInput::new(cx, "ws://127.0.0.1:6199/ws");
            input.set_value("ws://127.0.0.1:6199/ws", cx);
            input
        });
        let bot_token_input = cx.new(|cx| TextInput::new(cx, "Access Token（可选，留空表示无鉴权）"));

        cx.subscribe(&composer_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.submit_composer(cx);
            }
        })
        .detach();

        cx.subscribe(&new_group_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.create_group_from_input(cx);
            }
        })
        .detach();

        cx.subscribe(&join_ticket_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.join_group_from_input(cx);
            }
        })
        .detach();

        cx.subscribe(&search_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit | TextInputEvent::Changed) {
                this.run_message_search(cx);
            }
        })
        .detach();

        cx.subscribe(&announcement_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.update_announcement_from_input(cx);
            }
        })
        .detach();

        // Spawn GPUI async receiver for backend UiEvents without blocking UI thread.
        let events_rx = bridge.events();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events_rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    app.apply_ui_event(event, cx);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            focus_handle: cx.focus_handle(),
            bridge,
            active_tab: NavTab::Chat,
            show_right_drawer: true,
            show_disclaimer: true,
            dark_theme: true,
            profile: snapshot.profile,
            conversations: snapshot.conversations,
            selected_conv_id,
            messages_by_conv: snapshot.messages_by_conv,
            reactions_by_msg,
            members_by_group: snapshot.members_by_group,
            bots: snapshot.bots,
            protocol_logs: VecDeque::with_capacity(200),
            search_results: Vec::new(),
            onebot_server_running: false,
            onebot_server_addr: None,
            reply_target: None,
            status_banner: None,
            group_tickets,
            composer_input,
            search_input,
            new_group_input,
            join_ticket_input,
            announcement_input,
            bot_name_input,
            bot_ws_input,
            bot_token_input,
            bot_trigger_mode: BotTriggerMode::AllMessages,
        }
    }

    fn apply_ui_event(&mut self, event: UiEvent, cx: &mut Context<Self>) {
        match event {
            UiEvent::Initialized {
                profile,
                conversations,
                bots,
            } => {
                self.profile = profile;
                self.conversations = conversations;
                self.bots = bots;
            }
            UiEvent::ProfileUpdated(profile) => {
                self.profile = profile;
            }
            UiEvent::ConversationUpdated(conv) => {
                if let Some(existing) = self.conversations.iter_mut().find(|c| c.id == conv.id) {
                    *existing = conv.clone();
                } else {
                    self.conversations.insert(0, conv.clone());
                    if self.selected_conv_id.is_none() {
                        self.selected_conv_id = Some(conv.id.clone());
                    }
                }
                self.conversations
                    .sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.last_message_at.cmp(&a.last_message_at)));
            }
            UiEvent::MessageAppended(msg) => {
                let entry = self
                    .messages_by_conv
                    .entry(msg.conversation_id.clone())
                    .or_default();
                if !entry.iter().any(|m| m.id == msg.id) {
                    entry.push(msg);
                }
            }
            UiEvent::MessageDeleted {
                conversation_id,
                message_id,
            } => {
                if let Some(list) = self.messages_by_conv.get_mut(&conversation_id) {
                    list.retain(|m| m.id != message_id);
                }
            }
            UiEvent::MessageStatusUpdated {
                conversation_id,
                message_id,
                status,
            } => {
                if let Some(list) = self.messages_by_conv.get_mut(&conversation_id) {
                    if let Some(m) = list.iter_mut().find(|m| m.id == message_id) {
                        m.status = status;
                    }
                }
            }
            UiEvent::ReactionUpdated {
                message_id,
                reactions,
                ..
            } => {
                self.reactions_by_msg.insert(message_id, reactions);
            }
            UiEvent::PokeReceived {
                sender_name,
                target_name,
                ..
            } => {
                self.status_banner = Some(format!("{sender_name} 拍了拍 {target_name}"));
            }
            UiEvent::GroupMembersUpdated { group_id, members } => {
                self.members_by_group.insert(group_id, members);
            }
            UiEvent::GroupTicketGenerated { group_id, ticket } => {
                self.group_tickets.insert(group_id, ticket.clone());
                cx.write_to_clipboard(ClipboardItem::new_string(ticket));
                self.status_banner = Some("群联机已开启！邀请口令已自动复制到剪贴板，发给好友粘贴即可加入".into());
            }
            UiEvent::MediaReady { .. } => {}
            UiEvent::OneBotServerStatus { running, bind_addr } => {
                self.onebot_server_running = running;
                self.onebot_server_addr = bind_addr.clone();
                if running {
                    if let Some(addr) = bind_addr {
                        self.status_banner =
                            Some(format!("OneBot HTTP / 正向 WS 服务已启动: http://{addr}"));
                    }
                }
            }
            UiEvent::BotStatusChanged { bot_id, state } => {
                if let Some((_, st)) = self.bots.iter_mut().find(|(b, _)| b.id == bot_id) {
                    *st = state;
                }
            }
            UiEvent::BotConfigUpdated(cfg) => {
                if let Some((existing, _)) = self.bots.iter_mut().find(|(b, _)| b.id == cfg.id) {
                    *existing = cfg;
                } else {
                    self.bots.push((cfg, BotConnectionState::Disconnected));
                }
            }
            UiEvent::BotDeleted { bot_id } => {
                self.bots.retain(|(b, _)| b.id != bot_id);
            }
            UiEvent::ProtocolLog(entry) => {
                if self.protocol_logs.len() >= 200 {
                    self.protocol_logs.pop_front();
                }
                self.protocol_logs.push_back(entry);
            }
            UiEvent::ErrorNotice { message } => {
                self.status_banner = Some(message);
            }
        }
    }

    fn submit_composer(&mut self, cx: &mut Context<Self>) {
        let Some(conv_id) = self.selected_conv_id.clone() else {
            return;
        };
        let text = self.composer_input.read(cx).value();
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }

        let mut segments = Vec::new();
        if let Some(reply) = self.reply_target.take() {
            segments.push(MessageSegment::Reply {
                message_id: reply.id,
                numeric_id: Some(reply.numeric_id),
            });
        }

        // Convert leading `@BotName ` mentions into structured OneBot At segments for AstrBot.
        let mut remaining = trimmed.as_str();
        if let Some(members) = self.members_by_group.get(&conv_id) {
            for member in members.iter().filter(|m| m.kind == SenderKind::Bot) {
                let tag = format!("@{} ", member.nickname);
                if let Some(rest) = remaining.strip_prefix(&tag) {
                    segments.push(MessageSegment::At {
                        target_id: member.user_id.clone(),
                        target_numeric_id: Some(member.numeric_id),
                        display: Some(member.nickname.clone()),
                        is_all: false,
                    });
                    remaining = rest;
                }
            }
        }
        if !remaining.is_empty() {
            segments.push(MessageSegment::text(remaining));
        }

        self.composer_input.update(cx, |input, cx| input.clear(cx));
        self.bridge.send(AppCommand::SendMessage {
            conversation_id: conv_id,
            segments,
        });
        cx.notify();
    }

    fn create_group_from_input(&mut self, cx: &mut Context<Self>) {
        let title = self.new_group_input.read(cx).value().trim().to_string();
        if title.is_empty() {
            return;
        }
        self.new_group_input.update(cx, |input, cx| input.clear(cx));
        self.bridge.send(AppCommand::CreateGroup {
            title,
            bot_ids: vec![],
        });
        cx.notify();
    }

    fn join_group_from_input(&mut self, cx: &mut Context<Self>) {
        let ticket = self.join_ticket_input.read(cx).value().trim().to_string();
        if ticket.is_empty() {
            return;
        }
        self.join_ticket_input
            .update(cx, |input, cx| input.clear(cx));
        self.bridge.send(AppCommand::JoinGroupByTicket { ticket });
        self.status_banner = Some("正在解析口令并连接 P2P 群聊...".into());
        cx.notify();
    }

    fn run_message_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value().trim().to_string();
        if query.is_empty() {
            self.search_results.clear();
        } else {
            self.search_results = self.bridge.search_messages(&query, None, 20);
        }
        cx.notify();
    }

    fn update_announcement_from_input(&mut self, cx: &mut Context<Self>) {
        let Some(gid) = self.selected_conv_id.clone() else {
            return;
        };
        let text = self.announcement_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.announcement_input
            .update(cx, |input, cx| input.clear(cx));
        self.bridge.send(AppCommand::ApplyGovernance {
            group_id: gid,
            action: GovernanceAction::UpdateGroupInfo {
                title: None,
                announcement: Some(text),
            },
        });
        self.status_banner = Some("群公告已更新并广播".into());
        cx.notify();
    }

    fn pick_and_send_file(&mut self, cx: &mut Context<Self>) {
        let Some(conv_id) = self.selected_conv_id.clone() else {
            return;
        };
        let bridge = self.bridge.clone();
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要发送的图片或文件".into()),
        });
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(paths))) = prompt.await {
                if let Some(path) = paths.into_iter().next() {
                    bridge.send(AppCommand::ImportBlobFile {
                        conversation_id: conv_id,
                        path: path.to_string_lossy().to_string(),
                    });
                }
            }
        })
        .detach();
    }

    fn save_bot_from_form(&mut self, cx: &mut Context<Self>) {
        let name = self.bot_name_input.read(cx).value().trim().to_string();
        let ws_url = self.bot_ws_input.read(cx).value().trim().to_string();
        let token_raw = self.bot_token_input.read(cx).value().trim().to_string();

        if name.is_empty() || ws_url.is_empty() {
            self.status_banner = Some("请填写 Bot 名称和反向 WebSocket 地址".into());
            cx.notify();
            return;
        }

        let access_token = if token_raw.is_empty() {
            None
        } else {
            Some(token_raw)
        };
        let mut bot = BotConfig::new_astrbot_default("", 0, name, ws_url, access_token);
        bot.trigger_mode = self.bot_trigger_mode;

        self.bridge.send(AppCommand::UpsertBot(bot));
        self.status_banner = Some("已保存 Bot 配置并尝试发起反向 WebSocket 连接".into());
        cx.notify();
    }

    fn select_conversation(&mut self, conv_id: String, cx: &mut Context<Self>) {
        self.selected_conv_id = Some(conv_id.clone());
        self.reply_target = None;
        if !self.messages_by_conv.contains_key(&conv_id) {
            let msgs = self.bridge.list_messages(&conv_id, 100);
            self.messages_by_conv.insert(conv_id.clone(), msgs);
        }
        if !self.members_by_group.contains_key(&conv_id) {
            let members = self.bridge.list_group_members(&conv_id);
            self.members_by_group.insert(conv_id.clone(), members);
        }
        self.bridge.send(AppCommand::MarkConversationRead {
            conversation_id: conv_id,
        });
        cx.notify();
    }

    fn render_nav_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let avatar_char: String = self
            .profile
            .nickname
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "V".into());

        div()
            .w(px(68.))
            .h_full()
            .bg(rgb(0x0f172a))
            .border_r_1()
            .border_color(rgb(0x1e293b))
            .flex()
            .flex_col()
            .items_center()
            .py(px(16.))
            .gap(px(14.))
            .child(
                div()
                    .w(px(40.))
                    .h(px(40.))
                    .rounded(px(12.))
                    .bg(rgb(0x4f46e5))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(0xffffff))
                    .text_size(px(16.))
                    .child(avatar_char),
            )
            .child(self.nav_button("消息", NavTab::Chat, cx))
            .child(self.nav_button("Bot", NavTab::BotHub, cx))
            .child(self.nav_button("日志", NavTab::ProtocolLogs, cx))
            .child(
                div()
                    .mt_auto()
                    .w(px(48.))
                    .h(px(36.))
                    .rounded(px(8.))
                    .bg(rgb(0x1e293b))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(rgb(0xcbd5e1))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.dark_theme = !this.dark_theme;
                            cx.notify();
                        }),
                    )
                    .child(if self.dark_theme { "浅色" } else { "深色" }),
            )
    }

    fn nav_button(
        &self,
        label: &'static str,
        tab: NavTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_tab == tab;
        div()
            .w(px(48.))
            .h(px(42.))
            .rounded(px(10.))
            .bg(if active { rgb(0x312e81) } else { rgb(0x1e293b) })
            .border_1()
            .border_color(if active { rgb(0x6366f1) } else { rgb(0x1e293b) })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(if active { rgb(0xe0e7ff) } else { rgb(0x94a3b8) })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.active_tab = tab;
                    cx.notify();
                }),
            )
            .child(label)
    }

    fn render_conversation_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list_container = div().flex().flex_col().gap(px(4.)).p(px(8.));

        for conv in &self.conversations {
            let is_selected = self.selected_conv_id.as_deref() == Some(conv.id.as_str());
            let conv_id = conv.id.clone();
            let badge = match (conv.kind, conv.group_mode) {
                (ConversationKind::Group, GroupMode::P2p) => "P2P",
                (ConversationKind::Group, GroupMode::Local) => "本地",
                (ConversationKind::Private, _) => "私聊",
            };
            let preview = if conv.last_message_preview.is_empty() {
                "暂无消息".to_string()
            } else {
                conv.last_message_preview.clone()
            };

            list_container = list_container.child(
                div()
                    .w_full()
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(if is_selected {
                        rgb(0x1e293b)
                    } else {
                        rgb(0x111827)
                    })
                    .border_1()
                    .border_color(if is_selected {
                        rgb(0x4f46e5)
                    } else {
                        rgb(0x111827)
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.select_conversation(conv_id.clone(), cx);
                        }),
                    )
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(rgb(0x312e81))
                                            .text_size(px(10.))
                                            .text_color(rgb(0xc7d2fe))
                                            .child(badge),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(rgb(0xf8fafc))
                                            .child(conv.title.clone()),
                                    ),
                            )
                            .when(conv.unread_count > 0, |el| {
                                el.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(99.))
                                        .bg(rgb(0xef4444))
                                        .text_size(px(10.))
                                        .text_color(rgb(0xffffff))
                                        .child(conv.unread_count.to_string()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(0x94a3b8))
                            .child(preview),
                    ),
            );
        }

        div()
            .w(px(268.))
            .h_full()
            .bg(rgb(0x111827))
            .border_r_1()
            .border_color(rgb(0x1e293b))
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(12.))
                    .border_b_1()
                    .border_color(rgb(0x1e293b))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .text_color(rgb(0xf8fafc))
                                    .child("VelaChat"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(0x64748b))
                                    .child(format!("ID: {}", self.profile.numeric_id)),
                            ),
                    )
                    .child(self.search_input.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(self.new_group_input.clone())
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(8.))
                                    .bg(rgb(0x4f46e5))
                                    .text_size(px(12.))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.create_group_from_input(cx);
                                        }),
                                    )
                                    .child("+群"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(self.join_ticket_input.clone())
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(8.))
                                    .bg(rgb(0x0f766e))
                                    .text_size(px(12.))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.join_group_from_input(cx);
                                        }),
                                    )
                                    .child("加入"),
                            ),
                    ),
            )
            .when(!self.search_results.is_empty(), |el| {
                let mut res_list = div()
                    .p(px(8.))
                    .border_b_1()
                    .border_color(rgb(0x334155))
                    .bg(rgb(0x0f172a))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(0x93c5fd))
                            .child(format!("搜索命中 ({} 条)", self.search_results.len())),
                    );
                for hit in self.search_results.iter().take(6) {
                    let cid = hit.conversation_id.clone();
                    let snippet = format!(
                        "{}: {}",
                        hit.sender_name,
                        MessageSegment::plain_preview(&hit.segments)
                    );
                    res_list = res_list.child(
                        div()
                            .p(px(6.))
                            .rounded(px(6.))
                            .bg(rgb(0x1e293b))
                            .text_size(px(11.))
                            .text_color(rgb(0xe2e8f0))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    this.select_conversation(cid.clone(), cx);
                                }),
                            )
                            .child(snippet),
                    );
                }
                el.child(res_list)
            })
            .child(
                div()
                    .id("conv-list-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(list_container),
            )
    }

    fn render_chat_main(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_conv = self
            .selected_conv_id
            .as_deref()
            .and_then(|id| self.conversations.iter().find(|c| c.id == id));

        let Some(conv) = selected_conv else {
            return div()
                .flex_1()
                .h_full()
                .bg(rgb(0x0b1120))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0x64748b))
                .child("请选择或创建一个本地群聊，开始接入 AstrBot")
                .into_any_element();
        };

        let conv_id = conv.id.clone();
        let messages = self
            .messages_by_conv
            .get(&conv.id)
            .cloned()
            .unwrap_or_default();
        let members = self
            .members_by_group
            .get(&conv.id)
            .cloned()
            .unwrap_or_default();

        // Message stream
        let mut msg_list = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.));

        if messages.is_empty() {
            msg_list = msg_list.child(
                div()
                    .p(px(16.))
                    .rounded(px(10.))
                    .bg(rgb(0x111827))
                    .border_1()
                    .border_color(rgb(0x1e293b))
                    .text_size(px(13.))
                    .text_color(rgb(0x94a3b8))
                    .child("还没有消息。前往左侧「Bot」页面连接你的 AstrBot（默认 ws://127.0.0.1:6199/ws），然后在右侧将 Bot 拉入本群即可开始对话。"),
            );
        }

        for msg in &messages {
            let is_me = msg.sender_id == self.profile.id;
            let is_bot = msg.sender_kind == SenderKind::Bot;
            let time_str = format_timestamp(msg.timestamp);
            let msg_clone = msg.clone();
            let recall_conv_id = conv_id.clone();
            let recall_msg_id = msg.id.clone();
            let del_conv_id = conv_id.clone();
            let del_msg_id = msg.id.clone();
            let rxn_conv_id = conv_id.clone();
            let rxn_msg_id = msg.id.clone();
            let copy_text = MessageSegment::plain_preview(&msg.segments);
            let reactions = self
                .reactions_by_msg
                .get(&msg.id)
                .cloned()
                .unwrap_or_default();

            let bubble_bg = if msg.status == MessageStatus::Recalled {
                rgb(0x1e293b)
            } else if is_me {
                rgb(0x4338ca)
            } else if is_bot {
                rgb(0x172554)
            } else {
                rgb(0x1e293b)
            };

            let body_el = if msg.status == MessageStatus::Recalled {
                div()
                    .text_size(px(12.))
                    .text_color(rgb(0x94a3b8))
                    .child("消息已撤回")
                    .into_any_element()
            } else {
                self.render_message_segments(&msg.segments).into_any_element()
            };

            msg_list = msg_list.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_start()
                    .when(is_me, |el| el.items_end())
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(0x94a3b8))
                                    .child(msg.sender_name.clone()),
                            )
                            .when(is_bot, |el| {
                                el.child(
                                    div()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(0x0ea5e9))
                                        .text_size(px(9.))
                                        .text_color(rgb(0x082f49))
                                        .child("BOT"),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(0x475569))
                                    .child(time_str),
                            ),
                    )
                    .child(
                        div()
                            .max_w(px(560.))
                            .px(px(12.))
                            .py(px(9.))
                            .rounded(px(10.))
                            .bg(bubble_bg)
                            .border_1()
                            .border_color(if is_bot { rgb(0x1d4ed8) } else { rgb(0x334155) })
                            .text_size(px(13.))
                            .text_color(rgb(0xf8fafc))
                            .child(body_el),
                    )
                    .when(!reactions.is_empty(), |el| {
                        let mut counts: HashMap<String, usize> = HashMap::new();
                        for r in &reactions {
                            *counts.entry(r.emoji.clone()).or_insert(0) += 1;
                        }
                        let mut row = div().flex().items_center().gap(px(4.));
                        for (emoji, cnt) in counts {
                            row = row.child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(99.))
                                    .bg(rgb(0x1e293b))
                                    .border_1()
                                    .border_color(rgb(0x334155))
                                    .text_size(px(10.))
                                    .text_color(rgb(0xe2e8f0))
                                    .child(format!("{emoji} {cnt}")),
                            );
                        }
                        el.child(row)
                    })
                    .when(msg.status != MessageStatus::Recalled, |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .text_size(px(10.))
                                .text_color(rgb(0x64748b))
                                .child(
                                    div()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                                this.bridge.send(AppCommand::ToggleReaction {
                                                    conversation_id: rxn_conv_id.clone(),
                                                    message_id: rxn_msg_id.clone(),
                                                    emoji: "👍".into(),
                                                });
                                            }),
                                        )
                                        .child("👍"),
                                )
                                .child(
                                    div()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                                this.reply_target = Some(msg_clone.clone());
                                                cx.notify();
                                            }),
                                        )
                                        .child("回复"),
                                )
                                .child(
                                    div()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy_text.clone(),
                                                ));
                                                this.status_banner = Some("已复制消息内容".into());
                                                cx.notify();
                                            }),
                                        )
                                        .child("复制"),
                                )
                                .when(is_me, |el2| {
                                    el2.child(
                                        div()
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, _: &MouseDownEvent, _, cx| {
                                                        this.bridge.send(
                                                            AppCommand::RecallMessage {
                                                                conversation_id: recall_conv_id
                                                                    .clone(),
                                                                message_id: recall_msg_id.clone(),
                                                            },
                                                        );
                                                        cx.notify();
                                                    },
                                                ),
                                            )
                                            .child("撤回"),
                                    )
                                })
                                .child(
                                    div()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                                this.bridge.send(AppCommand::DeleteMessageLocal {
                                                    conversation_id: del_conv_id.clone(),
                                                    message_id: del_msg_id.clone(),
                                                });
                                            }),
                                        )
                                        .child("删除"),
                                ),
                        )
                    }),
            );
        }

        // Quick @Bot pills in composer toolbar
        let mut mention_bar = div().flex().items_center().gap(px(6.));
        for m in members.iter().filter(|m| m.kind == SenderKind::Bot) {
            let mention_str = format!("@{} ", m.nickname);
            mention_bar = mention_bar.child(
                div()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(rgb(0x1e293b))
                    .border_1()
                    .border_color(rgb(0x334155))
                    .text_size(px(11.))
                    .text_color(rgb(0x93c5fd))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.composer_input
                                .update(cx, |input, cx| input.append_text(&mention_str, cx));
                        }),
                    )
                    .child(format!("@{}", m.nickname)),
            );
        }

        let main_chat = div()
            .flex_1()
            .h_full()
            .bg(rgb(0x0b1120))
            .flex()
            .flex_col()
            // Top bar
            .child(
                div()
                    .h(px(54.))
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(0x1e293b))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .text_color(rgb(0xf8fafc))
                                    .child(conv.title.clone()),
                            )
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(rgb(0x1e293b))
                                    .text_size(px(11.))
                                    .text_color(rgb(0x94a3b8))
                                    .child(format!("号: {}", conv.numeric_id)),
                            ),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .bg(rgb(0x1e293b))
                            .text_size(px(12.))
                            .text_color(rgb(0xcbd5e1))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.show_right_drawer = !this.show_right_drawer;
                                    cx.notify();
                                }),
                            )
                            .child(if self.show_right_drawer {
                                "收起成员栏"
                            } else {
                                "群成员 / Bot"
                            }),
                    ),
            )
            // Message viewport
            .child(
                div()
                    .id("chat-msg-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .child(msg_list),
            )
            // Composer area
            .child(
                div()
                    .p(px(12.))
                    .border_t_1()
                    .border_color(rgb(0x1e293b))
                    .bg(rgb(0x0f172a))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when_some(self.reply_target.clone(), |el, target| {
                        el.child(
                            div()
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(px(6.))
                                .bg(rgb(0x1e293b))
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(11.))
                                .text_color(rgb(0x94a3b8))
                                .child(format!(
                                    "回复 {}: {}",
                                    target.sender_name,
                                    MessageSegment::plain_preview(&target.segments)
                                ))
                                .child(
                                    div()
                                        .cursor_pointer()
                                        .text_color(rgb(0xf87171))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                                this.reply_target = None;
                                                cx.notify();
                                            }),
                                        )
                                        .child("取消"),
                                ),
                        )
                    })
                    .child(mention_bar)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .rounded(px(8.))
                                    .bg(rgb(0x1e293b))
                                    .border_1()
                                    .border_color(rgb(0x334155))
                                    .text_size(px(12.))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.pick_and_send_file(cx);
                                        }),
                                    )
                                    .child("图/文件"),
                            )
                            .child(self.composer_input.clone())
                            .child(
                                div()
                                    .px(px(16.))
                                    .py(px(8.))
                                    .rounded(px(8.))
                                    .bg(rgb(0x4f46e5))
                                    .text_size(px(13.))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.submit_composer(cx);
                                        }),
                                    )
                                    .child("发送"),
                            ),
                    ),
            );

        div()
            .flex_1()
            .h_full()
            .flex()
            .child(main_chat)
            .when(self.show_right_drawer && conv.kind == ConversationKind::Group, |el| {
                el.child(self.render_group_drawer(conv, &members, cx))
            })
            .into_any_element()
    }

    fn render_message_segments(&self, segments: &[MessageSegment]) -> impl IntoElement {
        let mut container = div().flex().flex_col().gap(px(4.));
        for seg in segments {
            match seg {
                MessageSegment::Text { text } => {
                    if text.contains("```") {
                        container = container.child(
                            div()
                                .p(px(8.))
                                .rounded(px(6.))
                                .bg(rgb(0x020617))
                                .text_size(px(12.))
                                .text_color(rgb(0x93c5fd))
                                .child(text.clone()),
                        );
                    } else {
                        container = container.child(div().child(text.clone()));
                    }
                }
                MessageSegment::At {
                    display,
                    target_id,
                    is_all,
                    ..
                } => {
                    let label = if *is_all {
                        "@全体成员".to_string()
                    } else {
                        format!("@{}", display.as_deref().unwrap_or(target_id))
                    };
                    container = container.child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(rgb(0x1d4ed8))
                            .text_size(px(11.))
                            .text_color(rgb(0xe0f2fe))
                            .child(label),
                    );
                }
                MessageSegment::Reply { numeric_id, .. } => {
                    container = container.child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(4.))
                            .bg(rgb(0x0f172a))
                            .text_size(px(11.))
                            .text_color(rgb(0x94a3b8))
                            .child(format!("引用消息 #{}", numeric_id.unwrap_or(0))),
                    );
                }
                MessageSegment::Image {
                    blob_hash,
                    url,
                    filename,
                    ..
                } => {
                    let maybe_path = blob_hash
                        .as_deref()
                        .and_then(|h| self.bridge.blob_path(h));
                    if let Some(local_path) = maybe_path {
                        container = container.child(
                            img(local_path)
                                .max_w(px(280.))
                                .max_h(px(220.))
                                .rounded(px(6.)),
                        );
                    } else {
                        let label = filename
                            .as_deref()
                            .or(url.as_deref())
                            .or(blob_hash.as_deref())
                            .unwrap_or("image");
                        container = container.child(
                            div()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(rgb(0x0f172a))
                                .border_1()
                                .border_color(rgb(0x334155))
                                .text_size(px(12.))
                                .text_color(rgb(0x38bdf8))
                                .child(format!("[图片] {label}")),
                        );
                    }
                }
                MessageSegment::Forward { nodes } => {
                    let mut card = div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .bg(rgb(0x0f172a))
                        .border_1()
                        .border_color(rgb(0x334155))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(0x93c5fd))
                                .child(format!("合并转发聊天记录 ({} 条)", nodes.len())),
                        );
                    for node in nodes.iter().take(4) {
                        card = card.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(0xcbd5e1))
                                .child(format!(
                                    "{}: {}",
                                    node.sender_name,
                                    MessageSegment::plain_preview(&node.content)
                                )),
                        );
                    }
                    container = container.child(card);
                }
                MessageSegment::File { filename, size, .. } => {
                    container = container.child(
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(rgb(0x0f172a))
                            .text_size(px(12.))
                            .text_color(rgb(0xfbbf24))
                            .child(format!("[文件] {filename} ({size} B)")),
                    );
                }
                other => {
                    container = container.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(0x94a3b8))
                            .child(MessageSegment::plain_preview(std::slice::from_ref(other))),
                    );
                }
            }
        }
        container
    }

    fn render_group_drawer(
        &self,
        conv: &Conversation,
        members: &[GroupMember],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let group_id = conv.id.as_str();
        let group_mode = conv.group_mode;
        let gid_p2p = group_id.to_string();
        let gid_sync = group_id.to_string();
        let gid_pin = group_id.to_string();
        let gid_export = group_id.to_string();
        let next_pinned = !conv.pinned;
        let existing_ticket = self.group_tickets.get(group_id).cloned();
        let p2p_label = if group_mode == GroupMode::P2p {
            "复制 P2P 邀请口令"
        } else {
            "开启 P2P 群联机"
        };
        let mut member_list = div().flex().flex_col().gap(px(6.));
        for m in members {
            let is_bot = m.kind == SenderKind::Bot;
            let is_owner = m.role == MemberRole::Owner;
            let gid = group_id.to_string();
            let gid_poke = group_id.to_string();
            let gid_ban = group_id.to_string();
            let uid = m.user_id.clone();
            let uid_poke = m.user_id.clone();
            let uid_ban = m.user_id.clone();
            member_list = member_list.child(
                div()
                    .p(px(6.))
                    .rounded(px(6.))
                    .bg(rgb(0x1e293b))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0xf1f5f9))
                                    .child(m.nickname.clone()),
                            )
                            .when(is_bot, |el| {
                                el.child(
                                    div()
                                        .px(px(4.))
                                        .rounded(px(3.))
                                        .bg(rgb(0x0284c7))
                                        .text_size(px(9.))
                                        .text_color(rgb(0xffffff))
                                        .child("BOT"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                            this.bridge.send(AppCommand::SendPoke {
                                                conversation_id: gid_poke.clone(),
                                                target_id: uid_poke.clone(),
                                            });
                                        }),
                                    )
                                    .child("戳"),
                            )
                            .when(!is_owner && !is_bot, |el| {
                                el.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(0xfbbf24))
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                                this.bridge.send(AppCommand::ApplyGovernance {
                                                    group_id: gid_ban.clone(),
                                                    action: GovernanceAction::BanMember {
                                                        target_user_id: uid_ban.clone(),
                                                        duration_secs: 600,
                                                    },
                                                });
                                            }),
                                        )
                                        .child("禁言"),
                                )
                            })
                            .when(is_bot, |el| {
                                el.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(0xf87171))
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                                this.bridge.send(AppCommand::RemoveBotFromGroup {
                                                    group_id: gid.clone(),
                                                    bot_id: uid.clone(),
                                                });
                                            }),
                                        )
                                        .child("移出"),
                                )
                            }),
                    ),
            );
        }

        // Quick-add bots not yet in this group
        let mut addable_bots = div().flex().flex_col().gap(px(6.));
        for (bot, _) in &self.bots {
            if members.iter().any(|m| m.user_id == bot.id) {
                continue;
            }
            let gid = group_id.to_string();
            let bid = bot.id.clone();
            addable_bots = addable_bots.child(
                div()
                    .p(px(6.))
                    .rounded(px(6.))
                    .bg(rgb(0x172554))
                    .border_1()
                    .border_color(rgb(0x1d4ed8))
                    .text_size(px(11.))
                    .text_color(rgb(0xbfdbfe))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, _| {
                            this.bridge.send(AppCommand::AddBotToGroup {
                                group_id: gid.clone(),
                                bot_id: bid.clone(),
                            });
                        }),
                    )
                    .child(format!("+ 拉入 {}", bot.name)),
            );
        }

        div()
            .w(px(236.))
            .h_full()
            .bg(rgb(0x111827))
            .border_l_1()
            .border_color(rgb(0x1e293b))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .bg(rgb(0x0f172a))
                    .border_1()
                    .border_color(rgb(0x1e293b))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(0x94a3b8))
                            .child(format!(
                                "网络模式: {} ({})",
                                if group_mode == GroupMode::P2p {
                                    "P2P 联机群"
                                } else {
                                    "本地群"
                                },
                                self.bridge.transport_kind()
                            )),
                    )
                    .child(
                        div()
                            .py(px(6.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .bg(rgb(0x0f766e))
                            .text_size(px(11.))
                            .text_color(rgb(0xffffff))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    if let Some(ticket) = existing_ticket.clone() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(ticket));
                                        this.status_banner = Some("群邀请口令已复制到剪贴板".into());
                                        cx.notify();
                                    } else {
                                        this.bridge.send(AppCommand::UpgradeGroupToP2p {
                                            group_id: gid_p2p.clone(),
                                        });
                                    }
                                }),
                            )
                            .child(p2p_label),
                    )
                    .when(group_mode == GroupMode::P2p, |el| {
                        el.child(
                            div()
                                .py(px(4.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .bg(rgb(0x1e293b))
                                .text_size(px(11.))
                                .text_color(rgb(0x93c5fd))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                        this.bridge.send(AppCommand::SyncGroupHistory {
                                            group_id: gid_sync.clone(),
                                        });
                                    }),
                                )
                                .child("立即同步群历史"),
                        )
                    }),
            )
            .child(
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .bg(rgb(0x0f172a))
                    .border_1()
                    .border_color(rgb(0x1e293b))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(0x94a3b8))
                            .child(if conv.announcement.is_empty() {
                                "群公告：暂无".to_string()
                            } else {
                                format!("群公告：{}", conv.announcement)
                            }),
                    )
                    .child(self.announcement_input.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x1e293b))
                                    .flex()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .text_color(rgb(0xcbd5e1))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                            this.bridge.send(AppCommand::SetConversationFlags {
                                                conversation_id: gid_pin.clone(),
                                                pinned: Some(next_pinned),
                                                muted: None,
                                            });
                                        }),
                                    )
                                    .child(if conv.pinned { "取消置顶" } else { "置顶群聊" }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x1e293b))
                                    .flex()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                            if let Some(md) =
                                                this.bridge.export_conversation_markdown(&gid_export)
                                            {
                                                cx.write_to_clipboard(ClipboardItem::new_string(md));
                                                this.status_banner =
                                                    Some("已导出本群聊天记录 Markdown 到剪贴板".into());
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("导出 MD"),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(0x94a3b8))
                    .child(format!("群成员 ({})", members.len())),
            )
            .child(member_list)
            .child(
                div()
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(rgb(0x1e293b))
                    .text_size(px(12.))
                    .text_color(rgb(0x94a3b8))
                    .child("可拉入的 Bot"),
            )
            .child(addable_bots)
    }

    fn render_bot_hub(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bot_cards = div().flex().flex_col().gap(px(8.));
        for (bot, state) in &self.bots {
            let (dot_color, status_label): (u32, String) = match state {
                BotConnectionState::Connected => (0x22c55e, "已连接".into()),
                BotConnectionState::Connecting => (0xf59e0b, "连接中...".into()),
                BotConnectionState::Disconnected => (0x64748b, "未连接".into()),
                BotConnectionState::Error(e) => (0xef4444, format!("错误: {e}")),
            };
            let bid_toggle = bot.id.clone();
            let bid_dm = bot.id.clone();
            let bid_del = bot.id.clone();
            let next_enabled = !bot.enabled;

            bot_cards = bot_cards.child(
                div()
                    .p(px(12.))
                    .rounded(px(10.))
                    .bg(rgb(0x111827))
                    .border_1()
                    .border_color(rgb(0x1e293b))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .w(px(10.))
                                            .h(px(10.))
                                            .rounded(px(99.))
                                            .bg(rgb(dot_color)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .text_color(rgb(0xf8fafc))
                                            .child(bot.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(0x64748b))
                                            .child(format!("ID: {}", bot.numeric_id)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(dot_color))
                                    .child(status_label),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(0x94a3b8))
                            .child(format!("反向 WS: {}", bot.ws_url)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pt(px(4.))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x312e81))
                                    .text_size(px(11.))
                                    .text_color(rgb(0xe0e7ff))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                            this.bridge.send(AppCommand::OpenPrivateBotChat {
                                                bot_id: bid_dm.clone(),
                                            });
                                            this.active_tab = NavTab::Chat;
                                            cx.notify();
                                        }),
                                    )
                                    .child("发起私聊"),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x1e293b))
                                    .text_size(px(11.))
                                    .text_color(rgb(0xcbd5e1))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                            this.bridge.send(AppCommand::SetBotEnabled {
                                                bot_id: bid_toggle.clone(),
                                                enabled: next_enabled,
                                            });
                                        }),
                                    )
                                    .child(if bot.enabled { "断开" } else { "连接" }),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x450a0a))
                                    .text_size(px(11.))
                                    .text_color(rgb(0xfca5a5))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                            this.bridge.send(AppCommand::DeleteBot {
                                                bot_id: bid_del.clone(),
                                            });
                                        }),
                                    )
                                    .child("删除"),
                            ),
                    ),
            );
        }

        div()
            .flex_1()
            .h_full()
            .bg(rgb(0x0b1120))
            .p(px(24.))
            .flex()
            .gap(px(24.))
            // Left: Add AstrBot form
            .child(
                div()
                    .w(px(420.))
                    .p(px(20.))
                    .rounded(px(12.))
                    .bg(rgb(0x111827))
                    .border_1()
                    .border_color(rgb(0x1e293b))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .text_color(rgb(0xf8fafc))
                            .child("接入 AstrBot / OneBot v11 平台"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(0x94a3b8))
                            .child("在 AstrBot 管理面板中启用 aiocqhttp（反向 WebSocket），默认地址为 ws://127.0.0.1:6199/ws。"),
                    )
                    .child(field_label("Bot 显示名称"))
                    .child(self.bot_name_input.clone())
                    .child(field_label("反向 WebSocket 地址"))
                    .child(self.bot_ws_input.clone())
                    .child(field_label("Access Token（可选）"))
                    .child(self.bot_token_input.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(field_label("群消息触发策略："))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x1e293b))
                                    .text_size(px(12.))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.bot_trigger_mode = match this.bot_trigger_mode {
                                                BotTriggerMode::AllMessages => {
                                                    BotTriggerMode::MentionOnly
                                                }
                                                _ => BotTriggerMode::AllMessages,
                                            };
                                            cx.notify();
                                        }),
                                    )
                                    .child(match self.bot_trigger_mode {
                                        BotTriggerMode::AllMessages => "接收全群消息（点击切换）",
                                        BotTriggerMode::MentionOnly => "仅 @Bot 触发（点击切换）",
                                        BotTriggerMode::Disabled => "已禁用",
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(6.))
                            .py(px(10.))
                            .rounded(px(8.))
                            .bg(rgb(0x4f46e5))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.))
                            .text_color(rgb(0xffffff))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.save_bot_from_form(cx);
                                }),
                            )
                            .child("保存并连接"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pt(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .py(px(7.))
                                    .rounded(px(8.))
                                    .bg(if self.onebot_server_running {
                                        rgb(0x15803d)
                                    } else {
                                        rgb(0x1e293b)
                                    })
                                    .flex()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .text_color(rgb(0xf8fafc))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, _| {
                                            let next = !this.onebot_server_running;
                                            this.bridge.send(AppCommand::ConfigureOneBotServer(
                                                OneBotServerConfig {
                                                    enabled: next,
                                                    bind_addr: "127.0.0.1:5700".into(),
                                                    access_token: None,
                                                    self_bot_id: None,
                                                },
                                            ));
                                        }),
                                    )
                                    .child(if self.onebot_server_running {
                                        format!(
                                            "停止 HTTP/WS ({})",
                                            self.onebot_server_addr.as_deref().unwrap_or("5700")
                                        )
                                    } else {
                                        "启动本地 HTTP / 正向 WS (5700)".into()
                                    }),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(8.))
                                    .bg(rgb(0x1e293b))
                                    .text_size(px(11.))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            if let Some(bak) = this.bridge.export_identity_backup()
                                            {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    bak,
                                                ));
                                                this.status_banner = Some(
                                                    "已复制 Ed25519 身份备份 JSON 到剪贴板，请妥善保管".into(),
                                                );
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("备份身份"),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(8.))
                            .text_size(px(11.))
                            .text_color(rgb(0x64748b))
                            .child(format!(
                                "本机媒体代理：{}  |  P2P 节点：{}",
                                self.bridge.media_base_url(),
                                self.bridge
                                    .node_id()
                                    .map(|id| id.chars().take(12).collect::<String>())
                                    .unwrap_or_else(|| "local-only".into())
                            )),
                    ),
            )
            // Right: Configured bots list
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .text_color(rgb(0xf8fafc))
                            .child(format!("已配置 Bot 实例 ({})", self.bots.len())),
                    )
                    .child(bot_cards),
            )
    }

    fn render_protocol_logs(&self) -> impl IntoElement {
        let mut list = div().flex().flex_col().gap(px(6.));
        for entry in self.protocol_logs.iter().rev().take(60) {
            let (dir_tag, tag_bg): (&'static str, u32) = match entry.direction {
                ProtocolDirection::Outbound => ("OUT", 0x1d4ed8),
                ProtocolDirection::Inbound => ("IN ", 0x15803d),
            };
            list = list.child(
                div()
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(0x111827))
                    .border_1()
                    .border_color(rgb(0x1e293b))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(rgb(tag_bg))
                                    .text_size(px(10.))
                                    .text_color(rgb(0xffffff))
                                    .child(dir_tag),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(0x94a3b8))
                                    .child(format!(
                                        "{}  [{}]",
                                        format_timestamp(entry.timestamp),
                                        entry.bot_id
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(0xe2e8f0))
                            .child(entry.payload.clone()),
                    ),
            );
        }

        div()
            .flex_1()
            .h_full()
            .bg(rgb(0x0b1120))
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .text_size(px(16.))
                    .text_color(rgb(0xf8fafc))
                    .child("OneBot v11 原始协议调试台（最近 60 条）"),
            )
            .child(
                div()
                    .id("proto-log-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(list),
            )
    }
}

impl Render for VelaApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.active_tab {
            NavTab::Chat => div()
                .flex_1()
                .h_full()
                .flex()
                .child(self.render_conversation_sidebar(cx))
                .child(self.render_chat_main(cx))
                .into_any_element(),
            NavTab::BotHub => self.render_bot_hub(cx).into_any_element(),
            NavTab::ProtocolLogs => self.render_protocol_logs().into_any_element(),
        };

        let root_bg = if self.dark_theme {
            rgb(0x0b1120)
        } else {
            rgb(0xe2e8f0)
        };
        let root_fg = if self.dark_theme {
            rgb(0xf1f5f9)
        } else {
            rgb(0x0f172a)
        };

        div()
            .w_full()
            .h_full()
            .bg(root_bg)
            .text_color(root_fg)
            .flex()
            .flex_col()
            .when(self.show_disclaimer, |el| {
                el.child(
                    div()
                        .w_full()
                        .px(px(14.))
                        .py(px(6.))
                        .bg(rgb(0x1e1b4b))
                        .border_b_1()
                        .border_color(rgb(0x312e81))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(11.))
                        .text_color(rgb(0xc7d2fe))
                        .child("VelaChat 为纯本地开源客户端与 OneBot v11 适配工具，不提供中心服务器，外部 Bot/大模型内容责任由使用者自行承担。")
                        .child(
                            div()
                                .cursor_pointer()
                                .text_color(rgb(0x93c5fd))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        this.show_disclaimer = false;
                                        cx.notify();
                                    }),
                                )
                                .child("知道了"),
                        ),
                )
            })
            .when_some(self.status_banner.clone(), |el, msg| {
                el.child(
                    div()
                        .w_full()
                        .px(px(14.))
                        .py(px(6.))
                        .bg(rgb(0x172554))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(11.))
                        .text_color(rgb(0xbfdbfe))
                        .child(msg)
                        .child(
                            div()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        this.status_banner = None;
                                        cx.notify();
                                    }),
                                )
                                .child("关闭"),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .child(self.render_nav_rail(cx))
                    .child(body),
            )
    }
}

fn field_label(text: &'static str) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .text_color(rgb(0xcbd5e1))
        .child(SharedString::from(text))
}

fn format_timestamp(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S").to_string())
        .unwrap_or_default()
}
