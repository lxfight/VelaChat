//! Desktop update coordinator bridging `vela_core::updater` with Tauri events,
//! cooperative cancellation, pending manifest persistence, and silent installer handoff.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter};
use tauri_plugin_opener::OpenerExt;
use vela_core::updater::{
    self, GITHUB_RELEASES_PAGE_URL, GITHUB_REPO_URL, PendingUpdateManifest, UpdateCheckResult,
    UpdateDownloadProgress,
};

#[derive(Debug, Clone, serde::Serialize)]
pub struct AppInfoDto {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub repo_url: String,
    pub releases_url: String,
    pub license: String,
}

#[derive(Default)]
pub struct UpdaterState {
    downloading: AtomicBool,
    cancel_flag: Mutex<Option<Arc<AtomicBool>>>,
    last_downloaded: Mutex<Option<PathBuf>>,
    exit_apply_dispatched: AtomicBool,
}

impl UpdaterState {
    pub fn updates_dir() -> PathBuf {
        std::env::temp_dir().join("VelaChatUpdates")
    }

    pub fn app_info() -> AppInfoDto {
        AppInfoDto {
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            repo_url: GITHUB_REPO_URL.to_string(),
            releases_url: GITHUB_RELEASES_PAGE_URL.to_string(),
            license: "Apache-2.0".to_string(),
        }
    }

    pub fn get_pending_update(&self) -> Option<PendingUpdateManifest> {
        let manifest =
            updater::load_valid_pending_update(&Self::updates_dir(), env!("CARGO_PKG_VERSION"))?;
        if let Ok(mut guard) = self.last_downloaded.lock() {
            *guard = Some(PathBuf::from(&manifest.file_path));
        }
        Some(manifest)
    }

    pub async fn check_updates(&self) -> Result<UpdateCheckResult, String> {
        updater::check_for_updates(env!("CARGO_PKG_VERSION"))
            .await
            .map_err(|e| e.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_update(
        &self,
        app: AppHandle,
        download_url: String,
        asset_name: String,
        expected_sha256: Option<String>,
        version: Option<String>,
        release_name: Option<String>,
        release_notes: Option<String>,
        release_url: Option<String>,
    ) -> Result<String, String> {
        if self
            .downloading
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("当前已有正在进行的更新下载任务".to_string());
        }

        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut slot) = self.cancel_flag.lock() {
            *slot = Some(Arc::clone(&cancel));
        }

        let safe_name = Path::new(&asset_name)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or("VelaChat-Update.exe");
        let updates_dir = Self::updates_dir();
        let dest_path = updates_dir.join(safe_name);

        let app_ev = app.clone();
        let res = updater::download_update_asset(
            env!("CARGO_PKG_VERSION"),
            &download_url,
            &dest_path,
            expected_sha256.as_deref(),
            &cancel,
            move |progress: UpdateDownloadProgress| {
                let _ = app_ev.emit("vela://update-progress", &progress);
            },
        )
        .await;

        self.downloading.store(false, Ordering::SeqCst);
        if let Ok(mut slot) = self.cancel_flag.lock() {
            *slot = None;
        }

        match res {
            Ok(saved) => {
                if let Ok(mut guard) = self.last_downloaded.lock() {
                    *guard = Some(saved.clone());
                }
                if let Some(ver) = version.filter(|v| !v.trim().is_empty()) {
                    let manifest = PendingUpdateManifest {
                        version: updater::normalize_version(&ver),
                        file_path: saved.to_string_lossy().to_string(),
                        asset_name: safe_name.to_string(),
                        sha256: expected_sha256,
                        release_name: release_name.unwrap_or_else(|| format!("VelaChat v{ver}")),
                        release_notes: release_notes.unwrap_or_default(),
                        release_url: release_url
                            .unwrap_or_else(|| GITHUB_RELEASES_PAGE_URL.to_string()),
                        prepared_at: chrono::Utc::now().timestamp_millis(),
                    };
                    let _ = updater::save_pending_update(&updates_dir, &manifest);
                }
                Ok(saved.to_string_lossy().to_string())
            }
            Err(err) => {
                let _ = app.emit(
                    "vela://update-progress",
                    &UpdateDownloadProgress {
                        downloaded_bytes: 0,
                        total_bytes: None,
                        percent: 0.0,
                        stage: "error".to_string(),
                    },
                );
                Err(err.to_string())
            }
        }
    }

