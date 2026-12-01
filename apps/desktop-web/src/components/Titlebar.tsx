import { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';

interface TitlebarProps {
  onCloseToTrayNotice?: () => void;
  closeToTray: boolean;
}

export function Titlebar({ closeToTray, onCloseToTrayNotice }: TitlebarProps) {
  const win = getCurrentWindow();
  const [maximized, setMaximized] = useState(false);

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
        <div
          className="w-4 h-4 rounded flex items-center justify-center text-[10px] font-bold text-white shadow-xs"
          style={{ background: 'linear-gradient(135deg, #2563eb, #0099ff)' }}
        >
          V
        </div>
        <span className="text-xs font-medium" style={{ color: 'var(--v-text-sec)' }}>
          VelaChat
        </span>
      </div>

      <div className="flex items-center gap-1">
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
