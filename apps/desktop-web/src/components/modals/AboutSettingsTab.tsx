import { useState } from 'react';
import {
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Download,
  ExternalLink,
  RefreshCw,
  ShieldCheck,
  X,
} from 'lucide-react';
import type { AppSettings, UpdateMode } from '../../types';
import type { AppUpdaterController } from '../../hooks/useAppUpdater';
import { openExternalUrl } from '../../api';
import { CURRENT_TERMS_VERSION, TERMS_INTRO, TERMS_SECTIONS } from '../../constants/terms';
import appIcon from '../../assets/app-icon.png';

interface AboutSettingsTabProps {
  settings: AppSettings;
  updater: AppUpdaterController;
  onSaveSettings: (patch: Partial<AppSettings>) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function formatPublishedDate(iso: string | null): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  return d.toLocaleDateString('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' });
}

export function AboutSettingsTab({
  settings,
  updater,
  onSaveSettings,
  onToast,
}: AboutSettingsTabProps) {
  const [notesExpanded, setNotesExpanded] = useState(true);
  const [termsExpanded, setTermsExpanded] = useState(false);
  const {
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
  } = updater;

  const activeVersion = result?.has_update ? result.latest_version : readyVersion;
  const isIgnored = Boolean(activeVersion && activeVersion === settings.ignored_update_version);
  const effectiveReleaseName =
    result?.release_name || pendingManifest?.release_name || (activeVersion ? `VelaChat v${activeVersion}` : '');
  const effectiveReleaseNotes = result?.release_notes || pendingManifest?.release_notes || '';
  const effectiveReleaseUrl = result?.release_url || pendingManifest?.release_url || appInfo.releases_url;
  const effectiveAssetName = result?.asset_name || pendingManifest?.asset_name || null;
  const effectiveSha256 = result?.sha256 || pendingManifest?.sha256 || null;

  const handleModeChange = (mode: UpdateMode) => {
    onSaveSettings({
      update_mode: mode,
      auto_check_updates: mode !== 'manual',
    });
  };

  return (
    <div className="space-y-3.5">
      {/* Brand Identity Card */}
      <div
        className="p-4 rounded-xl flex items-center justify-between gap-3"
        style={{ background: 'var(--v-input-bg)' }}
      >
        <div className="flex items-center gap-3.5 min-w-0">
          <img
            src={appIcon}
            alt="VelaChat"
            className="w-12 h-12 rounded-xl object-contain shrink-0"
            draggable={false}
          />
          <div className="min-w-0">
            <div className="flex items-center gap-2 flex-wrap">
              <span className="text-sm font-semibold" style={{ color: 'var(--v-text)' }}>
                VelaChat
              </span>
              {appInfo.version && (
                <span
                  className="px-2 py-0.5 rounded-full text-[10.5px] font-mono font-medium"
                  style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                >
                  v{appInfo.version}
                </span>
              )}
              {appInfo.os && appInfo.arch && (
                <span
                  className="px-1.5 py-0.5 rounded text-[10px] font-mono"
                  style={{ background: 'var(--v-surface)', color: 'var(--v-text-muted)' }}
                >
                  {appInfo.os} · {appInfo.arch}
                </span>
              )}
            </div>
            <div className="text-[11px] mt-1 leading-snug" style={{ color: 'var(--v-text-sec)' }}>
              开源、本地优先的 P2P 与 OneBot v11 桌面即时通讯客户端
            </div>
          </div>
        </div>
      </div>

      {/* Software Update Card */}
      <div className="p-3.5 rounded-xl space-y-3" style={{ background: 'var(--v-input-bg)' }}>
        <div className="flex items-center justify-between gap-2">
          <div>
            <div className="font-medium flex items-center gap-1.5" style={{ color: 'var(--v-text)' }}>
              软件更新
              {readyVersion && !isIgnored ? (
                <span
                  className="px-1.5 py-0.5 rounded text-[10px] font-medium text-white"
                  style={{ background: '#10b981' }}
                >
                  v{readyVersion} 已就绪
                </span>
              ) : activeVersion && !isIgnored ? (
                <span
                  className="px-1.5 py-0.5 rounded text-[10px] font-medium text-white"
                  style={{ background: 'var(--v-accent)' }}
                >
                  新版本 v{activeVersion}
                </span>
              ) : null}
            </div>
            <div className="text-[11px] mt-0.5" style={{ color: 'var(--v-text-muted)' }}>
              {checking
                ? '正在连接 GitHub Releases 检查最新版本...'
                : silentDownloading
                ? `正在后台静默下载 v${activeVersion} 并执行完整性校验...`
                : readyVersion
                ? `v${readyVersion} 已在后台完成下载与 SHA-256 校验，可随时静默重启更新`
                : result?.has_update
                ? `检测到新版本 v${result.latest_version}${
                    formatPublishedDate(result.published_at)
                      ? ` · 发布于 ${formatPublishedDate(result.published_at)}`
                      : ''
                  }`
                : result
                ? `当前已是最新版本（v${result.current_version}）`
                : '通过 GitHub Releases 自动获取经过 SHA-256 校验的桌面更新'}
            </div>
          </div>

          <button
            type="button"
            disabled={checking || downloading}
            onClick={() => void updater.checkNow(true)}
            className="px-3 py-1.5 rounded-lg text-[11px] font-medium flex items-center gap-1.5 cursor-pointer disabled:opacity-50 shrink-0"
            style={{ background: 'var(--v-surface)', color: 'var(--v-text)' }}
          >
            <RefreshCw size={12} className={checking ? 'animate-spin' : ''} />
            {checking ? '检查中...' : '检查更新'}
          </button>
        </div>

        {error && (
          <div
            className="px-3 py-2 rounded-lg text-[11px] leading-relaxed"
            style={{ background: 'rgba(239, 68, 68, 0.12)', color: '#ef4444' }}
          >
            {error}
          </div>
        )}

        {activeVersion && (
          <div
            className="p-3 rounded-xl space-y-2.5"
            style={{ background: 'var(--v-surface)', border: '1px solid var(--v-border-subtle)' }}
          >
            <div className="flex items-center justify-between gap-2">
              <div className="font-medium text-xs" style={{ color: 'var(--v-text)' }}>
                {effectiveReleaseName}
              </div>
              {effectiveAssetName && (
                <span className="text-[10.5px] font-mono" style={{ color: 'var(--v-text-muted)' }}>
                  {effectiveAssetName}
                  {result?.asset_size ? ` (${formatBytes(result.asset_size)})` : ''}
                </span>
              )}
            </div>

            {effectiveSha256 && (
              <div
                className="flex items-center gap-1.5 text-[10.5px]"
                style={{ color: 'var(--v-text-muted)' }}
              >
                <ShieldCheck size={12} style={{ color: '#10b981' }} />
                <span>
                  {downloadedPath
                    ? '已完成 SHA-256 完整性校验，安装前将自动执行二次复核'
                    : '下载完成后将自动执行 SHA-256 完整性校验'}
                </span>
              </div>
            )}

            {effectiveReleaseNotes && (
              <div>
                <button
                  type="button"
                  onClick={() => setNotesExpanded((v) => !v)}
                  className="text-[11px] flex items-center gap-1 cursor-pointer mb-1"
                  style={{ color: 'var(--v-accent-text)' }}
                >
                  {notesExpanded ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
                  {notesExpanded ? '收起更新说明' : '查看更新说明'}
                </button>
                {notesExpanded && (
                  <div
                    className="max-h-28 overflow-y-auto p-2.5 rounded-lg text-[11px] whitespace-pre-wrap leading-relaxed select-text"
                    style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
                  >
                    {effectiveReleaseNotes}
                  </div>
                )}
              </div>
            )}

            {downloading && progress && (
              <div className="space-y-1">
                <div className="flex items-center justify-between text-[10.5px]" style={{ color: 'var(--v-text-muted)' }}>
                  <span>
                    {progress.stage === 'verifying'
                      ? '正在校验安装包完整性...'
                      : `正在下载 ${formatBytes(progress.downloaded_bytes)}${
                          progress.total_bytes ? ` / ${formatBytes(progress.total_bytes)}` : ''
                        }`}
                  </span>
                  <span className="font-mono">{Math.round(progress.percent)}%</span>
                </div>
                <div className="w-full h-1.5 rounded-full overflow-hidden" style={{ background: 'var(--v-input-bg)' }}>
                  <div
                    className="h-full rounded-full transition-all duration-150"
                    style={{
                      width: `${Math.max(3, Math.min(100, progress.percent))}%`,
                      background: 'var(--v-accent)',
                    }}
                  />
                </div>
              </div>
            )}

            <div className="flex items-center justify-between gap-2 pt-0.5 flex-wrap">
              <div className="flex items-center gap-2 flex-wrap">
                {downloadedPath ? (
                  <>
                    <button
                      type="button"
                      onClick={() => void updater.installNow(true, true)}
                      className="px-3 py-1.5 rounded-lg text-[11px] font-medium text-white flex items-center gap-1.5 cursor-pointer"
                      style={{ background: '#10b981' }}
                    >
                      <CheckCircle2 size={12} />
                      静默安装并重启
                    </button>
                    <button
                      type="button"
                      onClick={() => void updater.installNow(false, true)}
                      className="px-2.5 py-1.5 rounded-lg text-[11px] cursor-pointer"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
                      title="打开常规安装向导手动安装"
                    >
                      向导安装
                    </button>
                  </>
                ) : downloading ? (
                  <button
                    type="button"
                    onClick={() => void updater.cancelDownload()}
                    className="px-3 py-1.5 rounded-lg text-[11px] font-medium flex items-center gap-1.5 cursor-pointer"
                    style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
                  >
                    <X size={12} />
                    取消下载
                  </button>
                ) : result?.download_url ? (
                  <button
                    type="button"
                    onClick={() => void updater.startDownload(false)}
                    className="px-3 py-1.5 rounded-lg text-[11px] font-medium text-white flex items-center gap-1.5 cursor-pointer"
                    style={{ background: 'var(--v-accent)' }}
                  >
                    <Download size={12} />
                    下载更新包
                  </button>
                ) : null}

                <button
                  type="button"
                  onClick={() => void openExternalUrl(effectiveReleaseUrl)}
                  className="px-2.5 py-1.5 rounded-lg text-[11px] flex items-center gap-1 cursor-pointer"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
                >
                  <ExternalLink size={11} />
                  发行页
                </button>
              </div>

              {!downloadedPath && !downloading && (
                <button
                  type="button"
                  onClick={() => {
                    const nextIgnored = isIgnored ? '' : activeVersion;
                    onSaveSettings({ ignored_update_version: nextIgnored });
                    onToast(
                      nextIgnored ? `已忽略 v${nextIgnored} 更新提醒` : '已恢复该版本的更新提醒',
                      'info'
                    );
                  }}
                  className="text-[11px] cursor-pointer hover:underline"
                  style={{ color: 'var(--v-text-muted)' }}
                >
                  {isIgnored ? '取消忽略' : '忽略此版本'}
                </button>
              )}
            </div>
          </div>
        )}

        {/* Update Mode Selector */}
        <div
          className="pt-2.5 space-y-2.5"
          style={{ borderTop: '1px solid var(--v-border-subtle)' }}
        >
          <div>
            <div className="font-medium mb-1.5">自动更新策略</div>
            <div className="grid grid-cols-3 gap-1.5">
              {([
                ['auto_silent', '静默自动更新'],
                ['notify_only', '仅检查提醒'],
                ['manual', '仅手动检查'],
              ] as const).map(([m, lbl]) => (
                <button
                  key={m}
                  type="button"
                  onClick={() => handleModeChange(m)}
                  className="py-1.5 px-2 rounded-lg text-[11px] border cursor-pointer transition"
                  style={{
                    background: settings.update_mode === m ? 'var(--v-accent-soft)' : 'var(--v-surface)',
                    borderColor: settings.update_mode === m ? 'var(--v-accent)' : 'transparent',
                    color: settings.update_mode === m ? 'var(--v-accent-text)' : 'var(--v-text-sec)',
                  }}
                >
                  {lbl}
                </button>
              ))}
            </div>
          </div>

          {settings.update_mode === 'auto_silent' && (
            <div className="flex items-center justify-between gap-2 pt-1">
              <div>
                <div className="font-medium">退出应用时自动静默应用更新</div>
                <div className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                  更新包已在后台校验就绪时，退出 VelaChat 自动无感完成覆盖安装
                </div>
              </div>
              <button
                type="button"
                onClick={() => onSaveSettings({ apply_update_on_exit: !settings.apply_update_on_exit })}
                className="px-3 py-1 rounded-full text-[11px] text-white cursor-pointer shrink-0"
                style={{ background: settings.apply_update_on_exit ? 'var(--v-accent)' : '#71717a' }}
              >
                {settings.apply_update_on_exit ? '已开启' : '已关闭'}
              </button>
            </div>
          )}
        </div>
      </div>

      {/* Architecture, Privacy & Open-Source Notice */}
      <div
        className="p-3.5 rounded-xl space-y-2 leading-relaxed"
        style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
      >
        <div className="flex items-center justify-between gap-2">
          <div className="font-medium" style={{ color: 'var(--v-text)' }}>
            使用协议、免责声明与开源许可
          </div>
          <span className="text-[10.5px] font-mono" style={{ color: '#10b981' }}>
            {settings.accepted_terms_version === CURRENT_TERMS_VERSION
              ? `已同意 v${CURRENT_TERMS_VERSION}`
              : '未确认'}
          </span>
        </div>
        <p className="text-[11px]">
          VelaChat 采用本地优先（Local-First）架构，消息记录、身份密钥与媒体缓存均存储于本地设备，不提供中心化聊天服务器。使用本软件需遵守所在地法律法规及 Apache-2.0 开源许可。
        </p>

        <button
          type="button"
          onClick={() => setTermsExpanded((v) => !v)}
          className="text-[11px] flex items-center gap-1 cursor-pointer"
          style={{ color: 'var(--v-accent-text)' }}
        >
          {termsExpanded ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
          {termsExpanded ? '收起完整协议与免责声明' : '查看完整使用协议与免责声明'}
        </button>

        {termsExpanded && (
          <div
            className="max-h-44 overflow-y-auto p-3 rounded-lg space-y-2.5 text-[11px] leading-relaxed select-text"
            style={{ background: 'var(--v-surface)', border: '1px solid var(--v-border-subtle)' }}
          >
            <p className="font-medium" style={{ color: 'var(--v-text)' }}>
              {TERMS_INTRO}
            </p>
            {TERMS_SECTIONS.map((sec) => (
              <div key={sec.title} className="space-y-1">
                <div className="font-semibold" style={{ color: 'var(--v-text)' }}>
                  {sec.title}
                </div>
                <ul className="space-y-0.5 pl-4 list-disc">
                  {sec.items.map((item, idx) => (
                    <li key={idx}>{item}</li>
                  ))}
                </ul>
              </div>
            ))}
          </div>
        )}

        <div
          className="pt-2 flex items-center justify-between gap-2 text-[11px] flex-wrap"
          style={{ borderTop: '1px solid var(--v-border-subtle)' }}
        >
          <span style={{ color: 'var(--v-text-muted)' }}>
            开源许可：{appInfo.license} License
          </span>
          <div className="flex items-center gap-3">
            <button
              type="button"
              onClick={() => void openExternalUrl(appInfo.repo_url)}
              className="flex items-center gap-1 cursor-pointer hover:underline"
              style={{ color: 'var(--v-accent-text)' }}
            >
              GitHub 仓库
              <ExternalLink size={11} />
            </button>
            <button
              type="button"
              onClick={() => void openExternalUrl(appInfo.releases_url)}
              className="flex items-center gap-1 cursor-pointer hover:underline"
              style={{ color: 'var(--v-accent-text)' }}
            >
              版本历史
              <ExternalLink size={11} />
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
