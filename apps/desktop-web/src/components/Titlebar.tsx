import { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import appIcon from '../assets/app-icon.png';

interface TitlebarProps {
  onCloseToTrayNotice?: () => void;
  closeToTray: boolean;
  readyUpdateVersion?: string | null;
  onApplyReadyUpdate?: () => void;
}

export function Titlebar({
  closeToTray,
  onCloseToTrayNotice,
  readyUpdateVersion,
  onApplyReadyUpdate,
}: TitlebarProps) {
  const win = getCurrentWindow();
  const [maximized, setMaximized] = useState(false);
  const isMac =
    typeof navigator !== 'undefined' &&
    (/Mac/i.test(navigator.platform) || /Macintosh|Mac OS X/i.test(navigator.userAgent));

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    const syncState = () => {
      void win
        .isMaximized()
        .then((val) => {
          if (!cancelled) setMaximized(val);
        })
        .catch(() => {});
    };
    syncState();
    void win
      .onResized(() => {
        syncState();
      })
      .then((fn) => {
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
  }, [win]);

  const handleMinimize = () => {
    void win.minimize();
  };

  const handleToggleMaximize = () => {
    void win.toggleMaximize().then(() => win.isMaximized().then(setMaximized)).catch(() => {});
  };

  const handleClose = () => {
    if (closeToTray) {
      onCloseToTrayNotice?.();
    }
    void win.close();
  };

  if (isMac) {
    return (
      <div
        data-tauri-drag-region
        onDoubleClick={handleToggleMaximize}
        className="h-9 shrink-0 flex items-center justify-between px-3.5 select-none"
        style={{
          background: 'var(--v-titlebar)',
          borderBottom: '1px solid var(--v-border-subtle)',
        }}
      >
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={handleClose}
            title={closeToTray ? '最小化到菜单栏' : '退出 VelaChat'}
            className="w-3 h-3 rounded-full cursor-pointer transition hover:brightness-90"
            style={{ background: '#ff5f57', border: '0.5px solid rgba(0,0,0,0.16)' }}
          />
          <button
            type="button"
            onClick={handleMinimize}
            title="最小化"
            className="w-3 h-3 rounded-full cursor-pointer transition hover:brightness-90"
            style={{ background: '#febc2e', border: '0.5px solid rgba(0,0,0,0.16)' }}
          />
          <button
            type="button"
            onClick={handleToggleMaximize}
            title={maximized ? '向下还原' : '最大化'}
            className="w-3 h-3 rounded-full cursor-pointer transition hover:brightness-90"
            style={{ background: '#28c840', border: '0.5px solid rgba(0,0,0,0.16)' }}
          />
        </div>

        <div data-tauri-drag-region className="flex items-center gap-2 pointer-events-none">
          <img
            src={appIcon}
            alt="VelaChat"
            className="w-[18px] h-[18px] object-contain shrink-0"
            draggable={false}
          />
          <span className="text-xs font-medium" style={{ color: 'var(--v-text-sec)' }}>
            VelaChat
          </span>
        </div>

        <div className="flex items-center gap-2">
          {readyUpdateVersion && onApplyReadyUpdate ? (
            <button
              type="button"
              onClick={onApplyReadyUpdate}
              title={`新版本 v${readyUpdateVersion} 已在后台完成下载与校验，点击静默更新并重启`}
              className="px-2 py-0.5 rounded-full text-[10.5px] font-medium text-white cursor-pointer transition hover:brightness-110"
              style={{ background: '#10b981' }}
            >
              更新就绪 v{readyUpdateVersion}
            </button>
          ) : (
            <div className="w-12" />
          )}
        </div>
      </div>
    );
  }

  return (
    <div
      data-tauri-drag-region
      onDoubleClick={handleToggleMaximize}
      className="h-9 shrink-0 flex items-center justify-between px-3.5 select-none"
      style={{
        background: 'var(--v-titlebar)',
        borderBottom: '1px solid var(--v-border-subtle)',
      }}
    >
      <div data-tauri-drag-region className="flex items-center gap-2 pointer-events-none">
        <img
          src={appIcon}
          alt="VelaChat"
          className="w-[18px] h-[18px] object-contain shrink-0"
          draggable={false}
        />
        <span className="text-xs font-medium" style={{ color: 'var(--v-text-sec)' }}>
          VelaChat
        </span>
      </div>

      <div className="flex items-center gap-1">
        {readyUpdateVersion && onApplyReadyUpdate && (
          <button
            type="button"
            onClick={onApplyReadyUpdate}
            title={`新版本 v${readyUpdateVersion} 已在后台完成下载与校验，点击静默安装并重启`}
            className="mr-1.5 px-2.5 py-0.5 rounded-full text-[10.5px] font-medium text-white cursor-pointer transition hover:brightness-110"
            style={{ background: '#10b981' }}
          >
            v{readyUpdateVersion} 已就绪 · 重启更新
          </button>
        )}
        <button
          type="button"
          onClick={handleMinimize}
          title="最小化"
          className="w-8 h-6 rounded flex items-center justify-center cursor-pointer transition hover:bg-black/10"
          style={{ color: 'var(--v-text-sec)' }}
        >
          <svg width="10" height="10" viewBox="0 0 10 10">
            <path d="M1 5h8" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
          </svg>
        </button>
        <button
          type="button"
          onClick={handleToggleMaximize}
          title={maximized ? '向下还原' : '最大化'}
          className="w-8 h-6 rounded flex items-center justify-center cursor-pointer transition hover:bg-black/10"
          style={{ color: 'var(--v-text-sec)' }}
        >
          {maximized ? (
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none">
              <path d="M3 3V1.5h5.5V7H7" stroke="currentColor" strokeWidth="1.1" strokeLinejoin="round" />
              <rect x="1.5" y="3" width="5.5" height="5.5" rx="0.8" stroke="currentColor" strokeWidth="1.1" />
            </svg>
          ) : (
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none">
              <rect x="1.5" y="1.5" width="7" height="7" rx="1" stroke="currentColor" strokeWidth="1.15" />
            </svg>
          )}
        </button>
        <button
          type="button"
          onClick={handleClose}
          title={closeToTray ? '最小化到系统托盘' : '退出 VelaChat'}
          className="w-8 h-6 rounded flex items-center justify-center cursor-pointer transition hover:bg-red-500 hover:text-white"
          style={{ color: 'var(--v-text-sec)' }}
        >
          <svg width="10" height="10" viewBox="0 0 10 10">
            <path d="M2 2l6 6M8 2l-6 6" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
          </svg>
        </button>
      </div>
    </div>
  );
}
