//! Application update checker, asset resolver, and verified streaming downloader
//! backed by GitHub Releases.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

pub const GITHUB_REPO_OWNER: &str = "lxfight";
pub const GITHUB_REPO_NAME: &str = "VelaChat";
pub const GITHUB_REPO_URL: &str = "https://github.com/lxfight/VelaChat";
pub const GITHUB_RELEASES_PAGE_URL: &str = "https://github.com/lxfight/VelaChat/releases";
pub const GITHUB_RELEASES_API_URL: &str =
    "https://api.github.com/repos/lxfight/VelaChat/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_name: String,
    pub release_notes: String,
    pub published_at: Option<String>,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub target_platform: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateDownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: f32,
    pub stage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingUpdateManifest {
    pub version: String,
    pub file_path: String,
    pub asset_name: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub release_name: String,
    #[serde(default)]
    pub release_notes: String,
    #[serde(default)]
    pub release_url: String,
    pub prepared_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubAsset {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

impl ParsedSemVer {
    fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches(['v', 'V']);
        let without_build = trimmed.split('+').next()?.trim();
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p.to_string()).filter(|s| !s.is_empty())),
            None => (without_build, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

impl Ord for ParsedSemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for ParsedSemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(nx), Ok(ny)) => nx.cmp(&ny),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Returns `true` when `candidate` is strictly newer than `current` under SemVer rules.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (ParsedSemVer::parse(current), ParsedSemVer::parse(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => {
            let c = current.trim().trim_start_matches(['v', 'V']);
            let n = candidate.trim().trim_start_matches(['v', 'V']);
            !n.is_empty() && n != c
        }
    }
}

/// Normalizes a version string by stripping any leading `v`/`V`.
pub fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

/// Parses a `SHA256SUMS.txt` style checksum file and extracts the 64-char hex digest for `filename`.
pub fn parse_sha256_for_file(checksum_text: &str, filename: &str) -> Option<String> {
    let target = Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(filename)
        .to_ascii_lowercase();

    for line in checksum_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        let rest = parts.collect::<Vec<_>>().join(" ");
        if first.len() == 64 && first.chars().all(|c| c.is_ascii_hexdigit()) {
            let cleaned = rest.trim_start_matches('*').trim();
            if cleaned.is_empty() {
                // Single-file `<asset>.sha256` containing only the hash
                return Some(first.to_ascii_lowercase());
            }
            let entry_name = Path::new(cleaned)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(cleaned)
                .to_ascii_lowercase();
            if entry_name == target {
                return Some(first.to_ascii_lowercase());
            }
        }
    }
    None
}

fn arch_score(lower_name: &str, target_os: &str, target_arch: &str) -> Option<u32> {
    let mentions_universal = lower_name.contains("universal");
    let mentions_arm64 = lower_name.contains("arm64") || lower_name.contains("aarch64");
    let mentions_x64 =
        lower_name.contains("x64") || lower_name.contains("x86_64") || lower_name.contains("amd64");
    let mentions_x86 =
        (lower_name.contains("x86") && !lower_name.contains("x86_64")) || lower_name.contains("i686");

    if mentions_universal && target_os == "macos" {
        return Some(30);
    }

    match target_arch {
        "x86_64" => {
            if mentions_arm64 || mentions_x86 {
                None
            } else if mentions_x64 {
                Some(50)
            } else {
                Some(20)
            }
        }
        "aarch64" => {
            if mentions_arm64 {
                Some(50)
            } else if mentions_x64 {
                // Windows 11 ARM64 seamlessly runs x64 installers via Prism when no native arm64 build is published.
                if target_os == "windows" {
                    Some(10)
                } else {
                    None
                }
            } else if mentions_x86 {
                None
            } else {
                Some(20)
            }
        }
        "x86" => {
            if mentions_x64 || mentions_arm64 {
                None
            } else if mentions_x86 {
                Some(50)
            } else {
                Some(20)
            }
        }
        _ => Some(20),
    }
}

fn select_platform_asset<'a>(
    assets: &'a [GitHubAsset],
    target_os: &str,
    target_arch: &str,
) -> Option<&'a GitHubAsset> {
    let candidates: Vec<(&GitHubAsset, u32)> = assets
        .iter()
        .filter_map(|a| {
            let lower = a.name.to_ascii_lowercase();
            if lower.ends_with(".sha256")
                || lower.ends_with(".sig")
                || lower.ends_with(".txt")
                || lower.ends_with(".json")
                || lower.ends_with(".pdb")
                || lower.contains("headless")
            {
                return None;
            }
            let arch_bonus = arch_score(&lower, target_os, target_arch)?;
            Some((a, arch_bonus))
        })
        .collect();

    let format_score = |a: &GitHubAsset| -> Option<u32> {
        let lower = a.name.to_ascii_lowercase();
        match target_os {
            "windows" => {
                if lower.ends_with("-setup.exe") || (lower.contains("nsis") && lower.ends_with(".exe")) {
                    Some(100)
                } else if lower.ends_with(".msi") {
                    Some(90)
                } else if lower.ends_with(".exe") {
                    Some(75)
                } else if lower.ends_with(".zip") && (lower.contains("win") || lower.contains("x64")) {
                    Some(50)
                } else {
                    None
                }
            }
            "macos" => {
                if lower.ends_with(".dmg") {
                    Some(100)
                } else if lower.ends_with(".app.tar.gz") {
                    Some(90)
                } else {
                    None
                }
            }
            "linux" => {
                if lower.ends_with(".appimage") {
                    Some(100)
                } else if lower.ends_with(".deb") {
                    Some(90)
                } else if lower.ends_with(".rpm") {
                    Some(80)
                } else {
                    None
                }
            }
            _ => None,
        }
    };

    candidates
        .into_iter()
        .filter_map(|(a, arch_bonus)| format_score(a).map(|fmt| (arch_bonus * 10 + fmt, a)))
        .max_by_key(|(s, _)| *s)
        .map(|(_, a)| a)
}

