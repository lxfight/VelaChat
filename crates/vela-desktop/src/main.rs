#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod tray;

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, RwLock};

use base64::Engine;
use image::imageops::FilterType;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_opener::OpenerExt;
use tracing_subscriber::EnvFilter;
use tray::TrayController;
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
    apply_windows_menu_theme(if dark {
        WinMenuThemeMode::ForceDark
    } else {
        WinMenuThemeMode::ForceLight
    });
}

#[derive(Clone, Copy)]
enum WinMenuThemeMode {
    AllowDark = 1,
    ForceDark = 2,
    ForceLight = 3,
}

#[cfg(target_os = "windows")]
fn apply_windows_menu_theme(mode: WinMenuThemeMode) {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(
            lp_lib_file_name: *const u16,
            h_file: *mut c_void,
            dw_flags: u32,
        ) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
        fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
    }

    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    let dll_name: Vec<u16> = "uxtheme.dll\0".encode_utf16().collect();

    unsafe {
        let h_mod = LoadLibraryExW(
            dll_name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if h_mod.is_null() {
            return;
        }

        // Undocumented uxtheme.dll ordinals used by Win10/11 apps to enable dark Win32 popup menus:
        // 135 = SetPreferredAppMode, 104 = RefreshImmersiveColorPolicyState, 136 = FlushMenuThemes
        let set_mode_ptr = GetProcAddress(h_mod, 135usize as *const u8);
        if !set_mode_ptr.is_null() {
            let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 =
                std::mem::transmute(set_mode_ptr);
            let _ = set_preferred_app_mode(mode as i32);
        }

        let refresh_ptr = GetProcAddress(h_mod, 104usize as *const u8);
        if !refresh_ptr.is_null() {
            let refresh_policy: unsafe extern "system" fn() = std::mem::transmute(refresh_ptr);
            refresh_policy();
        }

        let flush_ptr = GetProcAddress(h_mod, 136usize as *const u8);
        if !flush_ptr.is_null() {
            let flush_menus: unsafe extern "system" fn() = std::mem::transmute(flush_ptr);
            flush_menus();
        }

        let _ = FreeLibrary(h_mod);
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_windows_menu_theme(_mode: WinMenuThemeMode) {}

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
    let tray_slot: Arc<RwLock<Option<Arc<TrayController>>>> = Arc::new(RwLock::new(None));
    let tray_slot_setup = Arc::clone(&tray_slot);
    let tray_slot_win = Arc::clone(&tray_slot);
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
            let saved_theme = core
                .load_settings()
                .map(|s| s.theme_mode)
                .unwrap_or_else(|_| "system".to_string());
            let initial_menu_mode = match saved_theme.as_str() {
                "dark" => WinMenuThemeMode::ForceDark,
                "light" => WinMenuThemeMode::ForceLight,
                _ => WinMenuThemeMode::AllowDark,
            };
            apply_windows_menu_theme(initial_menu_mode);

            if let Some(win) = app.get_webview_window("main") {
                apply_windows_chrome_colors(&win, saved_theme == "dark");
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

            // Stream VelaCore UiEvents directly to the Tauri webview + fire native notifications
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
                            if should_refresh_tray {
                                if let Some(ref ctrl) = tray_ctrl {
                                    ctrl.refresh(&handle, &core_ev);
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
        .on_window_event(move |window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                let close_to_tray = state_for_close
                    .core
                    .load_settings()
                    .map(|s| s.close_to_tray)
                    .unwrap_or(true);
                if close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                    if let Ok(guard) = tray_slot_win.read() {
                        if let Some(ref ctrl) = *guard {
                            ctrl.refresh_window_label(window.app_handle());
                        }
                    }
                }
            }
            WindowEvent::Focused(_) | WindowEvent::Resized(_) => {
                if let Ok(guard) = tray_slot_win.read() {
                    if let Some(ref ctrl) = *guard {
                        ctrl.refresh_window_label(window.app_handle());
                    }
                }
            }
            _ => {}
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
