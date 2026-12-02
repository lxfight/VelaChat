#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use base64::Engine;
use image::imageops::FilterType;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_opener::OpenerExt;
use tracing_subscriber::EnvFilter;
use vela_core::{CoreConfig, VelaCore};
use vela_protocol::{
    AppCommand, AppSettings, BotConfig, BotConnectionState, ChatMessage, Conversation,
    ConversationKind, GroupAnnouncement, GroupMember, MessageReaction, MessageSegment,
    MessageStatus, UiEvent, UserProfile,
};

struct AppState {
    core: VelaCore,
}

#[derive(Debug, Serialize)]
struct InitialSnapshotDto {
    profile: UserProfile,
    settings: AppSettings,
    conversations: Vec<Conversation>,
    bots: Vec<(BotConfig, BotConnectionState)>,
    messages_by_conv: HashMap<String, Vec<ChatMessage>>,
    members_by_group: HashMap<String, Vec<GroupMember>>,
    announcements_by_group: HashMap<String, Vec<GroupAnnouncement>>,
    essences_by_group: HashMap<String, Vec<String>>,
    whole_ban_by_group: HashMap<String, bool>,
    reactions_by_msg: HashMap<String, Vec<MessageReaction>>,
    group_tickets: HashMap<String, String>,
    media_base_url: String,
    transport_kind: String,
    node_id: Option<String>,
    total_blob_bytes: u64,
}

#[derive(Debug, Serialize)]
struct BlobUploadDto {
    blob_hash: String,
    filename: String,
    mime: Option<String>,
    size: u64,
    is_image: bool,
}

#[tauri::command]
async fn get_snapshot(state: State<'_, Arc<AppState>>) -> Result<InitialSnapshotDto, String> {
    let core = &state.core;
    let profile = core.profile();
    let settings = core.load_settings().unwrap_or_default();
    let conversations = core.list_conversations().map_err(|e| e.to_string())?;
    let bots = core.list_bots().map_err(|e| e.to_string())?;

    let mut messages_by_conv = HashMap::new();
    let mut members_by_group = HashMap::new();
    let mut announcements_by_group = HashMap::new();
    let mut essences_by_group = HashMap::new();
    let mut whole_ban_by_group = HashMap::new();
    let mut reactions_by_msg = HashMap::new();
    let mut group_tickets = HashMap::new();

    for conv in &conversations {
        if let Ok(msgs) = core.list_messages(&conv.id, 300) {
            messages_by_conv.insert(conv.id.clone(), msgs);
        }
        if let Ok(members) = core.list_group_members(&conv.id) {
            members_by_group.insert(conv.id.clone(), members);
        }
        if conv.kind == ConversationKind::Group {
            if let Ok(anns) = core.list_group_announcements(&conv.id) {
                announcements_by_group.insert(conv.id.clone(), anns);
            }
            if let Ok(essences) = core.list_essence_message_ids(&conv.id) {
                essences_by_group.insert(conv.id.clone(), essences);
            }
            if let Ok(banned) = core.is_group_whole_banned(&conv.id) {
                whole_ban_by_group.insert(conv.id.clone(), banned);
            }
        }
        if let Ok(rxns) = core.list_reactions(&conv.id) {
            for (mid, list) in rxns {
                reactions_by_msg.insert(mid, list);
            }
        }
        if let Ok(Some(ticket)) = core.get_group_ticket(&conv.id) {
            group_tickets.insert(conv.id.clone(), ticket);
        }
    }

    Ok(InitialSnapshotDto {
        profile,
        settings,
        conversations,
        bots,
        messages_by_conv,
        members_by_group,
        announcements_by_group,
        essences_by_group,
        whole_ban_by_group,
        reactions_by_msg,
        group_tickets,
        media_base_url: core.media_base_url().to_string(),
        transport_kind: core.transport_kind().to_string(),
        node_id: core.node_id(),
        total_blob_bytes: core.total_blob_bytes().unwrap_or(0),
    })
}

