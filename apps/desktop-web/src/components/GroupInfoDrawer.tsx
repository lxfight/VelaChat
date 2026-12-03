import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  Bell,
  BellOff,
  Check,
  ChevronRight,
  Copy,
  Link2,
  Megaphone,
  MoreHorizontal,
  Pencil,
  Pin,
  Plus,
  Search,
  ShieldAlert,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import type { Conversation, GroupAnnouncement, MemberRole, UserProfile } from '../types';
import type { ResolvedActor } from '../entities';
import { dispatchCommand, exportConversationJson, exportConversationMarkdown } from '../api';
import { Avatar } from './Avatar';
import type { ConfirmDialogState } from './ConfirmModal';

interface GroupInfoDrawerProps {
  conversation: Conversation;
  profile: UserProfile;
  members: ResolvedActor[];
  announcements: GroupAnnouncement[];
  wholeBan: boolean;
  myGroupRole: MemberRole;
  mediaBaseUrl: string;
  width: number;
  open: boolean;
  isNarrowWindow: boolean;
  isOverlayExiting: boolean;
  onOpenModal: (kind: 'edit-group' | 'invite-bot' | 'p2p-ticket' | 'group-announcements') => void;
  onInspectMember: (actor: ResolvedActor, anchorY: number) => void;
  onConfirm: (cfg: ConfirmDialogState) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

function memberSortRank(m: ResolvedActor): number {
  if (m.role === 'owner') return 0;
  if (m.role === 'admin') return 1;
  if (m.kind === 'bot') return m.online ? 2 : 3;
  return m.online ? 4 : 5;
}

export function GroupInfoDrawer({
  conversation,
  profile,
  members,
  announcements,
  wholeBan,
  myGroupRole,
  mediaBaseUrl,
  width,
  open,
  isNarrowWindow,
  isOverlayExiting,
  onOpenModal,
  onInspectMember,
  onConfirm,
  onToast,
}: GroupInfoDrawerProps) {
  const [memberSearch, setMemberSearch] = useState('');
  const [showMoreMenu, setShowMoreMenu] = useState(false);
  const [annExpanded, setAnnExpanded] = useState(false);
  const [editingMyCard, setEditingMyCard] = useState(false);
  const [myCardInput, setMyCardInput] = useState('');
  const [savingMyCard, setSavingMyCard] = useState(false);
  const myCardInputRef = useRef<HTMLInputElement | null>(null);

  const canManageGroup = myGroupRole === 'owner' || myGroupRole === 'admin';
  const myMember = useMemo(
    () => members.find((m) => m.id === profile.id) || null,
    [members, profile.id]
  );
  const myCurrentCard = myMember?.card?.trim() || '';

  // Reset transient state when switching conversations
  useEffect(() => {
    setMemberSearch('');
    setShowMoreMenu(false);
    setAnnExpanded(false);
    setEditingMyCard(false);
  }, [conversation.id]);

  // Dismiss "more" menu on outside click / Escape
  useEffect(() => {
    if (!showMoreMenu) return;
    const close = () => setShowMoreMenu(false);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setShowMoreMenu(false);
    };
    window.addEventListener('click', close);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('click', close);
      window.removeEventListener('keydown', onKey);
    };
  }, [showMoreMenu]);

  useEffect(() => {
    if (editingMyCard) {
      requestAnimationFrame(() => myCardInputRef.current?.select());
    }
  }, [editingMyCard]);

  const sortedFilteredMembers = useMemo(() => {
    const q = memberSearch.trim().toLowerCase();
    const list = q
      ? members.filter(
          (m) =>
            m.nickname.toLowerCase().includes(q) ||
            m.displayName.toLowerCase().includes(q) ||
            String(m.numericId).includes(q)
        )
      : members;
    return list.slice().sort((a, b) => {
      const ra = memberSortRank(a);
      const rb = memberSortRank(b);
      if (ra !== rb) return ra - rb;
      return a.displayName.localeCompare(b.displayName, 'zh-CN');
    });
  }, [members, memberSearch]);

  const handleCopyGroupId = async () => {
    try {
      await navigator.clipboard.writeText(String(conversation.numeric_id));
      onToast(`已复制群号 ${conversation.numeric_id}`, 'success');
    } catch {
      onToast('复制群号失败', 'error');
    }
  };

  const handleSaveMyCard = async () => {
    if (savingMyCard) return;
    const trimmed = myCardInput.trim();
    setSavingMyCard(true);
    try {
      await dispatchCommand({
        ApplyGovernance: {
          group_id: conversation.id,
          action: {
            kind: 'set_member_card',
            target_user_id: profile.id,
            card: trimmed,
          },
        },
      });
      setEditingMyCard(false);
      onToast(trimmed ? '本群名片已更新' : '已清除本群名片', 'success');
    } catch (err) {
      onToast(`修改名片失败: ${String(err)}`, 'error');
    } finally {
      setSavingMyCard(false);
    }
  };

  const featuredAnnouncement = useMemo(
    () => announcements.find((a) => a.pinned) || announcements[0] || null,
    [announcements]
  );
  const descriptionText = conversation.description.trim();

  return (
    <aside
      className={`${
        isNarrowWindow
          ? `absolute right-0 top-0 bottom-0 z-30 shadow-2xl ${
              isOverlayExiting ? 'v-drawer-overlay-exit' : 'v-drawer-overlay-enter'
            }`
          : 'v-panel-smooth shrink-0'
      } h-full flex flex-col overflow-hidden`}
      style={{
        width: !isNarrowWindow ? (open ? width : 0) : width,
        opacity: !isNarrowWindow ? (open ? 1 : 0) : 1,
        pointerEvents: !isNarrowWindow && !open ? 'none' : 'auto',
        background: 'var(--v-sidebar)',
        borderLeft: !isNarrowWindow && !open ? 'none' : '1px solid var(--v-border)',
      }}
    >
      {/* Section 1: Minimal Group Hero Card */}
      <div className="px-3.5 pt-3.5 pb-3 shrink-0" style={{ borderBottom: '1px solid var(--v-border-subtle)' }}>
        <div className="flex items-start gap-2.5">
          <Avatar
            blobHash={conversation.avatar_blob}
            mediaBaseUrl={mediaBaseUrl}
            seed={conversation.id}
            name={conversation.title}
            size={44}
            editable={canManageGroup}
            onClick={canManageGroup ? () => onOpenModal('edit-group') : undefined}
            title={canManageGroup ? '点击编辑群资料与头像' : undefined}
          />
          <div className="min-w-0 flex-1">
            <div className="flex items-center justify-between gap-1.5">
              <div className="text-[13.5px] font-semibold truncate" title={conversation.title}>
                {conversation.title}
              </div>
              {canManageGroup && (
                <button
                  type="button"
                  onClick={() => onOpenModal('edit-group')}
                  title="编辑群名称、头像与简介"
                  className="v-pressable w-6 h-6 rounded-md flex items-center justify-center shrink-0 cursor-pointer hover:bg-black/5"
                  style={{ color: 'var(--v-text-muted)' }}
                >
                  <Pencil size={12.5} />
                </button>
              )}
            </div>

            <div className="mt-1 flex items-center gap-1.5 flex-wrap">
              <button
                type="button"
                onClick={() => void handleCopyGroupId()}
                title="点击复制群号 (OneBot group_id)"
                className="v-pressable inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-[10.5px] font-mono cursor-pointer hover:opacity-85"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
              >
                <span>{conversation.numeric_id}</span>
                <Copy size={9.5} style={{ color: 'var(--v-text-muted)' }} />
              </button>
              <span
                className="px-1.5 py-0.5 rounded-md text-[10px] font-medium"
                style={{
                  background:
                    conversation.group_mode === 'p2p' ? 'rgba(16,185,129,0.14)' : 'var(--v-accent-soft)',
                  color: conversation.group_mode === 'p2p' ? '#10b981' : 'var(--v-accent-text)',
                }}
              >
                {conversation.group_mode === 'p2p' ? 'P2P 联机' : '本地群'}
              </span>
            </div>
          </div>
        </div>

        {descriptionText && (
          <p
            className="mt-2.5 text-[11.5px] leading-relaxed line-clamp-2 break-words"
            style={{ color: 'var(--v-text-sec)' }}
            title={descriptionText}
          >
            {descriptionText}
          </p>
        )}

        {/* Section 2: Telegram-style 4-Key Quick Action Row */}
        <div className="mt-3 grid grid-cols-4 gap-1.5 relative">
          <button
            type="button"
            onClick={() =>
              void dispatchCommand({
                SetConversationFlags: {
                  conversation_id: conversation.id,
                  pinned: null,
                  muted: !conversation.muted,
                },
              }).catch((err) => onToast(`操作失败: ${String(err)}`, 'error'))
            }
            title={conversation.muted ? '关闭消息免打扰' : '开启消息免打扰'}
            className="v-pressable py-2 px-1 rounded-xl flex flex-col items-center justify-center gap-1 cursor-pointer hover:brightness-95"
            style={{
              background: conversation.muted ? 'var(--v-accent-soft)' : 'var(--v-input-bg)',
              color: conversation.muted ? 'var(--v-accent-text)' : 'var(--v-text-sec)',
            }}
          >
            {conversation.muted ? <BellOff size={15} /> : <Bell size={15} />}
            <span className="text-[10px] leading-none">{conversation.muted ? '已静音' : '免打扰'}</span>
          </button>

          <button
            type="button"
            onClick={() =>
              void dispatchCommand({
                SetConversationFlags: {
                  conversation_id: conversation.id,
                  pinned: !conversation.pinned,
                  muted: null,
                },
              }).catch((err) => onToast(`操作失败: ${String(err)}`, 'error'))
            }
            title={conversation.pinned ? '取消置顶群聊' : '置顶群聊'}
            className="v-pressable py-2 px-1 rounded-xl flex flex-col items-center justify-center gap-1 cursor-pointer hover:brightness-95"
            style={{
              background: conversation.pinned ? 'var(--v-accent-soft)' : 'var(--v-input-bg)',
              color: conversation.pinned ? 'var(--v-accent-text)' : 'var(--v-text-sec)',
            }}
          >
            <Pin size={15} />
            <span className="text-[10px] leading-none">{conversation.pinned ? '已置顶' : '置顶'}</span>
          </button>

          <button
            type="button"
            onClick={() => onOpenModal('p2p-ticket')}
            title="P2P 联机与邀请口令"
            className="v-pressable relative py-2 px-1 rounded-xl flex flex-col items-center justify-center gap-1 cursor-pointer hover:brightness-95"
            style={{
              background: conversation.group_mode === 'p2p' ? 'rgba(16,185,129,0.12)' : 'var(--v-input-bg)',
              color: conversation.group_mode === 'p2p' ? '#10b981' : 'var(--v-text-sec)',
            }}
          >
            <Link2 size={15} />
            <span className="text-[10px] leading-none">P2P</span>
          </button>

          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              setShowMoreMenu((v) => !v);
            }}
            title="更多群操作"
            className="v-pressable py-2 px-1 rounded-xl flex flex-col items-center justify-center gap-1 cursor-pointer hover:brightness-95"
            style={{
              background: showMoreMenu ? 'var(--v-accent-soft)' : 'var(--v-input-bg)',
              color: showMoreMenu ? 'var(--v-accent-text)' : 'var(--v-text-sec)',
            }}
          >
            <MoreHorizontal size={15} />
            <span className="text-[10px] leading-none">更多</span>
          </button>

          {/* Compact Popover for Low-Frequency & Destructive Group Actions */}
          {showMoreMenu && (
            <div
              onClick={(e) => e.stopPropagation()}
              className="v-popover-down absolute right-0 top-full mt-1.5 w-44 rounded-xl py-1.5 shadow-2xl z-40 text-xs"
              style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
            >
              {canManageGroup && (
                <>
                  <button
                    type="button"
                    onClick={async () => {
                      setShowMoreMenu(false);
                      try {
                        await dispatchCommand({
                          ApplyGovernance: {
                            group_id: conversation.id,
                            action: { kind: 'set_whole_ban', enabled: !wholeBan },
                          },
                        });
                        onToast(wholeBan ? '已解除全体禁言' : '已开启全体禁言（仅群主与管理员可发言）', 'success');
                      } catch (err) {
                        onToast(`设置全员禁言失败: ${String(err)}`, 'error');
                      }
                    }}
                    className="w-full px-3 py-1.5 text-left cursor-pointer hover:bg-black/5 flex items-center gap-1.5"
                    style={{ color: wholeBan ? '#10b981' : '#d97706' }}
                  >
                    {wholeBan ? <ShieldCheck size={12.5} /> : <ShieldAlert size={12.5} />}
                    <span>{wholeBan ? '解除全体禁言' : '开启全体禁言'}</span>
                  </button>
                  <div className="my-1" style={{ borderTop: '1px solid var(--v-border-subtle)' }} />
                </>
              )}
              <button
                type="button"
                onClick={async () => {
                  setShowMoreMenu(false);
                  try {
                    const md = await exportConversationMarkdown(conversation.id);
                    await navigator.clipboard.writeText(md);
                    onToast('已导出 Markdown 到剪贴板', 'success');
                  } catch (err) {
                    onToast(`导出失败: ${String(err)}`, 'error');
                  }
                }}
                className="w-full px-3 py-1.5 text-left cursor-pointer hover:bg-black/5"
              >
                导出 Markdown
              </button>
              <button
                type="button"
                onClick={async () => {
                  setShowMoreMenu(false);
                  try {
                    const json = await exportConversationJson(conversation.id);
                    await navigator.clipboard.writeText(json);
                    onToast('已导出 JSON 到剪贴板', 'success');
                  } catch (err) {
                    onToast(`导出失败: ${String(err)}`, 'error');
                  }
                }}
                className="w-full px-3 py-1.5 text-left cursor-pointer hover:bg-black/5"
              >
                导出 JSON
              </button>
              <div className="my-1" style={{ borderTop: '1px solid var(--v-border-subtle)' }} />
              <button
                type="button"
                onClick={() => {
                  setShowMoreMenu(false);
                  onConfirm({
                    title: '清空本地聊天记录',
                    description: `确定清空「${conversation.title}」的所有本地消息记录吗？此操作不可撤销。`,
                    confirmText: '确认清空',
                    danger: true,
                    onConfirm: async () => {
                      try {
                        await dispatchCommand({
                          ClearConversationMessages: { conversation_id: conversation.id },
                        });
                        onToast('本地聊天记录已清空', 'success');
                      } catch (err) {
                        onToast(`清空失败: ${String(err)}`, 'error');
                      }
                    },
                  });
                }}
                className="w-full px-3 py-1.5 text-left cursor-pointer hover:bg-black/5 text-red-500 flex items-center gap-1.5"
              >
                <Trash2 size={12} /> 清空本地记录
              </button>
              <button
                type="button"
                onClick={() => {
                  setShowMoreMenu(false);
                  onConfirm({
                    title: '删除群聊',
                    description: `确定删除群聊「${conversation.title}」及其本地消息记录吗？此操作不可撤销。`,
                    confirmText: '确认删除',
                    danger: true,
                    onConfirm: async () => {
                      try {
                        await dispatchCommand({
                          DeleteConversation: { conversation_id: conversation.id },
                        });
                        onToast(`已删除群聊「${conversation.title}」`, 'success');
                      } catch (err) {
                        onToast(`删除群聊失败: ${String(err)}`, 'error');
                      }
                    },
                  });
                }}
                className="w-full px-3 py-1.5 text-left cursor-pointer hover:bg-black/5 text-red-500 flex items-center gap-1.5"
              >
                <Trash2 size={12} /> 删除群聊
              </button>
            </div>
          )}
        </div>
      </div>

      {/* Section 3: Compact Announcement Summary + Inline My Group Card */}
      <div
        className="px-3.5 py-2.5 space-y-2 shrink-0"
        style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
      >
        {featuredAnnouncement ? (
          <div
            className="group relative px-2.5 py-2 rounded-xl border-l-[2.5px] text-xs"
            style={{
              borderColor: 'var(--v-accent)',
              background: 'var(--v-input-bg)',
            }}
          >
            <div className="flex items-center justify-between gap-1 mb-0.5">
              <span
                className="inline-flex items-center gap-1 text-[11px] font-semibold"
                style={{ color: 'var(--v-accent-text)' }}
              >
                {featuredAnnouncement.pinned ? <Pin size={10.5} /> : <Megaphone size={11} />}
                <span>{featuredAnnouncement.pinned ? '置顶公告' : '群公告'}</span>
              </span>
              <button
                type="button"
                onClick={() => onOpenModal('group-announcements')}
                title="查看和管理全部群公告"
                className="inline-flex items-center gap-0.5 px-1 py-0.5 rounded text-[10.5px] cursor-pointer hover:bg-black/5"
                style={{ color: 'var(--v-text-muted)' }}
              >
                <span>全部 ({announcements.length})</span>
                <ChevronRight size={11} />
              </button>
            </div>
            <p
              onClick={() => setAnnExpanded((v) => !v)}
              title="点击展开或收起公告"
              className={`text-[11.5px] leading-relaxed break-words cursor-pointer whitespace-pre-wrap ${
                annExpanded ? '' : 'line-clamp-3'
              }`}
              style={{ color: 'var(--v-text-sec)' }}
            >
              {featuredAnnouncement.content}
            </p>
          </div>
        ) : canManageGroup ? (
          <button
            type="button"
            onClick={() => onOpenModal('group-announcements')}
            className="w-full px-2.5 py-1.5 rounded-lg border border-dashed text-[11px] flex items-center justify-center gap-1.5 cursor-pointer hover:opacity-85 transition"
            style={{ borderColor: 'var(--v-border)', color: 'var(--v-text-muted)' }}
          >
            <Megaphone size={11} /> 发布群公告
          </button>
        ) : null}

        {/* Inline Editable My Group Card */}
        <div className="flex items-center justify-between gap-2 text-[11.5px] min-h-[26px]">
          <span className="shrink-0" style={{ color: 'var(--v-text-muted)' }}>
            本群名片
          </span>
          {editingMyCard ? (
            <div className="flex items-center gap-1 flex-1 min-w-0">
              <input
                ref={myCardInputRef}
                value={myCardInput}
                onChange={(e) => setMyCardInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    void handleSaveMyCard();
                  } else if (e.key === 'Escape') {
                    setEditingMyCard(false);
                  }
                }}
                placeholder="未设置（留空跟随个人昵称）"
                className="flex-1 min-w-0 h-6 px-2 rounded-md outline-none text-[11.5px] select-text"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
              />
              <button
                type="button"
                disabled={savingMyCard}
                onClick={() => void handleSaveMyCard()}
                title="保存"
                className="v-pressable w-6 h-6 rounded-md flex items-center justify-center text-white cursor-pointer shrink-0 disabled:opacity-50"
                style={{ background: 'var(--v-accent)' }}
              >
                <Check size={12} />
              </button>
            </div>
          ) : (
            <button
              type="button"
              onClick={() => {
                setMyCardInput(myCurrentCard);
                setEditingMyCard(true);
              }}
              title="点击设置或修改我的本群名片"
              className="min-w-0 flex items-center gap-1 px-1.5 py-0.5 rounded-md cursor-pointer hover:bg-black/5 transition"
              style={{ color: myCurrentCard ? 'var(--v-text)' : 'var(--v-text-muted)' }}
            >
              <span className={myCurrentCard ? 'truncate font-medium' : 'truncate'}>
                {myCurrentCard || '未设置'}
              </span>
              <Pencil size={10.5} style={{ color: 'var(--v-text-muted)' }} className="shrink-0" />
            </button>
          )}
        </div>
      </div>

      {/* Section 4: Full-Height Flat Compact Sorted Member List */}
      <div className="flex-1 min-h-0 flex flex-col px-3 pt-2.5 pb-2 overflow-hidden">
        <div className="flex items-center justify-between gap-2 px-0.5 mb-2 shrink-0">
          <span className="text-xs font-semibold">成员 ({members.length})</span>
          <button
            type="button"
            onClick={() => onOpenModal('invite-bot')}
            className="v-pressable inline-flex items-center gap-0.5 px-2 py-0.5 rounded-full text-[11px] font-medium cursor-pointer hover:opacity-90"
            style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
          >
            <Plus size={11} /> Bot
          </button>
        </div>

        {members.length > 4 && (
          <div
            className="mb-2 h-7 px-2 rounded-lg flex items-center gap-1.5 shrink-0"
            style={{ background: 'var(--v-input-bg)' }}
          >
            <Search size={12} style={{ color: 'var(--v-text-muted)' }} className="shrink-0" />
            <input
              value={memberSearch}
              onChange={(e) => setMemberSearch(e.target.value)}
              placeholder="搜索成员..."
              className="w-full bg-transparent outline-none text-[11px] select-text"
              style={{ color: 'var(--v-text)' }}
            />
            {memberSearch && (
              <button
                type="button"
                onClick={() => setMemberSearch('')}
                className="text-[10px] cursor-pointer"
                style={{ color: 'var(--v-text-muted)' }}
              >
                ✕
              </button>
            )}
          </div>
        )}

        <div className="flex-1 min-h-0 overflow-y-auto vela-scroll space-y-0.5">
          {sortedFilteredMembers.map((mem) => (
            <div
              key={mem.id}
              onClick={(e) => {
                e.stopPropagation();
                onInspectMember(mem, e.currentTarget.getBoundingClientRect().top);
              }}
              className="v-pressable px-2 py-1.5 rounded-lg flex items-center gap-2 cursor-pointer hover:bg-black/5"
              style={{ opacity: mem.online ? 1 : 0.72 }}
            >
              <Avatar
                blobHash={mem.avatarBlob}
                mediaBaseUrl={mediaBaseUrl}
                seed={mem.id}
                name={mem.displayName}
                size={28}
                dotColor={mem.online ? '#10b981' : '#9ca3af'}
                dotBorderColor="var(--v-sidebar)"
              />
              <span className="text-xs truncate flex-1 min-w-0">
                {mem.displayName}
                {mem.id === profile.id && (
                  <span className="ml-1 text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
                    (我)
                  </span>
                )}
              </span>
              {mem.role === 'owner' && (
                <span
                  className="px-1 rounded text-[9px] shrink-0"
                  style={{ background: '#fef3c7', color: '#b45309' }}
                >
                  群主
                </span>
              )}
              {mem.role === 'admin' && (
                <span
                  className="px-1 rounded text-[9px] shrink-0"
                  style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                >
                  管理
                </span>
              )}
              {mem.kind === 'bot' && (
                <span
                  className="px-1 rounded text-[9px] shrink-0"
                  style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                >
                  BOT
                </span>
              )}
            </div>
          ))}
        </div>
      </div>
    </aside>
  );
}
