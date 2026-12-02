import {
  BellOff,
  ChevronRight,
  PanelRight,
  Pin,
  Search,
  ShieldAlert,
  X,
} from 'lucide-react';
import type { Conversation, GroupAnnouncement } from '../../types';
import type { ResolvedActor, ResolvedConversation } from '../../entities';
import { Avatar } from '../Avatar';

interface ChatHeaderProps {
  conversation: Conversation;
  resolvedConv: ResolvedConversation | null;
  isGroup: boolean;
  currentMembers: ResolvedActor[];
  currentWholeBan: boolean;
  typingUsers?: string[];
  pinnedAnnouncement: GroupAnnouncement | null;
  announcementCount: number;
  pinnedBannerDismissedKey: string | undefined;
  pinnedBannerExpanded: boolean;
  drawerOpen: boolean;
  mediaBaseUrl: string;
  onToggleDrawer: () => void;
  onOpenHistory: () => void;
  onOpenAnnouncements: () => void;
  onToggleBannerExpanded: () => void;
  onDismissBanner: (key: string) => void;
}

export function ChatHeader({
  conversation,
  resolvedConv,
  isGroup,
  currentMembers,
  currentWholeBan,
  typingUsers = [],
  pinnedAnnouncement,
  announcementCount,
  pinnedBannerDismissedKey,
  pinnedBannerExpanded,
  drawerOpen,
  mediaBaseUrl,
  onToggleDrawer,
  onOpenHistory,
  onOpenAnnouncements,
  onToggleBannerExpanded,
  onDismissBanner,
}: ChatHeaderProps) {
  const bannerKey = pinnedAnnouncement
    ? `${pinnedAnnouncement.id}:${pinnedAnnouncement.updated_at}`
    : '';

  return (
    <>
      <header
        className="h-14 shrink-0 px-5 flex items-center justify-between gap-2"
        style={{ background: 'var(--v-surface)', borderBottom: '1px solid var(--v-border)' }}
      >
        <div className="flex items-center gap-2.5 min-w-0">
          {isGroup ? (
            <Avatar
              blobHash={conversation.avatar_blob}
              mediaBaseUrl={mediaBaseUrl}
              seed={conversation.id}
              name={resolvedConv?.title || conversation.title}
              size={34}
              onClick={onToggleDrawer}
              title="点击查看或收起群信息"
            />
          ) : (
            <Avatar
              blobHash={resolvedConv?.avatarBlob ?? conversation.avatar_blob}
              mediaBaseUrl={mediaBaseUrl}
              seed={conversation.id}
              name={resolvedConv?.title || conversation.title}
              size={34}
              dotColor={
                resolvedConv?.boundBot
                  ? resolvedConv.boundBotState?.state === 'connected'
                    ? '#10b981'
                    : '#9ca3af'
                  : conversation.group_mode === 'p2p'
                  ? '#10b981'
                  : undefined
              }
              dotBorderColor="var(--v-surface)"
            />
          )}
          <div className="min-w-0">
            <div className="flex items-center gap-2 min-w-0">
              <h1 className="text-[14.5px] font-semibold truncate">
                {resolvedConv?.title || conversation.title}
              </h1>
              {isGroup ? (
                <>
                  <span
                    className="px-1.5 py-0.5 rounded text-[10px] font-medium shrink-0"
                    style={{
                      background:
                        conversation.group_mode === 'p2p'
                          ? 'rgba(16,185,129,0.14)'
                          : 'var(--v-accent-soft)',
                      color:
                        conversation.group_mode === 'p2p' ? '#10b981' : 'var(--v-accent-text)',
                    }}
                  >
                    {conversation.group_mode === 'p2p' ? 'P2P 联机' : '本地群'}
                  </span>
                  {currentWholeBan && (
                    <span
                      title="本群已开启全体禁言，仅群主与管理员可发言"
                      className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded text-[10px] font-medium shrink-0"
                      style={{ background: 'rgba(245,158,11,0.15)', color: '#d97706' }}
                    >
                      <ShieldAlert size={10} /> 全员禁言中
                    </span>
                  )}
                  {conversation.muted && (
                    <span title="消息免打扰已开启" className="shrink-0">
                      <BellOff size={12.5} style={{ color: 'var(--v-text-muted)' }} />
                    </span>
                  )}
                </>
              ) : resolvedConv?.boundBot ? (
                <span
                  className="px-1.5 py-0.5 rounded text-[10px] font-medium shrink-0"
                  style={{
                    background:
                      resolvedConv.boundBotState?.state === 'connected'
                        ? 'rgba(16,185,129,0.14)'
                        : 'var(--v-input-bg)',
                    color:
                      resolvedConv.boundBotState?.state === 'connected'
                        ? '#10b981'
                        : 'var(--v-text-muted)',
                  }}
                >
                  {resolvedConv.boundBotState?.state === 'connected' ? 'BOT 在线' : 'BOT'}
                </span>
              ) : conversation.group_mode === 'p2p' ? (
                <span
                  className="px-1.5 py-0.5 rounded text-[10px] font-medium shrink-0"
                  style={{ background: 'rgba(16,185,129,0.14)', color: '#10b981' }}
                >
                  P2P 私聊
                </span>
              ) : null}
            </div>
            {typingUsers.length > 0 ? (
              <div className="text-[11px] font-medium truncate" style={{ color: 'var(--v-accent-text)' }}>
                {typingUsers.slice(0, 2).join('、')}
                {typingUsers.length > 2 ? ` 等 ${typingUsers.length} 人` : ''} 正在输入...
              </div>
            ) : isGroup ? (
              <div className="text-[11px] truncate" style={{ color: 'var(--v-text-muted)' }}>
                {(() => {
                  const botsInGroup = currentMembers.filter((m) => m.kind === 'bot');
                  const onlineBots = botsInGroup.filter((m) => m.online).length;
                  return botsInGroup.length > 0
                    ? `${currentMembers.length} 位成员 · ${onlineBots}/${botsInGroup.length} 个 Bot 在线`
                    : `${currentMembers.length} 位成员`;
                })()}
              </div>
            ) : (
              resolvedConv?.description && (
                <div className="text-[11px] truncate" style={{ color: 'var(--v-text-muted)' }}>
                  {resolvedConv.description}
                </div>
              )
            )}
          </div>
        </div>

        <div className="flex items-center gap-1 shrink-0">
          <button
            type="button"
            onClick={onOpenHistory}
            title="聊天记录管理器"
            className="v-pressable w-8 h-8 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <Search size={16} />
          </button>
          {isGroup && (
            <button
              type="button"
              onClick={onToggleDrawer}
              title={drawerOpen ? '收起群信息栏 (Ctrl+.)' : '展开群信息栏 (Ctrl+.)'}
              className="v-pressable w-8 h-8 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
              style={{
                background: drawerOpen ? 'var(--v-accent-soft)' : 'transparent',
                color: drawerOpen ? 'var(--v-accent)' : 'var(--v-text-sec)',
              }}
            >
              <PanelRight size={16} />
            </button>
          )}
        </div>
      </header>

      {isGroup && pinnedAnnouncement && pinnedBannerDismissedKey !== bannerKey && (
        <div
          className="shrink-0 px-4 py-1.5 flex items-start gap-2.5 text-xs shadow-2xs"
          style={{
            background: 'var(--v-surface)',
            borderBottom: '1px solid var(--v-border-subtle)',
          }}
        >
          <div
            onClick={onToggleBannerExpanded}
            className="flex-1 min-w-0 pl-2.5 border-l-[2.5px] cursor-pointer"
            style={{ borderColor: 'var(--v-accent)' }}
            title={pinnedBannerExpanded ? '点击收起置顶公告' : '点击展开完整置顶公告'}
          >
            <div
              className="inline-flex items-center gap-1 text-[10.5px] font-semibold"
              style={{ color: 'var(--v-accent-text)' }}
            >
              <Pin size={10} />
              <span>置顶公告</span>
            </div>
            <div
              className={`text-[12px] leading-snug break-words ${
                pinnedBannerExpanded ? 'mt-0.5 whitespace-pre-wrap' : 'truncate'
              }`}
              style={{ color: 'var(--v-text-sec)' }}
            >
              {pinnedAnnouncement.content}
            </div>
          </div>
          <div className="flex items-center gap-1 shrink-0 pt-0.5">
            <button
              type="button"
              onClick={onOpenAnnouncements}
              title="查看和管理全部群公告"
              className="v-pressable inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded-md text-[10.5px] cursor-pointer hover:bg-black/5"
              style={{ color: 'var(--v-accent-text)' }}
            >
              <span>全部 ({announcementCount})</span>
              <ChevronRight size={11} />
            </button>
            <button
              type="button"
              onClick={() => onDismissBanner(bannerKey)}
              title="暂时收起横幅（可在右侧群信息栏随时查看）"
              className="v-pressable w-6 h-6 rounded-md flex items-center justify-center cursor-pointer hover:bg-black/5"
              style={{ color: 'var(--v-text-muted)' }}
            >
              <X size={13} />
            </button>
          </div>
        </div>
      )}
    </>
  );
}
