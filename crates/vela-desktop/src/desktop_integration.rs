use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    TestNotification,
    Quit,
}

pub struct DesktopTray {
    _tray: TrayIcon,
    events_rx: async_channel::Receiver<TrayAction>,
}

impl DesktopTray {
    /// Creates the native OS system tray icon and menu on the UI thread.
    pub fn create() -> anyhow::Result<Self> {
        let menu = Menu::new();
        let show_item = MenuItem::with_id("vela_show", "打开 VelaChat 主窗口", true, None);
        let notify_item = MenuItem::with_id("vela_test_notify", "测试系统桌面通知", true, None);
        let sep = PredefinedMenuItem::separator();
        let quit_item = MenuItem::with_id("vela_quit", "退出 VelaChat", true, None);

        menu.append(&show_item)?;
        menu.append(&notify_item)?;
        menu.append(&sep)?;
        menu.append(&quit_item)?;

        let icon = build_vela_tray_icon()?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("VelaChat - P2P & OneBot v11 IM")
            .with_icon(icon)
            .build()?;

        let (tx, rx) = async_channel::unbounded::<TrayAction>();

        // Forward tray menu clicks into our GPUI async channel without blocking the UI thread.
        let tx_menu = tx.clone();
        std::thread::Builder::new()
            .name("vela-tray-menu-listener".into())
            .spawn(move || {
                let menu_rx = MenuEvent::receiver();
                while let Ok(ev) = menu_rx.recv() {
                    let action = match ev.id.0.as_str() {
                        "vela_show" => Some(TrayAction::ShowWindow),
                        "vela_test_notify" => Some(TrayAction::TestNotification),
                        "vela_quit" => Some(TrayAction::Quit),
                        _ => None,
                    };
                    if let Some(act) = action {
                        if tx_menu.send_blocking(act).is_err() {
                            break;
                        }
                    }
                }
            })?;

        // Forward direct tray icon left-clicks / double-clicks to restore the main window.
        std::thread::Builder::new()
            .name("vela-tray-click-listener".into())
            .spawn(move || {
                let tray_rx = TrayIconEvent::receiver();
                while let Ok(ev) = tray_rx.recv() {
                    let should_show = matches!(
                        ev,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } | TrayIconEvent::DoubleClick {
                            button: MouseButton::Left,
                            ..
                        }
                    );
                    if should_show && tx.send_blocking(TrayAction::ShowWindow).is_err() {
                        break;
                    }
                }
            })?;

        Ok(Self {
            _tray: tray,
            events_rx: rx,
        })
    }

    pub fn receiver(&self) -> async_channel::Receiver<TrayAction> {
        self.events_rx.clone()
    }
}

/// Fires a native OS desktop notification asynchronously on a detached thread so GPUI never blocks.
pub fn send_native_notification(title: impl Into<String>, body: impl Into<String>) {
    let title = title.into();
    let body = body.into();
    std::thread::spawn(move || {
        let res = notify_rust::Notification::new()
            .appname("VelaChat")
            .summary(&title)
            .body(&body)
            .show();
        if let Err(err) = res {
            tracing::debug!("desktop notification failed: {err}");
        }
    });
}

/// Procedurally generates a crisp 32x32 RGBA rounded-square VelaChat indigo/sky icon.
fn build_vela_tray_icon() -> anyhow::Result<Icon> {
    const W: usize = 32;
    const H: usize = 32;
    let mut rgba = vec![0u8; W * H * 4];

    for y in 0..H {
        for x in 0..W {
            let idx = (y * W + x) * 4;
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Rounded square background (radius 7px)
            let cx = (fx - 16.0).abs();
            let cy = (fy - 16.0).abs();
            let r = 7.0;
            let bx = (cx - (15.0 - r)).max(0.0);
            let by = (cy - (15.0 - r)).max(0.0);
            let inside_bg = (bx * bx + by * by) <= r * r;

            if !inside_bg {
                continue;
            }

            // Indigo-to-sky gradient background
            let t = (fx + fy) / 64.0;
            let bg_r = (67.0 * (1.0 - t) + 14.0 * t) as u8;
            let bg_g = (56.0 * (1.0 - t) + 165.0 * t) as u8;
            let bg_b = (202.0 * (1.0 - t) + 233.0 * t) as u8;

            // Stylized crisp white "V" sail mark in center
            let dy = fy - 8.5;
            let in_v = if (0.0..=15.0).contains(&dy) {
                let left_x = 9.0 + dy * (7.0 / 15.0);
                let right_x = 23.0 - dy * (7.0 / 15.0);
                (fx - left_x).abs() < 2.2 || (fx - right_x).abs() < 2.2
            } else {
                false
            };

            if in_v {
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            } else {
                rgba[idx] = bg_r;
                rgba[idx + 1] = bg_g;
                rgba[idx + 2] = bg_b;
                rgba[idx + 3] = 255;
            }
        }
    }

    Ok(Icon::from_rgba(rgba, W as u32, H as u32)?)
}