#[tauri::command]
async fn dispatch_command(
    state: State<'_, Arc<AppState>>,
    cmd: AppCommand,
) -> Result<(), String> {
    state.core.dispatch(cmd).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_messages(
    state: State<'_, Arc<AppState>>,
    conversation_id: String,
    limit: usize,
) -> Result<Vec<ChatMessage>, String> {
    state
        .core
        .list_messages(&conversation_id, limit)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_messages_before(
    state: State<'_, Arc<AppState>>,
    conversation_id: String,
    before_timestamp: i64,
    before_numeric_id: i32,
    limit: usize,
) -> Result<Vec<ChatMessage>, String> {
    state
        .core
        .list_messages_before(&conversation_id, before_timestamp, before_numeric_id, limit)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_group_members(
    state: State<'_, Arc<AppState>>,
    group_id: String,
) -> Result<Vec<GroupMember>, String> {
    state
        .core
        .list_group_members(&group_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn search_messages(
    state: State<'_, Arc<AppState>>,
    query: String,
    conversation_id: Option<String>,
    limit: usize,
) -> Result<Vec<ChatMessage>, String> {
    state
        .core
        .search_messages(&query, conversation_id.as_deref(), limit)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_blob_file(
    state: State<'_, Arc<AppState>>,
    path: String,
) -> Result<BlobUploadDto, String> {
    let meta = state
        .core
        .import_blob_file(&path)
        .map_err(|e| e.to_string())?;
    let is_image = meta
        .mime
        .as_deref()
        .map(|m| m.starts_with("image/"))
        .unwrap_or(false);
    Ok(BlobUploadDto {
        blob_hash: meta.hash,
        filename: meta.filename.unwrap_or_else(|| "file".into()),
        mime: meta.mime,
        size: meta.size,
        is_image,
    })
}

#[tauri::command]
async fn import_blob_base64(
    state: State<'_, Arc<AppState>>,
    data_base64: String,
    filename: Option<String>,
    mime: Option<String>,
) -> Result<BlobUploadDto, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.trim())
        .map_err(|e| format!("invalid base64: {e}"))?;
    let meta = state
        .core
        .import_blob_bytes(&bytes, filename, mime)
        .map_err(|e| e.to_string())?;
    let is_image = meta
        .mime
        .as_deref()
        .map(|m| m.starts_with("image/"))
        .unwrap_or(false);
    Ok(BlobUploadDto {
        blob_hash: meta.hash,
        filename: meta.filename.unwrap_or_else(|| "image.png".into()),
        mime: meta.mime,
        size: meta.size,
        is_image,
    })
}

/// Center-crops any uploaded image into a crisp 256x256 1:1 square PNG avatar and stores it in BlobStore.
#[tauri::command]
async fn import_avatar_cropped(
    state: State<'_, Arc<AppState>>,
    path: String,
) -> Result<String, String> {
    let img = image::open(&path).map_err(|e| format!("无法读取图片: {e}"))?;
    let (w, h) = (img.width(), img.height());
    let side = w.min(h);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let cropped = img
        .crop_imm(x, y, side, side)
        .resize_exact(256, 256, FilterType::Lanczos3);
    let mut buf = Cursor::new(Vec::new());
    cropped
        .write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("头像编码失败: {e}"))?;
    let meta = state
        .core
        .import_blob_bytes(
            &buf.into_inner(),
            Some("avatar.png".into()),
            Some("image/png".into()),
        )
        .map_err(|e| e.to_string())?;
    Ok(meta.hash)
}

#[tauri::command]
async fn export_conversation_markdown(
    state: State<'_, Arc<AppState>>,
    conversation_id: String,
) -> Result<String, String> {
    state
        .core
        .export_conversation_markdown(&conversation_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_conversation_json(
    state: State<'_, Arc<AppState>>,
    conversation_id: String,
) -> Result<String, String> {
    state
        .core
        .export_conversation_json(&conversation_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_identity_backup(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    state
        .core
        .export_identity_backup()
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_identity_backup(
    state: State<'_, Arc<AppState>>,
    backup_json: String,
) -> Result<UserProfile, String> {
    state
        .core
        .import_identity_backup(&backup_json)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_blob_to_file(
    state: State<'_, Arc<AppState>>,
    blob_hash: String,
    dest_path: String,
) -> Result<(), String> {
    let bytes = state
        .core
        .read_blob_bytes(&blob_hash)
        .map_err(|e| format!("读取本地文件失败: {e}"))?;
    std::fs::write(&dest_path, bytes).map_err(|e| format!("保存文件失败: {e}"))?;
    Ok(())
}

#[tauri::command]
async fn open_blob_file(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    blob_hash: String,
    filename: Option<String>,
) -> Result<(), String> {
    let bytes = state
        .core
        .read_blob_bytes(&blob_hash)
        .map_err(|e| format!("读取本地文件失败: {e}"))?;
    let safe_name = filename
        .as_deref()
        .and_then(|n| std::path::Path::new(n).file_name())
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("attachment.bin");
    let preview_dir = std::env::temp_dir().join("vela-chat-open");
    std::fs::create_dir_all(&preview_dir).map_err(|e| format!("创建临时目录失败: {e}"))?;
    let prefix: String = blob_hash.chars().take(12).collect();
    let target_path = preview_dir.join(format!("{prefix}_{safe_name}"));
    std::fs::write(&target_path, bytes).map_err(|e| format!("写入临时文件失败: {e}"))?;
    app.opener()
        .open_path(target_path.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| format!("打开文件失败: {e}"))?;
    Ok(())
}

#[tauri::command]
async fn total_blob_bytes(state: State<'_, Arc<AppState>>) -> Result<u64, String> {
    state.core.total_blob_bytes().map_err(|e| e.to_string())
}

#[tauri::command]
async fn test_notification() -> Result<(), String> {
    send_native_notification("VelaChat 桌面通知", "系统托盘与原生通知工作正常！");
    Ok(())
}

#[tauri::command]
fn sync_window_theme(window: tauri::WebviewWindow, dark: bool) {
    apply_windows_chrome_colors(&window, dark);
}

#[cfg(target_os = "windows")]
fn apply_windows_chrome_colors(window: &tauri::WebviewWindow, dark: bool) {
    use std::ffi::c_void;

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut c_void,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

    // Exact BGR COLORREF matching CSS `--v-titlebar`:
    // Light `#ebecef` -> 0x00efeceb, Dark `#17212b` -> 0x002b2117
    let caption_color: u32 = if dark { 0x002b_2117 } else { 0x00ef_eceb };
    let border_color: u32 = DWMWA_COLOR_NONE;
    let dark_flag: i32 = if dark { 1 } else { 0 };

    if let Ok(hwnd) = window.hwnd() {
        let raw_hwnd = hwnd.0 as *mut c_void;
        unsafe {
            let _ = DwmSetWindowAttribute(
                raw_hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_flag as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                raw_hwnd,
                DWMWA_BORDER_COLOR,
                &border_color as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                raw_hwnd,
                DWMWA_CAPTION_COLOR,
                &caption_color as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_windows_chrome_colors(_window: &tauri::WebviewWindow, _dark: bool) {}

fn send_native_notification(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new()
            .summary(&title)
            .body(&body)
            .show();
    });
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show_i = MenuItem::with_id(app, "show", "打开 VelaChat", true, None::<&str>)?;
    let notify_i = MenuItem::with_id(app, "notify", "测试桌面通知", true, None::<&str>)?;
    let quit_i = MenuItem::with_id(app, "quit", "彻底退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_i, &notify_i, &quit_i])?;

    let icon = app.default_window_icon().cloned();
    let mut builder = TrayIconBuilder::with_id("vela-tray")
        .menu(&menu)
        .tooltip("VelaChat")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.unminimize();
                    let _ = win.set_focus();
                }
            }
            "notify" => {
                send_native_notification("VelaChat 桌面通知", "系统托盘与原生通知工作正常！");
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.unminimize();
                    let _ = win.set_focus();
                }
            }
        });

    if let Some(ic) = icon {
        builder = builder.icon(ic);
    }
    let _ = builder.build(app)?;
    Ok(())
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();

    // Start VelaCore on Tauri's permanent global multi-threaded Tokio runtime so
    // LocalMediaProxy, OneBotGateway, IrohTransport, and the UiEvent bridge stay alive
    // for the entire lifetime of the application (never dropped after `.setup()` returns!).
    let core = tauri::async_runtime::block_on(VelaCore::start(CoreConfig::default_desktop()))
        .expect("failed to start VelaCore");

    let state = Arc::new(AppState { core: core.clone() });
    let state_for_close = Arc::clone(&state);
    let core_for_exit = core.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            dispatch_command,
            list_messages,
            list_messages_before,
            list_group_members,
            search_messages,
            import_blob_file,
            import_blob_base64,
            import_avatar_cropped,
            export_conversation_markdown,
            export_conversation_json,
            export_identity_backup,
            import_identity_backup,
            save_blob_to_file,
            open_blob_file,
            total_blob_bytes,
            test_notification,
            sync_window_theme,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            if let Some(win) = app.get_webview_window("main") {
                let is_dark = core
                    .load_settings()
                    .map(|s| s.theme_mode == "dark")
                    .unwrap_or(false);
                apply_windows_chrome_colors(&win, is_dark);
            }
            if let Err(err) = setup_tray(&handle) {
                tracing::warn!("system tray init failed: {err}");
            }

            // Stream VelaCore UiEvents directly to the Tauri webview + fire native notifications.
            let mut rx = core.subscribe_events();
            let core_ev = core.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            if let UiEvent::MessageAppended(ref msg) = ev {
                                let me = core_ev.profile();
                                let settings = core_ev.load_settings().unwrap_or_default();
                                if msg.sender_id != me.id
                                    && settings.notifications_enabled
                                    && msg.status != MessageStatus::Streaming
                                {
                                    let preview = MessageSegment::plain_preview(&msg.segments);
                                    send_native_notification(&msg.sender_name, &preview);
                                }
                            } else if let UiEvent::PokeReceived {
                                ref sender_name,
                                ref target_name,
                                ..
                            } = ev
                            {
                                let settings = core_ev.load_settings().unwrap_or_default();
                                if settings.notifications_enabled {
                                    send_native_notification(
                                        "VelaChat 戳一戳",
                                        &format!("{sender_name} 拍了拍 {target_name}"),
                                    );
                                }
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
        .on_window_event(move |window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let close_to_tray = state_for_close
                    .core
                    .load_settings()
                    .map(|s| s.close_to_tray)
                    .unwrap_or(true);
                if close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building VelaChat Tauri application")
        .run(move |_app, event| {
            if let tauri::RunEvent::Exit = event {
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
