import React, { useEffect, useState } from 'react';
import { ChevronLeft, ChevronRight, Download, RotateCcw, X, ZoomIn, ZoomOut } from 'lucide-react';
import {
  type AppSettings,
  type BotConfig,
  type BotConnectionState,
  type BotProtocolMode,
  type Conversation,
  type ForwardNode,
  type GroupAnnouncement,
  type GroupMember,
  type MemberRole,
  type UserPresence,
  type UserProfile,
  protocolBadge,
} from '../types';
import {
  dispatchCommand,
  exportIdentityBackup,
  importIdentityBackup,
  pickSaveFilePath,
  saveBlobToFile,
  testNotification,
} from '../api';
import { Avatar } from './Avatar';
import { AvatarCropModal } from './AvatarCropModal';
import { ForwardDetailModal } from './ForwardDetailModal';
import { GroupAnnouncementsModal } from './GroupAnnouncementsModal';
import type { ConfirmDialogState } from './ConfirmModal';
import type { LightboxImageItem } from './ChatView';

export type ActiveModal =
  | { kind: 'profile' }
  | { kind: 'edit-group' }
  | { kind: 'group-announcements' }
  | { kind: 'forward-detail'; nodes: ForwardNode[]; title?: string }
  | { kind: 'create-group' }
  | { kind: 'join-ticket' }
  | { kind: 'p2p-ticket' }
  | { kind: 'add-bot' }
  | { kind: 'invite-bot' }
  | { kind: 'lightbox'; items: LightboxImageItem[]; index: number }
  | { kind: 'settings'; tab: 'appearance' | 'network' | 'security' };

interface ModalsProps {
  modal: ActiveModal;
  isExiting?: boolean;
  isDark: boolean;
  onClose: () => void;
  profile: UserProfile;
  settings: AppSettings;
  onUpdateSettings: (next: AppSettings) => void;
  currentConv: Conversation | null;
  currentMembers: GroupMember[];
  currentAnnouncements: GroupAnnouncement[];
  myGroupRole: MemberRole;
  bots: [BotConfig, BotConnectionState][];
  groupTickets: Record<string, string>;
  mediaBaseUrl: string;
  transportKind: string;
  nodeId: string | null;
  totalBlobBytes: number;
  onRefreshBlobBytes: () => Promise<void>;
  onAfterCreateGroupP2p: () => void;
  onSwitchToBots: () => void;
  onOpenLightbox: (items: LightboxImageItem[], index: number) => void;
  onConfirm: (cfg: ConfirmDialogState) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

function ModalShell({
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

function LightboxView({
  items,
  initialIndex,
  isExiting = false,
  onClose,
  onToast,
}: {
  items: LightboxImageItem[];
  initialIndex: number;
  isExiting?: boolean;
  onClose: () => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}) {
  const [idx, setIdx] = useState(Math.max(0, Math.min(items.length - 1, initialIndex)));
  const [scale, setScale] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [dragging, setDragging] = useState(false);
  const [dragOrigin, setDragOrigin] = useState({ px: 0, py: 0, ox: 0, oy: 0 });

  const item = items[idx] || items[0];

  const resetView = () => {
    setScale(1);
    setPan({ x: 0, y: 0 });
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'ArrowLeft' && items.length > 1) {
        setIdx((i) => (i - 1 + items.length) % items.length);
        resetView();
      } else if (e.key === 'ArrowRight' && items.length > 1) {
        setIdx((i) => (i + 1) % items.length);
        resetView();
      } else if (e.key === '+' || e.key === '=') {
        setScale((s) => Math.min(4, Number((s + 0.25).toFixed(2))));
      } else if (e.key === '-') {
        setScale((s) => Math.max(0.5, Number((s - 0.25).toFixed(2))));
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [items.length]);

  const handleSaveAs = async () => {
    if (!item) return;
    if (item.blobHash) {
      try {
        const dest = await pickSaveFilePath(item.title.includes('.') ? item.title : `${item.title}.png`);
        if (!dest) return;
        await saveBlobToFile(item.blobHash, dest);
        onToast(`图片已保存到 ${dest}`, 'success');
      } catch (err) {
        onToast(`保存图片失败: ${String(err)}`, 'error');
      }
    } else {
      window.open(item.url, '_blank');
    }
  };

  if (!item) return null;

  return (
    <div
      className={`w-[92%] max-w-[900px] h-[84vh] max-h-[700px] rounded-2xl shadow-2xl overflow-hidden flex flex-col ${
        isExiting ? 'v-modal-exit' : 'v-modal-enter'
      }`}
      style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
      onClick={(e) => e.stopPropagation()}
    >
      {/* Top Toolbar */}
      <div
        className="px-4 py-2.5 shrink-0 flex items-center justify-between gap-3 text-xs"
        style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
      >
        <div className="flex items-center gap-2 min-w-0">
          <span className="font-semibold truncate">{item.title}</span>
          {items.length > 1 && (
            <span className="text-[11px] shrink-0" style={{ color: 'var(--v-text-muted)' }}>
              ({idx + 1} / {items.length})
            </span>
          )}
        </div>
        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            onClick={() => setScale((s) => Math.max(0.5, Number((s - 0.25).toFixed(2))))}
            title="缩小"
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <ZoomOut size={15} />
          </button>
          <span className="w-11 text-center font-mono text-[11px]" style={{ color: 'var(--v-text-sec)' }}>
            {Math.round(scale * 100)}%
          </span>
          <button
            type="button"
            onClick={() => setScale((s) => Math.min(4, Number((s + 0.25).toFixed(2))))}
            title="放大"
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <ZoomIn size={15} />
          </button>
          <button
            type="button"
            onClick={resetView}
            title="重置缩放"
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <RotateCcw size={14} />
          </button>
          <button
            type="button"
            onClick={() => void handleSaveAs()}
            className="px-2.5 py-1 rounded-lg flex items-center gap-1 cursor-pointer hover:opacity-85"
            style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
          >
            <Download size={13} /> 另存为
          </button>
          <button
            type="button"
            onClick={onClose}
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5 ml-1"
            style={{ color: 'var(--v-text-muted)' }}
          >
            <X size={15} />
          </button>
        </div>
      </div>

      {/* Viewport */}
      <div
        className="relative flex-1 min-h-0 overflow-hidden flex items-center justify-center select-none"
        style={{
          background: 'var(--v-canvas)',
          cursor: scale > 1 ? (dragging ? 'grabbing' : 'grab') : 'default',
        }}
        onWheel={(e) => {
          e.preventDefault();
          const delta = e.deltaY < 0 ? 0.2 : -0.2;
          setScale((s) => {
            const next = Math.max(0.5, Math.min(4, Number((s + delta).toFixed(2))));
            if (next <= 1) setPan({ x: 0, y: 0 });
            return next;
          });
        }}
        onMouseDown={(e) => {
          if (scale <= 1) return;
          setDragging(true);
          setDragOrigin({ px: e.clientX, py: e.clientY, ox: pan.x, oy: pan.y });
        }}
        onMouseMove={(e) => {
          if (!dragging) return;
          setPan({ x: dragOrigin.ox + (e.clientX - dragOrigin.px), y: dragOrigin.oy + (e.clientY - dragOrigin.py) });
        }}
        onMouseUp={() => setDragging(false)}
        onMouseLeave={() => setDragging(false)}
      >
        <img
          src={item.url}
          alt={item.title}
          draggable={false}
          className={`max-w-full max-h-full object-contain ${
            dragging ? 'transition-none' : 'transition-transform duration-150 ease-out'
          }`}
          style={{
            transform: `translate(${pan.x}px, ${pan.y}px) scale(${scale})`,
          }}
        />

        {items.length > 1 && (
          <>
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                setIdx((i) => (i - 1 + items.length) % items.length);
                resetView();
              }}
              className="absolute left-3 top-1/2 -translate-y-1/2 w-9 h-9 rounded-full flex items-center justify-center text-white cursor-pointer hover:opacity-90"
              style={{ background: 'rgba(15, 23, 42, 0.55)' }}
            >
              <ChevronLeft size={18} />
            </button>
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                setIdx((i) => (i + 1) % items.length);
                resetView();
              }}
              className="absolute right-3 top-1/2 -translate-y-1/2 w-9 h-9 rounded-full flex items-center justify-center text-white cursor-pointer hover:opacity-90"
              style={{ background: 'rgba(15, 23, 42, 0.55)' }}
            >
              <ChevronRight size={18} />
            </button>
          </>
        )}
      </div>
    </div>
  );
}

