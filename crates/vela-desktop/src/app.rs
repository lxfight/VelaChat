use std::collections::{HashMap, VecDeque};

use chrono::{DateTime, Local};
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, FocusHandle, Focusable, FontWeight, MouseButton,
    MouseDownEvent, PathPromptOptions, SharedString, Subscription, Window, WindowAppearance, div,
    img, prelude::*, px, rgb, rgba, svg,
};
use vela_protocol::{
    AppCommand, BotConfig, BotConnectionState, BotTriggerMode, ChatMessage, Conversation,
    ConversationKind, GovernanceAction, GroupMember, GroupMode, MemberRole, MessageReaction,
    MessageSegment, MessageStatus, OneBotServerConfig, ProtocolDirection, ProtocolLogEntry,
    SenderKind, UiEvent, UserProfile,
};

use crate::bridge::{CoreBridge, InitialSnapshot};
use crate::desktop_integration::send_native_notification;
use crate::markdown::render_markdown;
use crate::text_input::{InputVariant, TextInput, TextInputEvent};
use crate::theme::{ThemeMode, ThemePalette, avatar_color_for};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Chat,
    Bots,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    OneBot,
    ProtocolDebug,
    IdentityAbout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveModal {
    CreateGroup,
    JoinTicket,
    AddBot,
    P2pTicket,
    EditAnnouncement,
    InviteBot,
    Profile,
    Settings(SettingsTab),
}

pub struct VelaApp {
    focus_handle: FocusHandle,
    bridge: CoreBridge,
    _appearance_sub: Subscription,

    theme_mode: ThemeMode,
    system_appearance: WindowAppearance,
    notifications_enabled: bool,

    active_tab: NavTab,
    show_right_drawer: bool,
    show_plus_menu: bool,
    active_modal: Option<ActiveModal>,
    toast_message: Option<String>,

    profile: UserProfile,
    conversations: Vec<Conversation>,
    selected_conv_id: Option<String>,
    selected_bot_id: Option<String>,
    messages_by_conv: HashMap<String, Vec<ChatMessage>>,
    reactions_by_msg: HashMap<String, Vec<MessageReaction>>,
    members_by_group: HashMap<String, Vec<GroupMember>>,
    bots: Vec<(BotConfig, BotConnectionState)>,
    protocol_logs: VecDeque<ProtocolLogEntry>,
    search_results: Vec<ChatMessage>,
    group_tickets: HashMap<String, String>,

    onebot_server_running: bool,
    onebot_server_addr: Option<String>,
    reply_target: Option<ChatMessage>,

    // Inputs
    composer_input: Entity<TextInput>,
    search_input: Entity<TextInput>,
    modal_group_name: Entity<TextInput>,
    modal_ticket_input: Entity<TextInput>,
    modal_announcement_input: Entity<TextInput>,
    modal_nickname_input: Entity<TextInput>,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let theme_mode = ThemeMode::System;
        let system_appearance = window.appearance();
        let dark = theme_mode.is_dark(system_appearance);

        let selected_conv_id = snapshot.conversations.first().map(|c| c.id.clone());
        let selected_bot_id = snapshot.bots.first().map(|(b, _)| b.id.clone());

        let composer_input = cx.new(|cx| {
            TextInput::new(
                cx,
                "输入消息，支持 Markdown 与 @Bot（Enter 发送）...",
                InputVariant::BorderlessComposer,
                dark,
            )
        });
        let search_input = cx.new(|cx| TextInput::new(cx, "搜索", InputVariant::PillSearch, dark));
        let modal_group_name = cx.new(|cx| {
            TextInput::new(cx, "例如：AI 闲聊实验室", InputVariant::FormField, dark)
        });
        let modal_ticket_input = cx.new(|cx| {
            TextInput::new(cx, "粘贴 vela1:... 群邀请口令", InputVariant::FormField, dark)
        });
        let modal_announcement_input = cx.new(|cx| {
            TextInput::new(cx, "输入群公告内容...", InputVariant::FormField, dark)
        });
        let nickname_init = snapshot.profile.nickname.clone();
        let modal_nickname_input = cx.new(|cx| {
            let mut input = TextInput::new(cx, "你的显示昵称", InputVariant::FormField, dark);
            input.set_value(nickname_init, cx);
            input
        });
        let bot_name_input = cx.new(|cx| {
            let mut input = TextInput::new(cx, "Bot 名称（如 AstrBot）", InputVariant::FormField, dark);
            input.set_value("AstrBot", cx);
            input
        });
        let bot_ws_input = cx.new(|cx| {
            let mut input = TextInput::new(cx, "ws://127.0.0.1:6199/ws", InputVariant::FormField, dark);
            input.set_value("ws://127.0.0.1:6199/ws", cx);
            input
        });
        let bot_token_input = cx.new(|cx| {
            TextInput::new(cx, "Access Token（可选，留空表示无鉴权）", InputVariant::FormField, dark)
        });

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

        cx.subscribe(&composer_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.submit_composer(cx);
            } else {
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&search_input, |this, _, _: &TextInputEvent, cx| {
            this.run_message_search(cx);
        })
        .detach();

