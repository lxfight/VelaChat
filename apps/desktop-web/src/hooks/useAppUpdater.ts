import { useCallback, useEffect, useRef, useState } from 'react';
import type { AppInfoDto, UpdateCheckResult, UpdateDownloadProgress } from '../types';
import {
  cancelUpdateDownload,
  checkForUpdates,
  downloadUpdate,
  getAppInfo,
  installDownloadedUpdate,
  subscribeUpdateProgress,
} from '../api';

export interface AppUpdaterController {
  appInfo: AppInfoDto;
  checking: boolean;
  downloading: boolean;
  result: UpdateCheckResult | null;
  progress: UpdateDownloadProgress | null;
  downloadedPath: string | null;
  error: string | null;
  lastCheckedAt: number | null;
  hasUnignoredUpdate: boolean;
  checkNow: (interactive?: boolean) => Promise<void>;
  startDownload: () => Promise<void>;
  cancelDownload: () => Promise<void>;
  installNow: () => Promise<void>;
}

const DEFAULT_APP_INFO: AppInfoDto = {
  version: '0.1.0',
  os: 'windows',
  arch: 'x86_64',
  repo_url: 'https://github.com/lxfight/VelaChat',
  releases_url: 'https://github.com/lxfight/VelaChat/releases',
  license: 'Apache-2.0',
};

export function useAppUpdater(params: {
  ready: boolean;
  autoCheckEnabled: boolean;
  ignoredVersion: string;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}): AppUpdaterController {
  const { ready, autoCheckEnabled, ignoredVersion, onToast } = params;
  const [appInfo, setAppInfo] = useState<AppInfoDto>(DEFAULT_APP_INFO);
  const [checking, setChecking] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [result, setResult] = useState<UpdateCheckResult | null>(null);
  const [progress, setProgress] = useState<UpdateDownloadProgress | null>(null);
  const [downloadedPath, setDownloadedPath] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [lastCheckedAt, setLastCheckedAt] = useState<number | null>(null);

  const autoCheckedRef = useRef(false);
  const checkingRef = useRef(false);

  useEffect(() => {
    void getAppInfo()
      .then((info) => setAppInfo(info))
      .catch(() => {
        // Keep default fallback metadata in dev/preview mode
      });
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
          setProgress(null);
          if (interactive) {
            onToast(`当前已是最新版本 v${res.current_version}`, 'success');
          }
        } else if (interactive) {
          onToast(`发现新版本 v${res.latest_version}`, 'info');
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
    [onToast]
  );

  // Silent background check once after startup if enabled
  useEffect(() => {
    if (!ready || !autoCheckEnabled || autoCheckedRef.current) return;
    autoCheckedRef.current = true;
    const timer = window.setTimeout(() => {
      void checkNow(false);
    }, 4500);
    return () => window.clearTimeout(timer);
  }, [ready, autoCheckEnabled, checkNow]);

  const startDownload = useCallback(async () => {
    if (!result?.download_url || !result.asset_name || downloading) return;
    setDownloading(true);
    setError(null);
    setDownloadedPath(null);
    setProgress({
      downloaded_bytes: 0,
      total_bytes: result.asset_size ?? null,
      percent: 0,
      stage: 'downloading',
    });
    try {
      const savedPath = await downloadUpdate({
        downloadUrl: result.download_url,
        assetName: result.asset_name,
        expectedSha256: result.sha256,
      });
      setDownloadedPath(savedPath);
      onToast('更新安装包下载并校验完成，可立即安装', 'success');
    } catch (err) {
      const message = String(err);
      setError(message);
      if (!message.includes('取消')) {
        onToast(message, 'error');
      } else {
        onToast('已取消更新下载', 'info');
      }
    } finally {
      setDownloading(false);
    }
  }, [downloading, onToast, result]);

  const cancelDownload = useCallback(async () => {
    try {
      await cancelUpdateDownload();
    } catch {
      // ignore
    }
  }, []);

  const installNow = useCallback(async () => {
    if (!downloadedPath) return;
    try {
      await installDownloadedUpdate(downloadedPath);
    } catch (err) {
      const message = String(err);
      setError(message);
      onToast(message, 'error');
    }
  }, [downloadedPath, onToast]);

  const hasUnignoredUpdate = Boolean(
    result?.has_update && result.latest_version && result.latest_version !== ignoredVersion
  );

  return {
    appInfo,
    checking,
    downloading,
    result,
    progress,
    downloadedPath,
    error,
    lastCheckedAt,
    hasUnignoredUpdate,
    checkNow,
    startDownload,
    cancelDownload,
    installNow,
  };
}
