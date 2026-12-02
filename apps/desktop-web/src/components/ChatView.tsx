import React, { useEffect, useMemo, useRef, useState } from 'react';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import {
  BellOff,
  Bot as BotIcon,
  ChevronRight,
  Folder,
  Image as ImageIcon,
  Link2,
  MessageCircle,
  PanelLeftClose,
  PanelLeftOpen,
  PanelRight,
  Pin,
  Plus,
  Search,
  SendHorizontal,
  ShieldAlert,
  Smile,
  Star,
  Users,
  X,
} from 'lucide-react';
import {
  type BlobUploadDto,
  type ChatMessage,
  type Conversation,
  type ForwardNode,
  type GroupAnnouncement,
  type MessageReaction,
  type MessageSegment,
  type UserProfile,
  formatDateYMD,
  formatTimeHM,
  plainPreview,
} from '../types';
import {
  actorAccentColor,
  formatDateDividerLabel,
  type EntityRegistry,
  type ResolvedActor,
} from '../entities';
import {
  dispatchCommand,
  exportConversationJson,
  exportConversationMarkdown,
  importBlobBase64,
  importBlobFile,
  openBlobFile,
  pickMediaFiles,
  pickSaveFilePath,
  saveBlobToFile,
  searchMessages,
} from '../api';
import { Avatar } from './Avatar';
import { GroupInfoDrawer } from './GroupInfoDrawer';
import { MessageBubble } from './MessageBubble';
import { SplitHandle } from './SplitHandle';
import { LAYOUT_LIMITS, type PanelLayoutState } from '../hooks/usePanelLayout';
import { useBooleanPresence } from '../hooks/usePresence';
import type { ConfirmDialogState } from './ConfirmModal';

const EMOJIS = [
  '😀', '😂', '🥰', '🤔', '😎', '🤯', '👍', '🔥', '🎉', '❤️', '👀', '🚀', '💡', '✅', '⚡', '🤖',
  '📌', '🙏', '😅', '✨', '💻',
];

const QUICK_REACTIONS = ['👍', '❤️', '😂', '🔥', '🎉', '👀'];

const SLASH_CMDS = [
  { cmd: '/help', desc: '查看群内 Bot 可用指令' },
  { cmd: '/reset', desc: '重置当前会话上下文' },
  { cmd: '/status', desc: '查询 Bot 运行状态' },
  { cmd: '/model', desc: '切换推理模型' },
];

const DRAFTS_STORAGE_KEY = 'vela_chat_drafts_v1';

export interface LightboxImageItem {
  title: string;
  url: string;
  blobHash?: string | null;
}

