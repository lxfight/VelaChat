import React from 'react';
import { X } from 'lucide-react';

export function ModalShell({
  title,
  maxWidth = 450,
  isExiting = false,
  onClose,
  children,
}: {
  title: string;
  maxWidth?: number;
  isExiting?: boolean;
  onClose: () => void;
  children: React.ReactNode;
}) {
  return (
    <div
      className={`w-full rounded-2xl shadow-2xl overflow-hidden ${
        isExiting ? 'v-modal-exit' : 'v-modal-enter'
      }`}
      style={{ maxWidth, background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
      onClick={(e) => e.stopPropagation()}
    >
      <div
        className="px-5 py-3.5 flex items-center justify-between"
        style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
      >
        <span className="text-sm font-semibold truncate">{title}</span>
        <button
          type="button"
          onClick={onClose}
          className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5 shrink-0"
          style={{ color: 'var(--v-text-muted)' }}
        >
          <X size={15} />
        </button>
      </div>
      <div className="p-5">{children}</div>
    </div>
  );
}
