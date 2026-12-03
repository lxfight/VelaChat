import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  AppInfoDto,
  PendingUpdateManifest,
  UpdateCheckResult,
  UpdateDownloadProgress,
  UpdateMode,
} from '../types';
import {
  cancelUpdateDownload,
  checkForUpdates,
  downloadUpdate,
  getAppInfo,
  getPendingUpdate,
  installDownloadedUpdate,
  subscribeUpdateProgress,
} from '../api';

export interface AppUpdaterController {
  appInfo: AppInfoDto;
  checking: boolean;
  downloading: boolean;
  silentDownloading: boolean;
  result: UpdateCheckResult | null;
  pendingManifest: PendingUpdateManifest | null;
  progress: UpdateDownloadProgress | null;
  downloadedPath: string | null;
  readyVersion: string | null;
  error: string | null;
  lastCheckedAt: number | null;
  hasUnignoredUpdate: boolean;
  checkNow: (interactive?: boolean) => Promise<void>;
  startDownload: (silent?: boolean) => Promise<void>;
  cancelDownload: () => Promise<void>;
  installNow: (silent?: boolean, relaunch?: boolean) => Promise<void>;
}

const DEFAULT_APP_INFO: AppInfoDto = {
  version: '0.1.1',
  os: 'windows',
  arch: 'x86_64',
  repo_url: 'https://github.com/lxfight/VelaChat',
  releases_url: 'https://github.com/lxfight/VelaChat/releases',
  license: 'Apache-2.0',
};

const PERIODIC_CHECK_MS = 6 * 60 * 60 * 1000;

