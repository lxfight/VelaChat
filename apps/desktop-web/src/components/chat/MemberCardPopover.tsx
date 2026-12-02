import { useState } from 'react';
import { Bot as BotIcon, MessageCircle } from 'lucide-react';
import type { Conversation, MemberRole, UserProfile } from '../../types';
import type { ResolvedActor } from '../../entities';
import { dispatchCommand } from '../../api';
import { Avatar } from '../Avatar';
import type { ConfirmDialogState } from '../ConfirmModal';

interface MemberCardPopoverProps {
  member: ResolvedActor;
  conversation: Conversation;
  profile: UserProfile;
  myGroupRole: MemberRole;
  anchorY: number;
  drawerOpen: boolean;
  drawerWidth: number;
  mediaBaseUrl: string;
  onClose: () => void;
  onInsertMention: (text: string) => void;
  onOpenBotDm: (botId: string) => void;
  onOpenBotWorkbench: (botId: string) => void;
  onConfirm: (cfg: ConfirmDialogState) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

export function MemberCardPopover({
  member,
  conversation,
  profile,
  myGroupRole,
  anchorY,
  drawerOpen,
  drawerWidth,
  mediaBaseUrl,
  onClose,
  onInsertMention,
  onOpenBotDm,
  onOpenBotWorkbench,
  onConfirm,
  onToast,
}: MemberCardPopoverProps) {
  const [editingCardVal, setEditingCardVal] = useState(member.card || member.displayName);
  const [showCardEdit, setShowCardEdit] = useState(false);

  return (
    <div
      onClick={(e) => e.stopPropagation()}
      className="v-popover-down fixed z-40 w-72 rounded-2xl p-4 shadow-2xl space-y-3"
      style={{
        right: drawerOpen ? drawerWidth + 14 : 18,
        top: Math.max(52, Math.min(anchorY - 24, window.innerHeight - 330)),
        background: 'var(--v-modal-bg)',
        border: '1px solid var(--v-border)',
      }}
    >
      <div className="flex items-center gap-3">
        <Avatar
          blobHash={member.avatarBlob}
          mediaBaseUrl={mediaBaseUrl}
          seed={member.id}
          name={member.displayName}
          size={44}
        />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className="font-semibold text-sm truncate">{member.displayName}</span>
            {member.role === 'owner' && (
              <span className="px-1 rounded text-[9px]" style={{ background: '#fef3c7', color: '#b45309' }}>
                群主
              </span>
            )}
            {member.role === 'admin' && (
              <span className="px-1 rounded text-[9px]" style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}>
                管理
              </span>
            )}
            {member.kind === 'bot' && (
              <span className="px-1 rounded text-[9px]" style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}>
                BOT
              </span>
            )}
          </div>
          <div className="text-[11px] truncate" style={{ color: 'var(--v-text-muted)' }}>
            昵称: {member.nickname} · ID: {member.numericId}
          </div>
        </div>
      </div>

      {member.bio && (
        <div
          className="px-2.5 py-1.5 rounded-lg text-[11px] leading-relaxed break-words"
          style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
        >
          {member.bio}
        </div>
      )}

      {(member.id === profile.id || myGroupRole === 'owner' || myGroupRole === 'admin') && (
        <div className="text-xs">
          {showCardEdit ? (
            <div className="flex gap-1.5">
              <input
                value={editingCardVal}
                onChange={(e) => setEditingCardVal(e.target.value)}
                placeholder="输入群名片..."
                className="flex-1 h-7 px-2 rounded-lg outline-none select-text"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
              />
              <button
                type="button"
                onClick={async () => {
                  try {
                    await dispatchCommand({
                      ApplyGovernance: {
                        group_id: conversation.id,
                        action: {
                          kind: 'set_member_card',
                          target_user_id: member.id,
                          card: editingCardVal.trim(),
                        },
                      },
                    });
                    onToast('群名片已更新', 'success');
                    onClose();
                  } catch (err) {
                    onToast(`修改名片失败: ${String(err)}`, 'error');
                  }
                }}
                className="px-2.5 rounded-lg text-white cursor-pointer"
                style={{ background: 'var(--v-accent)' }}
              >
                保存
              </button>
            </div>
          ) : (
            <button
              type="button"
              onClick={() => setShowCardEdit(true)}
              className="text-[11px] cursor-pointer hover:underline"
              style={{ color: 'var(--v-accent-text)' }}
            >
              修改群名片
            </button>
          )}
        </div>
      )}

