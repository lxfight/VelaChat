import { useState } from 'react';
import { Check, Copy, Megaphone, Pencil, Pin, PinOff, Plus, Trash2, X } from 'lucide-react';
import {
  type Conversation,
  type GroupAnnouncement,
  formatDateYMD,
  formatTimeHM,
} from '../types';
import { dispatchCommand } from '../api';
import type { ConfirmDialogState } from './ConfirmModal';

interface GroupAnnouncementsModalProps {
  conversation: Conversation;
  announcements: GroupAnnouncement[];
  canManage: boolean;
  isExiting?: boolean;
  onClose: () => void;
  onConfirm: (cfg: ConfirmDialogState) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

export function GroupAnnouncementsModal({
  conversation,
  announcements,
  canManage,
  isExiting = false,
  onClose,
  onConfirm,
  onToast,
}: GroupAnnouncementsModalProps) {
  const [newContent, setNewContent] = useState('');
  const [pinNew, setPinNew] = useState(true);
  const [submitting, setSubmitting] = useState(false);

  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState('');
  const [savingEdit, setSavingEdit] = useState(false);

  const handlePublish = async () => {
    const trimmed = newContent.trim();
    if (!trimmed || submitting) return;
    setSubmitting(true);
    try {
      await dispatchCommand({
        ApplyGovernance: {
          group_id: conversation.id,
          action: {
            kind: 'create_announcement',
            id: null,
            content: trimmed,
            pinned: pinNew,
          },
        },
      });
      setNewContent('');
      onToast(pinNew ? '群公告已发布并置顶' : '群公告已发布', 'success');
    } catch (err) {
      onToast(`发布公告失败: ${String(err)}`, 'error');
    } finally {
      setSubmitting(false);
    }
  };

  const handleTogglePin = async (ann: GroupAnnouncement) => {
    try {
      await dispatchCommand({
        ApplyGovernance: {
          group_id: conversation.id,
          action: {
            kind: 'pin_announcement',
            id: ann.id,
            pinned: !ann.pinned,
          },
        },
      });
      onToast(ann.pinned ? '已取消置顶公告' : '已置顶该公告到聊天顶部', 'success');
    } catch (err) {
      onToast(`操作失败: ${String(err)}`, 'error');
    }
  };

  const handleSaveEdit = async (id: string) => {
    const trimmed = editDraft.trim();
    if (!trimmed || savingEdit) return;
    setSavingEdit(true);
    try {
      await dispatchCommand({
        ApplyGovernance: {
          group_id: conversation.id,
          action: {
            kind: 'update_announcement',
            id,
            content: trimmed,
          },
        },
      });
      setEditingId(null);
      setEditDraft('');
      onToast('群公告已更新', 'success');
    } catch (err) {
      onToast(`更新公告失败: ${String(err)}`, 'error');
    } finally {
      setSavingEdit(false);
    }
  };

  const handleDelete = (ann: GroupAnnouncement) => {
    onConfirm({
      title: '删除群公告',
      description: '确定要删除这条群公告吗？此操作不可撤销。',
      confirmText: '确认删除',
      danger: true,
      onConfirm: async () => {
        try {
          await dispatchCommand({
            ApplyGovernance: {
              group_id: conversation.id,
              action: {
                kind: 'delete_announcement',
                id: ann.id,
              },
            },
          });
          if (editingId === ann.id) {
            setEditingId(null);
            setEditDraft('');
          }
          onToast('群公告已删除', 'success');
        } catch (err) {
          onToast(`删除公告失败: ${String(err)}`, 'error');
        }
      },
    });
  };

  return (
    <div
      className={`w-[92%] max-w-[560px] max-h-[82vh] flex flex-col rounded-2xl shadow-2xl overflow-hidden ${
        isExiting ? 'v-modal-exit' : 'v-modal-enter'
      }`}
      style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
      onClick={(e) => e.stopPropagation()}
    >
      {/* Header */}
      <div
        className="px-5 py-3.5 shrink-0 flex items-center justify-between gap-2"
        style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
      >
        <div className="flex items-center gap-2 min-w-0">
          <Megaphone size={16} style={{ color: 'var(--v-accent)' }} className="shrink-0" />
          <span className="text-sm font-semibold truncate">群公告 · {conversation.title}</span>
          <span
            className="px-2 py-0.5 rounded-full text-[10.5px] shrink-0"
            style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-muted)' }}
          >
            共 {announcements.length} 条
          </span>
        </div>
        <button
          type="button"
          onClick={onClose}
          className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5 shrink-0"
          style={{ color: 'var(--v-text-muted)' }}
        >
          <X size={15} />
        </button>
      </div>

      {/* Admin Composer */}
      {canManage && (
        <div
          className="px-5 py-3.5 shrink-0 space-y-2.5 text-xs"
          style={{ background: 'var(--v-canvas)', borderBottom: '1px solid var(--v-border-subtle)' }}
        >
          <textarea
            rows={3}
            value={newContent}
            onChange={(e) => setNewContent(e.target.value)}
            onKeyDown={(e) => {
              if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
                e.preventDefault();
                void handlePublish();
              }
            }}
            placeholder="输入新的群公告内容... (Ctrl+Enter 快速发布)"
            className="w-full p-2.5 rounded-xl outline-none resize-none select-text leading-relaxed"
            style={{
              background: 'var(--v-modal-bg)',
              color: 'var(--v-text)',
              border: '1px solid var(--v-border)',
            }}
          />
          <div className="flex items-center justify-between gap-2">
            <label
              className="inline-flex items-center gap-1.5 cursor-pointer select-none text-[11.5px]"
              style={{ color: 'var(--v-text-sec)' }}
            >
              <input
                type="checkbox"
                checked={pinNew}
                onChange={(e) => setPinNew(e.target.checked)}
                className="accent-[var(--v-accent)] cursor-pointer"
              />
              <span>发布并置顶到聊天顶部（每群最多置顶 1 条）</span>
            </label>
            <button
              type="button"
              disabled={!newContent.trim() || submitting}
              onClick={() => void handlePublish()}
              className="v-pressable inline-flex items-center gap-1 px-3.5 py-1.5 rounded-lg text-white font-medium cursor-pointer disabled:opacity-45 disabled:cursor-default"
              style={{ background: 'var(--v-accent)' }}
            >
              <Plus size={13} />
              <span>{submitting ? '发布中...' : '发布公告'}</span>
            </button>
          </div>
        </div>
      )}

