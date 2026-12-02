import { useState } from 'react';
import { Check, Copy, MessageCircle, Pencil, Trash2, UserPlus } from 'lucide-react';
import type { Contact } from '../../types';
import { dispatchCommand, exportContactTicket } from '../../api';
import { Avatar } from '../Avatar';
import { ModalShell } from './ModalShell';
import type { ConfirmDialogState } from '../ConfirmModal';

interface ContactModalProps {
  contacts: Contact[];
  myContactTicket: string | null;
  mediaBaseUrl: string;
  isExiting?: boolean;
  onClose: () => void;
  onSelectConv: (convId: string) => void;
  onConfirm: (cfg: ConfirmDialogState) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

export function ContactModal({
  contacts,
  myContactTicket,
  mediaBaseUrl,
  isExiting = false,
  onClose,
  onSelectConv,
  onConfirm,
  onToast,
}: ContactModalProps) {
  const [ticketInput, setTicketInput] = useState('');
  const [adding, setAdding] = useState(false);
  const [editingPeerId, setEditingPeerId] = useState<string | null>(null);
  const [remarkDraft, setRemarkDraft] = useState('');

  const handleCopyMyTicket = async () => {
    try {
      const code = await exportContactTicket().catch(() => myContactTicket || '');
      if (!code) {
        onToast('当前处于本地离线模式，请先启用 P2P 网络以生成好友码', 'error');
        return;
      }
      await navigator.clipboard.writeText(code);
      onToast('已复制我的好友码，发送给对方即可开启 1v1 加密私聊', 'success');
    } catch (err) {
      onToast(`复制好友码失败: ${String(err)}`, 'error');
    }
  };

  const handleAddContact = async () => {
    const trimmed = ticketInput.trim();
    if (!trimmed || adding) return;
    setAdding(true);
    try {
      await dispatchCommand({ AddContactByTicket: { ticket: trimmed } });
      setTicketInput('');
      onToast('已添加联系人并建立 P2P 私聊通道', 'success');
      onClose();
    } catch (err) {
      onToast(`添加联系人失败: ${String(err)}`, 'error');
    } finally {
      setAdding(false);
    }
  };

  return (
    <ModalShell title="P2P 联系人与 1v1 私聊" maxWidth={500} isExiting={isExiting} onClose={onClose}>
      <div className="space-y-4 text-xs">
        {/* My Shareable Contact Code */}
        <div
          className="p-3 rounded-xl flex items-center justify-between gap-3"
          style={{ background: 'var(--v-input-bg)' }}
        >
          <div className="min-w-0">
            <div className="font-medium">我的 P2P 好友码</div>
            <div className="text-[11px] truncate" style={{ color: 'var(--v-text-muted)' }}>
              {myContactTicket
                ? `${myContactTicket.slice(0, 34)}...`
                : '点对点模式就绪后自动生成'}
            </div>
          </div>
          <button
            type="button"
            onClick={() => void handleCopyMyTicket()}
            className="v-pressable inline-flex items-center gap-1 px-3 py-1.5 rounded-lg text-white font-medium cursor-pointer shrink-0"
            style={{ background: 'var(--v-accent)' }}
          >
            <Copy size={12} /> 复制好友码
          </button>
        </div>

        {/* Add Peer Contact Input */}
        <div className="space-y-1.5">
          <label className="block font-medium" style={{ color: 'var(--v-text-sec)' }}>
            通过好友码添加联系人
          </label>
          <div className="flex gap-2">
            <input
              value={ticketInput}
              onChange={(e) => setTicketInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  void handleAddContact();
                }
              }}
              placeholder="粘贴对方分享的 vela-peer1:... 好友码"
              className="flex-1 h-9 px-3 rounded-lg outline-none font-mono text-[11.5px] select-text"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
            />
            <button
              type="button"
              disabled={!ticketInput.trim() || adding}
              onClick={() => void handleAddContact()}
              className="v-pressable inline-flex items-center gap-1 px-3.5 h-9 rounded-lg text-white font-medium cursor-pointer disabled:opacity-45 shrink-0"
              style={{ background: 'var(--v-accent)' }}
            >
              <UserPlus size={13} /> {adding ? '连接中...' : '添加并私聊'}
            </button>
          </div>
        </div>

        {/* Saved Contacts List */}
        <div className="space-y-2">
          <div className="flex items-center justify-between">
            <span className="font-medium" style={{ color: 'var(--v-text-sec)' }}>
              已添加联系人 ({contacts.length})
            </span>
          </div>

