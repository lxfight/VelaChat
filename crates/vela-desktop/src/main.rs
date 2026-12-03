#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod commands;
mod notify;
mod platform;
mod tray;
mod updater;

use std::sync::{Arc, RwLock};

use tauri::{Emitter, Manager, WindowEvent};
use tracing_subscriber::EnvFilter;
use vela_core::{CoreConfig, VelaCore};
use vela_protocol::{
    AccessRequestDirection, AccessRequestKind, AccessRequestStatus, MessageSegment, MessageStatus,
    UiEvent, UpdateMode,
};

use crate::commands::AppState;
use crate::platform::{
    SingleInstanceGuard, WinMenuThemeMode, apply_windows_chrome_colors, apply_windows_menu_theme,
    ensure_aumid_registered, sync_auto_launch,
};
use crate::tray::TrayController;

fn main() {
    // 1. Enforce single instance BEFORE opening SQLite or binding OneBot/Iroh ports.
    //    If another VelaChat is already running, wake & focus its main window and exit cleanly.
    let Some(single_instance) = SingleInstanceGuard::acquire_or_wakeup() else {
        return;
    };

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();

    ensure_aumid_registered();

    let launched_minimized_arg = std::env::args().any(|a| a == "--minimized" || a == "--silent");

    // 2. Start VelaCore on Tauri's permanent global multi-threaded Tokio runtime so
    //    LocalMediaProxy, OneBotGateway, IrohTransport, and the UiEvent bridge stay alive
    //    for the entire lifetime of the application.
    let core = tauri::async_runtime::block_on(VelaCore::start(CoreConfig::default_desktop()))
        .expect("failed to start VelaCore");

    let initial_settings = core.load_settings().unwrap_or_default();
    if initial_settings.auto_launch {
        let _ = sync_auto_launch(true, initial_settings.start_minimized);
    }

    let state = Arc::new(AppState {
        core: core.clone(),
        updater: updater::UpdaterState::default(),
    });
    let state_for_close = Arc::clone(&state);
    let state_for_exit = Arc::clone(&state);
    let tray_slot: Arc<RwLock<Option<Arc<TrayController>>>> = Arc::new(RwLock::new(None));
    let tray_slot_setup = Arc::clone(&tray_slot);
    let tray_slot_win = Arc::clone(&tray_slot);
    let tray_slot_wake = Arc::clone(&tray_slot);
    let core_for_exit = core.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::dispatch_command,
            commands::list_messages,
            commands::list_messages_before,
            commands::list_group_members,
            commands::search_messages,
            commands::import_blob_file,
            commands::import_blob_base64,
            commands::import_avatar_cropped,
            commands::export_conversation_markdown,
            commands::export_conversation_json,
            commands::export_contact_ticket,
            commands::export_identity_backup,
            commands::import_identity_backup,
            commands::save_blob_to_file,
            commands::open_blob_file,
            commands::total_blob_bytes,
            commands::test_notification,
            commands::sync_window_theme,
            commands::get_app_info,
            commands::get_pending_update,
            commands::check_for_updates,
            commands::download_update,
            commands::cancel_update_download,
            commands::install_downloaded_update,
            commands::open_external_url,
            commands::exit_app,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let saved_settings = core.load_settings().unwrap_or_default();
            let initial_menu_mode = match saved_settings.theme_mode.as_str() {
                "dark" => WinMenuThemeMode::ForceDark,
                "light" => WinMenuThemeMode::ForceLight,
                _ => WinMenuThemeMode::AllowDark,
            };
            apply_windows_menu_theme(initial_menu_mode);

            let start_hidden = launched_minimized_arg || saved_settings.start_minimized;
            if let Some(win) = app.get_webview_window("main") {
                apply_windows_chrome_colors(&win, saved_settings.theme_mode == "dark");
                if start_hidden {
                    let _ = win.hide();
                }
            }

            let tray_ctrl = match TrayController::setup(&handle, core.clone()) {
                Ok(ctrl) => {
                    if let Ok(mut guard) = tray_slot_setup.write() {
                        *guard = Some(Arc::clone(&ctrl));
                    }
                    Some(ctrl)
                }
                Err(err) => {
                    tracing::warn!("system tray init failed: {err}");
                    None
                }
            };

            // Wake & focus this primary instance whenever a duplicate launch occurs,
            // and keep `single_instance` managed by Tauri for the entire process lifetime.
            let wake_handle = handle.clone();
            single_instance.spawn_wakeup_listener(move || {
                tray::show_and_focus_main_window(&wake_handle);
                if let Ok(guard) = tray_slot_wake.read()
                    && let Some(ref ctrl) = *guard {
                        ctrl.refresh_window_label(&wake_handle);
                    }
            });
            app.manage(single_instance);

            // Stream VelaCore UiEvents directly to the Tauri webview + fire clickable notifications
            // + keep the native system tray menu/tooltip/unread badge icon synced in real time.
            let mut rx = core.subscribe_events();
            let core_ev = core.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            let should_refresh_tray = matches!(
                                ev,
                                UiEvent::ProfileUpdated(_)
                                    | UiEvent::SettingsUpdated(_)
                                    | UiEvent::ConversationUpdated(_)
                                    | UiEvent::ConversationDeleted { .. }
                                    | UiEvent::ConversationCleared { .. }
                                    | UiEvent::BotStatusChanged { .. }
                                    | UiEvent::BotConfigUpdated(_)
                                    | UiEvent::BotDeleted { .. }
                                    | UiEvent::MessageAppended(_)
                            );
                            if let UiEvent::MessageAppended(ref msg) = ev {
                                let me = core_ev.profile();
                                if msg.sender_id != me.id
                                    && msg.status != MessageStatus::Streaming
                                    && notify::should_notify(
                                        &handle,
                                        &core_ev,
                                        Some(&msg.conversation_id),
                                    )
                                {
                                    let preview = MessageSegment::plain_preview(&msg.segments);
                                    notify::show_clickable_notification(
                                        handle.clone(),
                                        &msg.sender_name,
                                        &preview,
                                        Some(msg.conversation_id.clone()),
                                    );
                                }
                            } else if let UiEvent::PokeReceived {
                                ref conversation_id,
                                ref sender_name,
                                ref target_name,
                                ..
                            } = ev
                                && notify::should_notify(
                                    &handle,
                                    &core_ev,
                                    Some(conversation_id),
                                ) {
                                    notify::show_clickable_notification(
                                        handle.clone(),
                                        "VelaChat 戳一戳",
                                        &format!("{sender_name} 拍了拍 {target_name}"),
                                        Some(conversation_id.clone()),
                                    );
                                } else if let UiEvent::AccessRequestUpdated(ref req) = ev
                                && req.direction == AccessRequestDirection::Incoming
                                && req.status == AccessRequestStatus::Pending
                                && notify::should_notify(&handle, &core_ev, None)
                            {
                                let body = match req.kind {
                                    AccessRequestKind::GroupJoin => format!(
                                        "{} 申请加入群聊「{}」",
                                        req.requester_name, req.target_title
                                    ),
                                    AccessRequestKind::Friend => {
                                        format!("{} 申请添加您为好友", req.requester_name)
                                    }
                                };
                                notify::show_clickable_notification(
                                    handle.clone(),
                                    "VelaChat 验证申请",
                                    &body,
                                    None,
                                );
                            }
                            if should_refresh_tray
                                && let Some(ref ctrl) = tray_ctrl {
                                    ctrl.refresh(&handle, &core_ev);
                                }
                            let _ = handle.emit("vela://event", &ev);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            Ok(())
        })
        .on_window_event(move |window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                let saved = state_for_close
                    .core
                    .load_settings()
                    .unwrap_or_default();
                let initialized = state_for_close.core.profile().profile_initialized;
                let allow_hide_to_tray = saved.close_to_tray
                    && !saved.accepted_terms_version.trim().is_empty()
                    && initialized;
                if allow_hide_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                    if let Ok(guard) = tray_slot_win.read()
                        && let Some(ref ctrl) = *guard {
                            ctrl.refresh_window_label(window.app_handle());
                        }
                }
            }
            WindowEvent::Focused(_) | WindowEvent::Resized(_) => {
                if let Ok(guard) = tray_slot_win.read()
                    && let Some(ref ctrl) = *guard {
                        ctrl.refresh_window_label(window.app_handle());
                    }
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building VelaChat Tauri application")
        .run(move |_app, event| {
            if let tauri::RunEvent::Exit = event {
                let saved = state_for_exit.core.load_settings().unwrap_or_default();
                if saved.update_mode == UpdateMode::AutoSilent && saved.apply_update_on_exit {
                    state_for_exit.updater.apply_pending_on_exit();
                }
                tauri::async_runtime::block_on(async {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(2),
                        core_for_exit.shutdown(),
                    )
                    .await;
                });
            }
        });
}