export function Modals({
  modal,
  isExiting = false,
  isDark,
  onClose,
  profile,
  settings,
  onUpdateSettings,
  currentConv,
  currentMembers,
  currentAnnouncements,
  myGroupRole,
  bots,
  groupTickets,
  mediaBaseUrl,
  transportKind,
  nodeId,
  totalBlobBytes,
  onRefreshBlobBytes,
  onAfterCreateGroupP2p,
  onSwitchToBots,
  onOpenLightbox,
  onConfirm,
  onToast,
}: ModalsProps) {
  // Profile state
  const [pfNick, setPfNick] = useState(profile.nickname);
  const [pfBio, setPfBio] = useState(profile.bio || '');
  const [pfPresence, setPfPresence] = useState<UserPresence>(profile.presence || 'online');
  const [pfAvatar, setPfAvatar] = useState<string | null>(profile.avatar_blob);
  const [showProfileCrop, setShowProfileCrop] = useState(false);

  // Group edit state
  const myMember = currentMembers.find((m) => m.user_id === profile.id);
  const [egTitle, setEgTitle] = useState(currentConv?.title || '');
  const [egDesc, setEgDesc] = useState(currentConv?.description || '');
  const [egCard, setEgCard] = useState(myMember?.card || myMember?.nickname || profile.nickname);
  const [egAvatar, setEgAvatar] = useState<string | null>(currentConv?.avatar_blob || null);
  const [showGroupCrop, setShowGroupCrop] = useState(false);

  // Create group state
  const [cgName, setCgName] = useState('');
  const [cgBots, setCgBots] = useState<string[]>(bots[0] ? [bots[0][0].id] : []);
  const [cgP2p, setCgP2p] = useState(false);

  // Join ticket state
  const [joinTicket, setJoinTicket] = useState('');

  // Add bot state
  const [nbProto, setNbProto] = useState<BotProtocolMode>('reverse_ws');
  const [nbName, setNbName] = useState('');
  const [nbEp, setNbEp] = useState('ws://127.0.0.1:6199/ws');
  const [nbTok, setNbTok] = useState('');

  // Settings tab & fields
  const [setTab, setSetTab] = useState<'appearance' | 'network' | 'security'>(
    modal.kind === 'settings' ? modal.tab : 'appearance'
  );
  const [relayUrl, setRelayUrl] = useState(settings.custom_relay_url || '');
  const [cacheLimitMb, setCacheLimitMb] = useState(String(settings.max_blob_cache_mb || 1024));
  const [showImportIdentity, setShowImportIdentity] = useState(false);
  const [importJson, setImportJson] = useState('');

  if (modal.kind === 'lightbox') {
    return (
      <LightboxView
        items={modal.items}
        initialIndex={modal.index}
        isExiting={isExiting}
        onClose={onClose}
        onToast={onToast}
      />
    );
  }

  if (modal.kind === 'group-announcements' && currentConv) {
    return (
      <GroupAnnouncementsModal
        conversation={currentConv}
        announcements={currentAnnouncements}
        canManage={myGroupRole === 'owner' || myGroupRole === 'admin'}
        isExiting={isExiting}
        onClose={onClose}
        onConfirm={onConfirm}
        onToast={onToast}
      />
    );
  }

  if (modal.kind === 'forward-detail') {
    return (
      <ForwardDetailModal
        nodes={modal.nodes}
        title={modal.title}
        mediaBaseUrl={mediaBaseUrl}
        isDark={isDark}
        isExiting={isExiting}
        onClose={onClose}
        onOpenLightbox={onOpenLightbox}
        onToast={onToast}
      />
    );
  }

  if (modal.kind === 'profile') {
    return (
      <>
        <ModalShell title="编辑个人名片" maxWidth={430} isExiting={isExiting} onClose={onClose}>
          <div className="space-y-3.5 text-xs">
            <div className="flex items-center gap-3.5">
              <Avatar
                blobHash={pfAvatar}
                mediaBaseUrl={mediaBaseUrl}
                seed={profile.id}
                name={pfNick || profile.nickname}
                size={56}
                editable
                onClick={() => setShowProfileCrop(true)}
                title="点击自定义裁剪头像"
              />
              <div className="space-y-1">
                <div className="text-sm font-medium">{pfNick || profile.nickname}</div>
                <button
                  type="button"
                  onClick={() => setShowProfileCrop(true)}
                  className="text-xs cursor-pointer hover:underline"
                  style={{ color: 'var(--v-accent-text)' }}
                >
                  自定义裁剪 / 更换圆形头像
                </button>
              </div>
            </div>

            <div className="grid grid-cols-2 gap-2.5">
              <div>
                <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
                  显示昵称
                </label>
                <input
                  value={pfNick}
                  onChange={(e) => setPfNick(e.target.value)}
                  className="w-full h-9 px-3 rounded-lg outline-none select-text"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                />
              </div>
              <div>
                <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
                  在线状态
                </label>
                <select
                  value={pfPresence}
                  onChange={(e) => setPfPresence(e.target.value as UserPresence)}
                  className="w-full h-9 px-2.5 rounded-lg outline-none"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                >
                  <option value="online">🟢 在线</option>
                  <option value="busy">🔴 忙碌</option>
                  <option value="away">🟡 离开</option>
                </select>
              </div>
            </div>

            <div>
              <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
                个性签名 / 简介
              </label>
              <input
                value={pfBio}
                onChange={(e) => setPfBio(e.target.value)}
                placeholder="写一句个人签名..."
                className="w-full h-9 px-3 rounded-lg outline-none select-text"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
              />
            </div>

            <div
              className="p-2.5 rounded-lg flex items-center justify-between"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-muted)' }}
            >
              <span className="font-mono">数字 ID: {profile.numeric_id}</span>
              <button
                type="button"
                onClick={() => {
                  void navigator.clipboard.writeText(String(profile.numeric_id));
                  onToast('已复制数字 ID', 'success');
                }}
                className="cursor-pointer hover:underline"
                style={{ color: 'var(--v-accent-text)' }}
              >
                复制
              </button>
            </div>

            <div className="flex justify-end gap-2 pt-1">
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
                  try {
                    await dispatchCommand({
                      UpdateProfile: {
                        nickname: pfNick.trim() || profile.nickname,
                        bio: pfBio.trim(),
                        presence: pfPresence,
                        avatar_blob: pfAvatar ?? '',
                      },
                    });
                    onToast('个人名片与在线状态已保存并同步', 'success');
                    onClose();
                  } catch (err) {
                    onToast(`保存资料失败: ${String(err)}`, 'error');
                  }
                }}
                className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer"
                style={{ background: 'var(--v-accent)' }}
              >
                保存资料
              </button>
            </div>
          </div>
        </ModalShell>

        {showProfileCrop && (
          <AvatarCropModal
            title="自定义裁剪个人头像"
            currentBlobHash={pfAvatar}
            mediaBaseUrl={mediaBaseUrl}
            seed={profile.id}
            name={pfNick || profile.nickname}
            onSave={async (hash) => {
              setPfAvatar(hash);
              await dispatchCommand({
                UpdateProfile: {
                  nickname: pfNick.trim() || profile.nickname,
                  bio: pfBio.trim(),
                  presence: pfPresence,
                  avatar_blob: hash ?? '',
                },
              });
              onToast(hash ? '个人头像已裁剪并全局同步' : '已恢复默认首字头像', 'success');
            }}
            onClose={() => setShowProfileCrop(false)}
            onToast={onToast}
          />
        )}
      </>
    );
  }

  if (modal.kind === 'edit-group' && currentConv) {
    return (
      <>
        <ModalShell title="编辑群信息" maxWidth={450} isExiting={isExiting} onClose={onClose}>
          <div className="space-y-3 text-xs">
            <div className="flex items-center gap-3">
              <Avatar
                blobHash={egAvatar}
                mediaBaseUrl={mediaBaseUrl}
                seed={currentConv.id}
                name={egTitle || currentConv.title}
                size={52}
                editable
                onClick={() => setShowGroupCrop(true)}
                title="点击自定义裁剪群头像"
              />
              <button
                type="button"
                onClick={() => setShowGroupCrop(true)}
                className="text-xs cursor-pointer hover:underline"
                style={{ color: 'var(--v-accent-text)' }}
              >
                自定义裁剪 / 更换群头像
              </button>
            </div>

            <div className="grid grid-cols-2 gap-2.5">
              <div>
                <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
                  群名称
                </label>
                <input
                  value={egTitle}
                  onChange={(e) => setEgTitle(e.target.value)}
                  className="w-full h-9 px-3 rounded-lg outline-none select-text"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                />
              </div>
              <div>
                <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
                  我的本群名片
                </label>
                <input
                  value={egCard}
                  onChange={(e) => setEgCard(e.target.value)}
                  className="w-full h-9 px-3 rounded-lg outline-none select-text"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                />
              </div>
            </div>

            <div>
              <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
                群简介
              </label>
              <textarea
                rows={3}
                value={egDesc}
                onChange={(e) => setEgDesc(e.target.value)}
                placeholder="介绍一下这个群的主题或用途..."
                className="w-full p-2.5 rounded-lg outline-none resize-none select-text"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
              />
            </div>

            <div className="flex justify-end gap-2 pt-1">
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
                  try {
                    await dispatchCommand({
                      ApplyGovernance: {
                        group_id: currentConv.id,
                        action: {
                          kind: 'update_group_info',
                          title: egTitle.trim() || null,
                          description: egDesc.trim(),
                          announcement: null,
                          avatar_blob: egAvatar ?? '',
                        },
                      },
                    });
                    if (egCard.trim()) {
                      await dispatchCommand({
                        ApplyGovernance: {
                          group_id: currentConv.id,
                          action: { kind: 'set_member_card', target_user_id: profile.id, card: egCard.trim() },
                        },
                      });
                    }
                    onToast('群信息已保存并同步', 'success');
                    onClose();
                  } catch (err) {
                    onToast(`保存群信息失败: ${String(err)}`, 'error');
                  }
                }}
                className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer"
                style={{ background: 'var(--v-accent)' }}
              >
                保存并广播
              </button>
            </div>
          </div>
        </ModalShell>

        {showGroupCrop && (
          <AvatarCropModal
            title={`裁剪群头像 · ${currentConv.title}`}
            currentBlobHash={egAvatar}
            mediaBaseUrl={mediaBaseUrl}
            seed={currentConv.id}
            name={egTitle || currentConv.title}
            onSave={async (hash) => {
              setEgAvatar(hash);
              await dispatchCommand({
                ApplyGovernance: {
                  group_id: currentConv.id,
                  action: {
                    kind: 'update_group_info',
                    title: null,
                    description: null,
                    announcement: null,
                    avatar_blob: hash ?? '',
                  },
                },
              });
              onToast(hash ? '群头像已裁剪并同步' : '已恢复默认群头像', 'success');
            }}
            onClose={() => setShowGroupCrop(false)}
            onToast={onToast}
          />
        )}
      </>
    );
  }

  if (modal.kind === 'create-group') {
    return (
      <ModalShell title="创建群聊" maxWidth={440} isExiting={isExiting} onClose={onClose}>
        <div className="space-y-3 text-xs">
          <div>
            <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
              群聊名称
            </label>
            <input
              value={cgName}
              onChange={(e) => setCgName(e.target.value)}
              placeholder="例如：技术讨论群"
              className="w-full h-9 px-3 rounded-lg outline-none select-text"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
            />
          </div>

          <div>
            <label className="block mb-1.5" style={{ color: 'var(--v-text-sec)' }}>
              拉入 OneBot 端点
            </label>
            <div className="space-y-1.5 max-h-36 overflow-y-auto vela-scroll">
              {bots.length === 0 ? (
                <div style={{ color: 'var(--v-text-muted)' }}>暂无已创建的端点，建群后可随时拉入。</div>
              ) : (
                bots.map(([b]) => {
                  const checked = cgBots.includes(b.id);
                  return (
                    <label
                      key={b.id}
                      className="p-2 rounded-lg flex items-center justify-between cursor-pointer"
                      style={{ background: 'var(--v-input-bg)' }}
                    >
                      <span className="flex items-center gap-2">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() =>
                            setCgBots((prev) =>
                              prev.includes(b.id) ? prev.filter((x) => x !== b.id) : [...prev, b.id]
                            )
                          }
                          className="accent-[#0099ff]"
                        />
                        {b.name}
                      </span>
                      <span className="text-[10.5px]" style={{ color: 'var(--v-text-muted)' }}>
                        {protocolBadge(b.protocol_mode)}
                      </span>
                    </label>
                  );
                })
              )}
            </div>
          </div>

          <label className="flex items-center gap-2 cursor-pointer" style={{ color: 'var(--v-text-sec)' }}>
            <input
              type="checkbox"
              checked={cgP2p}
              onChange={(e) => setCgP2p(e.target.checked)}
              className="accent-[#0099ff]"
            />
            创建后立即开启 P2P 联机并复制邀请口令
          </label>

          <div className="flex justify-end gap-2 pt-1">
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
                if (!cgName.trim()) {
                  onToast('请输入群聊名称', 'error');
                  return;
                }
                try {
                  if (cgP2p) onAfterCreateGroupP2p();
                  await dispatchCommand({ CreateGroup: { title: cgName.trim(), bot_ids: cgBots } });
                  onClose();
                } catch (err) {
                  onToast(`创建群聊失败: ${String(err)}`, 'error');
                }
              }}
              className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer"
              style={{ background: 'var(--v-accent)' }}
            >
              创建
            </button>
          </div>
        </div>
      </ModalShell>
    );
  }

  if (modal.kind === 'join-ticket') {
    return (
      <ModalShell title="口令加入 P2P 群" maxWidth={440} isExiting={isExiting} onClose={onClose}>
        <div className="space-y-3 text-xs">
          <textarea
            rows={3}
            value={joinTicket}
            onChange={(e) => setJoinTicket(e.target.value)}
            placeholder="粘贴 vela1:... 邀请口令"
            className="w-full p-2.5 rounded-lg outline-none font-mono resize-none select-text"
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
              onClick={async () => {
                if (!joinTicket.trim()) {
                  onToast('请粘贴邀请口令', 'error');
                  return;
                }
                try {
                  await dispatchCommand({ JoinGroupByTicket: { ticket: joinTicket.trim() } });
                  onToast('正在连接 P2P 群并同步历史...', 'info');
                  onClose();
                } catch (err) {
                  onToast(`加群失败: ${String(err)}`, 'error');
                }
              }}
              className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer"
              style={{ background: 'var(--v-accent)' }}
            >
              加入
            </button>
          </div>
        </div>
      </ModalShell>
    );
  }

  if (modal.kind === 'p2p-ticket' && currentConv) {
    const ticket = groupTickets[currentConv.id];
    return (
      <ModalShell title="P2P 邀请口令" maxWidth={460} isExiting={isExiting} onClose={onClose}>
        <div className="space-y-3 text-xs">
          {ticket ? (
            <div className="p-3 rounded-lg font-mono break-all select-text" style={{ background: 'var(--v-input-bg)' }}>
              {ticket}
            </div>
          ) : (
            <div style={{ color: 'var(--v-text-sec)' }}>
              当前为本地群模式。点击下方按钮升级为去中心化 Iroh P2P 群聊并生成可分享的邀请口令。
            </div>
          )}
          <div className="flex justify-between gap-2">
            <button
              type="button"
              onClick={async () => {
                try {
                  await dispatchCommand({ SyncGroupHistory: { group_id: currentConv.id } });
                  onToast('已触发 P2P 增量历史同步', 'success');
                } catch (err) {
                  onToast(`同步失败: ${String(err)}`, 'error');
                }
              }}
              className="px-3.5 py-1.5 rounded-lg cursor-pointer"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
            >
              同步群历史
            </button>
            {ticket ? (
              <button
                type="button"
                onClick={() => {
                  void navigator.clipboard.writeText(ticket);
                  onToast('口令已复制到剪贴板', 'success');
                  onClose();
                }}
                className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer"
                style={{ background: 'var(--v-accent)' }}
              >
                复制口令
              </button>
            ) : (
              <button
                type="button"
                onClick={async () => {
                  try {
                    await dispatchCommand({ UpgradeGroupToP2p: { group_id: currentConv.id } });
                  } catch (err) {
                    onToast(`开启联机失败: ${String(err)}`, 'error');
                  }
                }}
                className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer"
                style={{ background: 'var(--v-accent)' }}
              >
                开启 P2P 联机并生成口令
              </button>
            )}
          </div>
        </div>
      </ModalShell>
    );
  }

  if (modal.kind === 'add-bot') {
    return (
      <ModalShell title="新建 OneBot v11 端点" maxWidth={460} isExiting={isExiting} onClose={onClose}>
        <div className="space-y-3 text-xs">
          <div>
            <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
              协议接入方式（不绑定任何特定框架）
            </label>
            <select
              value={nbProto}
              onChange={(e) => {
                const v = e.target.value as BotProtocolMode;
                setNbProto(v);
                setNbEp(v === 'reverse_ws' ? 'ws://127.0.0.1:6199/ws' : v === 'forward_ws' ? '127.0.0.1:5701' : '127.0.0.1:5700');
              }}
              className="w-full h-9 px-2.5 rounded-lg outline-none"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
            >
              <option value="reverse_ws">OneBot v11 · 反向 WebSocket 客户端（连接外部 Bot 框架）</option>
              <option value="forward_ws">OneBot v11 · 正向 WebSocket 服务端（等待外部接入）</option>
              <option value="http_api">OneBot v11 · HTTP API + Post 上报</option>
            </select>
          </div>

          <div>
            <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
              Bot 显示名称
            </label>
            <input
              value={nbName}
              onChange={(e) => setNbName(e.target.value)}
              placeholder="例如：通用助手 / 代码审查 Bot"
              className="w-full h-9 px-3 rounded-lg outline-none select-text"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
            />
          </div>

          <div>
            <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
              连接地址 / 本地监听端口
            </label>
            <input
              value={nbEp}
              onChange={(e) => setNbEp(e.target.value)}
              className="w-full h-9 px-3 rounded-lg outline-none font-mono select-text"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
            />
          </div>

          <div>
            <label className="block mb-1" style={{ color: 'var(--v-text-sec)' }}>
              Access Token（可选）
            </label>
            <input
              value={nbTok}
              onChange={(e) => setNbTok(e.target.value)}
              placeholder="留空表示无鉴权"
              className="w-full h-9 px-3 rounded-lg outline-none select-text"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
            />
          </div>

          <div className="flex justify-end gap-2 pt-2">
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
                try {
                  const finalName = nbName.trim() || 'OneBot 端点';
                  const cfg: BotConfig = {
                    id: '',
                    numeric_id: 0,
                    name: finalName,
                    bio: '',
                    avatar_blob: null,
                    protocol_mode: nbProto,
                    ws_url: nbEp.trim() || 'ws://127.0.0.1:6199/ws',
                    access_token: nbTok.trim() ? nbTok.trim() : null,
                    enabled: true,
                    stream_enabled: true,
                    heartbeat_interval_ms: 15000,
                  };
                  await dispatchCommand({ UpsertBot: cfg });
                  onToast(`已创建 OneBot v11 端点「${finalName}」`, 'success');
                  onSwitchToBots();
                  onClose();
                } catch (err) {
                  onToast(`创建端点失败: ${String(err)}`, 'error');
                }
              }}
              className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer"
              style={{ background: 'var(--v-accent)' }}
            >
              创建并启用
            </button>
          </div>
        </div>
      </ModalShell>
    );
  }

  if (modal.kind === 'invite-bot' && currentConv) {
    return (
      <ModalShell title="管理本群 OneBot 端点" maxWidth={400} isExiting={isExiting} onClose={onClose}>
        <div className="space-y-2 text-xs">
          {bots.length === 0 ? (
            <div style={{ color: 'var(--v-text-muted)' }}>暂无已创建的端点，请先前往左侧「OneBot 端点」新建。</div>
          ) : (
            bots.map(([b]) => {
              const inGrp = currentMembers.some((m) => m.user_id === b.id);
              return (
                <div
                  key={b.id}
                  className="p-2.5 rounded-xl flex items-center justify-between"
                  style={{ background: 'var(--v-input-bg)' }}
                >
                  <div className="flex items-center gap-2 min-w-0">
                    <Avatar blobHash={b.avatar_blob} mediaBaseUrl={mediaBaseUrl} seed={b.id} name={b.name} size={26} />
                    <span className="truncate font-medium">{b.name}</span>
                  </div>
                  <button
                    type="button"
                    onClick={async () => {
                      try {
                        await dispatchCommand(
                          inGrp
                            ? { RemoveBotFromGroup: { group_id: currentConv.id, bot_id: b.id } }
                            : { AddBotToGroup: { group_id: currentConv.id, bot_id: b.id } }
                        );
                        onClose();
                      } catch (err) {
                        onToast(`操作失败: ${String(err)}`, 'error');
                      }
                    }}
                    className="px-3 py-1 rounded-lg cursor-pointer shrink-0"
                    style={{
                      background: inGrp ? 'rgba(239,68,68,0.14)' : 'var(--v-accent)',
                      color: inGrp ? '#ef4444' : '#ffffff',
                    }}
                  >
                    {inGrp ? '移出' : '拉入'}
                  </button>
                </div>
              );
            })
          )}
        </div>
      </ModalShell>
    );
  }

  if (modal.kind === 'settings') {
    const saveSettings = (patch: Partial<AppSettings>) => {
      const next = { ...settings, ...patch };
      onUpdateSettings(next);
      void dispatchCommand({ SaveSettings: next }).catch((err) => onToast(`保存设置失败: ${String(err)}`, 'error'));
    };

    return (
      <ModalShell title="系统设置" maxWidth={620} isExiting={isExiting} onClose={onClose}>
        <div className="flex gap-4 min-h-[300px]">
          <div className="w-32 shrink-0 space-y-1 text-xs">
            {([
              ['appearance', '外观与窗口'],
              ['network', '网络与缓存'],
              ['security', '身份与关于'],
            ] as const).map(([k, lbl]) => (
              <button
                key={k}
                type="button"
                onClick={() => setSetTab(k)}
                className="w-full px-3 py-2 rounded-lg text-left cursor-pointer"
                style={{
                  background: setTab === k ? 'var(--v-accent-soft)' : 'transparent',
                  color: setTab === k ? 'var(--v-accent-text)' : 'var(--v-text-sec)',
                }}
              >
                {lbl}
              </button>
            ))}
          </div>

          <div className="flex-1 min-w-0 pl-4 text-xs space-y-3.5" style={{ borderLeft: '1px solid var(--v-border-subtle)' }}>
            {setTab === 'appearance' && (
              <>
                <div>
                  <div className="font-medium mb-2">主题模式（默认跟随系统）</div>
                  <div className="grid grid-cols-3 gap-2">
                    {([
                      ['system', '跟随系统'],
                      ['light', '浅色模式'],
                      ['dark', '深色模式'],
                    ] as const).map(([m, lbl]) => (
                      <button
                        key={m}
                        type="button"
                        onClick={() => saveSettings({ theme_mode: m })}
                        className="py-2 rounded-xl border cursor-pointer"
                        style={{
                          background: settings.theme_mode === m ? 'var(--v-accent-soft)' : 'var(--v-input-bg)',
                          borderColor: settings.theme_mode === m ? 'var(--v-accent)' : 'transparent',
                          color: settings.theme_mode === m ? 'var(--v-accent-text)' : 'var(--v-text)',
                        }}
                      >
                        {lbl}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="p-3 rounded-xl flex items-center justify-between" style={{ background: 'var(--v-input-bg)' }}>
                  <div>
                    <div className="font-medium">原生桌面通知</div>
                    <div className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                      收到新消息或戳一戳时弹窗提醒
                    </div>
                  </div>
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => void testNotification().catch((err) => onToast(`测试通知失败: ${String(err)}`, 'error'))}
                      className="px-2.5 py-1 rounded-lg text-[11px] cursor-pointer"
                      style={{ background: 'var(--v-surface)', color: 'var(--v-text-sec)' }}
                    >
                      测试
                    </button>
                    <button
                      type="button"
                      onClick={() => saveSettings({ notifications_enabled: !settings.notifications_enabled })}
                      className="px-3 py-1 rounded-full text-[11px] text-white cursor-pointer"
                      style={{ background: settings.notifications_enabled ? 'var(--v-accent)' : '#71717a' }}
                    >
                      {settings.notifications_enabled ? '已开启' : '已关闭'}
                    </button>
                  </div>
                </div>

                <div className="p-3 rounded-xl flex items-center justify-between" style={{ background: 'var(--v-input-bg)' }}>
                  <div>
                    <div className="font-medium">关闭窗口行为</div>
                    <div className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                      后台驻留系统托盘保持 P2P 与 Bot 在线
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => saveSettings({ close_to_tray: !settings.close_to_tray })}
                    className="px-3 py-1 rounded-full text-[11px] text-white cursor-pointer"
                    style={{ background: settings.close_to_tray ? 'var(--v-accent)' : '#71717a' }}
                  >
                    {settings.close_to_tray ? '最小化托盘' : '直接退出'}
                  </button>
                </div>
              </>
            )}

            {setTab === 'network' && (
              <>
                <div className="p-3 rounded-xl space-y-1" style={{ background: 'var(--v-input-bg)' }}>
                  <div className="font-medium">P2P 传输引擎：{transportKind}</div>
                  <div className="text-[11px] font-mono break-all" style={{ color: 'var(--v-text-muted)' }}>
                    节点 ID：{nodeId || '本地模式'}
                  </div>
                </div>

                <div>
                  <label className="block font-medium mb-1">自定义 Iroh 中继服务器 URL（可选）</label>
                  <div className="flex gap-2">
                    <input
                      value={relayUrl}
                      onChange={(e) => setRelayUrl(e.target.value)}
                      placeholder="留空使用默认公共中继"
                      className="flex-1 h-9 px-3 rounded-lg outline-none font-mono select-text"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                    />
                    <button
                      type="button"
                      onClick={() => {
                        saveSettings({ custom_relay_url: relayUrl.trim() });
                        onToast('中继配置已保存（下次启动生效）', 'success');
                      }}
                      className="px-3 rounded-lg cursor-pointer"
                      style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                    >
                      保存
                    </button>
                  </div>
                </div>

                <div className="p-3 rounded-xl space-y-2.5" style={{ background: 'var(--v-input-bg)' }}>
                  <div className="flex items-center justify-between gap-2">
                    <div>
                      <div className="font-medium">本地 Blob 媒体缓存（LRU）</div>
                      <div className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                        当前占用 {(totalBlobBytes / (1024 * 1024)).toFixed(2)} MB · 上限 {settings.max_blob_cache_mb} MB
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={async () => {
                        try {
                          const limitMb = Math.max(64, Number(cacheLimitMb) || settings.max_blob_cache_mb);
                          saveSettings({ max_blob_cache_mb: limitMb });
                          await dispatchCommand({ PruneBlobsLru: { max_mb: limitMb } });
                          await onRefreshBlobBytes();
                          onToast('已按 LRU 策略清理媒体缓存', 'success');
                        } catch (err) {
                          onToast(`清理缓存失败: ${String(err)}`, 'error');
                        }
                      }}
                      className="px-3 py-1.5 rounded-lg text-white cursor-pointer shrink-0"
                      style={{ background: 'var(--v-accent)' }}
                    >
                      立即清理
                    </button>
                  </div>
                  <div className="flex items-center gap-2">
                    <span className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                      缓存上限 (MB):
                    </span>
                    <input
                      type="number"
                      min={64}
                      step={64}
                      value={cacheLimitMb}
                      onChange={(e) => setCacheLimitMb(e.target.value)}
                      className="w-24 h-7 px-2 rounded-lg outline-none font-mono select-text"
                      style={{ background: 'var(--v-surface)', color: 'var(--v-text)' }}
                    />
                    <button
                      type="button"
                      onClick={() => {
                        const limitMb = Math.max(64, Number(cacheLimitMb) || 1024);
                        setCacheLimitMb(String(limitMb));
                        saveSettings({ max_blob_cache_mb: limitMb });
                        onToast(`缓存上限已更新为 ${limitMb} MB`, 'success');
                      }}
                      className="px-2.5 py-1 rounded-lg text-[11px] cursor-pointer"
                      style={{ background: 'var(--v-surface)', color: 'var(--v-accent-text)' }}
                    >
                      应用上限
                    </button>
                  </div>
                </div>
              </>
            )}

            {setTab === 'security' && (
              <>
                <div className="p-3.5 rounded-xl space-y-2.5" style={{ background: 'var(--v-input-bg)' }}>
                  <div className="flex items-center justify-between gap-2">
                    <div>
                      <div className="font-medium">Ed25519 本地身份备份与恢复</div>
                      <div className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                        导出或导入密钥 JSON 用于换机恢复身份
                      </div>
                    </div>
                    <div className="flex items-center gap-1.5 shrink-0">
                      <button
                        type="button"
                        onClick={() => setShowImportIdentity((v) => !v)}
                        className="px-2.5 py-1.5 rounded-lg cursor-pointer"
                        style={{ background: 'var(--v-surface)', color: 'var(--v-text-sec)' }}
                      >
                        导入恢复
                      </button>
                      <button
                        type="button"
                        onClick={async () => {
                          try {
                            const json = await exportIdentityBackup();
                            await navigator.clipboard.writeText(json);
                            onToast('身份备份 JSON 已复制到剪贴板', 'success');
                          } catch (err) {
                            onToast(`导出失败: ${String(err)}`, 'error');
                          }
                        }}
                        className="px-3 py-1.5 rounded-lg text-white cursor-pointer"
                        style={{ background: 'var(--v-accent)' }}
                      >
                        导出备份
                      </button>
                    </div>
                  </div>

                  {showImportIdentity && (
                    <div className="space-y-2 pt-1">
                      <textarea
                        rows={4}
                        value={importJson}
                        onChange={(e) => setImportJson(e.target.value)}
                        placeholder='粘贴之前导出的 Ed25519 IdentityBackup JSON...'
                        className="w-full p-2 rounded-lg outline-none font-mono text-[11px] resize-none select-text"
                        style={{ background: 'var(--v-surface)', color: 'var(--v-text)' }}
                      />
                      <div className="flex justify-end gap-2">
                        <button
                          type="button"
                          onClick={() => {
                            setShowImportIdentity(false);
                            setImportJson('');
                          }}
                          className="px-3 py-1 rounded-lg cursor-pointer"
                          style={{ background: 'var(--v-surface)', color: 'var(--v-text-sec)' }}
                        >
                          取消
                        </button>
                        <button
                          type="button"
                          onClick={async () => {
                            if (!importJson.trim()) return;
                            try {
                              await importIdentityBackup(importJson.trim());
                              setShowImportIdentity(false);
                              setImportJson('');
                              onToast('身份密钥已成功导入恢复', 'success');
                            } catch (err) {
                              onToast(`身份导入失败，请检查 JSON 格式: ${String(err)}`, 'error');
                            }
                          }}
                          className="px-3 py-1 rounded-lg text-white cursor-pointer"
                          style={{ background: 'var(--v-accent)' }}
                        >
                          确认恢复身份
                        </button>
                      </div>
                    </div>
                  )}
                </div>

                <div className="p-3.5 rounded-xl leading-relaxed" style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}>
                  <div className="font-medium mb-1" style={{ color: 'var(--v-text)' }}>
                    关于 VelaChat 与合规声明
                  </div>
                  VelaChat 为协议中立的开源本地桌面客户端与标准 OneBot v11 端点工具，不提供开发者托管的中心服务器，不含任何商业 IM 逆向代码；外部网络节点与机器人内容责任由使用者自行承担。
                </div>
              </>
            )}
          </div>
        </div>
      </ModalShell>
    );
  }

  return null;
}
