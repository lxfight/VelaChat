import type {
  BotConfig,
  BotConnectionState,
  BotProtocolMode,
  ChatMessage,
  Conversation,
  GroupMember,
  MemberRole,
  SenderKind,
  UserProfile,
} from './types';

/**
 * Canonical live view-model for any chat actor (Local User, OneBot Endpoint, or P2P Group Member).
 * Guarantees that name, bio, numeric_id, and avatar updates propagate instantaneously across
 * every UI surface (message bubbles, avatars, reply quotes, FTS5 search, history, and member cards).
 */
export interface ResolvedActor {
  id: string;
  numericId: number;
  displayName: string;
  nickname: string;
  card: string;
  bio: string;
  avatarBlob: string | null;
  kind: SenderKind;
  role: MemberRole;
  online: boolean;
  isSelf: boolean;
  botConfig: BotConfig | null;
  botState: BotConnectionState | null;
}

/**
 * Canonical live view-model for any Conversation (Group or Bot Private DM).
 * For Bot DM conversations (`dm:{botId}`), automatically binds live Bot name, bio, avatar, and status.
 */
export interface ResolvedConversation {
  raw: Conversation;
  title: string;
  description: string;
  avatarBlob: string | null;
  boundBot: BotConfig | null;
  boundBotState: BotConnectionState | null;
}

export interface ResolveActorOptions {
  convId?: string;
  kind?: SenderKind;
  fallbackName?: string;
  fallbackNumericId?: number;
}

/**
 * Centralized Single-Source-of-Truth entity resolver shared across the entire desktop UI.
 */
export class EntityRegistry {
  private readonly botsById: Map<string, [BotConfig, BotConnectionState]>;

  constructor(
    private readonly profile: UserProfile | null,
    bots: readonly [BotConfig, BotConnectionState][],
    private readonly membersByGroup: Readonly<Record<string, GroupMember[]>>
  ) {
    this.botsById = new Map(bots.map((pair) => [pair[0].id, pair]));
  }

  resolveBot(botId: string): [BotConfig, BotConnectionState] | null {
    return this.botsById.get(botId) ?? null;
  }

  resolveActor(actorId: string, opts: ResolveActorOptions = {}): ResolvedActor {
    const member = opts.convId
      ? (this.membersByGroup[opts.convId] || []).find((m) => m.user_id === actorId)
      : undefined;

    // 1. Local User (Self)
    if (this.profile && actorId === this.profile.id) {
      const nickname = this.profile.nickname;
      const card = member?.card?.trim() || '';
      return {
        id: this.profile.id,
        numericId: this.profile.numeric_id,
        displayName: card || nickname,
        nickname,
        card,
        bio: this.profile.bio || '',
        avatarBlob: this.profile.avatar_blob,
        kind: 'human',
        role: member?.role ?? 'owner',
        online: true,
        isSelf: true,
        botConfig: null,
        botState: null,
      };
    }

    // 2. Managed OneBot v11 Endpoint
    const botPair = this.botsById.get(actorId);
    if (botPair) {
      const [bot, st] = botPair;
      const customCard =
        member?.card && member.card.trim() && member.card !== member.nickname
          ? member.card.trim()
          : '';
      return {
        id: bot.id,
        numericId: bot.numeric_id,
        displayName: customCard || bot.name,
        nickname: bot.name,
        card: customCard || bot.name,
        bio: bot.bio || '',
        avatarBlob: bot.avatar_blob,
        kind: 'bot',
        role: member?.role ?? 'member',
        online: st.state === 'connected',
        isSelf: false,
        botConfig: bot,
        botState: st,
      };
    }

    // 3. Remote P2P Member / Historical Fallback
    const nickname = member?.nickname || opts.fallbackName || actorId;
    const card = member?.card?.trim() || '';
    return {
      id: actorId,
      numericId: member?.numeric_id ?? opts.fallbackNumericId ?? 0,
      displayName: card || nickname,
      nickname,
      card,
      bio: '',
      avatarBlob: member?.avatar_blob ?? null,
      kind: member?.kind ?? opts.kind ?? 'human',
      role: member?.role ?? 'member',
      online: member?.online ?? false,
      isSelf: false,
      botConfig: null,
      botState: null,
    };
  }

  resolveMessageSender(msg: ChatMessage): ResolvedActor {
    return this.resolveActor(msg.sender_id, {
      convId: msg.conversation_id,
      kind: msg.sender_kind,
      fallbackName: msg.sender_name,
      fallbackNumericId: msg.sender_numeric_id,
    });
  }

  resolveGroupMembers(groupId: string): ResolvedActor[] {
    const rawMembers = this.membersByGroup[groupId] || [];
    return rawMembers.map((m) =>
      this.resolveActor(m.user_id, {
        convId: groupId,
        kind: m.kind,
        fallbackName: m.nickname,
        fallbackNumericId: m.numeric_id,
      })
    );
  }