export function useAppUpdater(params: {
  ready: boolean;
  updateMode: UpdateMode;
  autoCheckEnabled: boolean;
  ignoredVersion: string;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}): AppUpdaterController {
  const { ready, updateMode, autoCheckEnabled, ignoredVersion, onToast } = params;
  const [appInfo, setAppInfo] = useState<AppInfoDto>(DEFAULT_APP_INFO);
  const [checking, setChecking] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [silentDownloading, setSilentDownloading] = useState(false);
  const [result, setResult] = useState<UpdateCheckResult | null>(null);
  const [pendingManifest, setPendingManifest] = useState<PendingUpdateManifest | null>(null);
  const [progress, setProgress] = useState<UpdateDownloadProgress | null>(null);
  const [downloadedPath, setDownloadedPath] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [lastCheckedAt, setLastCheckedAt] = useState<number | null>(null);

  const checkingRef = useRef(false);
  const downloadingRef = useRef(false);
  const downloadedVersionRef = useRef<string | null>(null);
  const updateModeRef = useRef<UpdateMode>(updateMode);
  updateModeRef.current = updateMode;
  const ignoredVersionRef = useRef<string>(ignoredVersion);
  ignoredVersionRef.current = ignoredVersion;

  useEffect(() => {
    void getAppInfo()
      .then((info) => setAppInfo(info))
      .catch(() => {});
    void getPendingUpdate()
      .then((manifest) => {
        if (!manifest) return;
        setPendingManifest(manifest);
        setDownloadedPath(manifest.file_path);
        downloadedVersionRef.current = manifest.version;
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void subscribeUpdateProgress((p) => {
      if (cancelled) return;
      setProgress(p);
    }).then((fn) => {
      if (cancelled) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const triggerDownload = useCallback(
    async (target: UpdateCheckResult, silent: boolean) => {
      if (!target.download_url || !target.asset_name || downloadingRef.current) return;
      if (downloadedVersionRef.current === target.latest_version) return;

      downloadingRef.current = true;
      setDownloading(true);
      setSilentDownloading(silent);
      if (!silent) {
        setError(null);
      }
      setProgress({
        downloaded_bytes: 0,
        total_bytes: target.asset_size ?? null,
        percent: 0,
        stage: 'downloading',
      });
      try {
        const savedPath = await downloadUpdate({
          downloadUrl: target.download_url,
          assetName: target.asset_name,
          expectedSha256: target.sha256,
          version: target.latest_version,
          releaseName: target.release_name,
          releaseNotes: target.release_notes,
          releaseUrl: target.release_url,
        });
        setDownloadedPath(savedPath);
        downloadedVersionRef.current = target.latest_version;
        setPendingManifest({
          version: target.latest_version,
          file_path: savedPath,
          asset_name: target.asset_name,
          sha256: target.sha256,
          release_name: target.release_name,
          release_notes: target.release_notes,
          release_url: target.release_url,
          prepared_at: Date.now(),
        });
        if (!silent) {
          onToast('更新安装包下载并校验完成，可立即静默安装', 'success');
        }
      } catch (err) {
        const message = String(err);
        if (!silent) {
          setError(message);
          if (!message.includes('取消')) {
            onToast(message, 'error');
          } else {
            onToast('已取消更新下载', 'info');
          }
        }
      } finally {
        downloadingRef.current = false;
        setDownloading(false);
        setSilentDownloading(false);
      }
    },
    [onToast]
  );

  const checkNow = useCallback(
    async (interactive = false) => {
      if (checkingRef.current) return;
      checkingRef.current = true;
      setChecking(true);
      if (interactive) {
        setError(null);
      }
      try {
        const res = await checkForUpdates();
        setResult(res);
        setLastCheckedAt(Date.now());
        setError(null);
        if (!res.has_update) {
          setDownloadedPath(null);
          setPendingManifest(null);
          downloadedVersionRef.current = null;
          setProgress(null);
          if (interactive) {
            onToast(`当前已是最新版本 v${res.current_version}`, 'success');
          }
        } else {
          if (interactive) {
            onToast(`发现新版本 v${res.latest_version}`, 'info');
          }
          // In `auto_silent` mode, automatically stage & SHA-256 verify the update in background.
          const isIgnored = res.latest_version === ignoredVersionRef.current;
          if (
            !interactive &&
            updateModeRef.current === 'auto_silent' &&
            !isIgnored &&
            res.download_url &&
            res.asset_name &&
            downloadedVersionRef.current !== res.latest_version
          ) {
            void triggerDownload(res, true);
          }
        }
      } catch (err) {
        const message = String(err);
        if (interactive) {
          setError(message);
          onToast(message, 'error');
        }
      } finally {
        checkingRef.current = false;
        setChecking(false);
      }
    },
    [onToast, triggerDownload]
  );

  // Silent startup check + 6-hour background polling when not in manual mode
  useEffect(() => {
    const shouldAuto = ready && autoCheckEnabled && updateMode !== 'manual';
    if (!shouldAuto) return;
    const startupTimer = window.setTimeout(() => {
      void checkNow(false);
    }, 5000);
    const interval = window.setInterval(() => {
      void checkNow(false);
    }, PERIODIC_CHECK_MS);
    return () => {
      window.clearTimeout(startupTimer);
      window.clearInterval(interval);
    };
  }, [ready, autoCheckEnabled, updateMode, checkNow]);

  const startDownload = useCallback(
    async (silent = false) => {
      if (!result) return;
      await triggerDownload(result, silent);
    },
    [result, triggerDownload]
  );

  const cancelDownload = useCallback(async () => {
    try {
      await cancelUpdateDownload();
    } catch {
      // ignore
    }
  }, []);

  const installNow = useCallback(
    async (silent = true, relaunch = true) => {
      const targetPath = downloadedPath || pendingManifest?.file_path;
      if (!targetPath) return;
      try {
        await installDownloadedUpdate({
          downloadedPath: targetPath,
          silent,
          relaunch,
        });
      } catch (err) {
        const message = String(err);
        setError(message);
        onToast(message, 'error');
      }
    },
    [downloadedPath, onToast, pendingManifest]
  );

  const readyVersion =
    downloadedPath && (pendingManifest?.version || result?.latest_version)
      ? pendingManifest?.version || result?.latest_version || null
      : null;

  const hasUnignoredUpdate = Boolean(
    (result?.has_update && result.latest_version && result.latest_version !== ignoredVersion) ||
      (readyVersion && readyVersion !== ignoredVersion)
  );

  return {
    appInfo,
    checking,
    downloading,
    silentDownloading,
    result,
    pendingManifest,
    progress,
    downloadedPath,
    readyVersion,
    error,
    lastCheckedAt,
    hasUnignoredUpdate,
    checkNow,
    startDownload,
    cancelDownload,
    installNow,
  };
}
