import { useEffect, useRef, useState } from 'react';
import { CheckCircle2, FileText, LogOut, ShieldAlert } from 'lucide-react';
import { CURRENT_TERMS_VERSION, TERMS_INTRO, TERMS_SECTIONS } from '../constants/terms';
import { exitApp } from '../api';
import appIcon from '../assets/app-icon.png';

interface TermsConsentViewProps {
  onAccept: () => Promise<void>;
}

export function TermsConsentView({ onAccept }: TermsConsentViewProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [hasReachedBottom, setHasReachedBottom] = useState(false);
  const [checked, setChecked] = useState(false);
  const [submitting, setSubmitting] = useState(false);

  const checkScrollPosition = () => {
    const el = scrollRef.current;
    if (!el) return;
    if (el.scrollTop + el.clientHeight >= el.scrollHeight - 16) {
      setHasReachedBottom(true);
    }
  };

  useEffect(() => {
    checkScrollPosition();
    const timer = window.setTimeout(checkScrollPosition, 120);
    window.addEventListener('resize', checkScrollPosition);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener('resize', checkScrollPosition);
    };
  }, []);

  const canAccept = hasReachedBottom && checked && !submitting;

  const handleAccept = async () => {
    if (!canAccept) return;
    setSubmitting(true);
    try {
      await onAccept();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="flex-1 min-h-0 flex items-center justify-center p-6 overflow-hidden"
      style={{ background: 'var(--v-canvas)' }}
    >
      <div
        className="w-full max-w-[560px] max-h-full rounded-2xl p-6 shadow-xl flex flex-col gap-4"
        style={{
          background: 'var(--v-surface)',
          border: '1px solid var(--v-border-subtle)',
        }}
      >
        {/* Header */}
        <div className="flex items-center justify-between gap-3 shrink-0">
          <div className="flex items-center gap-3">
            <img
              src={appIcon}
              alt="VelaChat"
              className="w-10 h-10 rounded-xl object-contain shrink-0"
              draggable={false}
            />
            <div>
              <h1 className="text-base font-semibold flex items-center gap-2" style={{ color: 'var(--v-text)' }}>
                VelaChat 使用协议与免责声明
                <span
                  className="px-2 py-0.5 rounded-full text-[10px] font-mono font-medium"
                  style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                >
                  v{CURRENT_TERMS_VERSION}
                </span>
              </h1>
              <p className="text-[11px] mt-0.5" style={{ color: 'var(--v-text-muted)' }}>
                首次使用前，请完整阅读并确认同意以下安全边界与免责条款
              </p>
            </div>
          </div>
          <ShieldAlert size={20} style={{ color: 'var(--v-accent)' }} className="shrink-0 opacity-85" />
        </div>

        {/* Scrollable Terms Body */}
        <div
          ref={scrollRef}
          onScroll={checkScrollPosition}
          className="flex-1 min-h-[220px] max-h-[360px] overflow-y-auto rounded-xl p-4 space-y-3.5 text-xs leading-relaxed select-text"
          style={{
            background: 'var(--v-input-bg)',
            border: '1px solid var(--v-border-subtle)',
            color: 'var(--v-text-sec)',
          }}
        >
          <p className="font-medium" style={{ color: 'var(--v-text)' }}>
            {TERMS_INTRO}
          </p>

          {TERMS_SECTIONS.map((sec) => (
            <div key={sec.title} className="space-y-1.5">
              <div className="font-semibold text-[12px]" style={{ color: 'var(--v-text)' }}>
                {sec.title}
              </div>
              <ul className="space-y-1 pl-4 list-disc">
                {sec.items.map((item, idx) => (
                  <li key={idx}>{item}</li>
                ))}
              </ul>
            </div>
          ))}
        </div>

        {/* Read Progress & Checkbox */}
        <div className="space-y-2.5 shrink-0 text-xs">
          <div className="flex items-center justify-between text-[11px]">
            <span
              className="inline-flex items-center gap-1"
              style={{ color: hasReachedBottom ? '#10b981' : 'var(--v-text-muted)' }}
            >
              {hasReachedBottom ? (
                <>
                  <CheckCircle2 size={13} />
                  已滚动阅读至协议末尾
                </>
              ) : (
                <>
                  <FileText size={13} />
                  请向下滚动完整阅读协议内容后方可勾选同意
                </>
              )}
            </span>
          </div>

          <label
            className={`flex items-center gap-2 select-none ${
              hasReachedBottom ? 'cursor-pointer' : 'opacity-50 cursor-not-allowed'
            }`}
            style={{ color: 'var(--v-text)' }}
          >
            <input
              type="checkbox"
              disabled={!hasReachedBottom}
              checked={checked}
              onChange={(e) => setChecked(e.target.checked)}
              className="accent-[#1d9bf0]"
            />
            <span>我已完整阅读、理解并同意《VelaChat 使用协议与免责声明》（v{CURRENT_TERMS_VERSION}）</span>
          </label>

          <div className="flex items-center justify-between gap-3 pt-1">
            <button
              type="button"
              onClick={() => void exitApp()}
              className="px-4 py-2 rounded-xl text-xs font-medium flex items-center gap-1.5 cursor-pointer hover:opacity-90"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
            >
              <LogOut size={13} />
              不同意并退出
            </button>

            <button
              type="button"
              disabled={!canAccept}
              onClick={() => void handleAccept()}
              className="px-5 py-2 rounded-xl text-xs font-medium text-white cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed transition"
              style={{ background: 'var(--v-accent)' }}
            >
              {submitting ? '正在保存...' : '同意并继续'}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
