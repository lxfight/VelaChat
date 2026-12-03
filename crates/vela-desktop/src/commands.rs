//! Tauri IPC command surface cleanly separated from application bootstrap.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use base64::Engine;
use image::imageops::FilterType;
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use vela_core::VelaCore;
use vela_protocol::{
    AccessRequest, AppCommand, AppSettings, BotConfig, BotConnectionState, ChatMessage, Contact,
    Conversation, ConversationKind, GroupAnnouncement, GroupMember, MessageReaction, UserProfile,
};

use crate::notify;
use crate::platform::{
    WinMenuThemeMode, apply_windows_chrome_colors, apply_windows_menu_theme, sync_auto_launch,
};
use crate::updater::{AppInfoDto, UpdaterState};
use vela_core::updater::{PendingUpdateManifest, UpdateCheckResult};

pub struct AppState {
    pub core: VelaCore,
    pub updater: UpdaterState,
}

#[derive(Debug, Serialize)]
pub struct InitialSnapshotDto {
    pub profile: UserProfile,
    pub settings: AppSettings,
    pub conversations: Vec<Conversation>,
    pub contacts: Vec<Contact>,
    pub access_requests: Vec<AccessRequest>,
    pub my_contact_ticket: Option<String>,
    pub bots: Vec<(BotConfig, BotConnectionState)>,
    pub messages_by_conv: HashMap<String, Vec<ChatMessage>>,
    pub members_by_group: HashMap<String, Vec<GroupMember>>,
    pub announcements_by_group: HashMap<String, Vec<GroupAnnouncement>>,
    pub essences_by_group: HashMap<String, Vec<String>>,
    pub whole_ban_by_group: HashMap<String, bool>,
    pub reactions_by_msg: HashMap<String, Vec<MessageReaction>>,
    pub group_tickets: HashMap<String, String>,
    pub media_base_url: String,
    pub transport_kind: String,
    pub node_id: Option<String>,
    pub total_blob_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct BlobUploadDto {
    pub blob_hash: String,
    pub filename: String,
    pub mime: Option<String>,
    pub size: u64,
    pub is_image: bool,
    pub media_kind: String,
}

fn classify_media_kind(mime: Option<&str>, filename: Option<&str>) -> &'static str {
    if let Some(m) = mime {
        let lower = m.to_ascii_lowercase();
        if lower.starts_with("image/") {
            return "image";
        }
        if lower.starts_with("video/") {
            return "video";
        }
        if lower.starts_with("audio/") {
            return "audio";
        }
    }
    if let Some(ext) = filename
        .and_then(|n| std::path::Path::new(n).extension())
        .and_then(|e| e.to_str())
    {
        match ext.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" => return "image",
            "mp4" | "webm" | "mov" | "mkv" | "m4v" | "avi" => return "video",
            "mp3" | "wav" | "ogg" | "m4a" | "aac" | "flac" | "opus" | "amr" => return "audio",
            _ => {}
        }
    }
    "file"
}

