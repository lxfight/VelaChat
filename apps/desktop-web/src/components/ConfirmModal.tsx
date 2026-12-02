import { AlertTriangle, X } from 'lucide-react';

export interface ConfirmDialogState {
  title: string;
  description: string;
  confirmText?: string;
  danger?: boolean;
  onConfirm: () => Promise<void> | void;
}

export function ConfirmModal({
  state,
  isExiting = false,
  onClose,
}: {
  state: ConfirmDialogState;
  isExiting?: boolean;
  onClose: () => void;
}) {
  return (
    <div
      className={`fixed inset-0 z-50 flex items-center justify-center p-6 ${
        isExiting ? 'v-backdrop-exit' : 'v-backdrop-enter'
      }`}
      style={{ background: 'var(--v-overlay)', backdropFilter: 'blur(2px)' }}
      onClick={onClose}
    >
      <div
        className={`w-full max-w-[390px] rounded-2xl shadow-2xl overflow-hidden ${
          isExiting ? 'v-modal-exit' : 'v-modal-enter'
        }`}
        style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          className="px-5 py-3.5 flex items-center justify-between"
          style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
        >
          <div className="flex items-center gap-2 text-sm font-semibold">
            {state.danger && <AlertTriangle size={16} className="text-red-500 shrink-0" />}
            <span>{state.title}</span>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-muted)' }}
          >
            <X size={15} />
          </button>
        </div>

        <div className="p-5 space-y-4 text-xs">
          <p className="leading-relaxed" style={{ color: 'var(--v-text-sec)' }}>
            {state.description}
          </p>
          <div className="flex justify-end gap-2">
            <button
              type="button"
              onClick={onClose}
              className="px-4 py-1.5 rounded-lg cursor-pointer"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
            >
              取消
            </button>
            <button
              type="button"
              onClick={async () => {
                await state.onConfirm();
                onClose();
              }}
              className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer hover:opacity-90"
              style={{ background: state.danger ? '#ef4444' : 'var(--v-accent)' }}
            >
              {state.confirmText || '确认'}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
