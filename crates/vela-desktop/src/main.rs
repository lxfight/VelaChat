#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod assets;
mod bridge;
mod desktop_integration;
mod markdown;
mod text_input;
mod theme;

use gpui::{
    AppContext, Application, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions,
    actions, px, size,
};
use tracing_subscriber::EnvFilter;
use vela_core::CoreConfig;

use crate::app::VelaApp;
use crate::assets::VelaAssets;
use crate::bridge::CoreBridge;
use crate::desktop_integration::{DesktopTray, TrayAction, send_native_notification};
use crate::text_input::bind_text_input_keys;

actions!(vela_desktop, [QuitApp]);

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();

    let (bridge, snapshot) =
        CoreBridge::start(CoreConfig::default_desktop()).expect("failed to start VelaCore");

    Application::new().with_assets(VelaAssets).run(move |cx| {
        bind_text_input_keys(cx);
        cx.on_action(|_: &QuitApp, cx| cx.quit());
        cx.bind_keys([
            KeyBinding::new("cmd-q", QuitApp, None),
            KeyBinding::new("alt-f4", QuitApp, None),
        ]);

        let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("VelaChat".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| cx.new(|cx| VelaApp::new(bridge, snapshot, window, cx)),
            )
            .expect("failed to open VelaChat window");

        let _ = window.update(cx, |_, _, cx| {
            cx.activate(true);
        });

        match DesktopTray::create() {
            Ok(tray) => {
                let rx = tray.receiver();
                cx.spawn(async move |cx| {
                    let _keep_alive = tray;
                    while let Ok(action) = rx.recv().await {
                        match action {
                            TrayAction::ShowWindow => {
                                let _ = cx.update(|cx| {
                                    cx.activate(true);
                                    let _ = window.update(cx, |_, win, _| {
                                        win.activate_window();
                                    });
                                });
                            }
                            TrayAction::TestNotification => {
                                send_native_notification(
                                    "VelaChat 桌面通知",
                                    "系统托盘与原生通知工作正常！",
                                );
                            }
                            TrayAction::Quit => {
                                let _ = cx.update(|cx| cx.quit());
                                break;
                            }
                        }
                    }
                })
                .detach();
            }
            Err(err) => {
                tracing::warn!("failed to initialize system tray: {err}");
            }
        }
    });
}