    pub fn cancel_download(&self) {
        if let Ok(slot) = self.cancel_flag.lock()
            && let Some(ref flag) = *slot
        {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub fn install_downloaded(
        &self,
        app: &AppHandle,
        path_override: Option<String>,
        silent: bool,
        relaunch: bool,
    ) -> Result<(), String> {
        let updates_dir = Self::updates_dir();
        let pending = updater::load_valid_pending_update(&updates_dir, env!("CARGO_PKG_VERSION"));
        let target = match path_override.filter(|s| !s.trim().is_empty()) {
            Some(p) => PathBuf::from(p),
            None => self
                .last_downloaded
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .or_else(|| pending.as_ref().map(|m| PathBuf::from(&m.file_path)))
                .ok_or_else(|| "尚未找到已下载的更新安装包".to_string())?,
        };

        let canonical_dir = std::fs::canonicalize(&updates_dir)
            .map_err(|e| format!("更新目录不可访问: {e}"))?;
        let canonical_target = std::fs::canonicalize(&target)
            .map_err(|e| format!("更新安装包不存在或已被移除: {e}"))?;
        if !canonical_target.starts_with(&canonical_dir) {
            return Err("安全校验未通过：安装包不在受信任的更新目录内".to_string());
        }

        // Secondary SHA-256 integrity re-check immediately prior to execution.
        if let Some(ref m) = pending
            && let Some(ref expected) = m.sha256
            && !expected.trim().is_empty()
            && Path::new(&m.file_path) == target
        {
            let ok = updater::verify_file_sha256(&canonical_target, expected)
                .map_err(|e| format!("安装前完整性复核失败: {e}"))?;
            if !ok {
                let _ = std::fs::remove_file(&canonical_target);
                updater::clear_pending_update(&updates_dir);
                return Err("安装前 SHA-256 复核未通过，已中止安装".to_string());
            }
        }

        self.exit_apply_dispatched.store(true, Ordering::SeqCst);
        updater::clear_pending_update(&updates_dir);
        launch_installer(Some(app), &canonical_target, silent, relaunch)?;
        Ok(())
    }

    /// Invoked during graceful app shutdown to silently apply any staged update without popping up a window.
    pub fn apply_pending_on_exit(&self) {
        if self
            .exit_apply_dispatched
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let updates_dir = Self::updates_dir();
        let Some(manifest) =
            updater::load_valid_pending_update(&updates_dir, env!("CARGO_PKG_VERSION"))
        else {
            return;
        };
        let target = PathBuf::from(&manifest.file_path);
        updater::clear_pending_update(&updates_dir);
        if let Err(err) = launch_installer(None, &target, true, false) {
            tracing::warn!("silent update on exit failed: {err}");
        }
    }
}

fn launch_installer(
    app: Option<&AppHandle>,
    path: &Path,
    silent: bool,
    relaunch: bool,
) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        if silent && (ext == "exe" || ext == "msi") {
            let pid = std::process::id();
            let current_exe = std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let installer_escaped = path.to_string_lossy().replace('\'', "''");
            let current_exe_escaped = current_exe.replace('\'', "''");
            let install_cmd = if ext == "msi" {
                format!(
                    "Start-Process -FilePath 'msiexec.exe' -ArgumentList '/i','\"'{installer_escaped}'\"','/qn','/norestart' -Wait -WindowStyle Hidden"
                )
            } else {
                format!(
                    "Start-Process -FilePath '{installer_escaped}' -ArgumentList '/S' -Wait -WindowStyle Hidden"
                )
            };
            let relaunch_block = if relaunch {
                format!(
                    r#"
$candidates = @(
    '{current_exe_escaped}',
    (Join-Path $env:LOCALAPPDATA 'VelaChat\VelaChat.exe'),
    (Join-Path $env:ProgramFiles 'VelaChat\VelaChat.exe')
)
foreach ($exe in $candidates) {{
    if ($exe -and (Test-Path $exe)) {{
        Start-Process -FilePath $exe
        break
    }}
}}
"#
                )
            } else {
                String::new()
            };

            let script = format!(
                r#"$ErrorActionPreference = 'SilentlyContinue'
for ($i = 0; $i -lt 50; $i++) {{
    if (-not (Get-Process -Id {pid} -ErrorAction SilentlyContinue)) {{ break }}
    Start-Sleep -Milliseconds 500
}}
{install_cmd}
{relaunch_block}
Remove-Item -LiteralPath '{installer_escaped}' -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue
"#
            );

            let script_path = UpdaterState::updates_dir().join("apply_silent_update.ps1");
            std::fs::write(&script_path, script)
                .map_err(|e| format!("写入静默更新脚本失败: {e}"))?;

            std::process::Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-WindowStyle",
                    "Hidden",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&script_path)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| format!("启动静默更新程序失败: {e}"))?;

            if let Some(handle) = app {
                handle.exit(0);
            }
            return Ok(());
        }

        match ext.as_str() {
            "exe" => {
                std::process::Command::new(path)
                    .spawn()
                    .map_err(|e| format!("启动安装程序失败: {e}"))?;
                if let Some(handle) = app {
                    handle.exit(0);
                }
                return Ok(());
            }
            "msi" => {
                std::process::Command::new("msiexec")
                    .arg("/i")
                    .arg(path)
                    .spawn()
                    .map_err(|e| format!("启动 MSI 安装程序失败: {e}"))?;
                if let Some(handle) = app {
                    handle.exit(0);
                }
                return Ok(());
            }
            _ => {}
        }
    }

    #[cfg(target_os = "linux")]
    {
        if silent
            && ext == "appimage"
            && let Ok(current_appimage) = std::env::var("APPIMAGE")
            && !current_appimage.trim().is_empty()
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(path)
                .map_err(|e| format!("读取 AppImage 权限失败: {e}"))?
                .permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(path, perms);

            let dest = PathBuf::from(&current_appimage);
            if std::fs::rename(path, &dest).is_err() {
                std::fs::copy(path, &dest).map_err(|e| format!("替换 AppImage 失败: {e}"))?;
                let _ = std::fs::remove_file(path);
            }
            if relaunch {
                let _ = std::process::Command::new(&dest).spawn();
                if let Some(handle) = app {
                    handle.exit(0);
                }
            }
            return Ok(());
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let _ = (ext, silent, relaunch);

    if let Some(handle) = app {
        handle
            .opener()
            .open_path(path.to_string_lossy().to_string(), None::<&str>)
            .map_err(|e| format!("打开更新文件失败: {e}"))?;
    }
    Ok(())
}
