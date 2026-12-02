import React from 'react';
import { CheckSquare, Pencil, RotateCw, Star } from 'lucide-react';
import {
  type ChatMessage,
  type Conversation,
  type MemberRole,
  type MessageReaction,
  type UserProfile,
  plainPreview,
} from '../../types';
import { dispatchCommand, exportConversationJson, exportConversationMarkdown } from '../../api';
import type { ConfirmDialogState } from '../ConfirmModal';

const QUICK_REACTIONS = ['👍', '❤️', '😂', '🔥', '🎉', '👀'];

export type ContextMenuState =
  | { kind: 'conv'; convId: string; x: number; y: number }
  | { kind: 'msg'; convId: string; msg: ChatMessage; x: number; y: number };

interface ChatContextMenuProps {
  ctxMenu: ContextMenuState;
  conversations: Conversation[];
  profile: UserProfile;
  isGroup: boolean;
  myGroupRole: MemberRole;
  reactionsByMsg: Record<string, MessageReaction[]>;
  currentEssenceSet: Set<string>;
  onClose: () => void;
  onReply: (msg: ChatMessage) => void;
  onStartEdit: (msg: ChatMessage) => void;
  onRetryMessage: (convId: string, msgId: string) => void;
  onEnterMultiSelect: (msgId: string) => void;
  onConfirm: (cfg: ConfirmDialogState) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

export function ChatContextMenu({
  ctxMenu,
  conversations,
  profile,
  isGroup,
  myGroupRole,
  reactionsByMsg,
  currentEssenceSet,
  onClose,
  onReply,
  onStartEdit,
  onRetryMessage,
  onEnterMultiSelect,
  onConfirm,
  onToast,
}: ChatContextMenuProps) {
  const showRxnBar =
    ctxMenu.kind === 'msg' &&
    ctxMenu.msg.status !== 'recalled' &&
    ctxMenu.msg.status !== 'streaming';
  const showEssenceBtn =
    showRxnBar && isGroup && (myGroupRole === 'owner' || myGroupRole === 'admin');
  const canEditMsg =
    showRxnBar &&
    ctxMenu.kind === 'msg' &&
    ctxMenu.msg.sender_id === profile.id &&
    ctxMenu.msg.segments.some((s) => s.type === 'text' || s.type === 'at');
  const canRetryMsg =
    ctxMenu.kind === 'msg' &&
    ctxMenu.msg.sender_id === profile.id &&
    ctxMenu.msg.status === 'failed';

  const menuW = showRxnBar ? 228 : 176;
  const menuH =
    ctxMenu.kind === 'conv'
      ? 248
      : showRxnBar
      ? (ctxMenu.msg.sender_id === profile.id ? 240 : 208) +
        (showEssenceBtn ? 34 : 0) +
        (canEditMsg ? 34 : 0) +
        (canRetryMsg ? 34 : 0)
      : 112;

  const flipX = ctxMenu.x + menuW > window.innerWidth - 8;
  const flipY = ctxMenu.y + menuH > window.innerHeight - 8;
  const left = flipX ? Math.max(8, ctxMenu.x - menuW) : Math.max(8, ctxMenu.x);
  const top = flipY ? Math.max(8, ctxMenu.y - menuH) : Math.max(8, ctxMenu.y);
  const origin = `${flipY ? 'bottom' : 'top'} ${flipX ? 'right' : 'left'}`;

  return (
    <div
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
      className={`fixed z-50 flex flex-col ${flipX ? 'items-end' : 'items-start'}`}
      style={{ left, top }}
    >
      {showRxnBar && ctxMenu.kind === 'msg' && (
        <div
          className="v-rxn-bar mb-1.5 inline-flex items-center gap-0.5 px-2 py-1 rounded-full shadow-2xl"
          style={{
            transformOrigin: origin,
            background: 'var(--v-modal-bg)',
            border: '1px solid var(--v-border)',
          }}
        >
          {QUICK_REACTIONS.map((em, idx) => {
            const reactedByMe = (reactionsByMsg[ctxMenu.msg.id] || []).some(
              (r) => r.emoji === em && r.user_id === profile.id
            );
            return (
              <button
                key={em}
                type="button"
                onClick={() => {
                  void dispatchCommand({
                    ToggleReaction: {
                      conversation_id: ctxMenu.convId,
                      message_id: ctxMenu.msg.id,
                      emoji: em,
                    },
                  }).catch((err) => onToast(`回应失败: ${String(err)}`, 'error'));
                  onClose();
                }}
                title={reactedByMe ? `取消 ${em}` : `回应 ${em}`}
                className="v-rxn-emoji w-7 h-7 rounded-full flex items-center justify-center text-[15px] cursor-pointer transition-transform hover:scale-125 active:scale-90"
                style={
                  {
                    '--stagger-i': idx,
                    background: reactedByMe ? 'var(--v-accent-soft)' : 'transparent',
                  } as React.CSSProperties
                }
              >
                {em}
              </button>
            );
          })}
        </div>
      )}

      <div
        className="v-ctx-menu w-44 rounded-xl py-1.5 shadow-2xl text-xs"
        style={{
          transformOrigin: origin,
          background: 'var(--v-modal-bg)',
          border: '1px solid var(--v-border)',
        }}
      >
        {ctxMenu.kind === 'conv' ? (
          (() => {
            const c = conversations.find((x) => x.id === ctxMenu.convId);
            if (!c) return null;
            return (
              <>
                {c.unread_count > 0 && (
                  <button
                    type="button"
                    onClick={() => {
                      void dispatchCommand({ MarkConversationRead: { conversation_id: c.id } });
                      onClose();
                    }}
                    className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                  >
                    标为已读
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => {
                    void dispatchCommand({
                      SetConversationFlags: { conversation_id: c.id, pinned: !c.pinned, muted: null },
                    });
                    onClose();
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                >
                  {c.pinned ? '取消置顶' : '置顶会话'}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    void dispatchCommand({
                      SetConversationFlags: { conversation_id: c.id, pinned: null, muted: !c.muted },
                    });
                    onClose();
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                >
                  {c.muted ? '取消免打扰' : '消息免打扰'}
                </button>
                <div className="my-1" style={{ borderTop: '1px solid var(--v-border-subtle)' }} />
                <button
                  type="button"
                  onClick={async () => {
                    onClose();
                    try {
                      const md = await exportConversationMarkdown(c.id);
                      await navigator.clipboard.writeText(md);
                      onToast('已导出 Markdown 到剪贴板', 'success');
                    } catch (err) {
                      onToast(`导出失败: ${String(err)}`, 'error');
                    }
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                >
                  导出 Markdown
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    onClose();
                    try {
                      const json = await exportConversationJson(c.id);
                      await navigator.clipboard.writeText(json);
                      onToast('已导出 JSON 到剪贴板', 'success');
                    } catch (err) {
                      onToast(`导出失败: ${String(err)}`, 'error');
                    }
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                >
                  导出 JSON
                </button>
                <div className="my-1" style={{ borderTop: '1px solid var(--v-border-subtle)' }} />
                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    onConfirm({
                      title: '清空本地聊天记录',
                      description: `确定清空「${c.title}」的所有本地消息记录吗？此操作不可撤销。`,
                      confirmText: '确认清空',
                      danger: true,
                      onConfirm: async () => {
                        try {
                          await dispatchCommand({ ClearConversationMessages: { conversation_id: c.id } });
                          onToast('本地聊天记录已清空', 'success');
                        } catch (err) {
                          onToast(`清空失败: ${String(err)}`, 'error');
                        }
                      },
                    });
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5 text-red-500"
                >
                  清空本地记录
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    onConfirm({
                      title: '删除会话',
                      description: `确定删除会话「${c.title}」及其本地消息记录吗？此操作不可撤销。`,
                      confirmText: '确认删除',
                      danger: true,
                      onConfirm: async () => {
                        try {
                          await dispatchCommand({ DeleteConversation: { conversation_id: c.id } });
                          onToast(`已删除会话「${c.title}」`, 'success');
                        } catch (err) {
                          onToast(`删除会话失败: ${String(err)}`, 'error');
                        }
                      },
                    });
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5 text-red-500"
                >
                  删除会话
                </button>
              </>
            );
          })()
        ) : (
          <>
            {canRetryMsg && (
              <button
                type="button"
                onClick={() => {
                  onRetryMessage(ctxMenu.convId, ctxMenu.msg.id);
                  onClose();
                }}
                className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5 flex items-center gap-1.5 text-red-500"
              >
                <RotateCw size={12} /> 重新发送
              </button>
            )}
            {ctxMenu.msg.status !== 'recalled' && ctxMenu.msg.status !== 'streaming' && (
              <button
                type="button"
                onClick={() => {
                  onReply(ctxMenu.msg);
                  onClose();
                }}
                className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
              >
                引用回复
              </button>
            )}
            {canEditMsg && (
              <button
                type="button"
                onClick={() => {
                  onStartEdit(ctxMenu.msg);
                  onClose();
                }}
                className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5 flex items-center gap-1.5"
              >
                <Pencil size={12} /> 编辑消息
              </button>
            )}
            <button
              type="button"
              onClick={() => {
                void navigator.clipboard.writeText(plainPreview(ctxMenu.msg.segments));
                onToast('已复制消息原文', 'success');
                onClose();
              }}
              className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
            >
              复制原文
            </button>
            {ctxMenu.msg.status !== 'recalled' && ctxMenu.msg.status !== 'streaming' && (
              <button
                type="button"
                onClick={() => {
                  onEnterMultiSelect(ctxMenu.msg.id);
                  onClose();
                }}
                className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5 flex items-center gap-1.5"
              >
                <CheckSquare size={12} /> 多选 / 转发
              </button>
            )}
            {showEssenceBtn && (() => {
              const alreadyEssence = currentEssenceSet.has(ctxMenu.msg.id);
              return (
                <button
                  type="button"
                  onClick={async () => {
                    const targetConvId = ctxMenu.convId;
                    const targetMsgId = ctxMenu.msg.id;
                    onClose();
                    try {
                      await dispatchCommand({
                        ApplyGovernance: {
                          group_id: targetConvId,
                          action: {
                            kind: 'set_essence_message',
                            message_id: targetMsgId,
                            add: !alreadyEssence,
                          },
                        },
                      });
                      onToast(alreadyEssence ? '已取消群精华消息' : '已设为群精华消息', 'success');
                    } catch (err) {
                      onToast(`设置精华失败: ${String(err)}`, 'error');
                    }
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5 flex items-center gap-1.5"
                  style={{ color: alreadyEssence ? 'var(--v-text-sec)' : '#d97706' }}
                >
                  <Star size={12} fill={alreadyEssence ? 'none' : 'currentColor'} />
                  <span>{alreadyEssence ? '取消精华消息' : '设为精华消息'}</span>
                </button>
              );
            })()}
            <div className="my-1" style={{ borderTop: '1px solid var(--v-border-subtle)' }} />
            {ctxMenu.msg.sender_id === profile.id && ctxMenu.msg.status !== 'recalled' && (
              <button
                type="button"
                onClick={() => {
                  void dispatchCommand({
                    RecallMessage: { conversation_id: ctxMenu.convId, message_id: ctxMenu.msg.id },
                  }).catch((err) => onToast(`撤回失败: ${String(err)}`, 'error'));
                  onClose();
                }}
                className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
              >
                撤回消息
              </button>
            )}
            <button
              type="button"
              onClick={() => {
                void dispatchCommand({
                  DeleteMessageLocal: { conversation_id: ctxMenu.convId, message_id: ctxMenu.msg.id },
                }).catch((err) => onToast(`删除失败: ${String(err)}`, 'error'));
                onClose();
              }}
              className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5 text-red-500"
            >
              仅本地删除
            </button>
          </>
        )}
      </div>
    </div>
  );
}
