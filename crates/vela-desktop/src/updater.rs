//! Desktop update coordinator bridging `vela_core::updater` with Tauri events,
//! cooperative cancellation, and platform installer launch.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter};
use tauri_plugin_opener::OpenerExt;
use vela_core::updater::{
    self, GITHUB_RELEASES_PAGE_URL, GITHUB_REPO_URL, UpdateCheckResult, UpdateDownloadProgress,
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
}

impl UpdaterState {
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

    pub async fn check_updates(&self) -> Result<UpdateCheckResult, String> {
        updater::check_for_updates(env!("CARGO_PKG_VERSION"))
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn download_update(
        &self,
        app: AppHandle,
        download_url: String,
        asset_name: String,
        expected_sha256: Option<String>,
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
        let updates_dir = std::env::temp_dir().join("VelaChatUpdates");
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

    pub fn install_downloaded(&self, app: &AppHandle, path_override: Option<String>) -> Result<(), String> {
        let target = match path_override.filter(|s| !s.trim().is_empty()) {
            Some(p) => PathBuf::from(p),
            None => self
                .last_downloaded
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .ok_or_else(|| "尚未找到已下载的更新安装包".to_string())?,
        };

        let updates_dir = std::env::temp_dir().join("VelaChatUpdates");
        let canonical_dir = std::fs::canonicalize(&updates_dir)
            .map_err(|e| format!("更新目录不可访问: {e}"))?;
        let canonical_target = std::fs::canonicalize(&target)
            .map_err(|e| format!("更新安装包不存在或已被移除: {e}"))?;
        if !canonical_target.starts_with(&canonical_dir) {
            return Err("安全校验未通过：安装包不在受信任的更新目录内".to_string());
        }

        launch_installer(app, &canonical_target)?;
        Ok(())
    }
}

fn launch_installer(app: &AppHandle, path: &Path) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    #[cfg(target_os = "windows")]
    {
        match ext.as_str() {
            "exe" => {
                std::process::Command::new(path)
                    .spawn()
                    .map_err(|e| format!("启动安装程序失败: {e}"))?;
                app.exit(0);
                return Ok(());
            }
            "msi" => {
                std::process::Command::new("msiexec")
                    .arg("/i")
                    .arg(path)
                    .spawn()
                    .map_err(|e| format!("启动 MSI 安装程序失败: {e}"))?;
                app.exit(0);
                return Ok(());
            }
            _ => {}
        }
    }

    #[cfg(not(target_os = "windows"))]
    let _ = ext;

    app.opener()
        .open_path(path.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| format!("打开更新文件失败: {e}"))?;
    Ok(())
}