      <div className="grid grid-cols-2 gap-1.5 text-xs">
        <button
          type="button"
          onClick={() => {
            void dispatchCommand({ SendPoke: { conversation_id: conversation.id, target_id: member.id } }).catch(
              (err) => onToast(`拍一拍失败: ${String(err)}`, 'error')
            );
            onClose();
          }}
          className="py-1.5 rounded-lg cursor-pointer hover:opacity-85"
          style={{ background: 'var(--v-input-bg)' }}
        >
          拍一拍
        </button>
        <button
          type="button"
          onClick={() => {
            onInsertMention(`@${member.displayName} `);
            onClose();
          }}
          className="v-pressable py-1.5 rounded-lg cursor-pointer hover:opacity-85"
          style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
        >
          @提及
        </button>

        {member.kind === 'bot' && (
          <>
            <button
              type="button"
              onClick={() => {
                const bid = member.id;
                onClose();
                onOpenBotDm(bid);
              }}
              className="v-pressable py-1.5 rounded-lg flex items-center justify-center gap-1 cursor-pointer hover:opacity-85"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
            >
              <MessageCircle size={12} /> 发私聊
            </button>
            <button
              type="button"
              onClick={() => {
                const bid = member.id;
                onClose();
                onOpenBotWorkbench(bid);
              }}
              className="v-pressable py-1.5 rounded-lg flex items-center justify-center gap-1 cursor-pointer hover:opacity-85"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
            >
              <BotIcon size={12} /> Bot 工作台
            </button>
          </>
        )}

        {member.role !== 'owner' &&
          member.id !== profile.id &&
          (myGroupRole === 'owner' || myGroupRole === 'admin') && (
            <>
              {myGroupRole === 'owner' && (
                <button
                  type="button"
                  onClick={async () => {
                    const nextRole = member.role === 'admin' ? 'member' : 'admin';
                    try {
                      await dispatchCommand({
                        ApplyGovernance: {
                          group_id: conversation.id,
                          action: {
                            kind: 'set_member_role',
                            target_user_id: member.id,
                            role: nextRole,
                          },
                        },
                      });
                      onToast(nextRole === 'admin' ? '已设为管理员' : '已取消管理员', 'success');
                      onClose();
                    } catch (err) {
                      onToast(`权限设置失败: ${String(err)}`, 'error');
                    }
                  }}
                  className="col-span-2 py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-accent-text)' }}
                >
                  {member.role === 'admin' ? '取消管理员' : '设为管理员'}
                </button>
              )}

              <button
                type="button"
                onClick={async () => {
                  try {
                    await dispatchCommand({
                      ApplyGovernance: {
                        group_id: conversation.id,
                        action: { kind: 'ban_member', target_user_id: member.id, duration_secs: 600 },
                      },
                    });
                    onClose();
                    onToast('已禁言该成员 10 分钟', 'success');
                  } catch (err) {
                    onToast(`禁言失败: ${String(err)}`, 'error');
                  }
                }}
                className="py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                style={{ background: 'var(--v-input-bg)', color: '#d97706' }}
              >
                禁言 10 分
              </button>
              <button
                type="button"
                onClick={async () => {
                  try {
                    await dispatchCommand({
                      ApplyGovernance: {
                        group_id: conversation.id,
                        action: { kind: 'ban_member', target_user_id: member.id, duration_secs: 0 },
                      },
                    });
                    onClose();
                    onToast('已解除禁言', 'success');
                  } catch (err) {
                    onToast(`解禁失败: ${String(err)}`, 'error');
                  }
                }}
                className="py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                style={{ background: 'var(--v-input-bg)', color: '#10b981' }}
              >
                解除禁言
              </button>

              <button
                type="button"
                onClick={() => {
                  onClose();
                  onConfirm({
                    title: member.kind === 'bot' ? '移出本群 Bot' : '踢出群成员',
                    description: `确定将「${member.displayName}」${
                      member.kind === 'bot' ? '移出当前群聊' : '踢出当前群聊'
                    }吗？`,
                    confirmText: member.kind === 'bot' ? '确认移出' : '确认踢出',
                    danger: true,
                    onConfirm: async () => {
                      try {
                        await dispatchCommand(
                          member.kind === 'bot'
                            ? { RemoveBotFromGroup: { group_id: conversation.id, bot_id: member.id } }
                            : {
                                ApplyGovernance: {
                                  group_id: conversation.id,
                                  action: { kind: 'kick_member', target_user_id: member.id },
                                },
                              }
                        );
                        onToast(`已将「${member.displayName}」移出群聊`, 'success');
                      } catch (err) {
                        onToast(`操作失败: ${String(err)}`, 'error');
                      }
                    },
                  });
                }}
                className="col-span-2 py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                style={{ background: 'rgba(239,68,68,0.12)', color: '#ef4444' }}
              >
                {member.kind === 'bot' ? '移出本群' : '踢出群聊'}
              </button>
            </>
          )}
      </div>
    </div>
  );
}
