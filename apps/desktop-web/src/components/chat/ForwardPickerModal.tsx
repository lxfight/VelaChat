import { useMemo, useState } from 'react';
import { Check, Forward, Search, X } from 'lucide-react';
import type { Conversation } from '../../types';
import type { EntityRegistry } from '../../entities';
import { Avatar } from '../Avatar';

interface ForwardPickerModalProps {
  conversations: Conversation[];
  entities: EntityRegistry;
  mediaBaseUrl: string;
  selectedCount: number;
  merged: boolean;
  onConfirm: (targetConvId: string, comment: string) => Promise<void>;
  onClose: () => void;
}

export function ForwardPickerModal({
  conversations,
  entities,
  mediaBaseUrl,
  selectedCount,
  merged,
  onConfirm,
  onClose,
}: ForwardPickerModalProps) {
  const [query, setQuery] = useState('');
  const [targetId, setTargetId] = useState<string>(conversations[0]?.id || '');
  const [comment, setComment] = useState('');
  const [sending, setSending] = useState(false);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return conversations;
    return conversations.filter((c) => {
      const rc = entities.resolveConversation(c);
      return rc.title.toLowerCase().includes(q) || String(c.numeric_id).includes(q);
    });
  }, [conversations, entities, query]);

  const handleSubmit = async () => {
    if (!targetId || sending) return;
    setSending(true);
    try {
      await onConfirm(targetId, comment.trim());
      onClose();
    } finally {
      setSending(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-6 v-backdrop-enter"
      style={{ background: 'var(--v-overlay)', backdropFilter: 'blur(2px)' }}
      onClick={onClose}
    >
      <div
        className="w-full max-w-[440px] max-h-[78vh] flex flex-col rounded-2xl shadow-2xl overflow-hidden v-modal-enter"
        style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          className="px-5 py-3.5 shrink-0 flex items-center justify-between"
          style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
        >
          <div className="flex items-center gap-2">
            <Forward size={16} style={{ color: 'var(--v-accent)' }} />
            <span className="text-sm font-semibold">
              {merged ? '合并转发' : '逐条转发'} ({selectedCount} 条消息)
            </span>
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

        <div className="px-4 pt-3 pb-2 shrink-0">
          <div
            className="h-8 px-2.5 rounded-lg flex items-center gap-1.5 text-xs"
            style={{ background: 'var(--v-input-bg)' }}
          >
            <Search size={13} style={{ color: 'var(--v-text-muted)' }} />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索目标群聊或私聊..."
              className="flex-1 bg-transparent outline-none select-text"
              style={{ color: 'var(--v-text)' }}
            />
          </div>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto vela-scroll px-3 py-1 space-y-1">
          {filtered.map((c) => {
            const rc = entities.resolveConversation(c);
            const active = targetId === c.id;
            return (
              <button
                key={c.id}
                type="button"
                onClick={() => setTargetId(c.id)}
                className="w-full px-2.5 py-2 rounded-xl flex items-center gap-2.5 text-left cursor-pointer transition-colors"
                style={{
                  background: active ? 'var(--v-accent-soft)' : 'transparent',
                }}
              >
                <Avatar
                  blobHash={rc.avatarBlob}
                  mediaBaseUrl={mediaBaseUrl}
                  seed={c.id}
                  name={rc.title}
                  size={34}
                />
                <div className="flex-1 min-w-0">
                  <div className="text-xs font-medium truncate">{rc.title}</div>
                  <div className="text-[10.5px]" style={{ color: 'var(--v-text-muted)' }}>
                    {c.kind === 'group' ? '群聊' : '私聊'} · {c.numeric_id}
                  </div>
                </div>
                {active && (
                  <span
                    className="w-5 h-5 rounded-full flex items-center justify-center text-white shrink-0"
                    style={{ background: 'var(--v-accent)' }}
                  >
                    <Check size={12} />
                  </span>
                )}
              </button>
            );
          })}
          {filtered.length === 0 && (
            <div className="py-8 text-center text-xs" style={{ color: 'var(--v-text-muted)' }}>
              未找到匹配的会话
            </div>
          )}
        </div>

        <div
          className="p-4 shrink-0 space-y-2.5 text-xs"
          style={{ borderTop: '1px solid var(--v-border-subtle)' }}
        >
          <input
            value={comment}
            onChange={(e) => setComment(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault();
                void handleSubmit();
              }
            }}
            placeholder="给对方留句话（可选）..."
            className="w-full h-9 px-3 rounded-lg outline-none select-text"
            style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
          />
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
              disabled={!targetId || sending}
              onClick={() => void handleSubmit()}
              className="v-pressable px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer disabled:opacity-45"
              style={{ background: 'var(--v-accent)' }}
            >
              {sending ? '转发中...' : '确认转发'}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
