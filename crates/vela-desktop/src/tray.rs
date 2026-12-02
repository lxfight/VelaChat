use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use image::{Rgba, RgbaImage};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};
use vela_core::VelaCore;
use vela_protocol::{AppCommand, BotConnectionState, UserPresence};

const TRAY_ID: &str = "vela-tray";

const ID_HEADER: &str = "tray:header";
const ID_BOTS: &str = "tray:bots";
const ID_TOGGLE_WINDOW: &str = "tray:toggle_window";
const ID_MARK_ALL_READ: &str = "tray:mark_all_read";
const ID_PRESENCE_MENU: &str = "tray:presence_menu";
const ID_PRESENCE_ONLINE: &str = "tray:presence:online";
const ID_PRESENCE_BUSY: &str = "tray:presence:busy";
const ID_PRESENCE_AWAY: &str = "tray:presence:away";
const ID_TOGGLE_NOTIFY: &str = "tray:toggle_notify";
const ID_TOGGLE_CLOSE_TO_TRAY: &str = "tray:toggle_close_to_tray";
const ID_NAV_CHAT: &str = "tray:nav:chat";
const ID_NAV_BOTS: &str = "tray:nav:bots";
const ID_NAV_SETTINGS: &str = "tray:nav:settings";
const ID_CHECK_UPDATES: &str = "tray:check_updates";
const ID_QUIT: &str = "tray:quit";

pub struct TrayController {
    header_item: MenuItem<Wry>,
    bots_item: MenuItem<Wry>,
    toggle_window_item: MenuItem<Wry>,
    mark_all_read_item: MenuItem<Wry>,
    presence_online: CheckMenuItem<Wry>,
    presence_busy: CheckMenuItem<Wry>,
    presence_away: CheckMenuItem<Wry>,
    notify_toggle: CheckMenuItem<Wry>,
    close_to_tray_toggle: CheckMenuItem<Wry>,
    normal_icon: Option<Image<'static>>,
    unread_icon: Option<Image<'static>>,
    showing_unread_icon: AtomicBool,
}