fn find_checksum_asset<'a>(
    assets: &'a [GitHubAsset],
    target_asset_name: &str,
) -> Option<&'a GitHubAsset> {
    let exact_sidecar = format!("{}.sha256", target_asset_name.to_ascii_lowercase());
    assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase() == exact_sidecar)
        .or_else(|| {
            assets.iter().find(|a| {
                let lower = a.name.to_ascii_lowercase();
                lower.contains("sha256") && (lower.ends_with(".txt") || lower == "sha256sums")
            })
        })
}

fn build_http_client(current_version: &str, timeout: Duration) -> Result<reqwest::Client> {
    let ua = format!("VelaChat/{}", normalize_version(current_version));
    reqwest::Client::builder()
        .user_agent(ua)
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .build()
        .context("failed to initialize update HTTP client")
}

/// Checks GitHub Releases (`lxfight/VelaChat`) for the latest available desktop version.
pub async fn check_for_updates(current_version: &str) -> Result<UpdateCheckResult> {
    check_for_updates_from_url(
        current_version,
        GITHUB_RELEASES_API_URL,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
    .await
}

/// Checks a configurable GitHub-Releases-compatible JSON endpoint (also used by black-box tests).
pub async fn check_for_updates_from_url(
    current_version: &str,
    api_url: &str,
    target_os: &str,
    target_arch: &str,
) -> Result<UpdateCheckResult> {
    let client = build_http_client(current_version, Duration::from_secs(15))?;
    let current = normalize_version(current_version);
    let target_platform = format!("{target_os}-{target_arch}");

    let resp = client
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| anyhow!("无法连接更新服务器，请检查网络连接: {e}"))?;

    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(UpdateCheckResult {
            current_version: current.clone(),
            latest_version: current,
            has_update: false,
            release_name: String::new(),
            release_notes: String::new(),
            published_at: None,
            release_url: GITHUB_RELEASES_PAGE_URL.to_string(),
            asset_name: None,
            asset_size: None,
            download_url: None,
            sha256: None,
            target_platform,
        });
    }
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(anyhow!("更新接口请求频率受限，请稍后再试 (HTTP {status})"));
    }
    if !status.is_success() {
        return Err(anyhow!("检查更新失败，服务器返回状态码 HTTP {status}"));
    }

    let release: GitHubRelease = resp
        .json()
        .await
        .map_err(|e| anyhow!("解析版本发布信息失败: {e}"))?;

    let latest = normalize_version(&release.tag_name);
    let has_update = is_newer_version(&current, &latest);
    let matched_asset = select_platform_asset(&release.assets, target_os, target_arch);

    let sha256 = if let Some(asset) = matched_asset
        && let Some(sum_asset) = find_checksum_asset(&release.assets, &asset.name)
    {
        match client.get(&sum_asset.browser_download_url).send().await {
            Ok(sum_resp) if sum_resp.status().is_success() => sum_resp
                .text()
                .await
                .ok()
                .and_then(|txt| parse_sha256_for_file(&txt, &asset.name)),
            _ => None,
        }
    } else {
        None
    };

    Ok(UpdateCheckResult {
        current_version: current,
        latest_version: latest.clone(),
        has_update,
        release_name: release
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("VelaChat v{latest}")),
        release_notes: release.body.unwrap_or_default().trim().to_string(),
        published_at: release.published_at,
        release_url: release
            .html_url
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| GITHUB_RELEASES_PAGE_URL.to_string()),
        asset_name: matched_asset.map(|a| a.name.clone()),
        asset_size: matched_asset.map(|a| a.size),
        download_url: matched_asset.map(|a| a.browser_download_url.clone()),
        sha256,
        target_platform,
    })
}