        cx.subscribe(&modal_group_name, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.confirm_create_group(cx);
            }
        })
        .detach();

        cx.subscribe(&modal_ticket_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.confirm_join_ticket(cx);
            }
        })
        .detach();

        cx.subscribe(&modal_announcement_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.confirm_save_announcement(cx);
            }
        })
        .detach();

        // Live follow OS Dark/Light appearance changes.
        let entity = cx.entity().downgrade();
        let appearance_sub = window.observe_window_appearance(move |window, cx| {
            let new_app = window.appearance();
            let _ = entity.update(cx, |this, cx| {
                this.system_appearance = new_app;
                this.sync_inputs_theme(cx);
                cx.notify();
            });
        });

        // Bridge backend Tokio UiEvents into GPUI UI state.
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
            _appearance_sub: appearance_sub,
            theme_mode,
            system_appearance,
            notifications_enabled: true,
            active_tab: NavTab::Chat,
            show_right_drawer: true,
            show_plus_menu: false,
            active_modal: None,
            toast_message: None,
            profile: snapshot.profile,
            conversations: snapshot.conversations,
            selected_conv_id,
            selected_bot_id,
            messages_by_conv: snapshot.messages_by_conv,
            reactions_by_msg,
            members_by_group: snapshot.members_by_group,
            bots: snapshot.bots,
            protocol_logs: VecDeque::with_capacity(200),
            search_results: Vec::new(),
            group_tickets,
            onebot_server_running: false,
            onebot_server_addr: None,
            reply_target: None,
            composer_input,
            search_input,
            modal_group_name,
            modal_ticket_input,
            modal_announcement_input,
            modal_nickname_input,
            bot_name_input,
            bot_ws_input,
            bot_token_input,
            bot_trigger_mode: BotTriggerMode::AllMessages,
        }
    }

    fn palette(&self) -> ThemePalette {
        ThemePalette::for_mode(self.theme_mode, self.system_appearance)
    }

    fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.theme_mode = mode;
        self.sync_inputs_theme(cx);
        cx.notify();
    }

    fn sync_inputs_theme(&self, cx: &mut Context<Self>) {
        let dark = self.theme_mode.is_dark(self.system_appearance);
        for input in [
            &self.composer_input,
            &self.search_input,
            &self.modal_group_name,
            &self.modal_ticket_input,
            &self.modal_announcement_input,
            &self.modal_nickname_input,
            &self.bot_name_input,
            &self.bot_ws_input,
            &self.bot_token_input,
        ] {
            input.update(cx, |i, cx| i.set_dark_mode(dark, cx));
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
                    self.selected_conv_id = Some(conv.id.clone());
                }
                self.conversations.sort_by(|a, b| {
                    b.pinned
                        .cmp(&a.pinned)
                        .then(b.last_message_at.cmp(&a.last_message_at))
                });
            }
            UiEvent::MessageAppended(msg) => {
                let is_incoming = msg.sender_id != self.profile.id;
                let conv_muted = self
                    .conversations
                    .iter()
                    .find(|c| c.id == msg.conversation_id)
                    .map(|c| c.muted)
                    .unwrap_or(false);
                let conv_title = self
                    .conversations
                    .iter()
                    .find(|c| c.id == msg.conversation_id)
                    .map(|c| c.title.clone())
                    .unwrap_or_else(|| "VelaChat".into());

                let entry = self
                    .messages_by_conv
                    .entry(msg.conversation_id.clone())
                    .or_default();
                if !entry.iter().any(|m| m.id == msg.id) {
                    if is_incoming && self.notifications_enabled && !conv_muted {
                        let preview = MessageSegment::plain_preview(&msg.segments);
                        send_native_notification(
                            format!("{} · {}", msg.sender_name, conv_title),
                            preview,
                        );
                    }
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
                let text = format!("{sender_name} 拍了拍 {target_name}");
                if self.notifications_enabled {
                    send_native_notification("VelaChat 戳一戳", text.clone());
                }
                self.toast_message = Some(text);
            }
            UiEvent::GroupMembersUpdated { group_id, members } => {
                self.members_by_group.insert(group_id, members);
            }
            UiEvent::GroupTicketGenerated { group_id, ticket } => {
                self.group_tickets.insert(group_id, ticket.clone());
                cx.write_to_clipboard(ClipboardItem::new_string(ticket));
                self.toast_message = Some("P2P 群联机已开启，邀请口令已复制到剪贴板".into());
            }
            UiEvent::MediaReady { .. } => {}
            UiEvent::OneBotServerStatus { running, bind_addr } => {
                self.onebot_server_running = running;
                self.onebot_server_addr = bind_addr.clone();
                if running {
                    if let Some(addr) = bind_addr {
                        self.toast_message = Some(format!("OneBot HTTP / 正向 WS 已启动: {addr}"));
                    }
                }
            }
            UiEvent::BotStatusChanged { bot_id, state } => {
                if let Some((_, st)) = self.bots.iter_mut().find(|(b, _)| b.id == bot_id) {
                    *st = state;
                }
            }
            UiEvent::BotConfigUpdated(cfg) => {
                if self.selected_bot_id.is_none() {
                    self.selected_bot_id = Some(cfg.id.clone());
                }
                if let Some((existing, _)) = self.bots.iter_mut().find(|(b, _)| b.id == cfg.id) {
                    *existing = cfg;
                } else {
                    self.bots.push((cfg, BotConnectionState::Disconnected));
                }
            }
            UiEvent::BotDeleted { bot_id } => {
                self.bots.retain(|(b, _)| b.id != bot_id);
                if self.selected_bot_id.as_deref() == Some(bot_id.as_str()) {
                    self.selected_bot_id = self.bots.first().map(|(b, _)| b.id.clone());
                }
            }
            UiEvent::ProtocolLog(entry) => {
                if self.protocol_logs.len() >= 200 {
                    self.protocol_logs.pop_front();
                }
                self.protocol_logs.push_back(entry);
            }
            UiEvent::ErrorNotice { message } => {
                self.toast_message = Some(message);
            }
        }
    }

    fn submit_composer(&mut self, cx: &mut Context<Self>) {
        let Some(conv_id) = self.selected_conv_id.clone() else {
            return;
        };
        let raw = self.composer_input.read(cx).value();
        let trimmed = raw.trim().to_string();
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

    fn run_message_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_input.read(cx).value().trim().to_string();
        if q.is_empty() {
            self.search_results.clear();
        } else {
            self.search_results = self.bridge.search_messages(&q, None, 20);
        }
        cx.notify();
    }

    fn confirm_create_group(&mut self, cx: &mut Context<Self>) {
        let title = self.modal_group_name.read(cx).value().trim().to_string();
        if title.is_empty() {
            return;
        }
        self.modal_group_name.update(cx, |i, cx| i.clear(cx));
        self.active_modal = None;
        self.bridge.send(AppCommand::CreateGroup {
            title,
            bot_ids: vec![],
        });
        self.toast_message = Some("群聊已创建".into());
        cx.notify();
    }

    fn confirm_join_ticket(&mut self, cx: &mut Context<Self>) {
        let ticket = self.modal_ticket_input.read(cx).value().trim().to_string();
        if ticket.is_empty() {
            return;
        }
        self.modal_ticket_input.update(cx, |i, cx| i.clear(cx));
        self.active_modal = None;
        self.bridge.send(AppCommand::JoinGroupByTicket { ticket });
        self.toast_message = Some("正在解析口令并连接 P2P 群聊...".into());
        cx.notify();
    }

    fn confirm_save_bot(&mut self, cx: &mut Context<Self>) {
        let name = self.bot_name_input.read(cx).value().trim().to_string();
        let ws_url = self.bot_ws_input.read(cx).value().trim().to_string();
        let token_raw = self.bot_token_input.read(cx).value().trim().to_string();
        if name.is_empty() || ws_url.is_empty() {
            self.toast_message = Some("请填写 Bot 名称和反向 WebSocket 地址".into());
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
        self.active_modal = None;
        self.bridge.send(AppCommand::UpsertBot(bot));
        self.toast_message = Some("已保存配置并尝试连接 AstrBot".into());
        cx.notify();
    }

    fn confirm_save_announcement(&mut self, cx: &mut Context<Self>) {
        let Some(gid) = self.selected_conv_id.clone() else {
            return;
        };
        let text = self
            .modal_announcement_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.active_modal = None;
        self.bridge.send(AppCommand::ApplyGovernance {
            group_id: gid,
            action: GovernanceAction::UpdateGroupInfo {
                title: None,
                announcement: Some(text),
            },
        });
        self.toast_message = Some("群公告已更新".into());
        cx.notify();
    }

    fn confirm_save_nickname(&mut self, cx: &mut Context<Self>) {
        let nick = self
            .modal_nickname_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if nick.is_empty() {
            return;
        }
        self.active_modal = None;
        self.bridge.send(AppCommand::UpdateProfile { nickname: nick });
        self.toast_message = Some("昵称已更新".into());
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

    fn select_conversation(&mut self, conv_id: String, cx: &mut Context<Self>) {
        self.selected_conv_id = Some(conv_id.clone());
        self.reply_target = None;
        self.show_plus_menu = false;
        if !self.messages_by_conv.contains_key(&conv_id) {
            let msgs = self.bridge.list_messages(&conv_id, 100);
            self.messages_by_conv.insert(conv_id.clone(), msgs);
        }
        if !self.members_by_group.contains_key(&conv_id) {
            let members = self.bridge.list_group_members(&conv_id);
            self.members_by_group.insert(conv_id.clone(), members);
        }
        for (mid, rxns) in self.bridge.list_reactions(&conv_id) {
            self.reactions_by_msg.insert(mid, rxns);
        }
        self.bridge.send(AppCommand::MarkConversationRead {
            conversation_id: conv_id,
        });
        cx.notify();
    }

    // ==================== COLUMN 1: 60PX MINIMAL SVG NAV RAIL ====================
    fn render_nav_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();
        let avatar_char = first_char(&self.profile.nickname);
        let has_unread = self.conversations.iter().any(|c| c.unread_count > 0);

        div()
            .w(px(60.))
            .flex_shrink_0()
            .h_full()
            .bg(p.rail_bg)
            .border_r_1()
            .border_color(p.border_subtle)
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .py(px(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    // Top circular avatar with green online indicator
                    .child(
                        div()
                            .relative()
                            .w(px(38.))
                            .h(px(38.))
                            .rounded_full()
                            .bg(p.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.show_plus_menu = false;
                                    this.active_modal = Some(ActiveModal::Profile);
                                    cx.notify();
                                }),
                            )
                            .child(avatar_char)
                            .child(
                                div()
                                    .absolute()
                                    .right(px(-1.))
                                    .bottom(px(-1.))
                                    .w(px(11.))
                                    .h(px(11.))
                                    .rounded_full()
                                    .bg(p.online_dot)
                                    .border_2()
                                    .border_color(p.rail_bg),
                            ),
                    )
                    // Primary 2 icon buttons: Chat & Bot Contacts
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .child(self.rail_icon_btn(
                                "icons/chat.svg",
                                self.active_tab == NavTab::Chat,
                                has_unread,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.active_tab = NavTab::Chat;
                                    this.show_plus_menu = false;
                                    cx.notify();
                                }),
                            ))
                            .child(self.rail_icon_btn(
                                "icons/bot.svg",
                                self.active_tab == NavTab::Bots,
                                false,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.active_tab = NavTab::Bots;
                                    this.show_plus_menu = false;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            // Bottom single unified Settings icon
            .child(self.rail_icon_btn(
                "icons/settings.svg",
                matches!(self.active_modal, Some(ActiveModal::Settings(_))),
                false,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.show_plus_menu = false;
                    this.active_modal = Some(ActiveModal::Settings(SettingsTab::Appearance));
                    cx.notify();
                }),
            ))
    }

    fn rail_icon_btn(
        &self,
        icon_path: &'static str,
        active: bool,
        dot: bool,
        on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let p = self.palette();
        div()
            .relative()
            .w(px(40.))
            .h(px(40.))
            .rounded(px(10.))
            .bg(if active { p.accent_soft } else { rgba(0x00000000) })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, on_click)
            .child(
                svg()
                    .path(icon_path)
                    .size(px(20.))
                    .text_color(if active { p.accent } else { p.text_secondary }),
            )
            .when(dot, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(6.))
                        .right(px(6.))
                        .w(px(8.))
                        .h(px(8.))
                        .rounded_full()
                        .bg(rgb(0xef4444)),
                )
            })
    }

    // ==================== COLUMN 2: 260PX CLEAN CONVERSATION LIST ====================
    fn render_conversation_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();
        let search_query = self.search_input.read(cx).value().trim().to_lowercase();

        let mut list = div().flex().flex_col().gap(px(2.)).p(px(8.));

        if !self.search_results.is_empty() {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(11.))
                    .text_color(p.accent_text)
                    .child(format!("消息搜索命中 ({})", self.search_results.len())),
            );
            for hit in self.search_results.iter().take(6) {
                let cid = hit.conversation_id.clone();
                let snippet = format!(
                    "{}: {}",
                    hit.sender_name,
                    MessageSegment::plain_preview(&hit.segments)
                );
                list = list.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .bg(p.input_bg)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                this.select_conversation(cid.clone(), cx);
                            }),
                        )
                        .overflow_hidden()
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .child(snippet),
                );
            }
            list = list.child(div().h(px(1.)).my(px(6.)).bg(p.border_subtle));
        }

        for conv in &self.conversations {
            if !search_query.is_empty()
                && !conv.title.to_lowercase().contains(&search_query)
                && !conv
                    .last_message_preview
                    .to_lowercase()
                    .contains(&search_query)
            {
                continue;
            }
            let is_selected = self.selected_conv_id.as_deref() == Some(conv.id.as_str());
            let conv_id = conv.id.clone();
            let preview = if conv.last_message_preview.is_empty() {
                "暂无消息".to_string()
            } else {
                conv.last_message_preview.clone()
            };
            let time_str = if conv.last_message_at > 0 {
                format_short_time(conv.last_message_at)
            } else {
                String::new()
            };

            list = list.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(10.))
                    .py(px(9.))
                    .rounded(px(10.))
                    .bg(if is_selected {
                        p.surface_active
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(|s| {
                        if is_selected {
                            s.bg(p.surface_active)
                        } else {
                            s.bg(p.surface_hover)
                        }
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.select_conversation(conv_id.clone(), cx);
                        }),
                    )
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .w(px(40.))
                            .h(px(40.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(avatar_color_for(&conv.id))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child(first_char(&conv.title)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.text_primary)
                                                    .child(conv.title.clone()),
                                            )
                                            .when(conv.group_mode == GroupMode::P2p, |el| {
                                                el.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(4.))
                                                        .py(px(0.5))
                                                        .rounded(px(4.))
                                                        .bg(p.accent_soft)
                                                        .text_size(px(9.))
                                                        .text_color(p.accent_text)
                                                        .child("P2P"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(10.5))
                                            .text_color(p.text_muted)
                                            .child(time_str),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .child(preview),
                                    )
                                    .when(conv.unread_count > 0, |el| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.5))
                                                .py(px(1.))
                                                .rounded_full()
                                                .bg(rgb(0xef4444))
                                                .text_size(px(10.))
                                                .text_color(rgb(0xffffff))
                                                .child(conv.unread_count.to_string()),
                                        )
                                    }),
                            ),
                    ),
            );
        }

        div()
            .relative()
            .w(px(260.))
            .flex_shrink_0()
            .h_full()
            .bg(p.sidebar_bg)
            .border_r_1()
            .border_color(p.border)
            .flex()
            .flex_col()
            // Single clean top bar: Pill Search + '+' button
            .child(
                div()
                    .h(px(56.))
                    .flex_shrink_0()
                    .px(px(12.))
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .bg(p.input_bg)
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                svg()
                                    .path("icons/search.svg")
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .text_color(p.text_muted),
                            )
                            .child(self.search_input.clone()),
                    )
                    .child(
                        div()
                            .w(px(32.))
                            .h(px(32.))
                            .flex_shrink_0()
                            .rounded(px(8.))
                            .bg(p.input_bg)
                            .hover(|s| s.bg(p.surface_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.show_plus_menu = !this.show_plus_menu;
                                    cx.notify();
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/plus.svg")
                                    .size(px(15.))
                                    .text_color(p.text_secondary),
                            ),
                    ),
            )
            // Scrollable conversations
            .child(
                div()
                    .id("conv-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
            // Dropdown menu anchored under '+'
            .when(self.show_plus_menu, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(50.))
                        .right(px(12.))
                        .w(px(172.))
                        .py(px(6.))
                        .rounded(px(12.))
                        .bg(p.modal_bg)
                        .border_1()
                        .border_color(p.border)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .child(self.plus_menu_item(
                            "icons/users.svg",
                            "创建群聊",
                            p.text_primary,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.show_plus_menu = false;
                                this.active_modal = Some(ActiveModal::CreateGroup);
                                cx.notify();
                            }),
                        ))
                        .child(self.plus_menu_item(
                            "icons/link.svg",
                            "口令加入 P2P 群",
                            p.text_primary,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.show_plus_menu = false;
                                this.active_modal = Some(ActiveModal::JoinTicket);
                                cx.notify();
                            }),
                        ))
                        .child(div().h(px(1.)).my(px(4.)).bg(p.border_subtle))
                        .child(self.plus_menu_item(
                            "icons/bot.svg",
                            "接入 AstrBot",
                            p.accent_text,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.show_plus_menu = false;
                                this.active_modal = Some(ActiveModal::AddBot);
                                cx.notify();
                            }),
                        )),
                )
            })
    }

    fn plus_menu_item(
        &self,
        icon: &'static str,
        label: &'static str,
        color: gpui::Rgba,
        on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let p = self.palette();
        div()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .hover(|s| s.bg(p.surface_hover))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, on_click)
            .flex()
            .items_center()
            .gap(px(9.))
            .child(svg().path(icon).size(px(14.)).text_color(color))
            .child(div().text_size(px(12.5)).text_color(color).child(label))
    }

    // ==================== COLUMN 3: MAIN CHAT AREA (STRICT ZERO-OVERFLOW) ====================
    fn render_chat_main(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();
        let selected_conv = self
            .selected_conv_id
            .as_deref()
            .and_then(|id| self.conversations.iter().find(|c| c.id == id));

        let Some(conv) = selected_conv else {
            return div()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(p.canvas_bg)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(p.text_muted)
                .child("选择会话，或点击左上角 + 创建群聊 / 接入 AstrBot")
                .into_any_element();
        };

        let conv_id = conv.id.clone();
        let is_group = conv.kind == ConversationKind::Group;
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
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(20.))
            .py(px(16.));

        if messages.is_empty() {
            msg_list = msg_list.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .py(px(24.))
                    .child(
                        div()
                            .max_w(px(460.))
                            .px(px(16.))
                            .py(px(12.))
                            .rounded(px(12.))
                            .bg(p.surface_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .text_size(px(12.5))
                            .text_color(p.text_secondary)
                            .child("还没有消息。点击左上角「+ → 接入 AstrBot」连接你的机器人，然后点击右侧「+ 拉入 Bot」即可开始群聊。"),
                    ),
            );
        }

        for msg in &messages {
            let is_me = msg.sender_id == self.profile.id;
            let is_bot = msg.sender_kind == SenderKind::Bot;
            let time_str = format_short_time(msg.timestamp);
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
                p.surface_hover
            } else if is_me {
                p.bubble_self_bg
            } else {
                p.bubble_peer_bg
            };
            let bubble_fg = if msg.status == MessageStatus::Recalled {
                p.text_muted
            } else if is_me {
                p.bubble_self_text
            } else {
                p.text_primary
            };

            let body_el = if msg.status == MessageStatus::Recalled {
                div()
                    .text_size(px(12.))
                    .text_color(p.text_muted)
                    .child("消息已撤回")
                    .into_any_element()
            } else {
                self.render_message_segments(&msg.segments, is_me)
                    .into_any_element()
            };

            let avatar = div()
                .w(px(34.))
                .h(px(34.))
                .flex_shrink_0()
                .rounded_full()
                .bg(avatar_color_for(&msg.sender_id))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0xffffff))
                .child(first_char(&msg.sender_name));

            let bubble = div()
                .max_w(px(500.))
                .min_w_0()
                .overflow_hidden()
                .px(px(13.))
                .py(px(9.))
                .rounded_tl(if is_me { px(12.) } else { px(4.) })
                .rounded_tr(if is_me { px(4.) } else { px(12.) })
                .rounded_bl(px(12.))
                .rounded_br(px(12.))
                .bg(bubble_bg)
                .when(!is_me, |el| el.border_1().border_color(p.border_subtle))
                .text_size(px(13.5))
                .line_height(px(21.))
                .text_color(bubble_fg)
                .child(body_el);

            let content_col = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .when(is_me, |el| el.items_end())
                .when(!is_me, |el| el.items_start())
                .gap(px(4.))
                .when(!is_me && is_group, |el| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_secondary)
                                    .child(msg.sender_name.clone()),
                            )
                            .when(is_bot, |el2| {
                                el2.child(
                                    div()
                                        .px(px(5.))
                                        .py(px(0.5))
                                        .rounded(px(4.))
                                        .bg(p.accent_soft)
                                        .text_size(px(9.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.accent_text)
                                        .child("BOT"),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(p.text_muted)
                                    .child(time_str.clone()),
                            ),
                    )
                })
                .child(bubble)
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
                                .rounded_full()
                                .bg(p.surface_bg)
                                .border_1()
                                .border_color(p.border)
                                .text_size(px(10.5))
                                .text_color(p.text_secondary)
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
                            .text_size(px(10.5))
                            .text_color(p.text_muted)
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
                                            this.toast_message = Some("已复制消息内容".into());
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
                                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                                this.bridge.send(AppCommand::RecallMessage {
                                                    conversation_id: recall_conv_id.clone(),
                                                    message_id: recall_msg_id.clone(),
                                                });
                                                cx.notify();
                                            }),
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
                });

            let row = if is_me {
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .justify_end()
                    .gap(px(10.))
                    .child(content_col)
                    .child(avatar)
            } else {
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .child(avatar)
                    .child(content_col)
            };
            msg_list = msg_list.child(row);
        }

        // Quick @Bot pills in composer toolbar
        let mut mention_pills = div().flex().items_center().gap(px(6.));
        if is_group {
            for m in members.iter().filter(|m| m.kind == SenderKind::Bot) {
                let mention_str = format!("@{} ", m.nickname);
                mention_pills = mention_pills.child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .bg(p.accent_soft)
                        .text_size(px(11.))
                        .text_color(p.accent_text)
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
        }

        let has_composer_text = !self.composer_input.read(cx).value().trim().is_empty();

        let main_chat = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.canvas_bg)
            .overflow_hidden()
            .flex()
            .flex_col()
            // Top Header (56px)
            .child(
                div()
                    .h(px(56.))
                    .flex_shrink_0()
                    .px(px(20.))
                    .border_b_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(conv.title.clone()),
                            )
                            .when(is_group, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(12.))
                                        .text_color(p.text_muted)
                                        .child(format!("({})", members.len())),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.))
                                        .py(px(1.5))
                                        .rounded(px(5.))
                                        .bg(p.accent_soft)
                                        .text_size(px(10.5))
                                        .text_color(p.accent_text)
                                        .child(if conv.group_mode == GroupMode::P2p {
                                            "P2P 联机"
                                        } else {
                                            "本地群"
                                        }),
                                )
                            }),
                    )
                    .when(is_group, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .w(px(32.))
                                        .h(px(32.))
                                        .rounded(px(8.))
                                        .hover(|s| s.bg(p.surface_hover))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                                this.active_modal = Some(ActiveModal::P2pTicket);
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            svg()
                                                .path("icons/link.svg")
                                                .size(px(16.))
                                                .text_color(p.text_secondary),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(32.))
                                        .h(px(32.))
                                        .rounded(px(8.))
                                        .hover(|s| s.bg(p.surface_hover))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                                this.show_right_drawer = !this.show_right_drawer;
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            svg()
                                                .path("icons/more.svg")
                                                .size(px(17.))
                                                .text_color(p.text_secondary),
                                        ),
                                ),
                        )
                    }),
            )
            // Scrollable Message Stream
            .child(
                div()
                    .id("chat-msg-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w_0()
                    .overflow_y_scroll()
                    .child(msg_list),
            )
            // Classic Modern QQ 156px Composer Panel
            .child(
                div()
                    .h(px(156.))
                    .flex_shrink_0()
                    .w_full()
                    .min_w_0()
                    .px(px(16.))
                    .pt(px(8.))
                    .pb(px(12.))
                    .border_t_1()
                    .border_color(p.border)
                    .bg(p.canvas_bg)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    // Optional active reply quote bar
                    .when_some(self.reply_target.clone(), |el, target| {
                        el.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.surface_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(format!(
                                            "回复 {}: {}",
                                            target.sender_name,
                                            MessageSegment::plain_preview(&target.segments)
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .cursor_pointer()
                                        .text_color(p.text_muted)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                                this.reply_target = None;
                                                cx.notify();
                                            }),
                                        )
                                        .child("✕"),
                                ),
                        )
                    })
                    // Composer Toolbar
                    .child(
                        div()
                            .h(px(30.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .w(px(28.))
                                            .h(px(28.))
                                            .rounded(px(6.))
                                            .hover(|s| s.bg(p.surface_hover))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                                    this.pick_and_send_file(cx);
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path("icons/image.svg")
                                                    .size(px(16.))
                                                    .text_color(p.text_secondary),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w(px(28.))
                                            .h(px(28.))
                                            .rounded(px(6.))
                                            .hover(|s| s.bg(p.surface_hover))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                                    this.pick_and_send_file(cx);
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path("icons/folder.svg")
                                                    .size(px(16.))
                                                    .text_color(p.text_secondary),
                                            ),
                                    )
                                    .child(mention_pills),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_muted)
                                    .child("支持 Markdown · Enter 发送"),
                            ),
                    )
                    // Spacious borderless composer input
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .child(self.composer_input.clone()),
                    )
                    // Bottom-right classic QQ blue Send button
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .child(
                                div()
                                    .px(px(20.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(p.accent)
                                    .opacity(if has_composer_text { 1.0 } else { 0.45 })
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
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
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .child(main_chat)
            .when(self.show_right_drawer && is_group, |el| {
                el.child(self.render_group_drawer(conv, &members, cx))
            })
            .into_any_element()
    }

    fn render_message_segments(&self, segments: &[MessageSegment], is_me: bool) -> impl IntoElement {
        let p = self.palette();
        let mut container = div().w_full().min_w_0().flex().flex_col().gap(px(5.));
        for seg in segments {
            match seg {
                MessageSegment::Text { text } => {
                    container = container.child(render_markdown(text, &p, is_me));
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
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if is_me { rgb(0xdbeafe) } else { p.accent_text })
                            .child(label),
                    );
                }
                MessageSegment::Reply { numeric_id, .. } => {
                    container = container.child(
                        div()
                            .px(px(9.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(if is_me { rgba(0xffffff24) } else { p.quote_bg })
                            .border_l_2()
                            .border_color(if is_me { rgb(0xffffff) } else { p.accent })
                            .text_size(px(11.5))
                            .text_color(if is_me {
                                rgba(0xffffffdd)
                            } else {
                                p.text_secondary
                            })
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
                                .rounded(px(8.)),
                        );
                    } else {
                        let label = filename
                            .as_deref()
                            .or(url.as_deref())
                            .or(blob_hash.as_deref())
                            .unwrap_or("image");
                        container = container.child(
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(p.input_bg)
                                .text_size(px(12.))
                                .text_color(p.accent_text)
                                .child(format!("[图片] {label}")),
                        );
                    }
                }
                MessageSegment::Forward { nodes } => {
                    let mut card = div()
                        .p(px(9.))
                        .rounded(px(8.))
                        .bg(if is_me { rgba(0xffffff20) } else { p.quote_bg })
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("合并转发聊天记录 ({} 条)", nodes.len())),
                        );
                    for node in nodes.iter().take(4) {
                        card = card.child(div().text_size(px(11.5)).child(format!(
                            "{}: {}",
                            node.sender_name,
                            MessageSegment::plain_preview(&node.content)
                        )));
                    }
                    container = container.child(card);
                }
                MessageSegment::File { filename, size, .. } => {
                    container = container.child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(if is_me { rgba(0xffffff24) } else { p.quote_bg })
                            .text_size(px(12.))
                            .child(format!("[文件] {filename} ({size} B)")),
                    );
                }
                other => {
                    container = container.child(
                        div()
                            .text_size(px(12.))
                            .child(MessageSegment::plain_preview(std::slice::from_ref(other))),
                    );
                }
            }
        }
        container
    }

    // ==================== COLUMN 4: CLEAN 224PX GROUP DRAWER ====================
    fn render_group_drawer(
        &self,
        conv: &Conversation,
        members: &[GroupMember],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette();
        let group_id = conv.id.clone();
        let gid_pin = group_id.clone();
        let gid_export = group_id.clone();
        let next_pinned = !conv.pinned;
        let ann_text = if conv.announcement.is_empty() {
            "暂无群公告，点击右上角编辑。".to_string()
        } else {
            conv.announcement.clone()
        };
        let ann_init = conv.announcement.clone();

        let mut member_list = div().flex().flex_col().gap(px(3.));
        for m in members {
            let is_bot = m.kind == SenderKind::Bot;
            let is_owner = m.role == MemberRole::Owner;
            let gid_poke = group_id.clone();
            let gid_ban = group_id.clone();
            let gid_rm = group_id.clone();
            let uid_poke = m.user_id.clone();
            let uid_ban = m.user_id.clone();
            let uid_rm = m.user_id.clone();

            member_list = member_list.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(6.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .hover(|s| s.bg(p.surface_hover))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                div()
                                    .w(px(26.))
                                    .h(px(26.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(avatar_color_for(&m.user_id))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .child(first_char(&m.nickname)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(12.))
                                    .text_color(p.text_primary)
                                    .child(m.nickname.clone()),
                            )
                            .when(is_owner, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(4.))
                                        .rounded(px(3.))
                                        .bg(p.owner_badge_bg)
                                        .text_size(px(9.))
                                        .text_color(p.owner_badge_text)
                                        .child("群主"),
                                )
                            })
                            .when(is_bot, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(4.))
                                        .rounded(px(3.))
                                        .bg(p.accent_soft)
                                        .text_size(px(9.))
                                        .text_color(p.accent_text)
                                        .child("BOT"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(p.text_muted)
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
                                        .text_color(rgb(0xd97706))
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
                                        .text_color(rgb(0xef4444))
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                                this.bridge.send(AppCommand::RemoveBotFromGroup {
                                                    group_id: gid_rm.clone(),
                                                    bot_id: uid_rm.clone(),
                                                });
                                            }),
                                        )
                                        .child("移出"),
                                )
                            }),
                    ),
            );
        }

        div()
            .w(px(224.))
            .flex_shrink_0()
            .h_full()
            .bg(p.sidebar_bg)
            .border_l_1()
            .border_color(p.border)
            .flex()
            .flex_col()
            // Group announcement block (clean, click "编辑" to open modal)
            .child(
                div()
                    .p(px(14.))
                    .border_b_1()
                    .border_color(p.border_subtle)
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
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child("群公告"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.accent_text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                            this.modal_announcement_input.update(cx, |i, cx| {
                                                i.set_value(ann_init.clone(), cx);
                                            });
                                            this.active_modal = Some(ActiveModal::EditAnnouncement);
                                            cx.notify();
                                        }),
                                    )
                                    .child("编辑"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(p.text_secondary)
                            .child(ann_text),
                    ),
            )
            // Members section
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(14.))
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
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(format!("群成员 ({})", members.len())),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.accent_text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.active_modal = Some(ActiveModal::InviteBot);
                                            cx.notify();
                                        }),
                                    )
                                    .child("+ 拉入 Bot"),
                            ),
                    )
                    .child(
                        div()
                            .id("drawer-members-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(member_list),
                    ),
            )
            // Bottom clean quick actions
            .child(
                div()
                    .p(px(12.))
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .w_full()
                            .py(px(7.))
                            .rounded(px(8.))
                            .bg(p.accent_soft)
                            .flex()
                            .justify_center()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.accent_text)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.active_modal = Some(ActiveModal::P2pTicket);
                                    cx.notify();
                                }),
                            )
                            .child(if conv.group_mode == GroupMode::P2p {
                                "复制 P2P 邀请口令"
                            } else {
                                "开启 P2P 群联机"
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(p.input_bg)
                                    .flex()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .text_color(p.text_secondary)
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
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(p.input_bg)
                                    .flex()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .text_color(p.text_secondary)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                            if let Some(md) =
                                                this.bridge.export_conversation_markdown(&gid_export)
                                            {
                                                cx.write_to_clipboard(ClipboardItem::new_string(md));
                                                this.toast_message =
                                                    Some("已导出本群 Markdown 记录到剪贴板".into());
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("导出记录"),
                            ),
                    ),
            )
    }

    // ==================== VIEW B: 2-PANE BOT CONTACTS HUB ====================
    fn render_bot_contacts_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();
        let mut bot_list = div().flex().flex_col().gap(px(3.)).p(px(8.));

        for (bot, state) in &self.bots {
            let active = self.selected_bot_id.as_deref() == Some(bot.id.as_str());
            let bid = bot.id.clone();
            let (dot_color, sub_label): (u32, &'static str) = match state {
                BotConnectionState::Connected => (0x10b981, "反向 WS 已连接"),
                BotConnectionState::Connecting => (0xf59e0b, "连接中..."),
                BotConnectionState::Disconnected => (0x9ca3af, "未连接"),
                BotConnectionState::Error(_) => (0xef4444, "连接异常"),
            };

            bot_list = bot_list.child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(9.))
                    .rounded(px(10.))
                    .bg(if active {
                        p.surface_active
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(|s| {
                        if active {
                            s.bg(p.surface_active)
                        } else {
                            s.bg(p.surface_hover)
                        }
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.selected_bot_id = Some(bid.clone());
                            cx.notify();
                        }),
                    )
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .relative()
                            .w(px(38.))
                            .h(px(38.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(avatar_color_for(&bot.id))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child(first_char(&bot.name))
                            .child(
                                div()
                                    .absolute()
                                    .right(px(-1.))
                                    .bottom(px(-1.))
                                    .w(px(10.))
                                    .h(px(10.))
                                    .rounded_full()
                                    .bg(rgb(dot_color))
                                    .border_2()
                                    .border_color(p.sidebar_bg),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_primary)
                                    .child(bot.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_muted)
                                    .child(sub_label),
                            ),
                    ),
            );
        }

        let detail = if let Some((bot, state)) = self
            .selected_bot_id
            .as_deref()
            .and_then(|id| self.bots.iter().find(|(b, _)| b.id == id))
            .or_else(|| self.bots.first())
        {
            let status_text = match state {
                BotConnectionState::Connected => "在线".to_string(),
                BotConnectionState::Connecting => "连接中...".to_string(),
                BotConnectionState::Disconnected => "离线".to_string(),
                BotConnectionState::Error(e) => format!("错误: {e}"),
            };
            let bid_dm = bot.id.clone();
            let bid_toggle = bot.id.clone();
            let bid_del = bot.id.clone();
            let next_enabled = !bot.enabled;

            div()
                .w(px(440.))
                .p(px(24.))
                .rounded(px(16.))
                .bg(p.surface_bg)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .child(
                            div()
                                .w(px(58.))
                                .h(px(58.))
                                .rounded_full()
                                .bg(avatar_color_for(&bot.id))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(22.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .child(first_char(&bot.name)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(17.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(bot.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "OneBot ID: {}  ·  {}",
                                            bot.numeric_id, status_text
                                        )),
                                ),
                        ),
                )
                .child(
                    div()
                        .p(px(14.))
                        .rounded(px(12.))
                        .bg(p.canvas_bg)
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .child(div().text_color(p.text_muted).child("反向 WebSocket"))
                                .child(div().text_color(p.text_primary).child(bot.ws_url.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .child(div().text_color(p.text_muted).child("群触发策略"))
                                .child(div().text_color(p.text_primary).child(
                                    match bot.trigger_mode {
                                        BotTriggerMode::AllMessages => "接收全群消息",
                                        BotTriggerMode::MentionOnly => "仅 @Bot 触发",
                                        BotTriggerMode::Disabled => "已禁用",
                                    },
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .py(px(9.))
                                .rounded(px(10.))
                                .bg(p.accent)
                                .flex()
                                .justify_center()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0xffffff))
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
                                .child("发消息"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .py(px(9.))
                                .rounded(px(10.))
                                .bg(p.input_bg)
                                .flex()
                                .justify_center()
                                .text_size(px(12.5))
                                .text_color(p.text_primary)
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
                                .child(if bot.enabled { "断开连接" } else { "立即连接" }),
                        )
                        .child(
                            div()
                                .px(px(14.))
                                .py(px(9.))
                                .rounded(px(10.))
                                .bg(p.input_bg)
                                .text_size(px(12.5))
                                .text_color(rgb(0xef4444))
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
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(p.text_secondary)
                        .child("还没有接入任何 Bot 实例"),
                )
                .child(
                    div()
                        .px(px(18.))
                        .py(px(8.))
                        .rounded(px(10.))
                        .bg(p.accent)
                        .text_size(px(12.5))
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.active_modal = Some(ActiveModal::AddBot);
                                cx.notify();
                            }),
                        )
                        .child("+ 接入 AstrBot"),
                )
                .into_any_element()
        };

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(
                div()
                    .w(px(260.))
                    .flex_shrink_0()
                    .h_full()
                    .bg(p.sidebar_bg)
                    .border_r_1()
                    .border_color(p.border)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(56.))
                            .px(px(14.))
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child("Bot 联系人"),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded(px(8.))
                                    .bg(p.accent)
                                    .text_size(px(12.))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.active_modal = Some(ActiveModal::AddBot);
                                            cx.notify();
                                        }),
                                    )
                                    .child("+ 接入"),
                            ),
                    )
                    .child(
                        div()
                            .id("bot-list-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(bot_list),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(p.canvas_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .child(detail),
            )
            .into_any_element()
    }

    // ==================== CENTERED MODALS (CREATE / JOIN / BOT / SETTINGS) ====================
    fn render_modal(&self, modal: ActiveModal, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();
        let (title, width, body): (&'static str, f32, AnyElement) = match modal {
            ActiveModal::CreateGroup => (
                "创建群聊",
                400.,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(modal_label("群聊名称", p))
                    .child(self.modal_group_name.clone())
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(6.))
                            .child(self.btn_secondary("取消", cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })))
                            .child(self.btn_primary("创建", cx.listener(|this, _, _, cx| {
                                this.confirm_create_group(cx);
                            }))),
                    )
                    .into_any_element(),
            ),
            ActiveModal::JoinTicket => (
                "通过口令加入 P2P 群",
                440.,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child("粘贴好友分享的 vela1:... 邀请口令，无需注册即可直连入群并同步历史记录。"),
                    )
                    .child(self.modal_ticket_input.clone())
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(6.))
                            .child(self.btn_secondary("取消", cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })))
                            .child(self.btn_primary("立即加入", cx.listener(|this, _, _, cx| {
                                this.confirm_join_ticket(cx);
                            }))),
                    )
                    .into_any_element(),
            ),
            ActiveModal::AddBot => (
                "接入 AstrBot（OneBot v11）",
                440.,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(modal_label("Bot 显示名称", p))
                    .child(self.bot_name_input.clone())
                    .child(modal_label("反向 WebSocket 地址（AstrBot 默认 6199）", p))
                    .child(self.bot_ws_input.clone())
                    .child(modal_label("Access Token（可选）", p))
                    .child(self.bot_token_input.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt(px(2.))
                            .child(modal_label("群聊触发策略", p))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(p.accent_soft)
                                    .text_size(px(11.5))
                                    .text_color(p.accent_text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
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
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(8.))
                            .child(self.btn_secondary("取消", cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })))
                            .child(self.btn_primary("保存并连接", cx.listener(|this, _, _, cx| {
                                this.confirm_save_bot(cx);
                            }))),
                    )
                    .into_any_element(),
            ),
            ActiveModal::P2pTicket => {
                let gid = self.selected_conv_id.clone().unwrap_or_default();
                let ticket = self.group_tickets.get(&gid).cloned();
                let gid_up = gid.clone();
                let gid_sync = gid.clone();
                let ticket_copy = ticket.clone();
                (
                    "P2P 群联机与邀请口令",
                    460.,
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .child("无需中心服务器。复制口令发给好友，好友点击左上角「+ → 口令加入 P2P 群」即可一起聊天与 @AstrBot。"),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .p(px(10.))
                                .rounded(px(8.))
                                .bg(p.input_bg)
                                .text_size(px(11.5))
                                .text_color(p.text_primary)
                                .overflow_hidden()
                                .child(
                                    ticket
                                        .clone()
                                        .unwrap_or_else(|| "尚未开启 P2P 联机，点击下方按钮生成邀请口令。".into()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pt(px(4.))
                                .child(self.btn_secondary(
                                    "同步群历史",
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge.send(AppCommand::SyncGroupHistory {
                                            group_id: gid_sync.clone(),
                                        });
                                        this.toast_message = Some("已发起增量历史同步".into());
                                        cx.notify();
                                    }),
                                ))
                                .child(self.btn_primary(
                                    if ticket.is_some() {
                                        "复制口令"
                                    } else {
                                        "开启联机并生成口令"
                                    },
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(t) = ticket_copy.clone() {
                                            cx.write_to_clipboard(ClipboardItem::new_string(t));
                                            this.toast_message = Some("群邀请口令已复制到剪贴板".into());
                                            this.active_modal = None;
                                        } else {
                                            this.bridge.send(AppCommand::UpgradeGroupToP2p {
                                                group_id: gid_up.clone(),
                                            });
                                        }
                                        cx.notify();
                                    }),
                                )),
                        )
                        .into_any_element(),
                )
            }
            ActiveModal::EditAnnouncement => (
                "编辑群公告",
                420.,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.modal_announcement_input.clone())
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(self.btn_secondary("取消", cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })))
                            .child(self.btn_primary("发布公告", cx.listener(|this, _, _, cx| {
                                this.confirm_save_announcement(cx);
                            }))),
                    )
                    .into_any_element(),
            ),
            ActiveModal::InviteBot => {
                let gid = self.selected_conv_id.clone().unwrap_or_default();
                let mut rows = div().flex().flex_col().gap(px(8.));
                if self.bots.is_empty() {
                    rows = rows.child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child("暂无已配置 Bot，请先通过左上角「+ → 接入 AstrBot」添加。"),
                    );
                } else {
                    for (bot, _) in &self.bots {
                        let gid_add = gid.clone();
                        let bid = bot.id.clone();
                        rows = rows.child(
                            div()
                                .p(px(10.))
                                .rounded(px(10.))
                                .bg(p.input_bg)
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
                                                .w(px(30.))
                                                .h(px(30.))
                                                .rounded_full()
                                                .bg(avatar_color_for(&bot.id))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(12.))
                                                .text_color(rgb(0xffffff))
                                                .child(first_char(&bot.name)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(p.text_primary)
                                                .child(bot.name.clone()),
                                        ),
                                )
                                .child(self.btn_primary(
                                    "拉入",
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge.send(AppCommand::AddBotToGroup {
                                            group_id: gid_add.clone(),
                                            bot_id: bid.clone(),
                                        });
                                        this.active_modal = None;
                                        this.toast_message = Some("已将 Bot 拉入当前群聊".into());
                                        cx.notify();
                                    }),
                                )),
                        );
                    }
                }
                ("拉入 Bot 到当前群", 380., rows.into_any_element())
            }
            ActiveModal::Profile => {
                let id_str = self.profile.numeric_id.to_string();
                let node_short = self
                    .bridge
                    .node_id()
                    .map(|id| id.chars().take(16).collect::<String>())
                    .unwrap_or_else(|| "local-only".into());
                (
                    "个人名片",
                    380.,
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .w(px(48.))
                                        .h(px(48.))
                                        .rounded_full()
                                        .bg(p.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(18.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xffffff))
                                        .child(first_char(&self.profile.nickname)),
                                )
                                .child(
                                    div()
                                        .child(
                                            div()
                                                .text_size(px(15.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.text_primary)
                                                .child(self.profile.nickname.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(p.text_muted)
                                                .child(format!(
                                                    "ID: {id_str}  ·  {}: {node_short}",
                                                    self.bridge.transport_kind()
                                                )),
                                        ),
                                ),
                        )
                        .child(modal_label("修改显示昵称", p))
                        .child(self.modal_nickname_input.clone())
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .pt(px(4.))
                                .child(self.btn_secondary(
                                    "复制数字 ID",
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            id_str.clone(),
                                        ));
                                        this.toast_message = Some("已复制数字 ID".into());
                                        cx.notify();
                                    }),
                                ))
                                .child(self.btn_primary(
                                    "保存昵称",
                                    cx.listener(|this, _, _, cx| {
                                        this.confirm_save_nickname(cx);
                                    }),
                                )),
                        )
                        .into_any_element(),
                )
            }
            ActiveModal::Settings(tab) => ("设置", 640., self.render_settings_body(tab, cx)),
        };

        div()
            .absolute()
            .inset_0()
            .bg(p.overlay_bg)
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(width))
                    .rounded(px(16.))
                    .bg(p.modal_bg)
                    .border_1()
                    .border_color(p.border)
                    .shadow_lg()
                    .overflow_hidden()
                    // Stop backdrop click-through when clicking inside card
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .px(px(18.))
                            .py(px(13.))
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .w(px(26.))
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .hover(|s| s.bg(p.surface_hover))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.active_modal = None;
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        svg()
                                            .path("icons/close.svg")
                                            .size(px(13.))
                                            .text_color(p.text_muted),
                                    ),
                            ),
                    )
                    .child(div().p(px(18.)).child(body)),
            )
    }

    fn render_settings_body(&self, tab: SettingsTab, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();
        let nav_tabs = [
            (SettingsTab::Appearance, "外观与通知"),
            (SettingsTab::OneBot, "OneBot 服务"),
            (SettingsTab::ProtocolDebug, "协议调试台"),
            (SettingsTab::IdentityAbout, "身份与关于"),
        ];

        let mut left = div().w(px(126.)).flex_shrink_0().flex().flex_col().gap(px(4.));
        for (t, label) in nav_tabs {
            let active = tab == t;
            left = left.child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(if active {
                        p.accent_soft
                    } else {
                        rgba(0x00000000)
                    })
                    .text_size(px(12.5))
                    .text_color(if active {
                        p.accent_text
                    } else {
                        p.text_secondary
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.active_modal = Some(ActiveModal::Settings(t));
                            cx.notify();
                        }),
                    )
                    .child(label),
            );
        }

        let right: AnyElement = match tab {
            SettingsTab::Appearance => div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child("主题模式（默认跟随系统）"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(self.theme_option_btn("跟随系统", ThemeMode::System, cx))
                                .child(self.theme_option_btn("浅色模式", ThemeMode::Light, cx))
                                .child(self.theme_option_btn("深色模式", ThemeMode::Dark, cx)),
                        ),
                )
                .child(
                    div()
                        .p(px(12.))
                        .rounded(px(10.))
                        .bg(p.input_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child("系统原生桌面通知"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .child("收到新消息或戳一戳时弹出系统通知提醒"),
                                ),
                        )
                        .child(self.btn_primary(
                            if self.notifications_enabled {
                                "已开启"
                            } else {
                                "已关闭"
                            },
                            cx.listener(|this, _, _, cx| {
                                this.notifications_enabled = !this.notifications_enabled;
                                cx.notify();
                            }),
                        )),
                )
                .into_any_element(),
            SettingsTab::OneBot => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .p(px(12.))
                        .rounded(px(10.))
                        .bg(p.input_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child("本地 HTTP / 正向 WS 服务"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .child(
                                            self.onebot_server_addr
                                                .clone()
                                                .unwrap_or_else(|| "127.0.0.1:5700（仅回环监听）".into()),
                                        ),
                                ),
                        )
                        .child(self.btn_primary(
                            if self.onebot_server_running {
                                "停止服务"
                            } else {
                                "启动服务"
                            },
                            cx.listener(|this, _, _, _| {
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
                        )),
                )
                .child(
                    div()
                        .p(px(12.))
                        .rounded(px(10.))
                        .bg(p.input_bg)
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .child(format!(
                            "本机回环媒体代理：{}（用于向本机 AstrBot 交付本地/P2P 图片）",
                            self.bridge.media_base_url()
                        )),
                )
                .into_any_element(),
            SettingsTab::ProtocolDebug => {
                let mut logs = div().flex().flex_col().gap(px(6.));
                if self.protocol_logs.is_empty() {
                    logs = logs.child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_muted)
                            .child("暂无 OneBot 协议通信日志。接入 AstrBot 后此处实时展示原始 JSON 帧。"),
                    );
                } else {
                    for entry in self.protocol_logs.iter().rev().take(40) {
                        let (tag, bg): (&'static str, u32) = match entry.direction {
                            ProtocolDirection::Outbound => ("OUT", 0x0099ff),
                            ProtocolDirection::Inbound => ("IN ", 0x16a34a),
                        };
                        logs = logs.child(
                            div()
                                .p(px(8.))
                                .rounded(px(8.))
                                .bg(p.input_bg)
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .px(px(5.))
                                                .rounded(px(4.))
                                                .bg(rgb(bg))
                                                .text_size(px(9.5))
                                                .text_color(rgb(0xffffff))
                                                .child(tag),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(p.text_muted)
                                                .child(format!(
                                                    "{} [{}]",
                                                    format_short_time(entry.timestamp),
                                                    entry.bot_id
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_secondary)
                                        .child(entry.payload.clone()),
                                ),
                        );
                    }
                }
                div()
                    .id("settings-proto-scroll")
                    .h(px(280.))
                    .overflow_y_scroll()
                    .child(logs)
                    .into_any_element()
            }
            SettingsTab::IdentityAbout => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .p(px(12.))
                        .rounded(px(10.))
                        .bg(p.input_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child("Ed25519 本地身份备份"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .child("导出密钥对 JSON 以便换机恢复身份"),
                                ),
                        )
                        .child(self.btn_primary(
                            "复制备份",
                            cx.listener(|this, _, _, cx| {
                                if let Some(bak) = this.bridge.export_identity_backup() {
                                    cx.write_to_clipboard(ClipboardItem::new_string(bak));
                                    this.toast_message =
                                        Some("身份备份 JSON 已复制到剪贴板，请妥善保管".into());
                                    cx.notify();
                                }
                            }),
                        )),
                )
                .child(
                    div()
                        .p(px(12.))
                        .rounded(px(10.))
                        .bg(p.input_bg)
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child("关于 VelaChat 与合规声明"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(18.))
                                .text_color(p.text_secondary)
                                .child("VelaChat 为纯本地开源桌面客户端与 OneBot v11 协议适配工具，不提供开发者托管的中心聊天服务器，不包含任何商业 IM 逆向代码；用户自行连接的第三方网络节点与大模型内容责任由使用者自行承担。"),
                        ),
                )
                .into_any_element(),
        };

        div()
            .flex()
            .gap(px(16.))
            .min_h(px(280.))
            .child(left)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(16.))
                    .border_l_1()
                    .border_color(p.border_subtle)
                    .child(right),
            )
            .into_any_element()
    }

    fn theme_option_btn(
        &self,
        label: &'static str,
        mode: ThemeMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette();
        let active = self.theme_mode == mode;
        div()
            .flex_1()
            .py(px(8.))
            .rounded(px(10.))
            .bg(if active { p.accent_soft } else { p.input_bg })
            .border_1()
            .border_color(if active { p.accent } else { rgba(0x00000000) })
            .flex()
            .justify_center()
            .text_size(px(12.))
            .text_color(if active { p.accent_text } else { p.text_primary })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.set_theme_mode(mode, cx);
                }),
            )
            .child(label)
    }

    fn btn_primary(
        &self,
        label: &'static str,
        on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let p = self.palette();
        div()
            .px(px(14.))
            .py(px(7.))
            .rounded(px(8.))
            .bg(p.accent)
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(0xffffff))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, on_click)
            .child(label)
    }

    fn btn_secondary(
        &self,
        label: &'static str,
        on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let p = self.palette();
        div()
            .px(px(14.))
            .py(px(7.))
            .rounded(px(8.))
            .bg(p.input_bg)
            .text_size(px(12.))
            .text_color(p.text_secondary)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, on_click)
            .child(label)
    }
}

