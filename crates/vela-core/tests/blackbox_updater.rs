//! Pure black-box integration tests for VelaChat's GitHub Releases update engine,
//! SemVer comparison, platform asset selection, streaming download, and SHA-256 verification.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use vela_core::updater::{
    PendingUpdateManifest, check_for_updates_from_url, download_update_asset, is_newer_version,
    load_valid_pending_update, parse_sha256_for_file, save_pending_update,
};
use vela_protocol::AppSettings;

#[derive(Clone)]
struct MockReleaseServerState {
    base_url: String,
    installer_bytes: Vec<u8>,
    sha256_sums_body: String,
}

async fn start_mock_github_server(installer_bytes: Vec<u8>) -> (String, String) {
    let mut hasher = Sha256::new();
    hasher.update(&installer_bytes);
    let expected_sha256 = hex::encode(hasher.finalize());

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock github server");
    let addr: SocketAddr = listener.local_addr().expect("local addr");
    let base_url = format!("http://{addr}");

    let sha256_sums_body = format!(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  VelaChat_0.2.0_x64_en-US.msi\n\
         {expected_sha256}  VelaChat_0.2.0_x64-setup.exe\n"
    );

    let state = Arc::new(MockReleaseServerState {
        base_url: base_url.clone(),
        installer_bytes,
        sha256_sums_body,
    });

    let app = Router::new()
        .route(
            "/repos/lxfight/VelaChat/releases/latest",
            get(|State(st): State<Arc<MockReleaseServerState>>| async move {
                Json(json!({
                    "tag_name": "v0.2.0",
                    "name": "VelaChat v0.2.0",
                    "body": "## What's New\n- In-app update support\n- Polished About experience",
                    "html_url": "https://github.com/lxfight/VelaChat/releases/tag/v0.2.0",
                    "published_at": "2026-12-02T10:00:00Z",
                    "assets": [
                        {
                            "name": "VelaChat_0.2.0_arm64-setup.exe",
                            "size": 1234,
                            "browser_download_url": format!("{}/download/arm64", st.base_url)
                        },
                        {
                            "name": "VelaChat_0.2.0_x64_en-US.msi",
                            "size": 2345,
                            "browser_download_url": format!("{}/download/msi", st.base_url)
                        },
                        {
                            "name": "VelaChat_0.2.0_x64-setup.exe",
                            "size": st.installer_bytes.len(),
                            "browser_download_url": format!("{}/download/setup.exe", st.base_url)
                        },
                        {
                            "name": "VelaChat_0.2.0_aarch64.dmg",
                            "size": 4000,
                            "browser_download_url": format!("{}/download/mac-arm64.dmg", st.base_url)
                        },
                        {
                            "name": "VelaChat_0.2.0_x64.dmg",
                            "size": 4100,
                            "browser_download_url": format!("{}/download/mac-x64.dmg", st.base_url)
                        },
                        {
                            "name": "vela-chat_0.2.0_amd64.AppImage",
                            "size": 5000,
                            "browser_download_url": format!("{}/download/linux-x64.AppImage", st.base_url)
                        },
                        {
                            "name": "vela-chat_0.2.0_aarch64.AppImage",
                            "size": 5100,
                            "browser_download_url": format!("{}/download/linux-arm64.AppImage", st.base_url)
                        },
                        {
                            "name": "vela-headless-aarch64-unknown-linux-gnu",
                            "size": 3000,
                            "browser_download_url": format!("{}/download/headless-arm64", st.base_url)
                        },
                        {
                            "name": "SHA256SUMS.txt",
                            "size": st.sha256_sums_body.len(),
                            "browser_download_url": format!("{}/download/SHA256SUMS.txt", st.base_url)
                        }
                    ]
                }))
            }),
        )
        .route(
            "/repos/lxfight/WinX64Only/releases/latest",
            get(|State(st): State<Arc<MockReleaseServerState>>| async move {
                Json(json!({
                    "tag_name": "v0.2.0",
                    "name": "VelaChat v0.2.0",
                    "body": "Windows x64 release",
                    "assets": [
                        {
                            "name": "VelaChat_0.2.0_x64-setup.exe",
                            "size": st.installer_bytes.len(),
                            "browser_download_url": format!("{}/download/setup.exe", st.base_url)
                        }
                    ]
                }))
            }),
        )
        .route(
            "/repos/lxfight/EmptyRepo/releases/latest",
            get(|| async { StatusCode::NOT_FOUND }),
        )
        .route(
            "/download/setup.exe",
            get(|State(st): State<Arc<MockReleaseServerState>>| async move {
                st.installer_bytes.clone()
            }),
        )
        .route(
            "/download/SHA256SUMS.txt",
            get(|State(st): State<Arc<MockReleaseServerState>>| async move {
                st.sha256_sums_body.clone()
            }),
        )
        .with_state(state);

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    (base_url, expected_sha256)
}