/// Streams a release installer/binary to `dest_path`, reporting throttled progress,
/// supporting cooperative cancellation, and verifying optional SHA-256 checksums.
pub async fn download_update_asset<F>(
    current_version: &str,
    download_url: &str,
    dest_path: &Path,
    expected_sha256: Option<&str>,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(UpdateDownloadProgress),
{
    if let Some(parent) = dest_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .context("创建更新下载目录失败")?;
    }

    let part_path = dest_path.with_extension(format!(
        "{}.part",
        dest_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("bin")
    ));
    let _ = tokio::fs::remove_file(&part_path).await;

    let client = build_http_client(current_version, Duration::from_secs(600))?;
    let resp = client
        .get(download_url)
        .send()
        .await
        .map_err(|e| anyhow!("下载更新包失败，请检查网络连接: {e}"))?;

    if !resp.status().is_success() {
        return Err(anyhow!("下载更新包失败，HTTP {}", resp.status()));
    }

    let total_bytes = resp.content_length();
    let mut file = tokio::fs::File::create(&part_path)
        .await
        .context("创建临时安装包文件失败")?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: 0,
        total_bytes,
        percent: 0.0,
        stage: "downloading".to_string(),
    });

    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        if cancel_flag.load(AtomicOrdering::Relaxed) {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            on_progress(UpdateDownloadProgress {
                downloaded_bytes: downloaded,
                total_bytes,
                percent: 0.0,
                stage: "cancelled".to_string(),
            });
            return Err(anyhow!("已取消更新下载"));
        }

        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(anyhow!("下载过程中连接中断: {e}"));
            }
        };

        file.write_all(&chunk)
            .await
            .context("写入更新安装包失败")?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;

        if last_emit.elapsed() >= Duration::from_millis(120) {
            let percent = total_bytes
                .filter(|&t| t > 0)
                .map(|t| ((downloaded as f64 / t as f64) * 100.0).min(99.5) as f32)
                .unwrap_or(0.0);
            on_progress(UpdateDownloadProgress {
                downloaded_bytes: downloaded,
                total_bytes,
                percent,
                stage: "downloading".to_string(),
            });
            last_emit = Instant::now();
        }
    }

    file.flush().await.context("刷新下载文件缓冲失败")?;
    drop(file);

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes,
        percent: 99.8,
        stage: "verifying".to_string(),
    });

    if let Some(expected) = expected_sha256.filter(|s| !s.trim().is_empty()) {
        let actual = hex::encode(hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(anyhow!(
                "安装包 SHA-256 完整性校验未通过，已自动中止安装"
            ));
        }
    }

    let _ = tokio::fs::remove_file(dest_path).await;
    tokio::fs::rename(&part_path, dest_path)
        .await
        .context("重命名已完成安装包失败")?;

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: 100.0,
        stage: "completed".to_string(),
    });

    Ok(dest_path.to_path_buf())
}

/// Computes the lowercase hex SHA-256 digest of a local file.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).context("打开安装包文件失败")?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).context("读取安装包文件失败")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verifies a local file against an expected lowercase/uppercase hex SHA-256 digest.
pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<bool> {
    let actual = compute_file_sha256(path)?;
    Ok(actual.eq_ignore_ascii_case(expected_hex.trim()))
}

const PENDING_MANIFEST_FILE: &str = "pending_update.json";

pub fn save_pending_update(updates_dir: &Path, manifest: &PendingUpdateManifest) -> Result<()> {
    std::fs::create_dir_all(updates_dir).context("创建更新缓存目录失败")?;
    let path = updates_dir.join(PENDING_MANIFEST_FILE);
    let json = serde_json::to_string_pretty(manifest)?;
    std::fs::write(path, json).context("写入待安装更新清单失败")?;
    Ok(())
}

pub fn clear_pending_update(updates_dir: &Path) {
    let _ = std::fs::remove_file(updates_dir.join(PENDING_MANIFEST_FILE));
}

/// Loads and validates a staged silent update manifest.
/// Automatically cleans up stale manifests once the running version catches up or if verification fails.
pub fn load_valid_pending_update(
    updates_dir: &Path,
    current_version: &str,
) -> Option<PendingUpdateManifest> {
    let manifest_path = updates_dir.join(PENDING_MANIFEST_FILE);
    let raw = std::fs::read_to_string(&manifest_path).ok()?;
    let manifest: PendingUpdateManifest = serde_json::from_str(&raw).ok()?;

    if !is_newer_version(current_version, &manifest.version) {
        let _ = std::fs::remove_file(&manifest.file_path);
        clear_pending_update(updates_dir);
        return None;
    }

    let file_path = PathBuf::from(&manifest.file_path);
    let canon_dir = std::fs::canonicalize(updates_dir).ok()?;
    let canon_file = std::fs::canonicalize(&file_path).ok()?;
    if !canon_file.starts_with(&canon_dir) {
        clear_pending_update(updates_dir);
        return None;
    }

    if let Some(ref expected) = manifest.sha256
        && !expected.trim().is_empty()
    {
        match verify_file_sha256(&canon_file, expected) {
            Ok(true) => {}
            _ => {
                let _ = std::fs::remove_file(&canon_file);
                clear_pending_update(updates_dir);
                return None;
            }
        }
    }

    Some(manifest)
}