impl Render for VelaApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();
        let body = match self.active_tab {
            NavTab::Chat => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .flex()
                .child(self.render_conversation_sidebar(cx))
                .child(self.render_chat_main(cx))
                .into_any_element(),
            NavTab::Bots => self.render_bot_contacts_view(cx),
        };

        div()
            .relative()
            .w_full()
            .h_full()
            .overflow_hidden()
            .bg(p.canvas_bg)
            .text_color(p.text_primary)
            .flex()
            .child(self.render_nav_rail(cx))
            .child(body)
            .when_some(self.active_modal, |el, modal| {
                el.child(self.render_modal(modal, cx))
            })
            .when_some(self.toast_message.clone(), |el, msg| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(18.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(16.))
                                .py(px(8.))
                                .rounded_full()
                                .bg(rgba(0x0f172ae6))
                                .text_size(px(12.))
                                .text_color(rgb(0xffffff))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.toast_message = None;
                                        cx.notify();
                                    }),
                                )
                                .child(format!("{msg}  ✕")),
                        ),
                )
            })
    }
}

fn modal_label(text: &'static str, p: ThemePalette) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .text_color(p.text_secondary)
        .child(SharedString::from(text))
}

fn first_char(s: &str) -> String {
    s.chars()
        .next()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "V".into())
}

fn format_short_time(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}