interface ChatViewProps {
  profile: UserProfile;
  entities: EntityRegistry;
  isDark: boolean;
  conversations: Conversation[];
  selectedConvId: string | null;
  onSelectConv: (id: string) => void;
  onJumpToMessageInConv: (convId: string, msgId: string) => void;
  onLoadOlderMessages: (convId: string) => Promise<number>;
  messagesByConv: Record<string, ChatMessage[]>;
  announcementsByGroup: Record<string, GroupAnnouncement[]>;
  essencesByGroup: Record<string, string[]>;
  wholeBanByGroup: Record<string, boolean>;
  reactionsByMsg: Record<string, MessageReaction[]>;
  mediaBaseUrl: string;
  highlightMsgId: string | null;
  onClearHighlight: () => void;
  searchInputRef: React.RefObject<HTMLInputElement | null>;
  sidebarWidth: number;
  sidebarCompact: boolean;
  drawerWidth: number;
  drawerOpen: boolean;
  isNarrowWindow: boolean;
  onUpdateLayout: (patch: Partial<PanelLayoutState>) => void;
  onOpenModal: (
    kind:
      | 'create-group'
      | 'join-ticket'
      | 'add-bot'
      | 'p2p-ticket'
      | 'edit-group'
      | 'invite-bot'
      | 'group-announcements'
  ) => void;
  onOpenHistory: () => void;
  onOpenLightbox: (items: LightboxImageItem[], index: number) => void;
  onOpenForwardDetail: (nodes: ForwardNode[], title?: string) => void;
  onOpenBotDm: (botId: string) => void;
  onOpenBotWorkbench: (botId: string) => void;
  onConfirm: (cfg: ConfirmDialogState) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

type ContextMenuState =
  | { kind: 'conv'; convId: string; x: number; y: number }
  | { kind: 'msg'; convId: string; msg: ChatMessage; x: number; y: number };

type SidebarFilter = 'all' | 'unread' | 'group' | 'private';

type MentionCandidate =
  | { kind: 'all'; id: '__all__'; display: string }
  | { kind: 'member'; id: string; display: string; actor: ResolvedActor };

function loadSavedDrafts(): Record<string, string> {
  try {
    const raw = localStorage.getItem(DRAFTS_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === 'object' ? parsed : {};
  } catch {
    return {};
  }
}

function saveDrafts(drafts: Record<string, string>) {
  try {
    localStorage.setItem(DRAFTS_STORAGE_KEY, JSON.stringify(drafts));
  } catch {
    // ignore storage quota errors
  }
}

export function ChatView({
  profile,
  entities,
  isDark,
  conversations,
  selectedConvId,
  onSelectConv,
  onJumpToMessageInConv,
  onLoadOlderMessages,
  messagesByConv,
  announcementsByGroup,
  essencesByGroup,
  wholeBanByGroup,
  reactionsByMsg,
  mediaBaseUrl,
  highlightMsgId,
  onClearHighlight,
  searchInputRef,
  sidebarWidth,
  sidebarCompact,
  drawerWidth,
  drawerOpen,
  isNarrowWindow,
  onUpdateLayout,
  onOpenModal,
  onOpenHistory,
  onOpenLightbox,
  onOpenForwardDetail,
  onOpenBotDm,
  onOpenBotWorkbench,
  onConfirm,
  onToast,
}: ChatViewProps) {
  const [sidebarQuery, setSidebarQuery] = useState('');
  const [sidebarFilter, setSidebarFilter] = useState<SidebarFilter>('all');
  const [ftsHits, setFtsHits] = useState<ChatMessage[]>([]);
  const [showPlusMenu, setShowPlusMenu] = useState(false);
  const [showEmoji, setShowEmoji] = useState(false);
  const [memberPopoverUserId, setMemberPopoverUserId] = useState<string | null>(null);
  const [memberPopoverAnchorY, setMemberPopoverAnchorY] = useState<number>(140);
  const [editingCardVal, setEditingCardVal] = useState('');
  const [showCardEdit, setShowCardEdit] = useState(false);
  const [pinnedBannerDismissed, setPinnedBannerDismissed] = useState<Record<string, string>>({});
  const [pinnedBannerExpanded, setPinnedBannerExpanded] = useState(false);
  const [ctxMenu, setCtxMenu] = useState<ContextMenuState | null>(null);
  const [replyTarget, setReplyTarget] = useState<ChatMessage | null>(null);
  const [pendingAtts, setPendingAtts] = useState<BlobUploadDto[]>([]);
  const [drafts, setDrafts] = useState<Record<string, string>>(() => loadSavedDrafts());
  const [composerText, setComposerText] = useState('');
  const [cursorPos, setCursorPos] = useState(0);
  const [showScrollPill, setShowScrollPill] = useState(false);
  const [unreadBelowCount, setUnreadBelowCount] = useState(0);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [noMoreOlderByConv, setNoMoreOlderByConv] = useState<Record<string, boolean>>({});
  const [mentionIdx, setMentionIdx] = useState(0);
  const [slashIdx, setSlashIdx] = useState(0);
  const [draggingOver, setDraggingOver] = useState(false);
  const [recentNewMsgIds, setRecentNewMsgIds] = useState<Set<string>>(() => new Set());

  const streamRef = useRef<HTMLDivElement | null>(null);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);
  const nearBottomRef = useRef(true);
  const prevConvIdRef = useRef<string | null>(null);
  const prevMsgCountRef = useRef<number>(0);
  const seenMsgIdsByConvRef = useRef<Record<string, Set<string>>>({});
  const sidebarDragStartRef = useRef<number>(sidebarWidth);
  const drawerDragStartRef = useRef<number>(drawerWidth);

  const scrollPillPresence = useBooleanPresence(showScrollPill, 140);
  const overlayDrawerPresence = useBooleanPresence(Boolean(isNarrowWindow && drawerOpen), 160);

  const currentConv = useMemo(
    () => conversations.find((c) => c.id === selectedConvId) || conversations[0] || null,
    [conversations, selectedConvId]
  );
  const resolvedCurrentConv = useMemo(
    () => (currentConv ? entities.resolveConversation(currentConv) : null),
    [entities, currentConv]
  );
  const isGroup = currentConv?.kind === 'group';
  const currentMessages = currentConv ? messagesByConv[currentConv.id] || [] : [];
  const currentMembers = useMemo(
    () => (currentConv && isGroup ? entities.resolveGroupMembers(currentConv.id) : []),
    [entities, currentConv, isGroup]
  );
  const myGroupRole = useMemo(
    () => currentMembers.find((m) => m.id === profile.id)?.role || 'member',
    [currentMembers, profile.id]
  );
  const currentAnnouncements = useMemo(
    () => (currentConv && isGroup ? announcementsByGroup[currentConv.id] || [] : []),
    [announcementsByGroup, currentConv, isGroup]
  );
  const pinnedAnnouncement = useMemo(
    () => currentAnnouncements.find((a) => a.pinned) || null,
    [currentAnnouncements]
  );
  const currentEssenceSet = useMemo(
    () => new Set(currentConv && isGroup ? essencesByGroup[currentConv.id] || [] : []),
    [essencesByGroup, currentConv, isGroup]
  );
  const currentWholeBan = Boolean(currentConv && isGroup && wholeBanByGroup[currentConv.id]);
  const isBlockedByWholeBan = currentWholeBan && myGroupRole === 'member';
  const memberPopover = useMemo(
    () =>
      memberPopoverUserId && currentConv
        ? entities.resolveActor(memberPopoverUserId, { convId: currentConv.id })
        : null,
    [entities, memberPopoverUserId, currentConv]
  );

  // Persist drafts to localStorage
  useEffect(() => {
    saveDrafts(drafts);
  }, [drafts]);

  // Native Tauri v2 file drag-and-drop from OS Explorer
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (cancelled) return;
        if (event.payload.type === 'enter' || event.payload.type === 'over') {
          setDraggingOver(true);
        } else if (event.payload.type === 'leave') {
          setDraggingOver(false);
        } else if (event.payload.type === 'drop') {
          setDraggingOver(false);
          const paths = event.payload.paths || [];
          for (const p of paths) {
            void importBlobFile(p)
              .then((uploaded) => {
                setPendingAtts((prev) => [...prev, uploaded]);
              })
              .catch((err) => onToast(`拖入文件失败: ${String(err)}`, 'error'));
          }
          if (paths.length > 0) {
            onToast(`已添加 ${paths.length} 个拖入文件到待发送区`, 'success');
          }
        }
      })
      .then((fn) => {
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
  }, [onToast]);

  // Switch conversation: save & restore draft
  useEffect(() => {
    const prevId = prevConvIdRef.current;
    if (prevId && prevId !== selectedConvId) {
      setDrafts((d) => {
        const next = { ...d };
        if (composerText.trim()) next[prevId] = composerText;
        else delete next[prevId];
        return next;
      });
    }
    if (selectedConvId && prevId !== selectedConvId) {
      const restored = drafts[selectedConvId] || '';
      setComposerText(restored);
      setCursorPos(restored.length);
      setReplyTarget(null);
      setMemberPopoverUserId(null);
      setShowCardEdit(false);
      setCtxMenu(null);
      setUnreadBelowCount(0);
      setPinnedBannerExpanded(false);
      nearBottomRef.current = true;
      prevMsgCountRef.current = (messagesByConv[selectedConvId] || []).length;
      setTimeout(() => scrollToBottom(), 0);
    }
    prevConvIdRef.current = selectedConvId;
  }, [selectedConvId]);

  // Global click, Escape, or right-click elsewhere dismisses popovers
  useEffect(() => {
    const closeAll = () => {
      setShowPlusMenu(false);
      setShowEmoji(false);
      setMemberPopoverUserId(null);
      setShowCardEdit(false);
      setCtxMenu(null);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeAll();
    };
    window.addEventListener('click', closeAll);
    window.addEventListener('contextmenu', closeAll, true);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('click', closeAll);
      window.removeEventListener('contextmenu', closeAll, true);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, []);

  // Sidebar FTS5 search
  useEffect(() => {
    const q = sidebarQuery.trim();
    if (!q) {
      setFtsHits([]);
      return;
    }
    const timer = setTimeout(() => {
      void searchMessages(q, null, 20).then(setFtsHits).catch(() => setFtsHits([]));
    }, 140);
    return () => clearTimeout(timer);
  }, [sidebarQuery]);

  // Auto scroll when new message or streaming update arrives (if near bottom),
  // and mark ONLY newly appended live tail messages for spring entrance (never historical loads).
  useEffect(() => {
    const convId = currentConv?.id;
    const prevCount = prevMsgCountRef.current;
    const curCount = currentMessages.length;
    prevMsgCountRef.current = curCount;

    if (convId) {
      let seen = seenMsgIdsByConvRef.current[convId];
      if (!seen) {
        seen = new Set(currentMessages.map((m) => m.id));
        seenMsgIdsByConvRef.current[convId] = seen;
      } else if (loadingOlder) {
        for (const m of currentMessages) seen.add(m.id);
      } else {
        const newlyAdded: string[] = [];
        for (const m of currentMessages) {
          if (!seen.has(m.id)) {
            seen.add(m.id);
            newlyAdded.push(m.id);
          }
        }
        // Only animate small live batches (<= 3 messages), never bulk history fetches
        if (newlyAdded.length > 0 && newlyAdded.length <= 3) {
          setRecentNewMsgIds((prev) => {
            const next = new Set(prev);
            for (const id of newlyAdded) next.add(id);
            return next;
          });
          window.setTimeout(() => {
            setRecentNewMsgIds((prev) => {
              const next = new Set(prev);
              for (const id of newlyAdded) next.delete(id);
              return next;
            });
          }, 360);
        }
      }
    }

    if (nearBottomRef.current && streamRef.current) {
      streamRef.current.scrollTop = streamRef.current.scrollHeight;
      setUnreadBelowCount(0);
    } else if (curCount > prevCount && !loadingOlder) {
      setUnreadBelowCount((n) => n + (curCount - prevCount));
    }
  }, [currentConv?.id, currentMessages, loadingOlder]);

  // Jump-to-message flash from History Explorer, Reply Quote, or FTS5 Search
  useEffect(() => {
    if (!highlightMsgId) return;
    const el = document.getElementById(`chat-msg-${highlightMsgId}`);
    if (el) {
      el.scrollIntoView({ behavior: 'smooth', block: 'center' });
      const timer = setTimeout(onClearHighlight, 1600);
      return () => clearTimeout(timer);
    }
  }, [highlightMsgId, currentMessages.length, onClearHighlight]);

  const scrollToBottom = () => {
    if (streamRef.current) {
      streamRef.current.scrollTop = streamRef.current.scrollHeight;
      nearBottomRef.current = true;
      setShowScrollPill(false);
      setUnreadBelowCount(0);
    }
  };

  const handleStreamScroll = () => {
    const s = streamRef.current;
    if (!s) return;
    const dist = s.scrollHeight - s.scrollTop - s.clientHeight;
    nearBottomRef.current = dist < 70;
    setShowScrollPill(dist >= 70);
    if (dist < 70) setUnreadBelowCount(0);
  };

  const handleLoadOlder = async () => {
    if (!currentConv || loadingOlder) return;
    const s = streamRef.current;
    const prevScrollHeight = s?.scrollHeight || 0;
    setLoadingOlder(true);
    try {
      const added = await onLoadOlderMessages(currentConv.id);
      if (added === 0) {
        setNoMoreOlderByConv((prev) => ({ ...prev, [currentConv.id]: true }));
        onToast('已加载全部历史消息');
      } else if (s) {
        requestAnimationFrame(() => {
          const newScrollHeight = s.scrollHeight;
          s.scrollTop = Math.max(0, newScrollHeight - prevScrollHeight);
        });
      }
    } catch (err) {
      onToast(`加载更早消息失败: ${String(err)}`, 'error');
    } finally {
      setLoadingOlder(false);
    }
  };

  // All images in current conversation for Lightbox gallery prev/next navigation
  const conversationImages = useMemo<LightboxImageItem[]>(() => {
    const list: LightboxImageItem[] = [];
    for (const m of currentMessages) {
      if (m.status === 'recalled') continue;
      for (const s of m.segments) {
        if (s.type === 'image') {
          const url = s.blob_hash ? `${mediaBaseUrl}/media/${s.blob_hash}` : s.url || '';
          if (url) {
            list.push({
              title: s.filename || `图片_${m.numeric_id}`,
              url,
              blobHash: s.blob_hash,
            });
          }
        }
      }
    }
    return list;
  }, [currentMessages, mediaBaseUrl]);

  // Symbol Triggers: @mention at ARBITRARY cursor position & /command at start
  const textBeforeCursor = composerText.slice(0, cursorPos);
  const atMatch = isGroup ? textBeforeCursor.match(/(?:^|[\s\n])@([^\s@]*)$/) : null;
  const atKeyword = atMatch ? atMatch[1] : null;

  const mentionMatches = useMemo<MentionCandidate[]>(() => {
    if (atKeyword === null) return [];
    const kw = atKeyword.toLowerCase();
    const out: MentionCandidate[] = [];
    if (!kw || '全体成员'.includes(kw) || 'all'.startsWith(kw)) {
      out.push({ kind: 'all', id: '__all__', display: '全体成员' });
    }
    const members = currentMembers
      .filter((m) => m.id !== profile.id)
      .filter(
        (m) =>
          !kw ||
          m.nickname.toLowerCase().includes(kw) ||
          m.displayName.toLowerCase().includes(kw)
      )
      .sort((a, b) => Number(b.kind === 'bot') - Number(a.kind === 'bot'));
    for (const m of members) {
      out.push({ kind: 'member', id: m.id, display: m.displayName, actor: m });
    }
    return out;
  }, [atKeyword, currentMembers, profile.id]);

  const slashMatches = useMemo(() => {
    if (atKeyword !== null || !composerText.startsWith('/') || composerText.includes(' ') || composerText.includes('\n')) {
      return [];
    }
    const kw = composerText.toLowerCase();
    return SLASH_CMDS.filter((c) => c.cmd.startsWith(kw));
  }, [composerText, atKeyword]);

  const insertAtCursor = (snippet: string, replaceBeforeChars = 0) => {
    const start = Math.max(0, cursorPos - replaceBeforeChars);
    const nextText = composerText.slice(0, start) + snippet + composerText.slice(cursorPos);
    const nextPos = start + snippet.length;
    setComposerText(nextText);
    setCursorPos(nextPos);
    requestAnimationFrame(() => {
      if (composerRef.current) {
        composerRef.current.focus();
        composerRef.current.setSelectionRange(nextPos, nextPos);
      }
    });
  };

  const completeMention = (display: string) => {
    const replaceLen = atKeyword !== null ? atKeyword.length + 1 : 0; // '@'+keyword
    insertAtCursor(`@${display} `, replaceLen);
    setMentionIdx(0);
  };

  const completeSlash = (cmd: string) => {
    const next = `${cmd} `;
    setComposerText(next);
    setCursorPos(next.length);
    setSlashIdx(0);
    requestAnimationFrame(() => {
      composerRef.current?.focus();
      composerRef.current?.setSelectionRange(next.length, next.length);
    });
  };

  const handleComposerKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    // CRITICAL P0 FIX: Ignore Enter/Tab/Arrows while Chinese/CJK IME composition is active!
    if (e.nativeEvent.isComposing || e.keyCode === 229) {
      return;
    }

    if (mentionMatches.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setMentionIdx((i) => (i + 1) % mentionMatches.length);
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        setMentionIdx((i) => (i - 1 + mentionMatches.length) % mentionMatches.length);
        return;
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault();
        const item = mentionMatches[mentionIdx % mentionMatches.length];
        if (item) completeMention(item.display);
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        insertAtCursor(' ');
        return;
      }
    }

    if (slashMatches.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setSlashIdx((i) => (i + 1) % slashMatches.length);
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        setSlashIdx((i) => (i - 1 + slashMatches.length) % slashMatches.length);
        return;
      }
      if (e.key === 'Tab') {
        e.preventDefault();
        const c = slashMatches[slashIdx % slashMatches.length];
        if (c) completeSlash(c.cmd);
        return;
      }
    }

    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      void handleSend();
    }
  };

  const handlePaste = async (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const items = e.clipboardData?.items;
    if (!items) return;
    for (const item of Array.from(items)) {
      if (item.type.startsWith('image/')) {
        e.preventDefault();
        const file = item.getAsFile();
        if (!file) continue;
        const reader = new FileReader();
        reader.onload = async () => {
          const dataUrl = String(reader.result || '');
          const b64 = dataUrl.includes(',') ? dataUrl.split(',')[1] : dataUrl;
          try {
            const uploaded = await importBlobBase64(b64, `screenshot_${Date.now()}.png`, item.type);
            setPendingAtts((prev) => [...prev, uploaded]);
            onToast('已粘贴剪贴板截图到待发送区', 'success');
          } catch (err) {
            onToast(`贴图失败: ${String(err)}`, 'error');
          }
        };
        reader.readAsDataURL(file);
        return;
      }
    }
  };

  const handlePickFiles = async (imagesOnly: boolean) => {
    try {
      const paths = await pickMediaFiles(imagesOnly);
      for (const p of paths) {
        try {
          const uploaded = await importBlobFile(p);
          setPendingAtts((prev) => [...prev, uploaded]);
        } catch (err) {
          onToast(`导入文件失败: ${String(err)}`, 'error');
        }
      }
    } catch (err) {
      onToast(`打开文件选择器失败: ${String(err)}`, 'error');
    }
  };

  // Parse ALL @全体成员 and @MemberName tokens ANYWHERE in the message (start, middle, or end)
  const parseTextAndMentions = (raw: string): MessageSegment[] => {
    if (!isGroup) {
      return [{ type: 'text', text: raw }];
    }
    // Build match table sorted by token length descending so longer names match before shorter prefixes
    const tokens: { token: string; seg: MessageSegment }[] = [
      {
        token: '@全体成员',
        seg: { type: 'at', target_id: 'all', target_numeric_id: null, display: '全体成员', is_all: true },
      },
    ];
    for (const m of currentMembers) {
      const disp = m.displayName;
      tokens.push({
        token: `@${disp}`,
        seg: {
          type: 'at',
          target_id: m.id,
          target_numeric_id: m.numericId,
          display: disp,
          is_all: false,
        },
      });
      if (m.nickname && m.nickname !== disp) {
        tokens.push({
          token: `@${m.nickname}`,
          seg: {
            type: 'at',
            target_id: m.id,
            target_numeric_id: m.numericId,
            display: disp,
            is_all: false,
          },
        });
      }
    }
    tokens.sort((a, b) => b.token.length - a.token.length);

    const out: MessageSegment[] = [];
    let buf = '';
    let i = 0;
    while (i < raw.length) {
      if (raw[i] === '@') {
        const rest = raw.slice(i);
        const found = tokens.find((t) => rest.startsWith(t.token));
        if (found) {
          if (buf) {
            out.push({ type: 'text', text: buf });
            buf = '';
          }
          out.push(found.seg);
          i += found.token.length;
          if (raw[i] === ' ') i += 1; // consume single trailing separator space
          continue;
        }
      }
      buf += raw[i];
      i += 1;
    }
    if (buf) {
      out.push({ type: 'text', text: buf });
    }
    return out;
  };

  const handleSend = async () => {
    if (!currentConv) return;
    const raw = composerText.trim();
    if (!raw && pendingAtts.length === 0) return;

    const segments: MessageSegment[] = [];
    if (replyTarget) {
      segments.push({ type: 'reply', message_id: replyTarget.id, numeric_id: replyTarget.numeric_id });
    }
    if (raw) {
      segments.push(...parseTextAndMentions(raw));
    }

    for (const att of pendingAtts) {
      if (att.is_image) {
        segments.push({
          type: 'image',
          blob_hash: att.blob_hash,
          url: `${mediaBaseUrl}/media/${att.blob_hash}`,
          filename: att.filename,
          mime: att.mime,
        });
      } else {
        segments.push({
          type: 'file',
          blob_hash: att.blob_hash,
          filename: att.filename,
          size: att.size,
        });
      }
    }

    const prevText = composerText;
    const prevAtts = pendingAtts;
    const prevReply = replyTarget;

    setComposerText('');
    setCursorPos(0);
    setPendingAtts([]);
    setReplyTarget(null);
    setDrafts((d) => {
      const next = { ...d };
      delete next[currentConv.id];
      return next;
    });
    nearBottomRef.current = true;

    try {
      await dispatchCommand({
        SendMessage: { conversation_id: currentConv.id, segments },
      });
    } catch (err) {
      // Restore draft if sending failed
      setComposerText(prevText);
      setPendingAtts(prevAtts);
      setReplyTarget(prevReply);
      onToast(`发送失败: ${String(err)}`, 'error');
    }
  };

  // Auto-grow single-line Telegram pill textarea up to 220px
  useEffect(() => {
    const el = composerRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, [composerText, selectedConvId]);

  const filteredConversations = useMemo(() => {
    const q = sidebarQuery.trim().toLowerCase();
    return conversations.filter((c) => {
      const rc = entities.resolveConversation(c);
      if (q && !rc.title.toLowerCase().includes(q) && !rc.description.toLowerCase().includes(q)) {
        return false;
      }
      if (sidebarFilter === 'unread' && c.unread_count === 0) return false;
      if (sidebarFilter === 'group' && c.kind !== 'group') return false;
      if (sidebarFilter === 'private' && c.kind !== 'private') return false;
      return true;
    });
  }, [conversations, entities, sidebarQuery, sidebarFilter]);

  const openMemberCard = (actor: ResolvedActor, anchorY?: number) => {
    setMemberPopoverUserId(actor.id);
    if (typeof anchorY === 'number' && Number.isFinite(anchorY)) {
      setMemberPopoverAnchorY(anchorY);
    }
    setEditingCardVal(actor.card || actor.displayName);
    setShowCardEdit(false);
  };

  const handleOpenBlob = async (blobHash: string | null, filename: string) => {
    if (!blobHash) {
      onToast('该文件尚未缓存到本地', 'error');
      return;
    }
    try {
      await openBlobFile(blobHash, filename);
    } catch (err) {
      onToast(`打开文件失败: ${String(err)}`, 'error');
    }
  };

  const handleSaveBlob = async (blobHash: string | null, filename: string) => {
    if (!blobHash) {
      onToast('该文件尚未缓存到本地', 'error');
      return;
    }
    try {
      const dest = await pickSaveFilePath(filename);
      if (!dest) return;
      await saveBlobToFile(blobHash, dest);
      onToast(`已保存到 ${dest}`, 'success');
    } catch (err) {
      onToast(`保存文件失败: ${String(err)}`, 'error');
    }
  };

  return (
    <div className="flex-1 min-w-0 h-full flex overflow-hidden relative v-view-enter">
      {draggingOver && (
        <div
          className="absolute inset-0 z-50 flex items-center justify-center p-8 pointer-events-none v-backdrop-enter"
          style={{ background: 'rgba(0, 153, 255, 0.14)', backdropFilter: 'blur(2px)' }}
        >
          <div
            className="w-full h-full rounded-2xl border-2 border-dashed flex items-center justify-center text-base font-semibold v-modal-enter"
            style={{ borderColor: 'var(--v-accent)', color: 'var(--v-accent)', background: 'rgba(0,153,255,0.08)' }}
          >
            松开即可添加图片或文件到待发送区
          </div>
        </div>
      )}

      {/* Column 2: Resizable Conversation Sidebar (with 72px Telegram Pure-Avatar Compact Mode) */}
      <section
        className="v-panel-smooth shrink-0 h-full flex flex-col overflow-hidden relative"
        style={{
          width: sidebarWidth,
          background: 'var(--v-sidebar)',
          borderRight: '1px solid var(--v-border)',
        }}
      >
        {/* Top Search + Plus (or Compact Expand + Plus) */}
        <div
          className={`h-14 shrink-0 flex items-center relative ${
            sidebarCompact ? 'justify-center gap-1 px-1.5' : 'px-3 gap-2'
          }`}
          style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
        >
          {sidebarCompact ? (
            <>
              <button
                type="button"
                onClick={() => onUpdateLayout({ chatSidebarCompact: false })}
                title="展开会话列表 (Ctrl+Shift+S)"
                className="v-pressable w-8 h-8 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
                style={{ color: 'var(--v-text-sec)' }}
              >
                <PanelLeftOpen size={16} />
              </button>
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  setShowPlusMenu((v) => !v);
                }}
                title="创建群聊 / 口令加群 / 新建 OneBot 端点"
                className="v-pressable w-7 h-7 shrink-0 rounded-lg flex items-center justify-center cursor-pointer hover:opacity-80"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
              >
                <Plus size={14} />
              </button>
            </>
          ) : (
            <>
              <div
                className="flex-1 min-w-0 h-8 rounded-lg px-2.5 flex items-center gap-1.5"
                style={{ background: 'var(--v-input-bg)' }}
              >
                <Search size={14} style={{ color: 'var(--v-text-muted)' }} className="shrink-0" />
                <input
                  ref={searchInputRef}
                  value={sidebarQuery}
                  onChange={(e) => setSidebarQuery(e.target.value)}
                  placeholder="搜索 (Ctrl+K)"
                  className="w-full bg-transparent outline-none text-xs select-text"
                  style={{ color: 'var(--v-text)' }}
                />
                {sidebarQuery && (
                  <button
                    type="button"
                    onClick={() => setSidebarQuery('')}
                    className="text-[11px] cursor-pointer"
                    style={{ color: 'var(--v-text-muted)' }}
                  >
                    ✕
                  </button>
                )}
              </div>

              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  setShowPlusMenu((v) => !v);
                }}
                title="创建群聊 / 口令加群 / 新建 OneBot 端点"
                className="v-pressable w-8 h-8 shrink-0 rounded-lg flex items-center justify-center cursor-pointer hover:opacity-80"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
              >
                <Plus size={16} />
              </button>

              <button
                type="button"
                onClick={() => onUpdateLayout({ chatSidebarCompact: true })}
                title="收起为纯头像模式 (Ctrl+Shift+S)"
                className="v-pressable w-7 h-8 shrink-0 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
                style={{ color: 'var(--v-text-muted)' }}
              >
                <PanelLeftClose size={15} />
              </button>
            </>
          )}

          {showPlusMenu && (
            <div
              onClick={(e) => e.stopPropagation()}
              className={`v-popover-down w-48 rounded-xl py-1.5 shadow-xl z-50 ${
                sidebarCompact ? 'fixed left-[72px] top-[88px]' : 'absolute right-3 top-12'
              }`}
              style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
            >
              <button
                type="button"
                onClick={() => {
                  setShowPlusMenu(false);
                  onOpenModal('create-group');
                }}
                className="w-full px-3.5 py-2 text-left text-xs flex items-center gap-2.5 cursor-pointer hover:bg-black/5"
              >
                <Users size={14} /> 创建群聊
              </button>
              <button
                type="button"
                onClick={() => {
                  setShowPlusMenu(false);
                  onOpenModal('join-ticket');
                }}
                className="w-full px-3.5 py-2 text-left text-xs flex items-center gap-2.5 cursor-pointer hover:bg-black/5"
              >
                <Link2 size={14} /> 口令加入 P2P 群
              </button>
              <div className="my-1" style={{ borderTop: '1px solid var(--v-border-subtle)' }} />
              <button
                type="button"
                onClick={() => {
                  setShowPlusMenu(false);
                  onOpenModal('add-bot');
                }}
                className="w-full px-3.5 py-2 text-left text-xs flex items-center gap-2.5 cursor-pointer hover:bg-black/5"
                style={{ color: 'var(--v-accent-text)' }}
              >
                <Plus size={14} /> 新建 OneBot v11 端点
              </button>
            </div>
          )}
        </div>

        {/* Quick Filter Pills (hidden in 72px pure-avatar compact mode) */}
        {!sidebarCompact && (
          <div
            className="px-2.5 py-1.5 shrink-0 flex items-center gap-1 text-[11px]"
            style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
          >
            {([
              ['all', '全部'],
              ['unread', '未读'],
              ['group', '群聊'],
              ['private', '私聊'],
            ] as const).map(([k, lbl]) => (
              <button
                key={k}
                type="button"
                onClick={() => setSidebarFilter(k)}
                className="v-pressable px-2 py-0.5 rounded-md cursor-pointer"
                style={{
                  background: sidebarFilter === k ? 'var(--v-accent-soft)' : 'transparent',
                  color: sidebarFilter === k ? 'var(--v-accent-text)' : 'var(--v-text-muted)',
                  fontWeight: sidebarFilter === k ? 500 : 400,
                }}
              >
                {lbl}
              </button>
            ))}
          </div>
        )}

        {/* Conversation List */}
        <div
          className={`flex-1 min-h-0 overflow-y-auto vela-scroll ${
            sidebarCompact ? 'py-2 px-1.5 space-y-1.5 flex flex-col items-center' : 'p-2 space-y-0.5'
          }`}
        >
          {!sidebarCompact && sidebarQuery.trim() && ftsHits.length > 0 && (
            <div className="mb-2 pb-2" style={{ borderBottom: '1px solid var(--v-border-subtle)' }}>
              <div className="px-2 py-1 text-[10.5px] font-medium" style={{ color: 'var(--v-text-muted)' }}>
                聊天记录匹配 ({ftsHits.length})
              </div>
              {ftsHits.slice(0, 8).map((hit) => {
                const hitConv = conversations.find((x) => x.id === hit.conversation_id);
                const hitSender = entities.resolveMessageSender(hit);
                const hitConvTitle = hitConv ? entities.resolveConversation(hitConv).title : '';
                return (
                  <div
                    key={hit.id}
                    onClick={() => onJumpToMessageInConv(hit.conversation_id, hit.id)}
                    className="px-2.5 py-1.5 rounded-lg cursor-pointer hover:bg-black/5"
                  >
                    <div className="flex items-center justify-between gap-1 text-[11px]">
                      <span className="font-medium truncate" style={{ color: 'var(--v-accent-text)' }}>
                        {hitSender.displayName}
                      </span>
                      <span className="text-[9.5px] shrink-0" style={{ color: 'var(--v-text-muted)' }}>
                        {hitConvTitle}
                      </span>
                    </div>
                    <div className="text-[11px] truncate" style={{ color: 'var(--v-text-sec)' }}>
                      {plainPreview(hit.segments).replace(/\s+/g, ' ')}
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          {filteredConversations.length === 0 ? (
            !sidebarCompact && (
              <div className="py-10 text-center text-xs" style={{ color: 'var(--v-text-muted)' }}>
                暂无匹配会话
              </div>
            )
          ) : (
            filteredConversations.map((c) => {
              const rc = entities.resolveConversation(c);
              const active = c.id === currentConv?.id;
              const draft = drafts[c.id];
              const oneLinePreview = (c.last_message_preview || '暂无消息').replace(/\s+/g, ' ');

              if (sidebarCompact) {
                return (
                  <div
                    key={c.id}
                    onClick={() => onSelectConv(c.id)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      setCtxMenu({ kind: 'conv', convId: c.id, x: e.clientX, y: e.clientY });
                    }}
                    title={`${rc.title}${oneLinePreview ? ` — ${oneLinePreview}` : ''}`}
                    className="v-pressable relative w-[54px] h-[54px] shrink-0 rounded-2xl flex items-center justify-center cursor-pointer hover:bg-black/[0.04]"
                    style={{
                      background: active
                        ? 'var(--v-surface-active)'
                        : c.pinned
                        ? 'var(--v-surface-hover)'
                        : undefined,
                    }}
                  >
                    {active && (
                      <span
                        className="absolute -left-[6px] top-1/2 -translate-y-1/2 w-[3px] h-6 rounded-r-full"
                        style={{ background: 'var(--v-accent)' }}
                      />
                    )}
                    <Avatar
                      blobHash={rc.avatarBlob}
                      mediaBaseUrl={mediaBaseUrl}
                      seed={c.id}
                      name={rc.title}
                      size={42}
                    />
                    {c.unread_count > 0 && !c.muted && (
                      <span
                        className="v-rxn-pill absolute top-0.5 right-0.5 px-1 min-w-[17px] h-[17px] rounded-full bg-red-500 text-white text-[9.5px] font-medium flex items-center justify-center shadow-xs"
                        style={{ border: '1.5px solid var(--v-sidebar)' }}
                      >
                        {c.unread_count > 99 ? '99+' : c.unread_count}
                      </span>
                    )}
                    {c.unread_count > 0 && c.muted && (
                      <span
                        className="absolute top-1 right-1 w-2.5 h-2.5 rounded-full bg-zinc-400"
                        style={{ border: '1.5px solid var(--v-sidebar)' }}
                      />
                    )}
                    {c.pinned && c.unread_count === 0 && (
                      <span
                        className="absolute bottom-1 right-1 w-3.5 h-3.5 rounded-full flex items-center justify-center"
                        style={{ background: 'var(--v-sidebar)' }}
                      >
                        <Pin size={8} style={{ color: 'var(--v-accent)' }} />
                      </span>
                    )}
                  </div>
                );
              }

              return (
                <div
                  key={c.id}
                  onClick={() => onSelectConv(c.id)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    setCtxMenu({ kind: 'conv', convId: c.id, x: e.clientX, y: e.clientY });
                  }}
                  className="v-pressable h-[62px] shrink-0 w-full px-2.5 rounded-xl flex items-center gap-2.5 cursor-pointer hover:bg-black/[0.03]"
                  style={{
                    background: active
                      ? 'var(--v-surface-active)'
                      : c.pinned
                      ? 'var(--v-surface-hover)'
                      : undefined,
                  }}
                >
                  <Avatar
                    blobHash={rc.avatarBlob}
                    mediaBaseUrl={mediaBaseUrl}
                    seed={c.id}
                    name={rc.title}
                    size={40}
                  />
                  <div className="flex-1 min-w-0">
                    <div className="flex items-center justify-between gap-1.5">
                      <div className="flex items-center gap-1 min-w-0">
                        {c.pinned && (
                          <Pin size={10} style={{ color: 'var(--v-accent)' }} className="shrink-0" />
                        )}
                        <span className="text-[13px] font-medium truncate">{rc.title}</span>
                        {c.group_mode === 'p2p' && (
                          <span
                            className="px-1 rounded text-[9px] shrink-0"
                            style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                          >
                            P2P
                          </span>
                        )}
                      </div>
                      <span className="text-[10px] shrink-0" style={{ color: 'var(--v-text-muted)' }}>
                        {formatTimeHM(c.last_message_at)}
                      </span>
                    </div>
                    <div className="flex items-center justify-between gap-2 mt-0.5">
                      <span className="text-[11.5px] truncate" style={{ color: 'var(--v-text-muted)' }}>
                        {draft ? (
                          <>
                            <span className="text-red-500 mr-1">[草稿]</span>
                            {draft.replace(/\s+/g, ' ')}
                          </>
                        ) : c.has_mention && !active ? (
                          <>
                            <span className="text-red-500 font-medium mr-1">[有人@我]</span>
                            {oneLinePreview}
                          </>
                        ) : (
                          oneLinePreview
                        )}
                      </span>
                      <div className="flex items-center gap-1 shrink-0">
                        {c.muted && (
                          <BellOff size={11} style={{ color: 'var(--v-text-muted)' }} />
                        )}
                        {c.unread_count > 0 && !c.muted && (
                          <span className="v-rxn-pill px-1.5 min-w-[18px] h-[18px] rounded-full bg-red-500 text-white text-[10px] flex items-center justify-center">
                            {c.unread_count > 99 ? '99+' : c.unread_count}
                          </span>
                        )}
                        {c.unread_count > 0 && c.muted && (
                          <span className="w-2 h-2 rounded-full bg-zinc-400" />
                        )}
                      </div>
                    </div>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </section>

      <SplitHandle
        orientation="vertical"
        ariaLabel="调整会话列表宽度"
        title="左右拖动调整宽度 · 拖至最窄切换纯头像模式 · 双击恢复默认"
        onDragStart={() => {
          sidebarDragStartRef.current = sidebarWidth;
        }}
        onDrag={(delta) => {
          const raw = sidebarDragStartRef.current + delta;
          if (!sidebarCompact && raw < LAYOUT_LIMITS.chatSidebar.snapCollapseAt) {
            onUpdateLayout({ chatSidebarCompact: true });
          } else if (sidebarCompact && raw >= LAYOUT_LIMITS.chatSidebar.snapExpandAt) {
            onUpdateLayout({
              chatSidebarCompact: false,
              chatSidebarWidth: Math.max(
                LAYOUT_LIMITS.chatSidebar.min,
                Math.min(LAYOUT_LIMITS.chatSidebar.max, Math.round(raw))
              ),
            });
          } else if (!sidebarCompact) {
            onUpdateLayout({
              chatSidebarWidth: Math.max(
                LAYOUT_LIMITS.chatSidebar.min,
                Math.min(LAYOUT_LIMITS.chatSidebar.max, Math.round(raw))
              ),
            });
          }
        }}
        onDoubleClickReset={() =>
          onUpdateLayout({
            chatSidebarCompact: false,
            chatSidebarWidth: LAYOUT_LIMITS.chatSidebar.default,
          })
        }
        onKeyStep={(step) =>
          onUpdateLayout({
            chatSidebarCompact: false,
            chatSidebarWidth: Math.max(
              LAYOUT_LIMITS.chatSidebar.min,
              Math.min(LAYOUT_LIMITS.chatSidebar.max, sidebarWidth + step)
            ),
          })
        }
      />

      {/* Column 3: Main Chat Area (Telegram Ice-Blue Canvas + Floating Pill Composer) */}
      <main className="relative flex-1 min-w-0 h-full flex flex-col overflow-hidden vela-chat-canvas">
        {!currentConv ? (
          <div className="flex-1 flex items-center justify-center text-xs" style={{ color: 'var(--v-text-muted)' }}>
            选择或创建一个会话开始聊天
          </div>
        ) : (
          <>
            {/* Top Header (Unified Minimalist Group & Private Layout) */}
            <header
              className="h-14 shrink-0 px-5 flex items-center justify-between gap-2"
              style={{ background: 'var(--v-surface)', borderBottom: '1px solid var(--v-border)' }}
            >
              <div className="flex items-center gap-2.5 min-w-0">
                {isGroup ? (
                  <Avatar
                    blobHash={currentConv.avatar_blob}
                    mediaBaseUrl={mediaBaseUrl}
                    seed={currentConv.id}
                    name={resolvedCurrentConv?.title || currentConv.title}
                    size={34}
                    onClick={() => onUpdateLayout({ chatDrawerOpen: !drawerOpen })}
                    title="点击查看或收起群信息"
                  />
                ) : (
                  resolvedCurrentConv?.boundBot && (
                    <Avatar
                      blobHash={resolvedCurrentConv.avatarBlob}
                      mediaBaseUrl={mediaBaseUrl}
                      seed={currentConv.id}
                      name={resolvedCurrentConv.title}
                      size={34}
                      dotColor={
                        resolvedCurrentConv.boundBotState?.state === 'connected' ? '#10b981' : '#9ca3af'
                      }
                      dotBorderColor="var(--v-surface)"
                    />
                  )
                )}
                <div className="min-w-0">
                  <div className="flex items-center gap-2 min-w-0">
                    <h1 className="text-[14.5px] font-semibold truncate">
                      {resolvedCurrentConv?.title || currentConv.title}
                    </h1>
                    {isGroup ? (
                      <>
                        <span
                          className="px-1.5 py-0.5 rounded text-[10px] font-medium shrink-0"
                          style={{
                            background:
                              currentConv.group_mode === 'p2p'
                                ? 'rgba(16,185,129,0.14)'
                                : 'var(--v-accent-soft)',
                            color:
                              currentConv.group_mode === 'p2p' ? '#10b981' : 'var(--v-accent-text)',
                          }}
                        >
                          {currentConv.group_mode === 'p2p' ? 'P2P 联机' : '本地群'}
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
                        {currentConv.muted && (
                          <span title="消息免打扰已开启" className="shrink-0">
                            <BellOff size={12.5} style={{ color: 'var(--v-text-muted)' }} />
                          </span>
                        )}
                      </>
                    ) : (
                      resolvedCurrentConv?.boundBot && (
                        <span
                          className="px-1.5 py-0.5 rounded text-[10px] font-medium shrink-0"
                          style={{
                            background:
                              resolvedCurrentConv.boundBotState?.state === 'connected'
                                ? 'rgba(16,185,129,0.14)'
                                : 'var(--v-input-bg)',
                            color:
                              resolvedCurrentConv.boundBotState?.state === 'connected'
                                ? '#10b981'
                                : 'var(--v-text-muted)',
                          }}
                        >
                          {resolvedCurrentConv.boundBotState?.state === 'connected' ? 'BOT 在线' : 'BOT'}
                        </span>
                      )
                    )}
                  </div>
                  {isGroup ? (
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
                    resolvedCurrentConv?.description && (
                      <div className="text-[11px] truncate" style={{ color: 'var(--v-text-muted)' }}>
                        {resolvedCurrentConv.description}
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
                    onClick={() => onUpdateLayout({ chatDrawerOpen: !drawerOpen })}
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

            {/* Telegram-style Pinned Group Announcement Banner (Single Pinned Announcement + All Link) */}
            {isGroup &&
              pinnedAnnouncement &&
              pinnedBannerDismissed[currentConv.id] !==
                `${pinnedAnnouncement.id}:${pinnedAnnouncement.updated_at}` && (
                <div
                  className="shrink-0 px-4 py-1.5 flex items-start gap-2.5 text-xs shadow-2xs"
                  style={{
                    background: 'var(--v-surface)',
                    borderBottom: '1px solid var(--v-border-subtle)',
                  }}
                >
                  <div
                    onClick={() => setPinnedBannerExpanded((v) => !v)}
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
                      onClick={() => onOpenModal('group-announcements')}
                      title="查看和管理全部群公告"
                      className="v-pressable inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded-md text-[10.5px] cursor-pointer hover:bg-black/5"
                      style={{ color: 'var(--v-accent-text)' }}
                    >
                      <span>全部 ({currentAnnouncements.length})</span>
                      <ChevronRight size={11} />
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        setPinnedBannerDismissed((prev) => ({
                          ...prev,
                          [currentConv.id]: `${pinnedAnnouncement.id}:${pinnedAnnouncement.updated_at}`,
                        }))
                      }
                      title="暂时收起横幅（可在右侧群信息栏随时查看）"
                      className="v-pressable w-6 h-6 rounded-md flex items-center justify-center cursor-pointer hover:bg-black/5"
                      style={{ color: 'var(--v-text-muted)' }}
                    >
                      <X size={13} />
                    </button>
                  </div>
                </div>
              )}

            {/* Message Stream (Telegram Style: Centered Reading Column + Sticky Date Pills + Grouped Bubbles) */}
            <div
              ref={streamRef}
              onScroll={handleStreamScroll}
              className="flex-1 min-h-0 min-w-0 overflow-y-auto overflow-x-hidden vela-scroll px-5 py-3"
            >
              <div className="max-w-[840px] mx-auto w-full min-h-full flex flex-col justify-end pb-1">
                {currentMessages.length >= 40 && !noMoreOlderByConv[currentConv.id] && (
                  <div className="flex justify-center pb-2">
                    <button
                      type="button"
                      disabled={loadingOlder}
                      onClick={() => void handleLoadOlder()}
                      className="px-3 py-1 rounded-full text-[11px] cursor-pointer hover:opacity-85 disabled:opacity-50 shadow-xs"
                      style={{ background: 'var(--v-surface)', color: 'var(--v-accent-text)', border: '1px solid var(--v-border-subtle)' }}
                    >
                      {loadingOlder ? '加载中...' : '加载更早消息'}
                    </button>
                  </div>
                )}

                {currentMessages.length === 0 ? (
                  <div className="flex-1 flex items-center justify-center py-16">
                    <span
                      className="px-4 py-1.5 rounded-full text-xs shadow-xs"
                      style={{ background: 'var(--v-date-pill-bg)', color: 'var(--v-date-pill-text)' }}
                    >
                      暂无消息 · 发送第一条消息或敲 @ 提及成员与 Bot
                    </span>
                  </div>
                ) : (
                  currentMessages.map((m, idx) => {
                    const prev = idx > 0 ? currentMessages[idx - 1] : null;
                    const next = idx + 1 < currentMessages.length ? currentMessages[idx + 1] : null;
                    const curDay = formatDateYMD(m.timestamp);
                    const prevDay = prev ? formatDateYMD(prev.timestamp) : null;
                    const nextDay = next ? formatDateYMD(next.timestamp) : null;
                    const showDatePill = curDay !== prevDay;

                    const isFirstInGroup =
                      !prev ||
                      showDatePill ||
                      prev.sender_id !== m.sender_id ||
                      m.timestamp - prev.timestamp > 5 * 60 * 1000;
                    const isLastInGroup =
                      !next ||
                      nextDay !== curDay ||
                      next.sender_id !== m.sender_id ||
                      next.timestamp - m.timestamp > 5 * 60 * 1000;

                    const isMe = m.sender_id === profile.id;
                    const sender = entities.resolveMessageSender(m);
                    const canInspectSender = Boolean(isGroup && currentMembers.some((gm) => gm.id === m.sender_id));
                    const replySeg = m.segments.find((s): s is Extract<MessageSegment, { type: 'reply' }> => s.type === 'reply');
                    const replyRef = replySeg
                      ? currentMessages.find((x) => x.id === replySeg.message_id) || null
                      : null;
                    const replyRefSender = replyRef ? entities.resolveMessageSender(replyRef) : null;

                    return (
                      <React.Fragment key={m.id}>
                        {showDatePill && (
                          <div className="sticky top-1 z-10 flex justify-center py-2 pointer-events-none">
                            <span
                              className="px-3 py-0.5 rounded-full text-[11px] font-medium backdrop-blur-[2px] shadow-xs"
                              style={{ background: 'var(--v-date-pill-bg)', color: 'var(--v-date-pill-text)' }}
                            >
                              {formatDateDividerLabel(m.timestamp)}
                            </span>
                          </div>
                        )}

                        <MessageBubble
                          message={m}
                          sender={sender}
                          isMe={isMe}
                          isGroup={isGroup}
                          isFirstInGroup={isFirstInGroup}
                          isLastInGroup={isLastInGroup}
                          isDark={isDark}
                          isHighlighted={highlightMsgId === m.id}
                          isEssence={currentEssenceSet.has(m.id)}
                          animateEnter={recentNewMsgIds.has(m.id)}
                          canInspectSender={canInspectSender}
                          currentUserId={profile.id}
                          replyRef={replyRef}
                          replyRefSender={replyRefSender}
                          reactions={reactionsByMsg[m.id] || []}
                          mediaBaseUrl={mediaBaseUrl}
                          conversationImages={conversationImages}
                          onInspectSender={openMemberCard}
                          onReply={(msg) => {
                            setReplyTarget(msg);
                            composerRef.current?.focus();
                          }}
                          onToggleReaction={(mid, em) =>
                            void dispatchCommand({
                              ToggleReaction: { conversation_id: currentConv.id, message_id: mid, emoji: em },
                            }).catch((err) => onToast(`回应失败: ${String(err)}`, 'error'))
                          }
                          onOpenContextMenu={(msg, x, y) =>
                            setCtxMenu({ kind: 'msg', convId: currentConv.id, msg, x, y })
                          }
                          onJumpToMessage={(mid) => onJumpToMessageInConv(currentConv.id, mid)}
                          onOpenLightbox={onOpenLightbox}
                          onOpenForward={onOpenForwardDetail}
                          onOpenBlob={(h, fn) => void handleOpenBlob(h, fn)}
                          onSaveBlob={(h, fn) => void handleSaveBlob(h, fn)}
                          onCopyToast={(msg) => onToast(msg, 'success')}
                        />
                      </React.Fragment>
                    );
                  })
                )}
              </div>
            </div>

            {/* Scroll-to-bottom floating pill (Q-elastic spring enter/exit) */}
            {scrollPillPresence.mounted && (
              <button
                type="button"
                onClick={scrollToBottom}
                className={`v-pressable absolute right-6 bottom-[76px] z-20 px-3 py-1.5 rounded-full text-xs font-medium text-white shadow-lg cursor-pointer hover:opacity-95 ${
                  scrollPillPresence.isExiting ? 'v-float-pill-exit' : 'v-float-pill-enter'
                }`}
                style={{ background: 'var(--v-accent)' }}
              >
                {unreadBelowCount > 0 ? `↓ ${unreadBelowCount} 条新消息` : '↓ 回到最新'}
              </button>
            )}

            {/* Telegram Compact Floating Pill Auto-Grow Composer (or Whole-Ban Calm Notice) */}
            <footer className="shrink-0 px-4 pt-1 pb-3">
              {isBlockedByWholeBan ? (
                <div
                  className="max-w-[840px] mx-auto w-full h-[44px] rounded-[22px] px-4 flex items-center justify-center gap-2 text-xs select-none shadow-xs"
                  style={{
                    background: 'var(--v-pill-bg)',
                    border: '1px solid var(--v-border)',
                    color: 'var(--v-text-muted)',
                  }}
                >
                  <ShieldAlert size={14} style={{ color: '#d97706' }} />
                  <span>本群已开启全员禁言 · 仅群主与管理员可发言</span>
                </div>
              ) : (
              <div className="max-w-[840px] mx-auto w-full relative flex items-end gap-2">
                {/* @Mention Searchable Popover */}
                {mentionMatches.length > 0 && (
                  <div
                    className="v-popover-up absolute left-0 bottom-full mb-2 w-64 rounded-2xl py-1.5 shadow-2xl z-30"
                    style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
                  >
                    <div className="px-3 py-1 flex items-center justify-between text-[10.5px]" style={{ color: 'var(--v-text-muted)' }}>
                      <span>提及成员或 Bot</span>
                      <span>↑↓ Enter</span>
                    </div>
                    <div className="max-h-52 overflow-y-auto vela-scroll">
                      {mentionMatches.map((cand, idx) => (
                        <button
                          key={cand.id}
                          type="button"
                          onClick={() => completeMention(cand.display)}
                          className="w-full px-3 py-1.5 text-left text-xs flex items-center gap-2 cursor-pointer"
                          style={{
                            background: idx === mentionIdx % mentionMatches.length ? 'var(--v-surface-active)' : 'transparent',
                          }}
                        >
                          {cand.kind === 'all' ? (
                            <>
                              <span
                                className="w-5 h-5 rounded-full flex items-center justify-center text-[10px] font-bold text-white shrink-0"
                                style={{ background: '#f59e0b' }}
                              >
                                @
                              </span>
                              <span className="font-medium truncate">全体成员</span>
                              <span className="ml-auto text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
                                ALL
                              </span>
                            </>
                          ) : (
                            <>
                              <Avatar
                                blobHash={cand.actor.avatarBlob}
                                mediaBaseUrl={mediaBaseUrl}
                                seed={cand.actor.id}
                                name={cand.display}
                                size={20}
                              />
                              <span className="truncate">{cand.display}</span>
                              {cand.actor.kind === 'bot' ? (
                                <span
                                  className="ml-auto px-1 rounded text-[9px] shrink-0"
                                  style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                                >
                                  BOT
                                </span>
                              ) : (
                                <span className="ml-auto text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
                                  成员
                                </span>
                              )}
                            </>
                          )}
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {/* / Slash Command Popover */}
                {slashMatches.length > 0 && (
                  <div
                    className="v-popover-up absolute left-0 bottom-full mb-2 w-64 rounded-2xl py-1.5 shadow-2xl z-30"
                    style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
                  >
                    <div className="px-3 py-1 text-[10.5px]" style={{ color: 'var(--v-text-muted)' }}>
                      快捷斜杠指令 (Tab 补全)
                    </div>
                    {slashMatches.map((c, idx) => (
                      <button
                        key={c.cmd}
                        type="button"
                        onClick={() => completeSlash(c.cmd)}
                        className="w-full px-3 py-1.5 text-left text-xs flex items-center justify-between cursor-pointer"
                        style={{
                          background: idx === slashIdx % slashMatches.length ? 'var(--v-surface-active)' : 'transparent',
                        }}
                      >
                        <span className="font-mono font-medium" style={{ color: 'var(--v-accent-text)' }}>
                          {c.cmd}
                        </span>
                        <span className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                          {c.desc}
                        </span>
                      </button>
                    ))}
                  </div>
                )}

                {/* Emoji Picker Popover */}
                {showEmoji && (
                  <div
                    onClick={(e) => e.stopPropagation()}
                    className="v-popover-up absolute left-0 bottom-full mb-2 w-64 p-2.5 rounded-2xl shadow-2xl z-30"
                    style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
                  >
                    <div className="text-[11px] mb-1.5 px-1" style={{ color: 'var(--v-text-muted)' }}>
                      常用表情
                    </div>
                    <div className="grid grid-cols-7 gap-1 text-lg">
                      {EMOJIS.map((em) => (
                        <button
                          key={em}
                          type="button"
                          onClick={() => {
                            insertAtCursor(em);
                            setShowEmoji(false);
                          }}
                          className="v-pressable w-8 h-8 rounded-lg hover:bg-black/5 hover:scale-115 flex items-center justify-center cursor-pointer"
                        >
                          {em}
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {/* Main Floating Pill Container */}
                <div
                  className="flex-1 min-w-0 rounded-[22px] shadow-md transition-shadow focus-within:shadow-lg overflow-hidden"
                  style={{
                    background: 'var(--v-pill-bg)',
                    border: '1px solid var(--v-border)',
                  }}
                >
                  {/* Integrated Reply Preview Banner (Smooth Accordion Expand) */}
                  <div className="v-expand-grid" data-open={replyTarget ? 'true' : 'false'}>
                    <div>
                      {replyTarget && (() => {
                        const rtSender = entities.resolveMessageSender(replyTarget);
                        const rtColor = actorAccentColor(rtSender.id, isDark);
                        return (
                          <div
                            className="px-3.5 py-2 flex items-center justify-between gap-2 text-xs"
                            style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
                          >
                            <div
                              className="min-w-0 flex-1 pl-2.5 border-l-[2.5px]"
                              style={{ borderColor: rtColor }}
                            >
                              <div className="font-semibold text-[11.5px] truncate" style={{ color: rtColor }}>
                                回复 {rtSender.displayName}
                              </div>
                              <div className="text-[11.5px] truncate" style={{ color: 'var(--v-text-sec)' }}>
                                {plainPreview(replyTarget.segments)}
                              </div>
                            </div>
                            <button
                              type="button"
                              onClick={() => setReplyTarget(null)}
                              className="v-pressable w-6 h-6 rounded-full flex items-center justify-center cursor-pointer hover:bg-black/5 shrink-0"
                              style={{ color: 'var(--v-text-muted)' }}
                            >
                              ✕
                            </button>
                          </div>
                        );
                      })()}
                    </div>
                  </div>

                  {/* Integrated Pending Attachments Strip (Smooth Accordion Expand) */}
                  <div className="v-expand-grid" data-open={pendingAtts.length > 0 ? 'true' : 'false'}>
                    <div>
                      {pendingAtts.length > 0 && (
                        <div
                          className="px-3 py-2 flex items-center gap-2 flex-wrap max-h-24 overflow-y-auto vela-scroll"
                          style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
                        >
                          {pendingAtts.map((a, i) => (
                            <div
                              key={`${a.blob_hash}-${i}`}
                              className="v-rxn-pill pr-2 pl-1.5 py-1 rounded-xl flex items-center gap-2 text-xs"
                              style={{ background: 'var(--v-input-bg)' }}
                            >
                              {a.is_image ? (
                                <img
                                  src={`${mediaBaseUrl}/media/${a.blob_hash}`}
                                  alt={a.filename}
                                  className="w-8 h-8 rounded-lg object-cover shrink-0 bg-black/5"
                                />
                              ) : (
                                <span className="pl-1">📄</span>
                              )}
                              <span className="max-w-[140px] truncate">{a.filename}</span>
                              <button
                                type="button"
                                onClick={() => setPendingAtts((prev) => prev.filter((_, idx) => idx !== i))}
                                className="cursor-pointer hover:text-red-500"
                              >
                                ✕
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>

                  {/* Compact Single-Line Auto-Grow Input Row */}
                  <div className="flex items-end gap-0.5 px-2 py-1.5">
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        setShowEmoji((v) => !v);
                      }}
                      title="表情"
                      className="v-pressable w-8 h-8 shrink-0 rounded-full flex items-center justify-center cursor-pointer hover:bg-black/5"
                      style={{ color: 'var(--v-text-sec)' }}
                    >
                      <Smile size={18} />
                    </button>

                    <textarea
                      ref={composerRef}
                      rows={1}
                      value={composerText}
                      onChange={(e) => {
                        setComposerText(e.target.value);
                        setCursorPos(e.target.selectionStart ?? e.target.value.length);
                        setMentionIdx(0);
                        setSlashIdx(0);
                      }}
                      onClick={(e) => setCursorPos(e.currentTarget.selectionStart ?? composerText.length)}
                      onKeyUp={(e) => setCursorPos(e.currentTarget.selectionStart ?? composerText.length)}
                      onKeyDown={handleComposerKeyDown}
                      onPaste={handlePaste}
                      placeholder={
                        isGroup
                          ? '发消息 · @提及 · /指令 · Ctrl+V 贴图 (Shift+Enter 换行)'
                          : '发消息 · /指令 · Ctrl+V 贴图 (Shift+Enter 换行)'
                      }
                      className="flex-1 min-w-0 min-h-[32px] max-h-[220px] resize-none bg-transparent outline-none text-[13.5px] leading-[1.45] py-1.5 px-1.5 vela-scroll select-text"
                      style={{ color: 'var(--v-text)' }}
                    />

                    <div className="flex items-center gap-0.5 shrink-0">
                      {isGroup && (
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            insertAtCursor('@');
                          }}
                          title="提及成员或 Bot"
                          className="v-pressable w-8 h-8 rounded-full flex items-center justify-center cursor-pointer hover:bg-black/5 text-[15px] font-medium"
                          style={{ color: 'var(--v-text-sec)' }}
                        >
                          @
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => void handlePickFiles(true)}
                        title="发送图片（支持 Ctrl+V 贴图与拖拽）"
                        className="v-pressable w-8 h-8 rounded-full flex items-center justify-center cursor-pointer hover:bg-black/5"
                        style={{ color: 'var(--v-text-sec)' }}
                      >
                        <ImageIcon size={17} />
                      </button>
                      <button
                        type="button"
                        onClick={() => void handlePickFiles(false)}
                        title="发送文件"
                        className="v-pressable w-8 h-8 rounded-full flex items-center justify-center cursor-pointer hover:bg-black/5"
                        style={{ color: 'var(--v-text-sec)' }}
                      >
                        <Folder size={17} />
                      </button>
                    </div>
                  </div>
                </div>

                {/* Telegram Floating Circular Send Button (Q-elastic spring) */}
                <button
                  type="button"
                  onClick={() => void handleSend()}
                  disabled={!composerText.trim() && pendingAtts.length === 0}
                  title="发送消息 (Enter)"
                  className="v-send-btn w-[44px] h-[44px] rounded-full shrink-0 flex items-center justify-center text-white shadow-md cursor-pointer disabled:opacity-40 disabled:cursor-default"
                  style={{ background: 'var(--v-accent)' }}
                >
                  <SendHorizontal size={18} className="translate-x-[1px]" />
                </button>
              </div>
              )}
            </footer>
          </>
        )}
      </main>

      {/* Column 4: Resizable Group Drawer (Inline Push on Wide Windows, Overlay Slide on Narrow Windows) */}
      {currentConv && isGroup && !isNarrowWindow && drawerOpen && (
        <SplitHandle
          orientation="vertical"
          ariaLabel="调整群信息抽屉宽度"
          title="左右拖动调整宽度 · 拖至最窄自动收起 · 双击恢复默认"
          onDragStart={() => {
            drawerDragStartRef.current = drawerWidth;
          }}
          onDrag={(delta) => {
            const raw = drawerDragStartRef.current - delta;
            if (raw < LAYOUT_LIMITS.chatDrawer.snapCloseAt) {
              onUpdateLayout({ chatDrawerOpen: false });
            } else {
              onUpdateLayout({
                chatDrawerWidth: Math.max(
                  LAYOUT_LIMITS.chatDrawer.min,
                  Math.min(LAYOUT_LIMITS.chatDrawer.max, Math.round(raw))
                ),
              });
            }
          }}
          onDoubleClickReset={() =>
            onUpdateLayout({ chatDrawerWidth: LAYOUT_LIMITS.chatDrawer.default })
          }
          onKeyStep={(step) =>
            onUpdateLayout({
              chatDrawerWidth: Math.max(
                LAYOUT_LIMITS.chatDrawer.min,
                Math.min(LAYOUT_LIMITS.chatDrawer.max, drawerWidth - step)
              ),
            })
          }
        />
      )}

      {currentConv && isGroup && isNarrowWindow && overlayDrawerPresence.mounted && (
        <div
          onClick={() => onUpdateLayout({ chatDrawerOpen: false })}
          className={`absolute inset-0 z-20 ${
            overlayDrawerPresence.isExiting ? 'v-backdrop-exit' : 'v-backdrop-enter'
          }`}
          style={{ background: 'rgba(15, 23, 42, 0.22)' }}
        />
      )}

      {currentConv && isGroup && (!isNarrowWindow || overlayDrawerPresence.mounted) && (
        <GroupInfoDrawer
          conversation={currentConv}
          profile={profile}
          members={currentMembers}
          announcements={currentAnnouncements}
          wholeBan={currentWholeBan}
          myGroupRole={myGroupRole}
          mediaBaseUrl={mediaBaseUrl}
          width={drawerWidth}
          open={drawerOpen}
          isNarrowWindow={isNarrowWindow}
          isOverlayExiting={overlayDrawerPresence.isExiting}
          onOpenModal={(kind) => onOpenModal(kind)}
          onInspectMember={(actor, anchorY) => openMemberCard(actor, anchorY)}
          onConfirm={onConfirm}
          onToast={onToast}
        />
      )}

      {/* Anchor-Aware Member Card Governance Popover (Live-Resolved via EntityRegistry!) */}
      {memberPopover && currentConv && (
        <div
          onClick={(e) => e.stopPropagation()}
          className="v-popover-down fixed z-40 w-72 rounded-2xl p-4 shadow-2xl space-y-3"
          style={{
            right: drawerOpen ? drawerWidth + 14 : 18,
            top: Math.max(52, Math.min(memberPopoverAnchorY - 24, window.innerHeight - 330)),
            background: 'var(--v-modal-bg)',
            border: '1px solid var(--v-border)',
          }}
        >
          <div className="flex items-center gap-3">
            <Avatar
              blobHash={memberPopover.avatarBlob}
              mediaBaseUrl={mediaBaseUrl}
              seed={memberPopover.id}
              name={memberPopover.displayName}
              size={44}
            />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5">
                <span className="font-semibold text-sm truncate">
                  {memberPopover.displayName}
                </span>
                {memberPopover.role === 'owner' && (
                  <span className="px-1 rounded text-[9px]" style={{ background: '#fef3c7', color: '#b45309' }}>
                    群主
                  </span>
                )}
                {memberPopover.role === 'admin' && (
                  <span className="px-1 rounded text-[9px]" style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}>
                    管理
                  </span>
                )}
                {memberPopover.kind === 'bot' && (
                  <span className="px-1 rounded text-[9px]" style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}>
                    BOT
                  </span>
                )}
              </div>
              <div className="text-[11px] truncate" style={{ color: 'var(--v-text-muted)' }}>
                昵称: {memberPopover.nickname} · ID: {memberPopover.numericId}
              </div>
            </div>
          </div>

          {memberPopover.bio && (
            <div
              className="px-2.5 py-1.5 rounded-lg text-[11px] leading-relaxed break-words"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
            >
              {memberPopover.bio}
            </div>
          )}

          {/* Inline Edit Group Card */}
          {(memberPopover.id === profile.id || myGroupRole === 'owner' || myGroupRole === 'admin') && (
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
                            group_id: currentConv.id,
                            action: {
                              kind: 'set_member_card',
                              target_user_id: memberPopover.id,
                              card: editingCardVal.trim(),
                            },
                          },
                        });
                        onToast('群名片已更新', 'success');
                        setMemberPopoverUserId(null);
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
                void dispatchCommand({ SendPoke: { conversation_id: currentConv.id, target_id: memberPopover.id } })
                  .catch((err) => onToast(`拍一拍失败: ${String(err)}`, 'error'));
                setMemberPopoverUserId(null);
              }}
              className="py-1.5 rounded-lg cursor-pointer hover:opacity-85"
              style={{ background: 'var(--v-input-bg)' }}
            >
              拍一拍
            </button>
            <button
              type="button"
              onClick={() => {
                insertAtCursor(`@${memberPopover.displayName} `);
                setMemberPopoverUserId(null);
              }}
              className="v-pressable py-1.5 rounded-lg cursor-pointer hover:opacity-85"
              style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
            >
              @提及
            </button>

            {memberPopover.kind === 'bot' && (
              <>
                <button
                  type="button"
                  onClick={() => {
                    const bid = memberPopover.id;
                    setMemberPopoverUserId(null);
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
                    const bid = memberPopover.id;
                    setMemberPopoverUserId(null);
                    onOpenBotWorkbench(bid);
                  }}
                  className="v-pressable py-1.5 rounded-lg flex items-center justify-center gap-1 cursor-pointer hover:opacity-85"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
                >
                  <BotIcon size={12} /> Bot 工作台
                </button>
              </>
            )}

            {memberPopover.role !== 'owner' &&
              memberPopover.id !== profile.id &&
              (myGroupRole === 'owner' || myGroupRole === 'admin') && (
                <>
                  {myGroupRole === 'owner' && (
                    <button
                      type="button"
                      onClick={async () => {
                        const nextRole = memberPopover.role === 'admin' ? 'member' : 'admin';
                        try {
                          await dispatchCommand({
                            ApplyGovernance: {
                              group_id: currentConv.id,
                              action: {
                                kind: 'set_member_role',
                                target_user_id: memberPopover.id,
                                role: nextRole,
                              },
                            },
                          });
                          onToast(nextRole === 'admin' ? '已设为管理员' : '已取消管理员', 'success');
                          setMemberPopoverUserId(null);
                        } catch (err) {
                          onToast(`权限设置失败: ${String(err)}`, 'error');
                        }
                      }}
                      className="col-span-2 py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-accent-text)' }}
                    >
                      {memberPopover.role === 'admin' ? '取消管理员' : '设为管理员'}
                    </button>
                  )}

                  <button
                    type="button"
                    onClick={async () => {
                      try {
                        await dispatchCommand({
                          ApplyGovernance: {
                            group_id: currentConv.id,
                            action: { kind: 'ban_member', target_user_id: memberPopover.id, duration_secs: 600 },
                          },
                        });
                        setMemberPopoverUserId(null);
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
                            group_id: currentConv.id,
                            action: { kind: 'ban_member', target_user_id: memberPopover.id, duration_secs: 0 },
                          },
                        });
                        setMemberPopoverUserId(null);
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
                      const target = memberPopover;
                      setMemberPopoverUserId(null);
                      onConfirm({
                        title: target.kind === 'bot' ? '移出本群 Bot' : '踢出群成员',
                        description: `确定将「${target.displayName}」${
                          target.kind === 'bot' ? '移出当前群聊' : '踢出当前群聊'
                        }吗？`,
                        confirmText: target.kind === 'bot' ? '确认移出' : '确认踢出',
                        danger: true,
                        onConfirm: async () => {
                          try {
                            await dispatchCommand(
                              target.kind === 'bot'
                                ? { RemoveBotFromGroup: { group_id: currentConv.id, bot_id: target.id } }
                                : {
                                    ApplyGovernance: {
                                      group_id: currentConv.id,
                                      action: { kind: 'kick_member', target_user_id: target.id },
                                    },
                                  }
                            );
                            onToast(`已将「${target.displayName}」移出群聊`, 'success');
                          } catch (err) {
                            onToast(`操作失败: ${String(err)}`, 'error');
                          }
                        },
                      });
                    }}
                    className="col-span-2 py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                    style={{ background: 'rgba(239,68,68,0.12)', color: '#ef4444' }}
                  >
                    {memberPopover.kind === 'bot' ? '移出本群' : '踢出群聊'}
                  </button>
                </>
              )}
          </div>
        </div>
      )}

      {/* Right-Click Context Menu (Conversations & Telegram-style Message Reaction Pill + Menu) */}
      {ctxMenu && (() => {
        const showRxnBar =
          ctxMenu.kind === 'msg' &&
          ctxMenu.msg.status !== 'recalled' &&
          ctxMenu.msg.status !== 'streaming';
        const showEssenceBtn =
          showRxnBar &&
          isGroup &&
          (myGroupRole === 'owner' || myGroupRole === 'admin');
        const menuW = showRxnBar ? 228 : 176;
        const menuH =
          ctxMenu.kind === 'conv'
            ? 248
            : showRxnBar
            ? (ctxMenu.msg.sender_id === profile.id ? 206 : 174) + (showEssenceBtn ? 34 : 0)
            : 112;
        const flipX = ctxMenu.x + menuW > window.innerWidth - 8;
        const flipY = ctxMenu.y + menuH > window.innerHeight - 8;
        const left = flipX
          ? Math.max(8, ctxMenu.x - menuW)
          : Math.max(8, ctxMenu.x);
        const top = flipY
          ? Math.max(8, ctxMenu.y - menuH)
          : Math.max(8, ctxMenu.y);
        const origin = `${flipY ? 'bottom' : 'top'} ${flipX ? 'right' : 'left'}`;

        return (
        <div
          onClick={(e) => e.stopPropagation()}
          onContextMenu={(e) => e.preventDefault()}
          className={`fixed z-50 flex flex-col ${flipX ? 'items-end' : 'items-start'}`}
          style={{ left, top }}
        >
          {/* Telegram-style Floating Quick Reaction Pill above Message Context Menu */}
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
                        setCtxMenu(null);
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
                          setCtxMenu(null);
                        }}
                        className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                      >
                        标为已读
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => {
                        void dispatchCommand({ SetConversationFlags: { conversation_id: c.id, pinned: !c.pinned, muted: null } });
                        setCtxMenu(null);
                      }}
                      className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                    >
                      {c.pinned ? '取消置顶' : '置顶会话'}
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        void dispatchCommand({ SetConversationFlags: { conversation_id: c.id, pinned: null, muted: !c.muted } });
                        setCtxMenu(null);
                      }}
                      className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                    >
                      {c.muted ? '取消免打扰' : '消息免打扰'}
                    </button>
                    <div className="my-1" style={{ borderTop: '1px solid var(--v-border-subtle)' }} />
                    <button
                      type="button"
                      onClick={async () => {
                        setCtxMenu(null);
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
                        setCtxMenu(null);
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
                        setCtxMenu(null);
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
                        setCtxMenu(null);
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
                {ctxMenu.msg.status !== 'recalled' && ctxMenu.msg.status !== 'streaming' && (
                  <button
                    type="button"
                    onClick={() => {
                      setReplyTarget(ctxMenu.msg);
                      setCtxMenu(null);
                      composerRef.current?.focus();
                    }}
                    className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                  >
                    引用回复
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => {
                    void navigator.clipboard.writeText(plainPreview(ctxMenu.msg.segments));
                    onToast('已复制消息原文', 'success');
                    setCtxMenu(null);
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5"
                >
                  复制原文
                </button>
                {showEssenceBtn && (() => {
                  const alreadyEssence = currentEssenceSet.has(ctxMenu.msg.id);
                  return (
                    <button
                      type="button"
                      onClick={async () => {
                        const targetConvId = ctxMenu.convId;
                        const targetMsgId = ctxMenu.msg.id;
                        setCtxMenu(null);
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
                      setCtxMenu(null);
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
                    setCtxMenu(null);
                  }}
                  className="w-full px-3.5 py-2 text-left cursor-pointer hover:bg-black/5 text-red-500"
                >
                  本地删除
                </button>
              </>
            )}
          </div>
        </div>
        );
      })()}
    </div>
  );
}