          <div className="max-h-56 overflow-y-auto vela-scroll space-y-1.5">
            {contacts.length === 0 ? (
              <div
                className="py-8 text-center rounded-xl text-[11.5px]"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-muted)' }}
              >
                暂无 P2P 联系人 · 交换好友码即可开启端到端 1v1 私聊
              </div>
            ) : (
              contacts.map((c) => {
                const displayName = c.remark.trim() || c.nickname;
                const isEditing = editingPeerId === c.peer_id;
                return (
                  <div
                    key={c.peer_id}
                    className="p-2.5 rounded-xl flex items-center gap-2.5"
                    style={{ background: 'var(--v-input-bg)' }}
                  >
                    <Avatar
                      blobHash={c.avatar_blob}
                      mediaBaseUrl={mediaBaseUrl}
                      seed={c.peer_id}
                      name={displayName}
                      size={36}
                    />
                    <div className="flex-1 min-w-0">
                      {isEditing ? (
                        <div className="flex items-center gap-1">
                          <input
                            value={remarkDraft}
                            onChange={(e) => setRemarkDraft(e.target.value)}
                            onKeyDown={async (e) => {
                              if (e.key === 'Enter') {
                                e.preventDefault();
                                try {
                                  await dispatchCommand({
                                    UpdateContactRemark: { peer_id: c.peer_id, remark: remarkDraft.trim() },
                                  });
                                  setEditingPeerId(null);
                                  onToast('联系人备注已更新', 'success');
                                } catch (err) {
                                  onToast(`更新备注失败: ${String(err)}`, 'error');
                                }
                              } else if (e.key === 'Escape') {
                                setEditingPeerId(null);
                              }
                            }}
                            placeholder={c.nickname}
                            className="flex-1 h-7 px-2 rounded-md outline-none text-xs select-text"
                            style={{ background: 'var(--v-modal-bg)', color: 'var(--v-text)' }}
                          />
                          <button
                            type="button"
                            onClick={async () => {
                              try {
                                await dispatchCommand({
                                  UpdateContactRemark: { peer_id: c.peer_id, remark: remarkDraft.trim() },
                                });
                                setEditingPeerId(null);
                                onToast('联系人备注已更新', 'success');
                              } catch (err) {
                                onToast(`更新备注失败: ${String(err)}`, 'error');
                              }
                            }}
                            className="w-7 h-7 rounded-md flex items-center justify-center text-white cursor-pointer"
                            style={{ background: 'var(--v-accent)' }}
                          >
                            <Check size={12} />
                          </button>
                        </div>
                      ) : (
                        <>
                          <div className="font-medium truncate">
                            {displayName}
                            {c.remark.trim() && c.remark.trim() !== c.nickname && (
                              <span className="ml-1.5 text-[10.5px] font-normal" style={{ color: 'var(--v-text-muted)' }}>
                                ({c.nickname})
                              </span>
                            )}
                          </div>
                          <div className="text-[10.5px] truncate" style={{ color: 'var(--v-text-muted)' }}>
                            {c.bio || `ID: ${c.numeric_id}`}
                          </div>
                        </>
                      )}
                    </div>

                    <div className="flex items-center gap-1 shrink-0">
                      <button
                        type="button"
                        onClick={async () => {
                          try {
                            await dispatchCommand({ OpenContactChat: { peer_id: c.peer_id } });
                            onSelectConv(c.conversation_id);
                            onClose();
                          } catch (err) {
                            onToast(`打开私聊失败: ${String(err)}`, 'error');
                          }
                        }}
                        title="发私聊"
                        className="v-pressable px-2.5 py-1 rounded-lg inline-flex items-center gap-1 cursor-pointer"
                        style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                      >
                        <MessageCircle size={12} /> 私聊
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          setEditingPeerId(isEditing ? null : c.peer_id);
                          setRemarkDraft(c.remark || '');
                        }}
                        title="修改备注"
                        className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
                        style={{ color: 'var(--v-text-muted)' }}
                      >
                        <Pencil size={12} />
                      </button>
                      <button
                        type="button"
                        onClick={() =>
                          onConfirm({
                            title: '删除联系人',
                            description: `确定将「${displayName}」从联系人列表中移除吗？`,
                            confirmText: '确认删除',
                            danger: true,
                            onConfirm: async () => {
                              try {
                                await dispatchCommand({ DeleteContact: { peer_id: c.peer_id } });
                                onToast('已删除联系人', 'success');
                              } catch (err) {
                                onToast(`删除失败: ${String(err)}`, 'error');
                              }
                            },
                          })
                        }
                        title="删除联系人"
                        className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5 text-red-500"
                      >
                        <Trash2 size={12} />
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </div>
      </div>
    </ModalShell>
  );
}