impl TrayController {
    pub fn setup(app: &AppHandle, core: VelaCore) -> tauri::Result<Arc<Self>> {
        let header_item = MenuItem::with_id(app, ID_HEADER, "VelaChat", false, None::<&str>)?;
        let bots_item = MenuItem::with_id(app, ID_BOTS, "OneBot 端点：加载中...", false, None::<&str>)?;

        let sep1 = PredefinedMenuItem::separator(app)?;
        let toggle_window_item =
            MenuItem::with_id(app, ID_TOGGLE_WINDOW, "隐藏主窗口", true, None::<&str>)?;
        let mark_all_read_item =
            MenuItem::with_id(app, ID_MARK_ALL_READ, "全部标为已读", false, None::<&str>)?;

        let sep2 = PredefinedMenuItem::separator(app)?;
        let presence_online =
            CheckMenuItem::with_id(app, ID_PRESENCE_ONLINE, "在线", true, true, None::<&str>)?;
        let presence_busy =
            CheckMenuItem::with_id(app, ID_PRESENCE_BUSY, "忙碌", true, false, None::<&str>)?;
        let presence_away =
            CheckMenuItem::with_id(app, ID_PRESENCE_AWAY, "离开", true, false, None::<&str>)?;
        let presence_menu = Submenu::with_id_and_items(
            app,
            ID_PRESENCE_MENU,
            "在线状态",
            true,
            &[&presence_online, &presence_busy, &presence_away],
        )?;
        let notify_toggle = CheckMenuItem::with_id(
            app,
            ID_TOGGLE_NOTIFY,
            "开启桌面通知",
            true,
            true,
            None::<&str>,
        )?;
        let close_to_tray_toggle = CheckMenuItem::with_id(
            app,
            ID_TOGGLE_CLOSE_TO_TRAY,
            "关闭窗口最小化到托盘",
            true,
            true,
            None::<&str>,
        )?;

        let sep3 = PredefinedMenuItem::separator(app)?;
        let nav_chat = MenuItem::with_id(app, ID_NAV_CHAT, "打开消息列表", true, None::<&str>)?;
        let nav_bots = MenuItem::with_id(app, ID_NAV_BOTS, "打开 Bot 工作台", true, None::<&str>)?;
        let nav_settings =
            MenuItem::with_id(app, ID_NAV_SETTINGS, "系统设置...", true, None::<&str>)?;
        let check_updates_item =
            MenuItem::with_id(app, ID_CHECK_UPDATES, "检查更新...", true, None::<&str>)?;

        let sep4 = PredefinedMenuItem::separator(app)?;
        let quit_item =
            MenuItem::with_id(app, ID_QUIT, "退出 VelaChat", true, None::<&str>)?;

        let menu = Menu::with_items(
            app,
            &[
                &header_item,
                &bots_item,
                &sep1,
                &toggle_window_item,
                &mark_all_read_item,
                &sep2,
                &presence_menu,
                &notify_toggle,
                &close_to_tray_toggle,
                &sep3,
                &nav_chat,
                &nav_bots,
                &nav_settings,
                &check_updates_item,
                &sep4,
                &quit_item,
            ],
        )?;

        let normal_icon = app
            .default_window_icon()
            .map(|ic| Image::new_owned(ic.rgba().to_vec(), ic.width(), ic.height()));
        let unread_icon = normal_icon.as_ref().and_then(build_unread_badge_icon);

        let controller = Arc::new(Self {
            header_item,
            bots_item,
            toggle_window_item,
            mark_all_read_item,
            presence_online,
            presence_busy,
            presence_away,
            notify_toggle,
            close_to_tray_toggle,
            normal_icon: normal_icon.clone(),
            unread_icon,
            showing_unread_icon: AtomicBool::new(false),
        });

        let ctrl_menu = Arc::clone(&controller);
        let core_menu = core.clone();
        let ctrl_click = Arc::clone(&controller);
        let core_click = core.clone();

        let mut builder = TrayIconBuilder::with_id(TRAY_ID)
            .menu(&menu)
            .tooltip("VelaChat")
            .show_menu_on_left_click(false)
            .on_menu_event(move |app, event| {
                handle_menu_event(app, &core_menu, &ctrl_menu, event.id.as_ref());
            })
            .on_tray_icon_event(move |tray, event| {
                let app = tray.app_handle();
                match event {
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } => {
                        toggle_main_window(app);
                        ctrl_click.refresh_window_label(app);
                    }
                    TrayIconEvent::Click {
                        button: MouseButton::Right,
                        button_state: MouseButtonState::Down,
                        ..
                    } => {
                        // Sync window visibility & live stats right before native context menu pops up
                        ctrl_click.refresh(app, &core_click);
                    }
                    _ => {}
                }
            });

        if let Some(ic) = normal_icon {
            builder = builder.icon(ic);
        }
        let _ = builder.build(app)?;

