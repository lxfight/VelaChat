import { useState } from 'react';
import {
  Check,
  Copy,
  MessageCircle,
  Pencil,
  RefreshCw,
  ShieldCheck,
  Trash2,
  UserPlus,
  X,
} from 'lucide-react';
import type { AccessRequest, Contact } from '../../types';
import { dispatchCommand, exportContactTicket } from '../../api';
import { Avatar } from '../Avatar';
import { ModalShell } from './ModalShell';
import type { ConfirmDialogState } from '../ConfirmModal';

interface ContactModalProps {
  contacts: Contact[];
  accessRequests: AccessRequest[];
  initialTab?: 'contacts' | 'requests';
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
  accessRequests,
  initialTab = 'contacts',
  myContactTicket,
  mediaBaseUrl,
  isExiting = false,
  onClose,
  onSelectConv,
  onConfirm,
  onToast,
}: ContactModalProps) {
  const [tab, setTab] = useState<'contacts' | 'requests'>(initialTab);
  const [ticketInput, setTicketInput] = useState('');
  const [reasonInput, setReasonInput] = useState('');
  const [adding, setAdding] = useState(false);
  const [polling, setPolling] = useState(false);
  const [reviewingId, setReviewingId] = useState<string | null>(null);
  const [editingPeerId, setEditingPeerId] = useState<string | null>(null);
  const [remarkDraft, setRemarkDraft] = useState('');

  const incomingRequests = accessRequests.filter((r) => r.direction === 'incoming');
  const outgoingRequests = accessRequests.filter((r) => r.direction === 'outgoing');
  const pendingIncomingCount = incomingRequests.filter((r) => r.status === 'pending').length;

  const handleCopyMyTicket = async () => {
    try {
      const code = await exportContactTicket().catch(() => myContactTicket || '');
      if (!code) {
        onToast('当前处于本地离线模式，请先启用 P2P 网络以生成好友码', 'error');
        return;
      }
      await navigator.clipboard.writeText(code);
      onToast('已复制我的好友码，发送给对方即可添加好友', 'success');
    } catch (err) {
      onToast(`复制好友码失败: ${String(err)}`, 'error');
    }
  };

  const handleAddContact = async () => {
    const trimmed = ticketInput.trim();
    if (!trimmed || adding) return;
    setAdding(true);
    try {
      await dispatchCommand({
        RequestContactByTicket: {
          ticket: trimmed,
          reason: reasonInput.trim(),
        },
      });
      setTicketInput('');
      setReasonInput('');
      onToast('好友请求已发送，对方通过验证后将自动建立加密私聊', 'success');
      setTab('requests');
    } catch (err) {
      onToast(`发送好友申请失败: ${String(err)}`, 'error');
    } finally {
      setAdding(false);
    }
  };

  const handleReview = async (req: AccessRequest, approve: boolean) => {
    if (reviewingId) return;
    setReviewingId(req.id);
    try {
      await dispatchCommand({
        ReviewAccessRequest: {
          request_id: req.id,
          approve,
          reject_reason: '',
        },
      });
      onToast(
        approve
          ? req.kind === 'group_join'
            ? `已同意 ${req.requester_name} 加入群聊`
            : `已同意 ${req.requester_name} 的好友申请`
          : `已拒绝 ${req.requester_name} 的申请`,
        approve ? 'success' : 'info'
      );
    } catch (err) {
      onToast(`审批操作失败: ${String(err)}`, 'error');
    } finally {
      setReviewingId(null);
    }
  };

  const handlePollOutgoing = async () => {
    if (polling) return;
    setPolling(true);
    try {
      await dispatchCommand('PollOutgoingRequests');
      onToast('已刷新待审批申请状态', 'info');
    } catch (err) {
      onToast(`刷新状态失败: ${String(err)}`, 'error');
    } finally {
      setPolling(false);
    }
  };

  const handleOpenChat = async (contact: Contact) => {
    try {
      await dispatchCommand({ OpenContactChat: { peer_id: contact.peer_id } });
      onSelectConv(contact.conversation_id);
      onClose();
    } catch (err) {
      onToast(`打开私聊失败: ${String(err)}`, 'error');
    }
  };

  const handleSaveRemark = async (peerId: string) => {
    try {
      await dispatchCommand({
        UpdateContactRemark: { peer_id: peerId, remark: remarkDraft.trim() },
      });
      setEditingPeerId(null);
      setRemarkDraft('');
      onToast('联系人备注已更新', 'success');
    } catch (err) {
      onToast(`修改备注失败: ${String(err)}`, 'error');
    }
  };

  const handleDeleteContact = (contact: Contact) => {
    onConfirm({
      title: '删除联系人',
      description: `确定从通讯录移除「${contact.remark || contact.nickname}」吗？（不会删除已有的本地聊天记录）`,
      confirmText: '移除',
      danger: true,
      onConfirm: async () => {
        try {
          await dispatchCommand({ DeleteContact: { peer_id: contact.peer_id } });
          onToast('联系人已移除', 'info');
        } catch (err) {
          onToast(`删除失败: ${String(err)}`, 'error');
        }
      },
    });
  };

  const statusBadge = (status: AccessRequest['status']) => {
    if (status === 'approved') {
      return (
        <span className="px-2 py-0.5 rounded-full text-[10.5px] font-medium" style={{ background: 'rgba(16,185,129,0.14)', color: '#10b981' }}>
          已通过
        </span>
      );
    }
    if (status === 'rejected') {
      return (
        <span className="px-2 py-0.5 rounded-full text-[10.5px] font-medium" style={{ background: 'rgba(239,68,68,0.12)', color: '#ef4444' }}>
          已拒绝
        </span>
      );
    }
    return (
      <span className="px-2 py-0.5 rounded-full text-[10.5px] font-medium" style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}>
        待审批
      </span>
    );
  };

  return (
    <ModalShell
      title="联系人与验证中心"
      maxWidth={540}
      isExiting={isExiting}
      onClose={onClose}
    >
      <div className="space-y-3.5 text-xs">
        {/* Top Tab Switcher */}
        <div
          className="grid grid-cols-2 p-1 rounded-xl font-medium"
          style={{ background: 'var(--v-input-bg)' }}
        >
          <button
            type="button"
            onClick={() => setTab('contacts')}
            className="py-1.5 rounded-lg flex items-center justify-center gap-1.5 cursor-pointer transition"
            style={{
              background: tab === 'contacts' ? 'var(--v-surface)' : 'transparent',
              color: tab === 'contacts' ? 'var(--v-text)' : 'var(--v-text-muted)',
            }}
          >
            <UserPlus size={13} />
            好友列表 ({contacts.length})
          </button>
          <button
            type="button"
            onClick={() => setTab('requests')}
            className="py-1.5 rounded-lg flex items-center justify-center gap-1.5 cursor-pointer transition"
            style={{
              background: tab === 'requests' ? 'var(--v-surface)' : 'transparent',
              color: tab === 'requests' ? 'var(--v-text)' : 'var(--v-text-muted)',
            }}
          >
            <ShieldCheck size={13} />
            验证与审批
            {pendingIncomingCount > 0 && (
              <span className="px-1.5 py-0.2 rounded-full text-[10px] font-semibold text-white bg-red-500">
                {pendingIncomingCount}
              </span>
            )}
          </button>
        </div>

        {tab === 'contacts' ? (
          <>
            {/* My Shareable P2P Contact Code */}
            <div
              className="p-3 rounded-xl flex items-center justify-between gap-3"
              style={{ background: 'var(--v-input-bg)' }}
            >
              <div className="min-w-0">
                <div className="font-medium" style={{ color: 'var(--v-text)' }}>
                  我的 P2P 好友码
                </div>
                <div className="text-[11px] truncate mt-0.5 font-mono" style={{ color: 'var(--v-text-muted)' }}>
                  {myContactTicket || 'P2P 节点就绪后自动生成 vela-peer1:... 好友码'}
                </div>
              </div>
              <button
                type="button"
                onClick={() => void handleCopyMyTicket()}
                className="px-3 py-1.5 rounded-lg text-white font-medium flex items-center gap-1.5 cursor-pointer shrink-0"
                style={{ background: 'var(--v-accent)' }}
              >
                <Copy size={13} />
                复制我的好友码
              </button>
            </div>

            {/* Add Contact with Verification Reason */}
            <div className="space-y-1.5">
              <label className="block font-medium" style={{ color: 'var(--v-text-sec)' }}>
                通过好友码添加联系人
              </label>
              <div className="flex gap-2">
                <input
                  value={ticketInput}
                  onChange={(e) => setTicketInput(e.target.value)}
                  placeholder="粘贴对方的 vela-peer1:... 好友码"
                  className="flex-1 h-9 px-3 rounded-lg outline-none font-mono select-text"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                />
                <button
                  type="button"
                  disabled={!ticketInput.trim() || adding}
                  onClick={() => void handleAddContact()}
                  className="px-3.5 h-9 rounded-lg text-white font-medium flex items-center gap-1 cursor-pointer disabled:opacity-50 shrink-0"
                  style={{ background: 'var(--v-accent)' }}
                >
                  <UserPlus size={13} />
                  {adding ? '发送中...' : '申请添加'}
                </button>
              </div>
              <input
                value={reasonInput}
                onChange={(e) => setReasonInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && ticketInput.trim()) void handleAddContact();
                }}
                placeholder="验证附言（选填，例如：我是研发组的小明）"
                className="w-full h-8 px-3 rounded-lg outline-none text-[11px] select-text"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
              />
            </div>

            {/* Contacts List */}
            <div>
              <div className="flex items-center justify-between mb-1.5">
                <span className="font-medium" style={{ color: 'var(--v-text-sec)' }}>
                  已添加联系人 ({contacts.length})
                </span>
              </div>

              {contacts.length === 0 ? (
                <div
                  className="p-6 rounded-xl text-center text-[11px]"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-muted)' }}
                >
                  暂无 P2P 好友。复制上方好友码发给对方，或粘贴对方的好友码发起验证申请。
                </div>
              ) : (
                <div className="max-h-60 overflow-y-auto space-y-1.5 pr-1">
                  {contacts.map((c) => {
                    const displayName = c.remark || c.nickname;
                    const isEditing = editingPeerId === c.peer_id;
                    return (
                      <div
                        key={c.peer_id}
                        className="p-2.5 rounded-xl flex items-center justify-between gap-2.5"
                        style={{ background: 'var(--v-input-bg)' }}
                      >
                        <div className="flex items-center gap-2.5 min-w-0 flex-1">
                          <Avatar
                            blobHash={c.avatar_blob}
                            mediaBaseUrl={mediaBaseUrl}
                            seed={c.peer_id}
                            name={displayName}
                            size={36}
                          />
                          <div className="min-w-0 flex-1">
                            {isEditing ? (
                              <div className="flex items-center gap-1.5">
                                <input
                                  autoFocus
                                  value={remarkDraft}
                                  onChange={(e) => setRemarkDraft(e.target.value)}
                                  onKeyDown={(e) => {
                                    if (e.key === 'Enter') void handleSaveRemark(c.peer_id);
                                    if (e.key === 'Escape') setEditingPeerId(null);
                                  }}
                                  placeholder="输入备注名（留空恢复昵称）"
                                  className="flex-1 h-7 px-2 rounded outline-none text-xs select-text"
                                  style={{ background: 'var(--v-surface)', color: 'var(--v-text)' }}
                                />
                                <button
                                  type="button"
                                  onClick={() => void handleSaveRemark(c.peer_id)}
                                  className="w-7 h-7 rounded flex items-center justify-center text-white cursor-pointer"
                                  style={{ background: 'var(--v-accent)' }}
                                  title="保存备注"
                                >
                                  <Check size={13} />
                                </button>
                              </div>
                            ) : (
                              <>
                                <div className="flex items-center gap-1.5">
                                  <span className="font-medium truncate" style={{ color: 'var(--v-text)' }}>
                                    {displayName}
                                  </span>
                                  {c.remark && (
                                    <span className="text-[10.5px] truncate" style={{ color: 'var(--v-text-muted)' }}>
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
                        </div>

                        {!isEditing && (
                          <div className="flex items-center gap-1 shrink-0">
                            <button
                              type="button"
                              onClick={() => void handleOpenChat(c)}
                              className="px-2.5 py-1.5 rounded-lg text-white text-[11px] font-medium flex items-center gap-1 cursor-pointer"
                              style={{ background: 'var(--v-accent)' }}
                            >
                              <MessageCircle size={12} />
                              发消息
                            </button>
                            <button
                              type="button"
                              onClick={() => {
                                setEditingPeerId(c.peer_id);
                                setRemarkDraft(c.remark || '');
                              }}
                              title="修改备注"
                              className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/10"
                              style={{ color: 'var(--v-text-sec)' }}
                            >
                              <Pencil size={13} />
                            </button>
                            <button
                              type="button"
                              onClick={() => handleDeleteContact(c)}
                              title="删除联系人"
                              className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-red-500/15 text-red-500"
                            >
                              <Trash2 size={13} />
                            </button>
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </>
        ) : (
          <div className="space-y-3">
            <div className="flex items-center justify-between">
              <span className="font-medium" style={{ color: 'var(--v-text-sec)' }}>
                收到的审批申请 ({incomingRequests.length})
              </span>
              <button
                type="button"
                disabled={polling}
                onClick={() => void handlePollOutgoing()}
                className="px-2.5 py-1 rounded-lg text-[11px] flex items-center gap-1 cursor-pointer disabled:opacity-50"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-accent-text)' }}
              >
                <RefreshCw size={11} className={polling ? 'animate-spin' : ''} />
                刷新发出申请状态
              </button>
            </div>

            {incomingRequests.length === 0 ? (
              <div
                className="p-4 rounded-xl text-center text-[11px]"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-muted)' }}
              >
                暂无待审批的入群或好友验证申请
              </div>
            ) : (
              <div className="max-h-48 overflow-y-auto space-y-1.5 pr-1">
                {incomingRequests.map((req) => (
                  <div
                    key={req.id}
                    className="p-2.5 rounded-xl flex items-center justify-between gap-2.5"
                    style={{ background: 'var(--v-input-bg)' }}
                  >
                    <div className="flex items-center gap-2.5 min-w-0 flex-1">
                      <Avatar
                        blobHash={req.requester_avatar}
                        mediaBaseUrl={mediaBaseUrl}
                        seed={req.requester_id}
                        name={req.requester_name}
                        size={34}
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5 flex-wrap">
                          <span className="font-medium truncate" style={{ color: 'var(--v-text)' }}>
                            {req.requester_name}
                          </span>
                          <span
                            className="px-1.5 py-0.2 rounded text-[10px]"
                            style={{ background: 'var(--v-surface)', color: 'var(--v-text-sec)' }}
                          >
                            {req.kind === 'group_join'
                              ? `申请加入「${req.target_title}」`
                              : '申请添加好友'}
                          </span>
                        </div>
                        <div className="text-[11px] truncate mt-0.5" style={{ color: 'var(--v-text-muted)' }}>
                          {req.reason ? `附言：${req.reason}` : `ID: ${req.requester_numeric_id}`}
                        </div>
                      </div>
                    </div>

                    {req.status === 'pending' ? (
                      <div className="flex items-center gap-1.5 shrink-0">
                        <button
                          type="button"
                          disabled={reviewingId === req.id}
                          onClick={() => void handleReview(req, true)}
                          className="px-2.5 py-1 rounded-lg text-white text-[11px] font-medium flex items-center gap-1 cursor-pointer disabled:opacity-50"
                          style={{ background: '#10b981' }}
                        >
                          <Check size={12} />
                          同意
                        </button>
                        <button
                          type="button"
                          disabled={reviewingId === req.id}
                          onClick={() => void handleReview(req, false)}
                          className="px-2.5 py-1 rounded-lg text-[11px] font-medium flex items-center gap-1 cursor-pointer disabled:opacity-50"
                          style={{ background: 'var(--v-surface)', color: '#ef4444' }}
                        >
                          <X size={12} />
                          拒绝
                        </button>
                      </div>
                    ) : (
                      statusBadge(req.status)
                    )}
                  </div>
                ))}
              </div>
            )}

            <div className="pt-1">
              <div className="font-medium mb-1.5" style={{ color: 'var(--v-text-sec)' }}>
                我发出的申请 ({outgoingRequests.length})
              </div>
              {outgoingRequests.length === 0 ? (
                <div
                  className="p-3.5 rounded-xl text-center text-[11px]"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-muted)' }}
                >
                  暂无发出的入群或好友验证记录
                </div>
              ) : (
                <div className="max-h-36 overflow-y-auto space-y-1.5 pr-1">
                  {outgoingRequests.map((req) => (
                    <div
                      key={req.id}
                      className="p-2.5 rounded-xl flex items-center justify-between gap-2"
                      style={{ background: 'var(--v-input-bg)' }}
                    >
                      <div className="min-w-0">
                        <div className="font-medium truncate" style={{ color: 'var(--v-text)' }}>
                          {req.kind === 'group_join'
                            ? `申请加入群聊「${req.target_title}」`
                            : `申请添加「${req.target_title}」为好友`}
                        </div>
                        <div className="text-[10.5px] truncate mt-0.5" style={{ color: 'var(--v-text-muted)' }}>
                          {req.status === 'rejected' && req.reject_reason
                            ? `拒绝理由：${req.reject_reason}`
                            : req.reason
                            ? `附言：${req.reason}`
                            : '等待对方审批通过'}
                        </div>
                      </div>
                      {statusBadge(req.status)}
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}
      </div>
    </ModalShell>
  );
}