  resolveConversation(conv: Conversation): ResolvedConversation {
    if (conv.kind === 'private' && conv.id.startsWith('dm:')) {
      const botId = conv.id.slice(3);
      const pair = this.botsById.get(botId);
      if (pair) {
        const [bot, st] = pair;
        return {
          raw: conv,
          title: bot.name,
          description: bot.bio || '',
          avatarBlob: bot.avatar_blob,
          boundBot: bot,
          boundBotState: st,
        };
      }
    }
    return {
      raw: conv,
      title: conv.title,
      description: conv.description || '',
      avatarBlob: conv.avatar_blob,
      boundBot: null,
      boundBotState: null,
    };
  }
}

/**
 * Strongly-typed editable draft model for a OneBot v11 endpoint in BotWorkbench.
 * Ensures profile edits (name, bio, avatar) and protocol edits merge atomically
 * without ever losing unsaved fields when cropping an avatar.
 */
export interface BotEditorDraft {
  name: string;
  selfId: string;
  bio: string;
  protocolMode: BotProtocolMode;
  wsUrl: string;
  httpPostUrl: string;
  accessToken: string;
  heartbeatMs: string;
  streamEnabled: boolean;
}

const TG_NAME_COLORS_LIGHT = [
  '#1f78c1', // ocean blue
  '#7c4dff', // violet
  '#1b8a5a', // emerald
  '#c95b1e', // amber orange
  '#c62865', // rose crimson
  '#00838f', // deep cyan
  '#5e35b1', // indigo
];

const TG_NAME_COLORS_DARK = [
  '#6bc0ff',
  '#b69cff',
  '#6ee7b7',
  '#fbbf77',
  '#f48fb1',
  '#5eead4',
  '#a5b4fc',
];

/**
 * Deterministic Telegram-style per-actor accent color for in-bubble sender names & reply bars.
 */
export function actorAccentColor(seed: string, isDark: boolean): string {
  let hash = 0;
  for (let i = 0; i < seed.length; i++) {
    hash = (hash * 31 + seed.charCodeAt(i)) >>> 0;
  }
  const palette = isDark ? TG_NAME_COLORS_DARK : TG_NAME_COLORS_LIGHT;
  return palette[hash % palette.length];
}

export function formatDateDividerLabel(tsMs: number): string {
  const d = new Date(tsMs);
  const now = new Date();
  const sameYear = d.getFullYear() === now.getFullYear();
  const dayStart = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diffDays = Math.round((dayStart(now) - dayStart(d)) / 86400000);
  if (diffDays === 0) return '今天';
  if (diffDays === 1) return '昨天';
  if (sameYear) return `${d.getMonth() + 1}月${d.getDate()}日`;
  return `${d.getFullYear()}年${d.getMonth() + 1}月${d.getDate()}日`;
}

export class BotDraftMapper {
  static fromBot(bot: BotConfig): BotEditorDraft {
    return {
      name: bot.name,
      selfId: String(bot.numeric_id),
      bio: bot.bio || '',
      protocolMode: bot.protocol_mode || 'reverse_ws',
      wsUrl: bot.ws_url,
      httpPostUrl: bot.http_post_url || '',
      accessToken: bot.access_token || '',
      heartbeatMs: String(bot.heartbeat_interval_ms || 15000),
      streamEnabled: bot.stream_enabled,
    };
  }

  static isDirty(bot: BotConfig, draft: BotEditorDraft): boolean {
    const parsedId = Number(draft.selfId.trim());
    const nextId = Number.isFinite(parsedId) && parsedId > 0 ? Math.trunc(parsedId) : bot.numeric_id;
    const nextHb = Math.max(3000, Number(draft.heartbeatMs) || 15000);
    return (
      (draft.name.trim() || bot.name) !== bot.name ||
      nextId !== bot.numeric_id ||
      draft.bio.trim() !== (bot.bio || '') ||
      draft.protocolMode !== (bot.protocol_mode || 'reverse_ws') ||
      (draft.wsUrl.trim() || bot.ws_url) !== bot.ws_url ||
      draft.httpPostUrl.trim() !== (bot.http_post_url || '') ||
      (draft.accessToken.trim() || '') !== (bot.access_token || '') ||
      nextHb !== (bot.heartbeat_interval_ms || 15000) ||
      draft.streamEnabled !== bot.stream_enabled
    );
  }

  static toBotConfig(
    base: BotConfig,
    draft: BotEditorDraft,
    avatarOverride?: { set: true; value: string | null }
  ): BotConfig {
    const parsedId = Number(draft.selfId.trim());
    const numericId = Number.isFinite(parsedId) && parsedId > 0 ? Math.trunc(parsedId) : base.numeric_id;
    return {
      ...base,
      name: draft.name.trim() || base.name,
      numeric_id: numericId,
      bio: draft.bio.trim(),
      avatar_blob: avatarOverride ? avatarOverride.value : base.avatar_blob,
      protocol_mode: draft.protocolMode,
      ws_url: draft.wsUrl.trim() || base.ws_url,
      http_post_url: draft.httpPostUrl.trim() ? draft.httpPostUrl.trim() : null,
      access_token: draft.accessToken.trim() ? draft.accessToken.trim() : null,
      heartbeat_interval_ms: Math.max(3000, Number(draft.heartbeatMs) || 15000),
      stream_enabled: draft.streamEnabled,
    };
  }
}