        controller.refresh(app, &core);
        Ok(controller)
    }

    pub fn refresh_window_label(&self, app: &AppHandle) {
        let visible_and_active = is_main_window_shown(app);
        let label = if visible_and_active {
            "隐藏主窗口"
        } else {
            "显示主窗口"
        };
        let _ = self.toggle_window_item.set_text(label);
    }

    pub fn refresh(&self, app: &AppHandle, core: &VelaCore) {
        let profile = core.profile();
        let settings = core.load_settings().unwrap_or_default();
        let conversations = core.list_conversations().unwrap_or_default();
        let bots = core.list_bots().unwrap_or_default();

        // Compute unread counts: alert_unread excludes muted conversations (matches frontend badge)
        let alert_unread: u32 = conversations
            .iter()
            .filter(|c| !c.muted)
            .map(|c| c.unread_count)
            .sum();
        let total_unread: u32 = conversations.iter().map(|c| c.unread_count).sum();
        let has_any_unread =
            total_unread > 0 || conversations.iter().any(|c| c.has_mention);

        // Header line
        let header_text = if alert_unread > 0 {
            format!("VelaChat · {}（{} 条未读）", profile.nickname, alert_unread)
        } else if total_unread > 0 {
            format!("VelaChat · {}（{} 条静音未读）", profile.nickname, total_unread)
        } else {
            format!("VelaChat · {}", profile.nickname)
        };
        let _ = self.header_item.set_text(header_text);

        // OneBot endpoint summary line
        let total_bots = bots.len();
        let enabled_bots = bots.iter().filter(|(b, _)| b.enabled).count();
        let connected_bots = bots
            .iter()
            .filter(|(b, st)| b.enabled && matches!(st, BotConnectionState::Connected))
            .count();
        let error_bots = bots
            .iter()
            .filter(|(b, st)| b.enabled && matches!(st, BotConnectionState::Error { .. }))
            .count();

        let bots_text = if total_bots == 0 {
            "OneBot 端点：暂未配置".to_string()
        } else if enabled_bots == 0 {
            format!("OneBot 端点：{total_bots} 个已停用")
        } else if error_bots > 0 {
            format!("OneBot 端点：{connected_bots}/{enabled_bots} 在线 · ⚠ {error_bots} 个异常")
        } else {
            format!("OneBot 端点：{connected_bots}/{enabled_bots} 在线")
        };
        let _ = self.bots_item.set_text(&bots_text);

        // Window visibility label
        self.refresh_window_label(app);

        // Mark all read item
        if total_unread > 0 {
            let _ = self
                .mark_all_read_item
                .set_text(format!("全部标为已读 ({total_unread})"));
            let _ = self.mark_all_read_item.set_enabled(true);
        } else if has_any_unread {
            let _ = self.mark_all_read_item.set_text("全部标为已读");
            let _ = self.mark_all_read_item.set_enabled(true);
        } else {
            let _ = self.mark_all_read_item.set_text("全部标为已读");
            let _ = self.mark_all_read_item.set_enabled(false);
        }

        // Presence submenu checkmarks
        let _ = self
            .presence_online
            .set_checked(matches!(profile.presence, UserPresence::Online));
        let _ = self
            .presence_busy
            .set_checked(matches!(profile.presence, UserPresence::Busy));
        let _ = self
            .presence_away
            .set_checked(matches!(profile.presence, UserPresence::Away));

        // Quick settings checkmarks
        let _ = self.notify_toggle.set_checked(settings.notifications_enabled);
        let _ = self
            .close_to_tray_toggle
            .set_checked(settings.close_to_tray);

        // Dynamic tooltip & unread badge icon
        if let Some(tray) = app.tray_by_id(TRAY_ID) {
            let presence_label = match profile.presence {
                UserPresence::Online => "在线",
                UserPresence::Busy => "忙碌",
                UserPresence::Away => "离开",
            };
            let unread_part = if alert_unread > 0 {
                format!("未读消息: {alert_unread} 条")
            } else if total_unread > 0 {
                format!("静音未读: {total_unread} 条")
            } else {
                "暂无未读消息".to_string()
            };
            let tooltip = format!(
                "VelaChat · {} ({})\n{} | {}",
                profile.nickname, presence_label, unread_part, bots_text
            );
            let _ = tray.set_tooltip(Some(tooltip));

            let want_unread_icon = alert_unread > 0;
            let prev = self
                .showing_unread_icon
                .swap(want_unread_icon, Ordering::Relaxed);
            if prev != want_unread_icon {
                let target_icon = if want_unread_icon {
                    self.unread_icon.as_ref().or(self.normal_icon.as_ref())
                } else {
                    self.normal_icon.as_ref()
                };
                if let Some(ic) = target_icon {
                    let _ = tray.set_icon(Some(ic.clone()));
                }
            }
        }
    }
}

fn is_main_window_shown(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .map(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
        .unwrap_or(false)
}

pub fn show_and_focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn toggle_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        let minimized = win.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = win.hide();
        } else {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
}