      {/* Announcement List */}
      <div className="flex-1 min-h-0 overflow-y-auto vela-scroll p-5 space-y-3">
        {announcements.length === 0 ? (
          <div className="py-12 text-center space-y-1.5">
            <Megaphone size={26} className="mx-auto opacity-30" />
            <div className="text-xs font-medium" style={{ color: 'var(--v-text-sec)' }}>
              暂无群公告
            </div>
            <div className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
              {canManage ? '在上方输入内容即可发布群内首条公告' : '群主或管理员发布的公告会显示在这里'}
            </div>
          </div>
        ) : (
          announcements.map((ann) => {
            const isEditing = editingId === ann.id;
            const edited = ann.updated_at > ann.created_at + 1000;
            return (
              <div
                key={ann.id}
                className="rounded-xl p-3.5 space-y-2 transition-colors"
                style={{
                  background: ann.pinned ? 'var(--v-accent-soft)' : 'var(--v-input-bg)',
                  borderLeft: ann.pinned ? '3px solid var(--v-accent)' : '3px solid transparent',
                }}
              >
                <div className="flex items-center justify-between gap-2 text-[11px]">
                  <div className="flex items-center gap-1.5 min-w-0 flex-wrap">
                    {ann.pinned && (
                      <span
                        className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded-md text-[10px] font-semibold text-white shrink-0"
                        style={{ background: 'var(--v-accent)' }}
                      >
                        <Pin size={9.5} /> 已置顶
                      </span>
                    )}
                    <span className="font-medium truncate" style={{ color: 'var(--v-text)' }}>
                      {ann.author_name || '管理员'}
                    </span>
                    <span style={{ color: 'var(--v-text-muted)' }}>
                      {formatDateYMD(ann.created_at)} {formatTimeHM(ann.created_at)}
                      {edited ? ' · 已编辑' : ''}
                    </span>
                  </div>

                  <div className="flex items-center gap-0.5 shrink-0">
                    <button
                      type="button"
                      onClick={() => {
                        void navigator.clipboard.writeText(ann.content);
                        onToast('已复制公告内容', 'success');
                      }}
                      title="复制公告"
                      className="v-pressable w-6 h-6 rounded-md flex items-center justify-center cursor-pointer hover:bg-black/5"
                      style={{ color: 'var(--v-text-muted)' }}
                    >
                      <Copy size={12} />
                    </button>
                    {canManage && (
                      <>
                        <button
                          type="button"
                          onClick={() => void handleTogglePin(ann)}
                          title={ann.pinned ? '取消置顶' : '置顶到聊天顶部'}
                          className="v-pressable w-6 h-6 rounded-md flex items-center justify-center cursor-pointer hover:bg-black/5"
                          style={{ color: ann.pinned ? 'var(--v-accent-text)' : 'var(--v-text-muted)' }}
                        >
                          {ann.pinned ? <PinOff size={12.5} /> : <Pin size={12.5} />}
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            if (isEditing) {
                              setEditingId(null);
                              setEditDraft('');
                            } else {
                              setEditingId(ann.id);
                              setEditDraft(ann.content);
                            }
                          }}
                          title="编辑公告"
                          className="v-pressable w-6 h-6 rounded-md flex items-center justify-center cursor-pointer hover:bg-black/5"
                          style={{ color: 'var(--v-text-muted)' }}
                        >
                          <Pencil size={12} />
                        </button>
                        <button
                          type="button"
                          onClick={() => handleDelete(ann)}
                          title="删除公告"
                          className="v-pressable w-6 h-6 rounded-md flex items-center justify-center cursor-pointer hover:bg-black/5 text-red-500"
                        >
                          <Trash2 size={12} />
                        </button>
                      </>
                    )}
                  </div>
                </div>

                {isEditing ? (
                  <div className="space-y-2 text-xs">
                    <textarea
                      rows={3}
                      value={editDraft}
                      onChange={(e) => setEditDraft(e.target.value)}
                      className="w-full p-2.5 rounded-lg outline-none resize-none select-text leading-relaxed"
                      style={{
                        background: 'var(--v-modal-bg)',
                        color: 'var(--v-text)',
                        border: '1px solid var(--v-border)',
                      }}
                    />
                    <div className="flex justify-end gap-1.5">
                      <button
                        type="button"
                        onClick={() => {
                          setEditingId(null);
                          setEditDraft('');
                        }}
                        className="px-2.5 py-1 rounded-md cursor-pointer"
                        style={{ background: 'var(--v-modal-bg)', color: 'var(--v-text-sec)' }}
                      >
                        取消
                      </button>
                      <button
                        type="button"
                        disabled={!editDraft.trim() || savingEdit}
                        onClick={() => void handleSaveEdit(ann.id)}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded-md text-white cursor-pointer disabled:opacity-50"
                        style={{ background: 'var(--v-accent)' }}
                      >
                        <Check size={12} /> 保存
                      </button>
                    </div>
                  </div>
                ) : (
                  <div
                    className="text-[12.5px] leading-relaxed whitespace-pre-wrap break-words select-text"
                    style={{ color: 'var(--v-text)' }}
                  >
                    {ann.content}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
