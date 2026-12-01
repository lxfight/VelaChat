import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Bot, MessageCircle, Settings } from 'lucide-react';
import {
  type AppSettings,
  type BotConfig,
  type BotConnectionState,
  type ChatMessage,
  type Conversation,
  type GroupMember,
  type MessageReaction,
  type ProtocolLogEntry,
  type UserProfile,
} from './types';
import {
  dispatchCommand,
  getSnapshot,
  listGroupMembers,
  listMessages,
  listMessagesBefore,
  subscribeCoreEvents,
  totalBlobBytes,
} from './api';
import { Titlebar } from './components/Titlebar';
import { Avatar } from './components/Avatar';
import { ChatView, type LightboxImageItem } from './components/ChatView';
import { BotWorkbench } from './components/BotWorkbench';
import { HistoryModal } from './components/HistoryModal';
import { Modals, type ActiveModal } from './components/Modals';
import { ConfirmModal, type ConfirmDialogState } from './components/ConfirmModal';

type ToastType = 'info' | 'success' | 'error';

export default function App() {
  const [ready, setReady] = useState(false);
  const [activeNav, setActiveNav] = useState<'chat' | 'bots'>('chat');
  const [profile, setProfile] = useState<UserProfile | null>(null);
  const [settings, setSettings] = useState<AppSettings>({
    theme_mode: 'system',
    notifications_enabled: true,
    close_to_tray: true,
    custom_relay_url: '',
    max_blob_cache_mb: 1024,
  });
  const [conversations, setConversations] = useState<Conversation[]>([]);
  const [selectedConvId, setSelectedConvId] = useState<string | null>(null);
  const [selectedBotId, setSelectedBotId] = useState<string | null>(null);
  const [bots, setBots] = useState<[BotConfig, BotConnectionState][]>([]);
  const [messagesByConv, setMessagesByConv] = useState<Record<string, ChatMessage[]>>({});
  const [membersByGroup, setMembersByGroup] = useState<Record<string, GroupMember[]>>({});
  const [reactionsByMsg, setReactionsByMsg] = useState<Record<string, MessageReaction[]>>({});
  const [groupTickets, setGroupTickets] = useState<Record<string, string>>({});
  const [protocolLogs, setProtocolLogs] = useState<ProtocolLogEntry[]>([]);
  const [mediaBaseUrl, setMediaBaseUrl] = useState('');
  const [transportKind, setTransportKind] = useState('');
  const [nodeId, setNodeId] = useState<string | null>(null);
  const [blobBytes, setBlobBytes] = useState(0);

  const [activeModal, setActiveModal] = useState<ActiveModal | null>(null);
  const [confirmState, setConfirmState] = useState<ConfirmDialogState | null>(null);
  const [showHistory, setShowHistory] = useState(false);
  const [highlightMsgId, setHighlightMsgId] = useState<string | null>(null);
  const [toast, setToast] = useState<{ msg: string; type: ToastType } | null>(null);

  const toastTimerRef = useRef<number | null>(null);
  const pendingP2pUpgradeRef = useRef(false);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const messagesByConvRef = useRef(messagesByConv);
  messagesByConvRef.current = messagesByConv;

  const showToast = useCallback((msg: string, type: ToastType = 'info') => {
    setToast({ msg, type });
    if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setToast(null), type === 'error' ? 3800 : 2600);
  }, []);

  const refreshBlobBytes = useCallback(async () => {
    try {
      const bytes = await totalBlobBytes();
      setBlobBytes(bytes);
    } catch {
      // ignore
    }
  }, []);

  // Follow system light/dark mode automatically
  const [systemDark, setSystemDark] = useState(() =>
    window.matchMedia('(prefers-color-scheme: dark)').matches
  );
  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const effectiveTheme =
    settings.theme_mode === 'system' ? (systemDark ? 'dark' : 'light') : settings.theme_mode;

  // Global keyboard shortcuts (Ctrl+K, Ctrl+,, Ctrl+1, Ctrl+2, Esc)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (confirmState) {
          setConfirmState(null);
          return;
        }
        setActiveModal(null);
        setShowHistory(false);
        return;
      }
      if (e.ctrlKey || e.metaKey) {
        const key = e.key.toLowerCase();
        if (key === 'k') {
          e.preventDefault();
          setActiveNav('chat');
          setTimeout(() => searchInputRef.current?.focus(), 0);
        } else if (key === ',') {
          e.preventDefault();
          void refreshBlobBytes();
          setActiveModal({ kind: 'settings', tab: 'appearance' });
        } else if (key === '1') {
          e.preventDefault();
          setActiveNav('chat');
        } else if (key === '2') {
          e.preventDefault();
          setActiveNav('bots');
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [confirmState, refreshBlobBytes]);

  // Boot: load snapshot & subscribe to live VelaCore events
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    (async () => {
      const snap = await getSnapshot();
      setProfile(snap.profile);
      setSettings(snap.settings);
      setConversations(snap.conversations);
      setSelectedConvId(snap.conversations[0]?.id || null);
      setBots(snap.bots);
      setSelectedBotId(snap.bots[0]?.[0].id || null);
      setMessagesByConv(snap.messages_by_conv);
      setMembersByGroup(snap.members_by_group);
      setReactionsByMsg(snap.reactions_by_msg);
      setGroupTickets(snap.group_tickets);
      setMediaBaseUrl(snap.media_base_url);
      setTransportKind(snap.transport_kind);
      setNodeId(snap.node_id);
      setBlobBytes(snap.total_blob_bytes);
      setReady(true);

      unlisten = await subscribeCoreEvents((ev) => {
        if ('ProfileUpdated' in ev) {
          setProfile(ev.ProfileUpdated as UserProfile);
        } else if ('SettingsUpdated' in ev) {
          setSettings(ev.SettingsUpdated as AppSettings);
        } else if ('ConversationUpdated' in ev) {
          const conv = ev.ConversationUpdated as Conversation;
          setConversations((prev) => {
            const exists = prev.some((c) => c.id === conv.id);
            const next = exists ? prev.map((c) => (c.id === conv.id ? conv : c)) : [conv, ...prev];
            if (!exists) {
              setSelectedConvId(conv.id);
              if (conv.kind === 'group') {
                void listGroupMembers(conv.id)
                  .then((ms) => setMembersByGroup((mp) => ({ ...mp, [conv.id]: ms })))
                  .catch(() => {});
              }
              if (pendingP2pUpgradeRef.current && conv.kind === 'group') {
                pendingP2pUpgradeRef.current = false;
                void dispatchCommand({ UpgradeGroupToP2p: { group_id: conv.id } });
              }
            }
            return next.sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.last_message_at - a.last_message_at);
          });
        } else if ('ConversationDeleted' in ev) {
          const p = ev.ConversationDeleted as { conversation_id: string };
          setConversations((prev) => {
            const next = prev.filter((c) => c.id !== p.conversation_id);
            setSelectedConvId((cur) => (cur === p.conversation_id ? next[0]?.id || null : cur));
            return next;
          });
          setMessagesByConv((prev) => {
            const next = { ...prev };
            delete next[p.conversation_id];
            return next;
          });
          setMembersByGroup((prev) => {
            const next = { ...prev };
            delete next[p.conversation_id];
            return next;
          });
        } else if ('MessageAppended' in ev) {
          const msg = ev.MessageAppended as ChatMessage;
          setMessagesByConv((prev) => {
            const cur = prev[msg.conversation_id] || [];
            if (cur.some((m) => m.id === msg.id)) return prev;
            return { ...prev, [msg.conversation_id]: [...cur, msg] };
          });
        } else if ('MessageUpdated' in ev) {
          const msg = ev.MessageUpdated as ChatMessage;
          setMessagesByConv((prev) => {
            const cur = prev[msg.conversation_id] || [];
            const exists = cur.some((m) => m.id === msg.id);
            return {
              ...prev,
              [msg.conversation_id]: exists
                ? cur.map((m) => (m.id === msg.id ? msg : m))
                : [...cur, msg],
            };
          });
        } else if ('MessageStatusUpdated' in ev) {
          const p = ev.MessageStatusUpdated as { conversation_id: string; message_id: string; status: ChatMessage['status'] };
          setMessagesByConv((prev) => ({
            ...prev,
            [p.conversation_id]: (prev[p.conversation_id] || []).map((m) =>
              m.id === p.message_id ? { ...m, status: p.status } : m
            ),
          }));
        } else if ('MessageDeleted' in ev) {
          const p = ev.MessageDeleted as { conversation_id: string; message_id: string };
          setMessagesByConv((prev) => ({
            ...prev,
            [p.conversation_id]: (prev[p.conversation_id] || []).filter((m) => m.id !== p.message_id),
          }));
        } else if ('ConversationCleared' in ev) {
          const p = ev.ConversationCleared as { conversation_id: string };
          setMessagesByConv((prev) => ({ ...prev, [p.conversation_id]: [] }));
        } else if ('ReactionUpdated' in ev) {
          const p = ev.ReactionUpdated as { message_id: string; reactions: MessageReaction[] };
          setReactionsByMsg((prev) => ({ ...prev, [p.message_id]: p.reactions }));
        } else if ('GroupMembersUpdated' in ev) {
          const p = ev.GroupMembersUpdated as { group_id: string; members: GroupMember[] };
          setMembersByGroup((prev) => ({ ...prev, [p.group_id]: p.members }));
        } else if ('GroupTicketGenerated' in ev) {
          const p = ev.GroupTicketGenerated as { group_id: string; ticket: string };
          setGroupTickets((prev) => ({ ...prev, [p.group_id]: p.ticket }));
          void navigator.clipboard.writeText(p.ticket);
          showToast('P2P 群联机已开启，邀请口令已复制到剪贴板', 'success');
        } else if ('BotStatusChanged' in ev) {
          const p = ev.BotStatusChanged as { bot_id: string; state: BotConnectionState };
          setBots((prev) => prev.map(([b, st]) => (b.id === p.bot_id ? [b, p.state] : [b, st])));
        } else if ('BotConfigUpdated' in ev) {
          const cfg = ev.BotConfigUpdated as BotConfig;
          setBots((prev) => {
            const exists = prev.some(([b]) => b.id === cfg.id);
            if (!exists) setSelectedBotId(cfg.id);
            return exists
              ? prev.map(([b, st]) => (b.id === cfg.id ? [cfg, st] : [b, st]))
              : [...prev, [cfg, { state: 'disconnected' }]];
          });
        } else if ('BotDeleted' in ev) {
          const p = ev.BotDeleted as { bot_id: string };
          setBots((prev) => {
            const next = prev.filter(([b]) => b.id !== p.bot_id);
            setSelectedBotId((cur) => (cur === p.bot_id ? next[0]?.[0].id || null : cur));
            return next;
          });
        } else if ('ProtocolLog' in ev) {
          const entry = ev.ProtocolLog as ProtocolLogEntry;
          setProtocolLogs((prev) => [entry, ...prev].slice(0, 400));
        } else if ('PokeReceived' in ev) {
          const p = ev.PokeReceived as { sender_name: string; target_name: string };
          showToast(`${p.sender_name} 拍了拍 ${p.target_name}`, 'info');
        } else if ('ErrorNotice' in ev) {
          const p = ev.ErrorNotice as { message: string };
          showToast(p.message, 'error');
        }
      });
    })();
    return () => {
      unlisten?.();
    };
  }, [showToast]);

  // Unified synchronized avatar resolvers (Self / Bot / Group / P2P Member)
  const avatarForSender = useCallback(
    (convId: string, senderId: string, kind: ChatMessage['sender_kind']): string | null => {
      if (profile && senderId === profile.id) return profile.avatar_blob;
      if (kind === 'bot') {
        const found = bots.find(([b]) => b.id === senderId)?.[0];
        if (found) return found.avatar_blob;
      }
      const mem = (membersByGroup[convId] || []).find((m) => m.user_id === senderId);
      return mem?.avatar_blob || null;
    },
    [profile, bots, membersByGroup]
  );

  const avatarForConversation = useCallback(
    (conv: Conversation): string | null => {
      if (conv.avatar_blob) return conv.avatar_blob;
      if (conv.kind === 'private' && conv.id.startsWith('dm:')) {
        const botId = conv.id.slice(3);
        const found = bots.find(([b]) => b.id === botId)?.[0];
        if (found?.avatar_blob) return found.avatar_blob;
      }
      return null;
    },
    [bots]
  );

  const handleSelectConv = useCallback((id: string) => {
    setSelectedConvId(id);
    void dispatchCommand({ MarkConversationRead: { conversation_id: id } });
  }, []);

  const handleJumpToMessageInConv = useCallback(
    async (convId: string, msgId: string) => {
      setSelectedConvId(convId);
      void dispatchCommand({ MarkConversationRead: { conversation_id: convId } });
      const curList = messagesByConvRef.current[convId] || [];
      if (!curList.some((m) => m.id === msgId)) {
        try {
          const full = await listMessages(convId, 1000);
          setMessagesByConv((prev) => ({ ...prev, [convId]: full }));
        } catch {
          // ignore
        }
      }
      setHighlightMsgId(msgId);
    },
    []
  );

  const handleLoadOlderMessages = useCallback(async (convId: string): Promise<number> => {
    const cur = messagesByConvRef.current[convId] || [];
    if (cur.length === 0) return 0;
    const oldest = cur[0];
    const older = await listMessagesBefore(convId, oldest.timestamp, oldest.numeric_id, 60);
    if (older.length === 0) return 0;
    setMessagesByConv((prev) => {
      const list = prev[convId] || [];
      const existingIds = new Set(list.map((m) => m.id));
      const uniqueOlder = older.filter((m) => !existingIds.has(m.id));
      if (uniqueOlder.length === 0) return prev;
      return { ...prev, [convId]: [...uniqueOlder, ...list] };
    });
    return older.length;
  }, []);

  const handleOpenHistory = async () => {
    if (selectedConvId) {
      try {
        const full = await listMessages(selectedConvId, 1000);
        setMessagesByConv((prev) => ({ ...prev, [selectedConvId]: full }));
      } catch {
        // fallback to in-memory
      }
    }
    setShowHistory(true);
  };

  const handleOpenLightbox = useCallback((items: LightboxImageItem[], index: number) => {
    setActiveModal({ kind: 'lightbox', items, index });
  }, []);

  const currentConv = useMemo(
    () => conversations.find((c) => c.id === selectedConvId) || conversations[0] || null,
    [conversations, selectedConvId]
  );
  const totalUnread = useMemo(
    () => conversations.reduce((acc, c) => acc + (c.muted ? 0 : c.unread_count), 0),
    [conversations]
  );
  const hasBotError = useMemo(
    () => bots.some(([b, st]) => b.enabled && st.state === 'error'),
    [bots]
  );

  if (!ready || !profile) {
    return (
      <div
        data-theme={effectiveTheme}
        className="w-full h-full flex items-center justify-center text-xs"
        style={{ background: 'var(--v-canvas)', color: 'var(--v-text-muted)' }}
      >
        正在启动 VelaChat 核心...
      </div>
    );
  }

  const presenceColor =
    profile.presence === 'online' ? '#10b981' : profile.presence === 'busy' ? '#ef4444' : '#f59e0b';

  const toastBg =
    toast?.type === 'error'
      ? 'rgba(220, 38, 38, 0.94)'
      : toast?.type === 'success'
      ? 'rgba(16, 185, 129, 0.94)'
      : 'rgba(15, 23, 42, 0.92)';

  return (
    <div
      data-theme={effectiveTheme}
      className="relative w-full h-full flex flex-col overflow-hidden"
      style={{ background: 'var(--v-canvas)', color: 'var(--v-text)' }}
    >
      {/* Prototype-Matched 36px Custom Frameless Titlebar */}
      <Titlebar
        closeToTray={settings.close_to_tray}
        onCloseToTrayNotice={() => showToast('已最小化到系统托盘')}
      />

      <div className="flex-1 min-h-0 flex overflow-hidden">
        {/* Column 1: 60px Minimal Nav Rail */}
        <aside
          className="w-[60px] shrink-0 h-full flex flex-col items-center py-3.5 justify-between"
          style={{ background: 'var(--v-rail)', borderRight: '1px solid var(--v-border-subtle)' }}
        >
          <div className="flex flex-col items-center gap-4">
            <Avatar
              blobHash={profile.avatar_blob}
              mediaBaseUrl={mediaBaseUrl}
              seed={profile.id}
              name={profile.nickname}
              size={40}
              dotColor={presenceColor}
              dotBorderColor="var(--v-rail)"
              onClick={() => setActiveModal({ kind: 'profile' })}
              title="编辑个人名片与头像"
            />

            <div className="flex flex-col items-center gap-2 mt-1">
              <button
                type="button"
                onClick={() => setActiveNav('chat')}
                title="消息 (Ctrl+1)"
                className="relative w-10 h-10 rounded-xl flex items-center justify-center cursor-pointer transition"
                style={{
                  background: activeNav === 'chat' ? 'var(--v-accent-soft)' : 'transparent',
                  color: activeNav === 'chat' ? 'var(--v-accent)' : 'var(--v-text-sec)',
                }}
              >
                <MessageCircle size={20} />
                {totalUnread > 0 && (
                  <span className="absolute top-1.5 right-1.5 w-2 h-2 rounded-full bg-red-500" />
                )}
              </button>

              <button
                type="button"
                onClick={() => setActiveNav('bots')}
                title="OneBot v11 端点工作台 (Ctrl+2)"
                className="relative w-10 h-10 rounded-xl flex items-center justify-center cursor-pointer transition"
                style={{
                  background: activeNav === 'bots' ? 'var(--v-accent-soft)' : 'transparent',
                  color: activeNav === 'bots' ? 'var(--v-accent)' : 'var(--v-text-sec)',
                }}
              >
                <Bot size={20} />
                {hasBotError && (
                  <span
                    title="有已启用的 OneBot 端点连接异常"
                    className="absolute top-1.5 right-1.5 w-2 h-2 rounded-full bg-red-500"
                  />
                )}
              </button>
            </div>
          </div>

          <button
            type="button"
            onClick={async () => {
              await refreshBlobBytes();
              setActiveModal({ kind: 'settings', tab: 'appearance' });
            }}
            title="系统设置 (Ctrl+,)"
            className="w-10 h-10 rounded-xl flex items-center justify-center cursor-pointer transition hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <Settings size={20} />
          </button>
        </aside>

        {/* Main Workspace View */}
        {activeNav === 'chat' ? (
          <ChatView
            profile={profile}
            conversations={conversations}
            selectedConvId={selectedConvId}
            onSelectConv={handleSelectConv}
            onJumpToMessageInConv={(cid, mid) => void handleJumpToMessageInConv(cid, mid)}
            onLoadOlderMessages={handleLoadOlderMessages}
            messagesByConv={messagesByConv}
            membersByGroup={membersByGroup}
            reactionsByMsg={reactionsByMsg}
            bots={bots}
            mediaBaseUrl={mediaBaseUrl}
            avatarForSender={avatarForSender}
            avatarForConversation={avatarForConversation}
            highlightMsgId={highlightMsgId}
            onClearHighlight={() => setHighlightMsgId(null)}
            searchInputRef={searchInputRef}
            onOpenModal={(kind) => setActiveModal({ kind })}
            onOpenHistory={handleOpenHistory}
            onOpenLightbox={handleOpenLightbox}
            onConfirm={setConfirmState}
            onToast={showToast}
          />
        ) : (
          <BotWorkbench
            bots={bots}
            selectedBotId={selectedBotId}
            onSelectBot={setSelectedBotId}
            conversations={conversations}
            membersByGroup={membersByGroup}
            protocolLogs={protocolLogs}
            onClearBotLogs={(bid) => setProtocolLogs((prev) => prev.filter((l) => l.bot_id !== bid))}
            mediaBaseUrl={mediaBaseUrl}
            onOpenAddBot={() => setActiveModal({ kind: 'add-bot' })}
            onOpenDmChat={async (botId) => {
              try {
                await dispatchCommand({ OpenPrivateBotChat: { bot_id: botId } });
                setActiveNav('chat');
              } catch (err) {
                showToast(`打开私聊失败: ${String(err)}`, 'error');
              }
            }}
            onConfirm={setConfirmState}
            onToast={showToast}
          />
        )}
      </div>

      {/* Wide High-Density History Explorer Modal */}
      {showHistory && currentConv && (
        <div
          className="fixed inset-0 z-40 flex items-center justify-center p-5"
          style={{ background: 'var(--v-overlay)' }}
          onClick={() => setShowHistory(false)}
        >
          <HistoryModal
            conversation={currentConv}
            messages={messagesByConv[currentConv.id] || []}
            mediaBaseUrl={mediaBaseUrl}
            avatarForSender={(sid, kind) => avatarForSender(currentConv.id, sid, kind)}
            onClose={() => setShowHistory(false)}
            onJumpToMessage={(mid) => {
              setShowHistory(false);
              setHighlightMsgId(mid);
            }}
            onOpenLightbox={(items, index) => {
              setShowHistory(false);
              handleOpenLightbox(items, index);
            }}
            onToast={showToast}
          />
        </div>
      )}

      {/* Centered Modals */}
      {activeModal && (
        <div
          className="fixed inset-0 z-40 flex items-center justify-center p-6"
          style={{ background: 'var(--v-overlay)' }}
          onClick={() => setActiveModal(null)}
        >
          <Modals
            modal={activeModal}
            onClose={() => setActiveModal(null)}
            profile={profile}
            settings={settings}
            onUpdateSettings={setSettings}
            currentConv={currentConv}
            currentMembers={currentConv ? membersByGroup[currentConv.id] || [] : []}
            bots={bots}
            groupTickets={groupTickets}
            mediaBaseUrl={mediaBaseUrl}
            transportKind={transportKind}
            nodeId={nodeId}
            totalBlobBytes={blobBytes}
            onRefreshBlobBytes={refreshBlobBytes}
            onAfterCreateGroupP2p={() => {
              pendingP2pUpgradeRef.current = true;
            }}
            onSwitchToBots={() => setActiveNav('bots')}
            onToast={showToast}
          />
        </div>
      )}

      {/* Destructive Action Confirmation Dialog */}
      {confirmState && (
        <ConfirmModal state={confirmState} onClose={() => setConfirmState(null)} />
      )}

      {/* Auto-Dismiss Status Toast */}
      {toast && (
        <div
          onClick={() => setToast(null)}
          className="fixed bottom-5 left-1/2 -translate-x-1/2 z-50 px-4 py-2 rounded-full text-xs font-medium text-white shadow-lg cursor-pointer"
          style={{ background: toastBg }}
        >
          {toast.msg}
        </div>
      )}
    </div>
  );
}