fn handle_menu_event(app: &AppHandle, core: &VelaCore, ctrl: &Arc<TrayController>, id: &str) {
    match id {
        ID_TOGGLE_WINDOW => {
            toggle_main_window(app);
            ctrl.refresh_window_label(app);
        }
        ID_MARK_ALL_READ => {
            let core_c = core.clone();
            let app_c = app.clone();
            let ctrl_c = Arc::clone(ctrl);
            tauri::async_runtime::spawn(async move {
                if let Ok(convs) = core_c.list_conversations() {
                    for c in convs {
                        if c.unread_count > 0 || c.has_mention {
                            let _ = core_c
                                .dispatch(AppCommand::MarkConversationRead {
                                    conversation_id: c.id,
                                })
                                .await;
                        }
                    }
                }
                ctrl_c.refresh(&app_c, &core_c);
            });
        }
        ID_PRESENCE_ONLINE | ID_PRESENCE_BUSY | ID_PRESENCE_AWAY => {
            let next_presence = match id {
                ID_PRESENCE_BUSY => UserPresence::Busy,
                ID_PRESENCE_AWAY => UserPresence::Away,
                _ => UserPresence::Online,
            };
            let core_c = core.clone();
            let app_c = app.clone();
            let ctrl_c = Arc::clone(ctrl);
            tauri::async_runtime::spawn(async move {
                let me = core_c.profile();
                let _ = core_c
                    .update_profile(me.nickname, me.bio, next_presence, None)
                    .await;
                ctrl_c.refresh(&app_c, &core_c);
            });
        }
        ID_TOGGLE_NOTIFY => {
            let mut settings = core.load_settings().unwrap_or_default();
            settings.notifications_enabled = !settings.notifications_enabled;
            let _ = core.save_settings(settings);
            ctrl.refresh(app, core);
        }
        ID_TOGGLE_CLOSE_TO_TRAY => {
            let mut settings = core.load_settings().unwrap_or_default();
            settings.close_to_tray = !settings.close_to_tray;
            let _ = core.save_settings(settings);
            ctrl.refresh(app, core);
        }
        ID_NAV_CHAT => {
            show_and_focus_main_window(app);
            ctrl.refresh_window_label(app);
            let _ = app.emit("vela://tray-action", "chat");
        }
        ID_NAV_BOTS => {
            show_and_focus_main_window(app);
            ctrl.refresh_window_label(app);
            let _ = app.emit("vela://tray-action", "bots");
        }
        ID_NAV_SETTINGS => {
            show_and_focus_main_window(app);
            ctrl.refresh_window_label(app);
            let _ = app.emit("vela://tray-action", "settings");
        }
        ID_CHECK_UPDATES => {
            show_and_focus_main_window(app);
            ctrl.refresh_window_label(app);
            let _ = app.emit("vela://tray-action", "updates");
        }
        ID_QUIT => {
            app.exit(0);
        }
        _ => {}
    }
}

/// Synthesizes a crisp anti-aliased red notification badge dot on the top-right corner
/// of the application tray icon without needing any external asset files.
fn build_unread_badge_icon(base: &Image<'static>) -> Option<Image<'static>> {
    let w = base.width();
    let h = base.height();
    if w == 0 || h == 0 {
        return None;
    }
    let mut img = RgbaImage::from_raw(w, h, base.rgba().to_vec())?;
    let wf = w as f32;
    let hf = h as f32;
    let cx = wf * 0.76;
    let cy = hf * 0.24;
    let r_outer = wf.min(hf) * 0.235;
    let r_inner = wf.min(hf) * 0.175;

    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32 + 0.5) - cx;
            let dy = (y as f32 + 0.5) - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= r_outer + 1.0 {
                let outer_alpha = (r_outer + 0.6 - dist).clamp(0.0, 1.0);
                let inner_alpha = (r_inner + 0.5 - dist).clamp(0.0, 1.0);
                // White contrast ring blended with vivid #ef4444 red dot
                let ring = [255.0_f32, 255.0, 255.0];
                let red = [239.0_f32, 68.0, 68.0];
                let fg = [
                    ring[0] * (1.0 - inner_alpha) + red[0] * inner_alpha,
                    ring[1] * (1.0 - inner_alpha) + red[1] * inner_alpha,
                    ring[2] * (1.0 - inner_alpha) + red[2] * inner_alpha,
                ];
                let dst = img.get_pixel(x, y).0;
                let src_a = outer_alpha;
                let dst_a = dst[3] as f32 / 255.0;
                let out_a = src_a + dst_a * (1.0 - src_a);
                if out_a > 0.001 {
                    let blend = |f: f32, d: u8| -> u8 {
                        ((f * src_a + (d as f32) * dst_a * (1.0 - src_a)) / out_a)
                            .round()
                            .clamp(0.0, 255.0) as u8
                    };
                    img.put_pixel(
                        x,
                        y,
                        Rgba([
                            blend(fg[0], dst[0]),
                            blend(fg[1], dst[1]),
                            blend(fg[2], dst[2]),
                            (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                        ]),
                    );
                }
            }
        }
    }

    Some(Image::new_owned(img.into_raw(), w, h))
}
