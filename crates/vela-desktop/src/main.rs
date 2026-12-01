mod app;
mod bridge;
mod text_input;

use gpui::{AppContext, Application, Bounds, KeyBinding, WindowBounds, WindowOptions, actions, px, size};
use tracing_subscriber::EnvFilter;
use vela_core::CoreConfig;

use crate::app::VelaApp;
use crate::bridge::CoreBridge;
use crate::text_input::bind_text_input_keys;

actions!(vela_desktop, [QuitApp]);

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();

    let (bridge, snapshot) =
        CoreBridge::start(CoreConfig::default_desktop()).expect("failed to start VelaCore");

    Application::new().run(move |cx| {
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
                    ..Default::default()
                },
                move |_, cx| cx.new(|cx| VelaApp::new(bridge, snapshot, cx)),
            )
            .expect("failed to open VelaChat window");

        let _ = window.update(cx, |_, _, cx| {
            cx.activate(true);
        });
    });
}
