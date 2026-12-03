import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Bot, MessageCircle, Settings, ShieldCheck } from 'lucide-react';
import {
  type AccessRequest,
  type AppSettings,
  type BotConfig,
  type BotConnectionState,
  type ChatMessage,
  type Contact,
  type Conversation,
  type ForwardNode,
  type GroupAnnouncement,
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
  subscribeFocusConversation,
  subscribeTrayActions,
  syncWindowTheme,
  totalBlobBytes,
} from './api';
import { EntityRegistry } from './entities';
import { playMessageChime } from './utils/sound';
import { Titlebar } from './components/Titlebar';
import { Avatar } from './components/Avatar';
import { ChatView, type LightboxImageItem } from './components/ChatView';
import { BotWorkbench } from './components/BotWorkbench';
import { HistoryModal } from './components/HistoryModal';
import { Modals, type ActiveModal } from './components/Modals';
import { OnboardingView } from './components/OnboardingView';
import { TermsConsentView } from './components/TermsConsentView';
import { CURRENT_TERMS_VERSION } from './constants/terms';
import { ConfirmModal, type ConfirmDialogState } from './components/ConfirmModal';
import { GlobalContextMenuGuard } from './components/GlobalContextMenuGuard';
import { usePanelLayout } from './hooks/usePanelLayout';
import { useBooleanPresence, usePresence } from './hooks/usePresence';
import { useAppUpdater } from './hooks/useAppUpdater';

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
    auto_launch: false,
    start_minimized: false,
    sound_enabled: true,
    auto_check_updates: true,
    ignored_update_version: '',
    friend_approval_required: true,
    update_mode: 'auto_silent',
    apply_update_on_exit: true,
    accepted_terms_version: '',
  });
  const [conversations, setConversations] = useState<Conversation[]>([]);
  const [contacts, setContacts] = useState<Contact[]>([]);
  const [accessRequests, setAccessRequests] = useState<AccessRequest[]>([]);
  const [myContactTicket, setMyContactTicket] = useState<string | null>(null);
  const [typingByConv, setTypingByConv] = useState<
    Record<string, Record<string, { name: string; expiresAt: number }>>
  >({});
  const [selectedConvId, setSelectedConvId] = useState<string | null>(null);
  const [selectedBotId, setSelectedBotId] = useState<string | null>(null);
  const [bots, setBots] = useState<[BotConfig, BotConnectionState][]>([]);
  const [messagesByConv, setMessagesByConv] = useState<Record<string, ChatMessage[]>>({});
  const [membersByGroup, setMembersByGroup] = useState<Record<string, GroupMember[]>>({});
  const [announcementsByGroup, setAnnouncementsByGroup] = useState<Record<string, GroupAnnouncement[]>>({});
  const [essencesByGroup, setEssencesByGroup] = useState<Record<string, string[]>>({});
  const [wholeBanByGroup, setWholeBanByGroup] = useState<Record<string, boolean>>({});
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

  const {
    layout,
    isNarrowWindow,
    effectiveChatSidebarWidth,
    updateLayout,
    toggleSidebarCompact,
    toggleDrawerOpen,
  } = usePanelLayout();

  const historyPresence = useBooleanPresence(showHistory, 145);
  const modalPresence = usePresence(activeModal, 145);
  const confirmPresence = usePresence(confirmState, 145);
  const toastPresence = usePresence(toast, 150);

  const toastTimerRef = useRef<number | null>(null);
  const pendingP2pUpgradeRef = useRef(false);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const messagesByConvRef = useRef(messagesByConv);
  messagesByConvRef.current = messagesByConv;
  const profileRef = useRef(profile);
  profileRef.current = profile;
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const conversationsRef = useRef(conversations);
  conversationsRef.current = conversations;
  const selectedConvIdRef = useRef(selectedConvId);
  selectedConvIdRef.current = selectedConvId;
  const activeNavRef = useRef(activeNav);
  activeNavRef.current = activeNav;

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

  const updater = useAppUpdater({
    ready,
    updateMode: settings.update_mode || 'auto_silent',
    autoCheckEnabled: settings.auto_check_updates,
    ignoredVersion: settings.ignored_update_version,
    onToast: showToast,
  });
  const checkUpdatesRef = useRef(updater.checkNow);
  checkUpdatesRef.current = updater.checkNow;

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

  // Keep native Windows 11 DWM border/caption colors synced to active Light/Dark theme
  useEffect(() => {
    void syncWindowTheme(effectiveTheme === 'dark');
  }, [effectiveTheme]);

  // Listen to native system tray quick navigation actions (消息 / Bot 工作台 / 系统设置)
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void subscribeTrayActions((action) => {
      if (cancelled) return;
      if (action === 'chat') {
        setActiveNav('chat');
        setActiveModal(null);
      } else if (action === 'bots') {
        setActiveNav('bots');
        setActiveModal(null);
      } else if (action === 'settings') {
        void refreshBlobBytes();
        setActiveModal({ kind: 'settings', tab: 'appearance' });
      } else if (action === 'updates') {
        void refreshBlobBytes();
        setActiveModal({ kind: 'settings', tab: 'about' });
        void checkUpdatesRef.current(true);
      }
    }).then((fn) => {
      if (cancelled) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [refreshBlobBytes]);

  // Listen to clickable OS notification activations -> switch to target conversation
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void subscribeFocusConversation((convId) => {
      if (cancelled || !convId) return;
      setActiveNav('chat');
      setActiveModal(null);
      setShowHistory(false);
      setSelectedConvId(convId);
      void dispatchCommand({ MarkConversationRead: { conversation_id: convId } });
    }).then((fn) => {
      if (cancelled) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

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
          updateLayout({ chatSidebarCompact: false });
          setTimeout(() => searchInputRef.current?.focus(), 20);
        } else if (e.shiftKey && key === 's') {
          e.preventDefault();
          setActiveNav('chat');
          toggleSidebarCompact();
        } else if (e.key === '.') {
          e.preventDefault();
          setActiveNav('chat');
          toggleDrawerOpen();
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
  }, [confirmState, refreshBlobBytes, toggleDrawerOpen, toggleSidebarCompact, updateLayout]);

  // Boot: subscribe to live VelaCore events BEFORE snapshot so zero startup events are missed
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    (async () => {
      const fn = await subscribeCoreEvents((ev) => {
        if (cancelled) return;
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
          setAnnouncementsByGroup((prev) => {
            const next = { ...prev };
            delete next[p.conversation_id];
            return next;
          });
          setEssencesByGroup((prev) => {
            const next = { ...prev };
            delete next[p.conversation_id];
            return next;
          });
          setWholeBanByGroup((prev) => {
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
          // Soft chime for incoming messages (respects sound_enabled, muted conv, Busy DND, active view)
          const me = profileRef.current;
          const curSettings = settingsRef.current;
          const conv = conversationsRef.current.find((c) => c.id === msg.conversation_id);
          const isViewingThisConv =
            document.hasFocus() &&
            !document.hidden &&
            activeNavRef.current === 'chat' &&
            selectedConvIdRef.current === msg.conversation_id;
          if (
            curSettings.sound_enabled &&
            me &&
            msg.sender_id !== me.id &&
            me.presence !== 'busy' &&
            msg.status !== 'streaming' &&
            !conv?.muted &&
            !isViewingThisConv
          ) {
            playMessageChime();
          }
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
        } else if ('GroupAnnouncementsUpdated' in ev) {
          const p = ev.GroupAnnouncementsUpdated as { group_id: string; announcements: GroupAnnouncement[] };
          setAnnouncementsByGroup((prev) => ({ ...prev, [p.group_id]: p.announcements }));
        } else if ('GroupEssencesUpdated' in ev) {
          const p = ev.GroupEssencesUpdated as { group_id: string; message_ids: string[] };
          setEssencesByGroup((prev) => ({ ...prev, [p.group_id]: p.message_ids }));
        } else if ('GroupWholeBanUpdated' in ev) {
          const p = ev.GroupWholeBanUpdated as { group_id: string; enabled: boolean };
          setWholeBanByGroup((prev) => ({ ...prev, [p.group_id]: p.enabled }));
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
        } else if ('ContactUpdated' in ev) {
          const contact = ev.ContactUpdated as Contact;
          setContacts((prev) => {
            const exists = prev.some((c) => c.peer_id === contact.peer_id);
            return exists
              ? prev.map((c) => (c.peer_id === contact.peer_id ? contact : c))
              : [contact, ...prev];
          });
        } else if ('ContactDeleted' in ev) {
          const p = ev.ContactDeleted as { peer_id: string };
          setContacts((prev) => prev.filter((c) => c.peer_id !== p.peer_id));
        } else if ('AccessRequestUpdated' in ev) {
          const req = ev.AccessRequestUpdated as AccessRequest;
          setAccessRequests((prev) => {
            const exists = prev.some((r) => r.id === req.id);
            const next = exists ? prev.map((r) => (r.id === req.id ? req : r)) : [req, ...prev];
            return next.sort(
              (a, b) =>
                (a.status === 'pending' ? 0 : 1) - (b.status === 'pending' ? 0 : 1) ||
                b.updated_at - a.updated_at
            );
          });
          if (req.direction === 'incoming' && req.status === 'pending') {
            showToast(
              req.kind === 'group_join'
                ? `${req.requester_name} 申请加入群聊「${req.target_title}」`
                : `${req.requester_name} 申请添加您为好友`,
              'info'
            );
          }
        } else if ('AccessRequestsSynced' in ev) {
          setAccessRequests((ev.AccessRequestsSynced as AccessRequest[]) || []);
        } else if ('TypingUpdated' in ev) {
          const p = ev.TypingUpdated as {
            conversation_id: string;
            user_id: string;
            user_name: string;
            is_typing: boolean;
          };
          setTypingByConv((prev) => {
            const cur = { ...(prev[p.conversation_id] || {}) };
            if (p.is_typing) {
              cur[p.user_id] = { name: p.user_name, expiresAt: Date.now() + 4500 };
            } else {
              delete cur[p.user_id];
            }
            return { ...prev, [p.conversation_id]: cur };
          });
        } else if ('PokeReceived' in ev) {
          const p = ev.PokeReceived as { sender_name: string; target_name: string };
          showToast(`${p.sender_name} 拍了拍 ${p.target_name}`, 'info');
        } else if ('ErrorNotice' in ev) {
          const p = ev.ErrorNotice as { message: string };
          showToast(p.message, 'error');
        }
      });

      if (cancelled) {
        fn();
        return;
      }
      unlisten = fn;

      const snap = await getSnapshot();
      if (cancelled) return;
      setProfile(snap.profile);
      setSettings(snap.settings);
      setConversations(snap.conversations);
      setContacts(snap.contacts || []);
      setAccessRequests(snap.access_requests || []);
      setMyContactTicket(snap.my_contact_ticket || null);
      setSelectedConvId(snap.conversations[0]?.id || null);
      setBots(snap.bots);
      setSelectedBotId(snap.bots[0]?.[0].id || null);
      setMessagesByConv(snap.messages_by_conv);
      setMembersByGroup(snap.members_by_group);
      setAnnouncementsByGroup(snap.announcements_by_group || {});
      setEssencesByGroup(snap.essences_by_group || {});
      setWholeBanByGroup(snap.whole_ban_by_group || {});
      setReactionsByMsg(snap.reactions_by_msg);
      setGroupTickets(snap.group_tickets);
      setMediaBaseUrl(snap.media_base_url);
      setTransportKind(snap.transport_kind);
      setNodeId(snap.node_id);
      setBlobBytes(snap.total_blob_bytes);
      setReady(true);
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [showToast]);

  const reloadSnapshot = useCallback(async () => {
    const snap = await getSnapshot();
    setProfile(snap.profile);
    setSettings(snap.settings);
    setConversations(snap.conversations);
    setContacts(snap.contacts || []);
    setAccessRequests(snap.access_requests || []);
    setMyContactTicket(snap.my_contact_ticket || null);
    setSelectedConvId((cur) => cur || snap.conversations[0]?.id || null);
    setBots(snap.bots);
    setMessagesByConv(snap.messages_by_conv);
    setMembersByGroup(snap.members_by_group);
    setAnnouncementsByGroup(snap.announcements_by_group || {});
    setEssencesByGroup(snap.essences_by_group || {});
    setWholeBanByGroup(snap.whole_ban_by_group || {});
    setReactionsByMsg(snap.reactions_by_msg);
    setGroupTickets(snap.group_tickets);
    setBlobBytes(snap.total_blob_bytes);
  }, []);

  // Poll pending outgoing P2P group/friend requests once shortly after boot for offline recovery
  useEffect(() => {
    if (!ready || !profile?.profile_initialized) return;
    const timer = window.setTimeout(() => {
      void dispatchCommand('PollOutgoingRequests').catch(() => {});
    }, 6000);
    return () => window.clearTimeout(timer);
  }, [ready, profile?.profile_initialized]);

  // Auto-expire remote typing indicators every second when active
  const hasAnyTyping = useMemo(
    () => Object.values(typingByConv).some((m) => Object.keys(m).length > 0),
    [typingByConv]
  );
  useEffect(() => {
    if (!hasAnyTyping) return;
    const id = window.setInterval(() => {
      const now = Date.now();
      setTypingByConv((prev) => {
        let changed = false;
        const next: Record<string, Record<string, { name: string; expiresAt: number }>> = {};
        for (const [cid, map] of Object.entries(prev)) {
          const kept: Record<string, { name: string; expiresAt: number }> = {};
          for (const [uid, info] of Object.entries(map)) {
            if (info.expiresAt > now) kept[uid] = info;
            else changed = true;
          }
          if (Object.keys(kept).length > 0) next[cid] = kept;
        }
        return changed ? next : prev;
      });
    }, 1000);
    return () => window.clearInterval(id);
  }, [hasAnyTyping]);

  const typingNamesByConv = useMemo(() => {
    const out: Record<string, string[]> = {};
    for (const [cid, map] of Object.entries(typingByConv)) {
      const names = Object.values(map).map((v) => v.name);
      if (names.length > 0) out[cid] = names;
    }
    return out;
  }, [typingByConv]);

  // Unified Single-Source-of-Truth EntityRegistry
  const entities = useMemo(
    () => new EntityRegistry(profile, bots, membersByGroup),
    [profile, bots, membersByGroup]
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

  const handleOpenForwardDetail = useCallback((nodes: ForwardNode[], title?: string) => {
    setActiveModal({ kind: 'forward-detail', nodes, title });
  }, []);

  const currentConv = useMemo(
    () => conversations.find((c) => c.id === selectedConvId) || conversations[0] || null,
    [conversations, selectedConvId]
  );
  const currentMyGroupRole = useMemo(() => {
    if (!currentConv || !profile) return 'member' as const;
    return (
      (membersByGroup[currentConv.id] || []).find((m) => m.user_id === profile.id)?.role ||
      ('member' as const)
    );
  }, [currentConv, membersByGroup, profile]);
  const totalUnread = useMemo(
    () => conversations.reduce((acc, c) => acc + (c.muted ? 0 : c.unread_count), 0),
    [conversations]
  );
  const hasBotError = useMemo(
    () => bots.some(([b, st]) => b.enabled && st.state === 'error'),
    [bots]
  );
  const pendingIncomingRequests = useMemo(
    () =>
      accessRequests.filter((r) => r.direction === 'incoming' && r.status === 'pending').length,
    [accessRequests]
  );

  if (!ready || !profile) {
    return (
      <div
        data-theme={effectiveTheme}
        onContextMenu={(e) => e.preventDefault()}
        className="w-full h-full flex items-center justify-center text-xs select-none"
        style={{ background: 'var(--v-canvas)', color: 'var(--v-text-muted)' }}
      >
        正在初始化本地工作区...
      </div>
    );
  }

  const presenceColor =
    profile.presence === 'online' ? '#10b981' : profile.presence === 'busy' ? '#ef4444' : '#f59e0b';

  const renderedToast = toastPresence.rendered;
  const toastBg =
    renderedToast?.type === 'error'
      ? 'rgba(220, 38, 38, 0.94)'
      : renderedToast?.type === 'success'
      ? 'rgba(16, 185, 129, 0.94)'
      : 'rgba(15, 23, 42, 0.92)';

  if ((settings.accepted_terms_version || '') !== CURRENT_TERMS_VERSION) {
    return (
      <div
        data-theme={effectiveTheme}
        className="relative w-full h-full flex flex-col overflow-hidden"
        style={{ background: 'var(--v-canvas)', color: 'var(--v-text)' }}
      >
        <Titlebar closeToTray={false} />
        <TermsConsentView
          onAccept={async () => {
            const next = { ...settings, accepted_terms_version: CURRENT_TERMS_VERSION };
            setSettings(next);
            await dispatchCommand({ SaveSettings: next });
          }}
        />
        {renderedToast && (
          <div
            onClick={() => setToast(null)}
            className={`fixed bottom-5 left-1/2 z-50 px-4 py-2 rounded-full text-xs font-medium text-white shadow-lg cursor-pointer ${
              toastPresence.isExiting ? 'v-toast-exit' : 'v-toast-enter'
            }`}
            style={{ background: toastBg }}
          >
            {renderedToast.msg}
          </div>
        )}
        <GlobalContextMenuGuard onToast={showToast} />
      </div>
    );
  }

  if (profile.profile_initialized === false) {
    return (
      <div
        data-theme={effectiveTheme}
        className="relative w-full h-full flex flex-col overflow-hidden"
        style={{ background: 'var(--v-canvas)', color: 'var(--v-text)' }}
      >
        <Titlebar
          closeToTray={false}
          readyUpdateVersion={updater.readyVersion}
          onApplyReadyUpdate={() => void updater.installNow(true, true)}
        />
        <OnboardingView
          profile={profile}
          settings={settings}
          mediaBaseUrl={mediaBaseUrl}
          onUpdateSettings={setSettings}
          onReloadSnapshot={reloadSnapshot}
          onToast={showToast}
        />
        {renderedToast && (
          <div
            onClick={() => setToast(null)}
            className={`fixed bottom-5 left-1/2 z-50 px-4 py-2 rounded-full text-xs font-medium text-white shadow-lg cursor-pointer ${
              toastPresence.isExiting ? 'v-toast-exit' : 'v-toast-enter'
            }`}
            style={{ background: toastBg }}
          >
            {renderedToast.msg}
          </div>
        )}
        <GlobalContextMenuGuard onToast={showToast} />
      </div>
    );
  }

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
        readyUpdateVersion={updater.readyVersion}
        onApplyReadyUpdate={() => setActiveModal({ kind: 'settings', tab: 'about' })}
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
                className="v-pressable relative w-10 h-10 rounded-xl flex items-center justify-center cursor-pointer"
                style={{
                  background: activeNav === 'chat' ? 'var(--v-accent-soft)' : 'transparent',
                  color: activeNav === 'chat' ? 'var(--v-accent)' : 'var(--v-text-sec)',
                }}
              >
                <span
                  className="absolute -left-[10px] top-1/2 -translate-y-1/2 w-[3.5px] rounded-r-full transition-all duration-200"
                  style={{
                    height: activeNav === 'chat' ? 20 : 0,
                    opacity: activeNav === 'chat' ? 1 : 0,
                    background: 'var(--v-accent)',
                  }}
                />
                <MessageCircle size={20} />
                {totalUnread > 0 && (
                  <span className="v-rxn-pill absolute top-1.5 right-1.5 w-2 h-2 rounded-full bg-red-500" />
                )}
              </button>

              <button
                type="button"
                onClick={() => setActiveNav('bots')}
                title="OneBot v11 端点工作台 (Ctrl+2)"
                className="v-pressable relative w-10 h-10 rounded-xl flex items-center justify-center cursor-pointer"
                style={{
                  background: activeNav === 'bots' ? 'var(--v-accent-soft)' : 'transparent',
                  color: activeNav === 'bots' ? 'var(--v-accent)' : 'var(--v-text-sec)',
                }}
              >
                <span
                  className="absolute -left-[10px] top-1/2 -translate-y-1/2 w-[3.5px] rounded-r-full transition-all duration-200"
                  style={{
                    height: activeNav === 'bots' ? 20 : 0,
                    opacity: activeNav === 'bots' ? 1 : 0,
                    background: 'var(--v-accent)',
                  }}
                />
                <Bot size={20} />
                {hasBotError && (
                  <span
                    title="有已启用的 OneBot 端点连接异常"
                    className="v-rxn-pill absolute top-1.5 right-1.5 w-2 h-2 rounded-full bg-red-500"
                  />
                )}
              </button>

              <button
                type="button"
                onClick={() =>
                  setActiveModal({
                    kind: 'contacts',
                    tab: pendingIncomingRequests > 0 ? 'requests' : 'contacts',
                  })
                }
                title={
                  pendingIncomingRequests > 0
                    ? `联系人与验证中心（${pendingIncomingRequests} 条待审批）`
                    : '联系人与验证中心'
                }
                className="v-pressable relative w-10 h-10 rounded-xl flex items-center justify-center cursor-pointer hover:bg-black/5"
                style={{ color: 'var(--v-text-sec)' }}
              >
                <ShieldCheck size={19} />
                {pendingIncomingRequests > 0 && (
                  <span className="v-rxn-pill absolute -top-0.5 -right-0.5 min-w-[16px] h-4 px-1 rounded-full bg-red-500 text-white text-[10px] font-semibold flex items-center justify-center">
                    {pendingIncomingRequests > 99 ? '99+' : pendingIncomingRequests}
                  </span>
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
            title={updater.hasUnignoredUpdate ? '系统设置（发现新版本）(Ctrl+,)' : '系统设置 (Ctrl+,)'}
            className="v-pressable relative w-10 h-10 rounded-xl flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <Settings size={20} />
            {updater.hasUnignoredUpdate && (
              <span
                className="v-rxn-pill absolute top-1.5 right-1.5 w-2 h-2 rounded-full"
                style={{ background: 'var(--v-accent)' }}
              />
            )}
          </button>
        </aside>

        {/* Main Workspace View */}
        {activeNav === 'chat' ? (
          <ChatView
            profile={profile}
            entities={entities}
            isDark={effectiveTheme === 'dark'}
            conversations={conversations}
            selectedConvId={selectedConvId}
            onSelectConv={handleSelectConv}
            onJumpToMessageInConv={(cid, mid) => void handleJumpToMessageInConv(cid, mid)}
            onLoadOlderMessages={handleLoadOlderMessages}
            messagesByConv={messagesByConv}
            announcementsByGroup={announcementsByGroup}
            essencesByGroup={essencesByGroup}
            wholeBanByGroup={wholeBanByGroup}
            typingNamesByConv={typingNamesByConv}
            reactionsByMsg={reactionsByMsg}
            mediaBaseUrl={mediaBaseUrl}
            highlightMsgId={highlightMsgId}
            onClearHighlight={() => setHighlightMsgId(null)}
            searchInputRef={searchInputRef}
            sidebarWidth={effectiveChatSidebarWidth}
            sidebarCompact={layout.chatSidebarCompact}
            drawerWidth={layout.chatDrawerWidth}
            drawerOpen={layout.chatDrawerOpen}
            isNarrowWindow={isNarrowWindow}
            onUpdateLayout={updateLayout}
            onOpenModal={(kind) => setActiveModal({ kind })}
            onOpenHistory={handleOpenHistory}
            onOpenLightbox={handleOpenLightbox}
            onOpenForwardDetail={handleOpenForwardDetail}
            onOpenBotDm={async (botId) => {
              try {
                await dispatchCommand({ OpenPrivateBotChat: { bot_id: botId } });
              } catch (err) {
                showToast(`打开私聊失败: ${String(err)}`, 'error');
              }
            }}
            onOpenBotWorkbench={(botId) => {
              setSelectedBotId(botId);
              setActiveNav('bots');
            }}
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
            sidebarWidth={layout.botSidebarWidth}
            configHeight={layout.botConfigHeight}
            configCollapsed={layout.botConfigCollapsed}
            onUpdateLayout={updateLayout}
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
      {historyPresence.mounted && currentConv && (
        <div
          className={`fixed inset-0 z-40 flex items-center justify-center p-5 ${
            historyPresence.isExiting ? 'v-backdrop-exit' : 'v-backdrop-enter'
          }`}
          style={{ background: 'var(--v-overlay)', backdropFilter: 'blur(2px)' }}
          onClick={() => setShowHistory(false)}
        >
          <HistoryModal
            conversation={currentConv}
            messages={messagesByConv[currentConv.id] || []}
            essenceMsgIds={essencesByGroup[currentConv.id] || []}
            entities={entities}
            mediaBaseUrl={mediaBaseUrl}
            splitRatio={layout.historySplitRatio}
            onChangeSplitRatio={(ratio) => updateLayout({ historySplitRatio: ratio })}
            isExiting={historyPresence.isExiting}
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
      {modalPresence.rendered && (
        <div
          className={`fixed inset-0 z-40 flex items-center justify-center p-6 ${
            modalPresence.isExiting ? 'v-backdrop-exit' : 'v-backdrop-enter'
          }`}
          style={{ background: 'var(--v-overlay)', backdropFilter: 'blur(2px)' }}
          onClick={() => setActiveModal(null)}
        >
          <Modals
            modal={modalPresence.rendered}
            isExiting={modalPresence.isExiting}
            isDark={effectiveTheme === 'dark'}
            onClose={() => setActiveModal(null)}
            profile={profile}
            settings={settings}
            onUpdateSettings={setSettings}
            updater={updater}
            currentConv={currentConv}
            currentMembers={currentConv ? membersByGroup[currentConv.id] || [] : []}
            currentAnnouncements={currentConv ? announcementsByGroup[currentConv.id] || [] : []}
            myGroupRole={currentMyGroupRole}
            contacts={contacts}
            accessRequests={accessRequests}
            myContactTicket={myContactTicket}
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
            onSelectConv={handleSelectConv}
            onSwitchToBots={() => setActiveNav('bots')}
            onOpenLightbox={handleOpenLightbox}
            onConfirm={setConfirmState}
            onToast={showToast}
          />
        </div>
      )}

      {/* Destructive Action Confirmation Dialog */}
      {confirmPresence.rendered && (
        <ConfirmModal
          state={confirmPresence.rendered}
          isExiting={confirmPresence.isExiting}
          onClose={() => setConfirmState(null)}
        />
      )}

      {/* Auto-Dismiss Status Toast (Q-elastic spring enter/exit) */}
      {renderedToast && (
        <div
          onClick={() => setToast(null)}
          className={`fixed bottom-5 left-1/2 z-50 px-4 py-2 rounded-full text-xs font-medium text-white shadow-lg cursor-pointer ${
            toastPresence.isExiting ? 'v-toast-exit' : 'v-toast-enter'
          }`}
          style={{ background: toastBg }}
        >
          {renderedToast.msg}
        </div>
      )}
      {/* Global Native Desktop Context Menu Guard (Disables WebView Browser Context Menu) */}
      <GlobalContextMenuGuard onToast={showToast} />
    </div>
  );
}
