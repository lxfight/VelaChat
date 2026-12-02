//! Native desktop notifications with do-not-disturb suppression and click-to-focus routing.

use tauri::{AppHandle, Manager};
#[cfg(target_os = "windows")]
use tauri::Emitter;
use vela_core::VelaCore;
use vela_protocol::UserPresence;

#[cfg(target_os = "windows")]
use crate::tray;

/// Returns whether a native OS notification should be shown for `conversation_id`.
/// Suppresses notifications when disabled, when user is `Busy` (DND), when the conversation
/// is muted, or when the main window is already visible and focused in the foreground.
pub fn should_notify(app: &AppHandle, core: &VelaCore, conversation_id: Option<&str>) -> bool {
    let settings = core.load_settings().unwrap_or_default();
    if !settings.notifications_enabled {
        return false;
    }
    if matches!(core.profile().presence, UserPresence::Busy) {
        return false;
    }
    if let Some(cid) = conversation_id
        && let Ok(convs) = core.list_conversations()
            && convs.iter().any(|c| c.id == cid && c.muted) {
                return false;
            }
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        let minimized = win.is_minimized().unwrap_or(false);
        let focused = win.is_focused().unwrap_or(false);
        if visible && !minimized && focused {
            return false;
        }
    }
    true
}

pub fn show_clickable_notification(
    app: AppHandle,
    title: &str,
    body: &str,
    conversation_id: Option<String>,
) {
    let title = title.to_string();
    let body = body.to_string();

    #[cfg(target_os = "windows")]
    {
        std::thread::spawn(move || {
            let show_with = |app_id: &str, app_cb: AppHandle, cid_cb: Option<String>| {
                tauri_winrt_notification::Toast::new(app_id)
                    .title(&title)
                    .text1(&body)
                    .on_activated(move |_action| {
                        tray::show_and_focus_main_window(&app_cb);
                        if let Some(ref cid) = cid_cb {
                            let _ = app_cb.emit("vela://focus-conversation", cid.clone());
                        }
                        Ok(())
                    })
                    .show()
            };

            if show_with(crate::platform::VELA_AUMID, app.clone(), conversation_id.clone())
                .is_err()
            {
                let _ = show_with(
                    tauri_winrt_notification::Toast::POWERSHELL_APP_ID,
                    app,
                    conversation_id,
                );
            }
        });
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, conversation_id);
        std::thread::spawn(move || {
            let _ = notify_rust::Notification::new()
                .summary(&title)
                .body(&body)
                .show();
        });
    }
}

pub fn show_test_notification(app: AppHandle) {
    show_clickable_notification(
        app,
        "VelaChat 桌面通知",
        "系统托盘与原生通知工作正常！点击此通知可唤起主窗口。",
        None,
    );
}