#[tauri::command]
pub async fn get_snapshot(
    state: State<'_, Arc<AppState>>,
) -> Result<InitialSnapshotDto, String> {
    let core = &state.core;
    let profile = core.profile();
    let settings = core.load_settings().unwrap_or_default();
    let conversations = core.list_conversations().map_err(|e| e.to_string())?;
    let contacts = core.list_contacts().unwrap_or_default();
    let access_requests = core.list_access_requests().unwrap_or_default();
    let my_contact_ticket = core.export_contact_ticket().ok();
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
        contacts,
        access_requests,
        my_contact_ticket,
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
pub async fn dispatch_command(
    state: State<'_, Arc<AppState>>,
    cmd: AppCommand,
) -> Result<(), String> {
    let auto_launch_patch = match &cmd {
        AppCommand::SaveSettings(s) => Some((s.auto_launch, s.start_minimized)),
        _ => None,
    };
    state.core.dispatch(cmd).await.map_err(|e| e.to_string())?;
    if let Some((auto_launch, start_minimized)) = auto_launch_patch
        && let Err(err) = sync_auto_launch(auto_launch, start_minimized) {
            tracing::warn!("sync_auto_launch failed: {err}");
            return Err(err);
        }
    Ok(())
}

#[tauri::command]
pub async fn list_messages(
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
pub async fn list_messages_before(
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
pub async fn list_group_members(
    state: State<'_, Arc<AppState>>,
    group_id: String,
) -> Result<Vec<GroupMember>, String> {
    state
        .core
        .list_group_members(&group_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn search_messages(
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
pub async fn import_blob_file(
    state: State<'_, Arc<AppState>>,
    path: String,
) -> Result<BlobUploadDto, String> {
    let meta = state
        .core
        .import_blob_file(&path)
        .map_err(|e| e.to_string())?;
    let media_kind = classify_media_kind(meta.mime.as_deref(), meta.filename.as_deref());
    Ok(BlobUploadDto {
        blob_hash: meta.hash,
        filename: meta.filename.unwrap_or_else(|| "file".into()),
        mime: meta.mime,
        size: meta.size,
        is_image: media_kind == "image",
        media_kind: media_kind.to_string(),
    })
}

#[tauri::command]
pub async fn import_blob_base64(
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
    let media_kind = classify_media_kind(meta.mime.as_deref(), meta.filename.as_deref());
    Ok(BlobUploadDto {
        blob_hash: meta.hash,
        filename: meta.filename.unwrap_or_else(|| "image.png".into()),
        mime: meta.mime,
        size: meta.size,
        is_image: media_kind == "image",
        media_kind: media_kind.to_string(),
    })
}

/// Center-crops any uploaded image into a crisp 256x256 1:1 square PNG avatar and stores it in BlobStore.
#[tauri::command]
pub async fn import_avatar_cropped(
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
pub async fn export_conversation_markdown(
    state: State<'_, Arc<AppState>>,
    conversation_id: String,
) -> Result<String, String> {
    state
        .core
        .export_conversation_markdown(&conversation_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn export_conversation_json(
    state: State<'_, Arc<AppState>>,
    conversation_id: String,
) -> Result<String, String> {
    state
        .core
        .export_conversation_json(&conversation_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn export_contact_ticket(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    state.core.export_contact_ticket().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn export_identity_backup(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    state
        .core
        .export_identity_backup()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn import_identity_backup(
    state: State<'_, Arc<AppState>>,
    backup_json: String,
) -> Result<UserProfile, String> {
    state
        .core
        .import_identity_backup(&backup_json)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn save_blob_to_file(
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
pub async fn open_blob_file(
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
pub async fn total_blob_bytes(state: State<'_, Arc<AppState>>) -> Result<u64, String> {
    state.core.total_blob_bytes().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_notification(app: AppHandle) -> Result<(), String> {
    notify::show_test_notification(app);
    Ok(())
}

#[tauri::command]
pub fn sync_window_theme(window: tauri::WebviewWindow, dark: bool) {
    apply_windows_chrome_colors(&window, dark);
    apply_windows_menu_theme(if dark {
        WinMenuThemeMode::ForceDark
    } else {
        WinMenuThemeMode::ForceLight
    });
}

#[tauri::command]
pub fn get_app_info() -> AppInfoDto {
    UpdaterState::app_info()
}

#[tauri::command]
pub fn get_pending_update(state: State<'_, Arc<AppState>>) -> Option<PendingUpdateManifest> {
    state.updater.get_pending_update()
}

#[tauri::command]
pub async fn check_for_updates(
    state: State<'_, Arc<AppState>>,
) -> Result<UpdateCheckResult, String> {
    state.updater.check_updates().await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn download_update(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    download_url: String,
    asset_name: String,
    expected_sha256: Option<String>,
    version: Option<String>,
    release_name: Option<String>,
    release_notes: Option<String>,
    release_url: Option<String>,
) -> Result<String, String> {
    state
        .updater
        .download_update(
            app,
            download_url,
            asset_name,
            expected_sha256,
            version,
            release_name,
            release_notes,
            release_url,
        )
        .await
}

#[tauri::command]
pub fn cancel_update_download(state: State<'_, Arc<AppState>>) {
    state.updater.cancel_download();
}

#[tauri::command]
pub fn install_downloaded_update(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    downloaded_path: Option<String>,
    silent: Option<bool>,
    relaunch: Option<bool>,
) -> Result<(), String> {
    state.updater.install_downloaded(
        &app,
        downloaded_path,
        silent.unwrap_or(true),
        relaunch.unwrap_or(true),
    )
}

#[tauri::command]
pub fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("仅支持打开 HTTP/HTTPS 外部链接".to_string());
    }
    app.opener()
        .open_url(trimmed, None::<&str>)
        .map_err(|e| format!("打开外部链接失败: {e}"))
}

#[tauri::command]
pub fn exit_app(app: AppHandle) {
    app.exit(0);
}