#[tokio::test]
async fn bb_updater_01_github_releases_semver_download_and_sha256() {
    // 1. SemVer comparison rules
    assert!(is_newer_version("0.1.0", "v0.2.0"));
    assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
    assert!(is_newer_version("0.2.0-beta.2", "0.2.0-beta.10"));
    assert!(is_newer_version("0.2.0", "0.10.0"));
    assert!(!is_newer_version("v0.2.0", "0.2.0"));
    assert!(!is_newer_version("0.3.0", "0.2.9"));

    // 2. AppSettings backward compatibility for new updater preference fields
    let legacy_json = r#"{
        "theme_mode": "dark",
        "notifications_enabled": true,
        "close_to_tray": true,
        "custom_relay_url": "",
        "max_blob_cache_mb": 512
    }"#;
    let parsed_settings: AppSettings =
        serde_json::from_str(legacy_json).expect("deserialize legacy AppSettings");
    assert!(parsed_settings.auto_check_updates);
    assert_eq!(parsed_settings.ignored_update_version, "");

    // 3. Spin up a real local HTTP server mimicking GitHub Releases
    let payload: Vec<u8> = (0..64 * 1024).map(|i| (i % 251) as u8).collect();
    let (base_url, expected_sha256) = start_mock_github_server(payload.clone()).await;

    // 3a. HTTP 404 (no published release yet) gracefully reports up-to-date
    let empty_res = check_for_updates_from_url(
        "0.1.0",
        &format!("{base_url}/repos/lxfight/EmptyRepo/releases/latest"),
        "windows",
        "x86_64",
    )
    .await
    .expect("404 should resolve cleanly");
    assert!(!empty_res.has_update);
    assert_eq!(empty_res.current_version, "0.1.0");
    assert_eq!(empty_res.latest_version, "0.1.0");

    // 3b. Newer release resolves preferred x64 NSIS setup.exe + parses SHA256SUMS.txt
    let res = check_for_updates_from_url(
        "0.1.0",
        &format!("{base_url}/repos/lxfight/VelaChat/releases/latest"),
        "windows",
        "x86_64",
    )
    .await
    .expect("check latest release");
    assert!(res.has_update);
    assert_eq!(res.latest_version, "0.2.0");
    assert_eq!(
        res.asset_name.as_deref(),
        Some("VelaChat_0.2.0_x64-setup.exe")
    );
    assert_eq!(res.sha256.as_deref(), Some(expected_sha256.as_str()));
    assert!(res.release_notes.contains("In-app update support"));

    // 3c. Cross-platform & ARM64 asset matching matrix
    let mac_arm = check_for_updates_from_url(
        "0.1.0",
        &format!("{base_url}/repos/lxfight/VelaChat/releases/latest"),
        "macos",
        "aarch64",
    )
    .await
    .expect("macos arm64 check");
    assert_eq!(mac_arm.asset_name.as_deref(), Some("VelaChat_0.2.0_aarch64.dmg"));

    let mac_x64 = check_for_updates_from_url(
        "0.1.0",
        &format!("{base_url}/repos/lxfight/VelaChat/releases/latest"),
        "macos",
        "x86_64",
    )
    .await
    .expect("macos x64 check");
    assert_eq!(mac_x64.asset_name.as_deref(), Some("VelaChat_0.2.0_x64.dmg"));

    let linux_arm = check_for_updates_from_url(
        "0.1.0",
        &format!("{base_url}/repos/lxfight/VelaChat/releases/latest"),
        "linux",
        "aarch64",
    )
    .await
    .expect("linux arm64 check");
    assert_eq!(
        linux_arm.asset_name.as_deref(),
        Some("vela-chat_0.2.0_aarch64.AppImage")
    );

    let linux_x64 = check_for_updates_from_url(
        "0.1.0",
        &format!("{base_url}/repos/lxfight/VelaChat/releases/latest"),
        "linux",
        "x86_64",
    )
    .await
    .expect("linux x64 check");
    assert_eq!(
        linux_x64.asset_name.as_deref(),
        Some("vela-chat_0.2.0_amd64.AppImage")
    );

    // Windows ARM64 prefers native arm64 when present, and falls back to x64 when only x64 is published
    let win_arm_native = check_for_updates_from_url(
        "0.1.0",
        &format!("{base_url}/repos/lxfight/VelaChat/releases/latest"),
        "windows",
        "aarch64",
    )
    .await
    .expect("windows arm64 native check");
    assert_eq!(
        win_arm_native.asset_name.as_deref(),
        Some("VelaChat_0.2.0_arm64-setup.exe")
    );

    let win_arm_fallback = check_for_updates_from_url(
        "0.1.0",
        &format!("{base_url}/repos/lxfight/WinX64Only/releases/latest"),
        "windows",
        "aarch64",
    )
    .await
    .expect("windows arm64 fallback check");
    assert_eq!(
        win_arm_fallback.asset_name.as_deref(),
        Some("VelaChat_0.2.0_x64-setup.exe")
    );

    assert_eq!(
        parse_sha256_for_file(
            &format!("{expected_sha256} *VelaChat_0.2.0_x64-setup.exe\n"),
            "VelaChat_0.2.0_x64-setup.exe"
        )
        .as_deref(),
        Some(expected_sha256.as_str())
    );

    // 4. Streaming download with valid SHA-256 succeeds and persists exact bytes
    let tmp_dir = std::env::temp_dir().join(format!("vela-updater-bb-{}", uuid::Uuid::new_v4()));
    let dest = tmp_dir.join("VelaChat_0.2.0_x64-setup.exe");
    let cancel = AtomicBool::new(false);
    let mut stages = Vec::new();
    let saved = download_update_asset(
        "0.1.0",
        res.download_url.as_deref().expect("download url"),
        &dest,
        res.sha256.as_deref(),
        &cancel,
        |p| stages.push(p.stage),
    )
    .await
    .expect("valid download should pass SHA-256 verification");
    assert_eq!(saved, dest);
    assert_eq!(std::fs::read(&saved).expect("read downloaded"), payload);
    assert!(stages.iter().any(|s| s == "downloading"));
    assert!(stages.iter().any(|s| s == "verifying"));
    assert_eq!(stages.last().map(String::as_str), Some("completed"));

    // 5. Tampered SHA-256 MUST fail verification and leave no final artifact
    let bad_dest = tmp_dir.join("VelaChat_bad_setup.exe");
    let bad_err = download_update_asset(
        "0.1.0",
        res.download_url.as_deref().expect("download url"),
        &bad_dest,
        Some("0000000000000000000000000000000000000000000000000000000000000000"),
        &cancel,
        |_| {},
    )
    .await
    .expect_err("corrupted sha256 must be rejected");
    assert!(bad_err.to_string().contains("SHA-256"));
    assert!(!bad_dest.exists());

    // 6. Cooperative cancellation aborts download cleanly
    let cancel_now = AtomicBool::new(true);
    let cancelled_dest = tmp_dir.join("VelaChat_cancelled.exe");
    let cancel_err = download_update_asset(
        "0.1.0",
        res.download_url.as_deref().expect("download url"),
        &cancelled_dest,
        None,
        &cancel_now,
        |_| {},
    )
    .await
    .expect_err("pre-cancelled download must abort");
    assert!(cancel_err.to_string().contains("取消"));
    assert!(!cancelled_dest.exists());
    assert!(cancel_now.load(Ordering::Relaxed));

    // 7. Silent pending update manifest persistence, SHA-256 re-verification, and stale cleanup
    let manifest = PendingUpdateManifest {
        version: "0.2.0".into(),
        file_path: saved.to_string_lossy().to_string(),
        asset_name: "VelaChat_0.2.0_x64-setup.exe".into(),
        sha256: Some(expected_sha256.clone()),
        release_name: "VelaChat v0.2.0".into(),
        release_notes: "Silent update notes".into(),
        release_url: "https://github.com/lxfight/VelaChat/releases/tag/v0.2.0".into(),
        prepared_at: 1_700_000_000_000,
    };
    save_pending_update(&tmp_dir, &manifest).expect("save pending manifest");
    let loaded = load_valid_pending_update(&tmp_dir, "0.1.0")
        .expect("valid staged update should load and pass SHA-256 recheck");
    assert_eq!(loaded.version, "0.2.0");

    // Once current version catches up to 0.2.0, stale manifest and installer are auto-cleaned
    assert!(load_valid_pending_update(&tmp_dir, "0.2.0").is_none());
    assert!(!saved.exists());

    // Tampered installer file must fail secondary SHA-256 recheck and be discarded
    let tampered_path = tmp_dir.join("VelaChat_0.3.0_x64-setup.exe");
    std::fs::write(&tampered_path, b"corrupted installer bytes").unwrap();
    save_pending_update(
        &tmp_dir,
        &PendingUpdateManifest {
            version: "0.3.0".into(),
            file_path: tampered_path.to_string_lossy().to_string(),
            asset_name: "VelaChat_0.3.0_x64-setup.exe".into(),
            sha256: Some(expected_sha256),
            release_name: "VelaChat v0.3.0".into(),
            release_notes: String::new(),
            release_url: String::new(),
            prepared_at: 1_700_000_000_000,
        },
    )
    .unwrap();
    assert!(load_valid_pending_update(&tmp_dir, "0.1.0").is_none());
    assert!(!tampered_path.exists());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
