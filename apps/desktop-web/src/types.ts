export type SenderKind = 'human' | 'bot' | 'system';
export type ConversationKind = 'private' | 'group';
export type GroupMode = 'local' | 'p2p';
export type MemberRole = 'owner' | 'admin' | 'member';
export type UserPresence = 'online' | 'busy' | 'away';
export type BotProtocolMode = 'reverse_ws' | 'forward_ws' | 'http_api';
export type MessageStatus = 'sending' | 'streaming' | 'sent' | 'failed' | 'recalled';
export type ProtocolDirection = 'outbound' | 'inbound';

export type BotConnectionState =
  | { state: 'disconnected' }
  | { state: 'connecting' }
  | { state: 'connected' }
  | { state: 'error'; detail: string };

export interface UserProfile {
  id: string;
  numeric_id: number;
  nickname: string;
  bio: string;
  presence: UserPresence;
  avatar_blob: string | null;
  kind: SenderKind;
  online: boolean;
  profile_initialized?: boolean;
}

export type GroupJoinPolicy = 'open' | 'approval_required';

export type AccessRequestKind = 'group_join' | 'friend';
export type AccessRequestDirection = 'incoming' | 'outgoing';
export type AccessRequestStatus = 'pending' | 'approved' | 'rejected';

export interface AccessRequest {
  id: string;
  kind: AccessRequestKind;
  direction: AccessRequestDirection;
  target_id: string;
  target_title: string;
  requester_id: string;
  requester_numeric_id: number;
  requester_name: string;
  requester_bio: string;
  requester_avatar: string | null;
  requester_peer_addr: string;
  reason: string;
  status: AccessRequestStatus;
  reject_reason: string;
  responder_peer_addrs: string[];
  granted_topic_hex: string | null;
  created_at: number;
  updated_at: number;
}

export interface Conversation {
  id: string;
  numeric_id: number;
  kind: ConversationKind;
  title: string;
  description: string;
  announcement: string;
  avatar_blob: string | null;
  group_mode: GroupMode;
  join_policy?: GroupJoinPolicy;
  pinned: boolean;
  muted: boolean;
  unread_count: number;
  has_mention: boolean;
  last_message_preview: string;
  last_message_at: number;
  created_at: number;
}

export interface GroupMember {
  group_id: string;
  user_id: string;
  numeric_id: number;
  nickname: string;
  card: string;
  avatar_blob: string | null;
  kind: SenderKind;
  role: MemberRole;
  online: boolean;
}

export interface GroupAnnouncement {
  id: string;
  group_id: string;
  content: string;
  author_id: string;
  author_name: string;
  pinned: boolean;
  created_at: number;
  updated_at: number;
}

export interface Contact {
  peer_id: string;
  numeric_id: number;
  conversation_id: string;
  nickname: string;
  bio: string;
  avatar_blob: string | null;
  peer_addr: string;
  remark: string;
  created_at: number;
  updated_at: number;
}

export interface BotConfig {
  id: string;
  numeric_id: number;
  name: string;
  bio: string;
  avatar_blob: string | null;
  protocol_mode: BotProtocolMode;
  ws_url: string;
  http_post_url?: string | null;
  access_token: string | null;
  enabled: boolean;
  stream_enabled: boolean;
  heartbeat_interval_ms: number;
}

export interface ForwardNode {
  sender_name: string;
  sender_numeric_id: number;
  content: MessageSegment[];
}

export type MessageSegment =
  | { type: 'text'; text: string }
  | { type: 'at'; target_id: string; target_numeric_id: number | null; display: string | null; is_all: boolean }
  | { type: 'reply'; message_id: string; numeric_id: number | null }
  | { type: 'image'; blob_hash: string | null; url: string | null; filename: string | null; mime: string | null }
  | { type: 'file'; blob_hash: string | null; filename: string; size: number }
  | { type: 'record'; blob_hash: string | null; url: string | null; filename: string | null; mime: string | null; duration_secs?: number | null }
  | { type: 'video'; blob_hash: string | null; url: string | null; filename: string | null; mime: string | null }
  | { type: 'card'; card_type: string; title: string; content?: string | null; url?: string | null; image_url?: string | null; raw?: unknown }
  | { type: 'face'; id: string }
  | { type: 'poke'; target_id: string | null }
  | { type: 'forward'; nodes: ForwardNode[] }
  | { type: 'raw'; kind: string; data: unknown };

export interface ChatMessage {
  id: string;
  numeric_id: number;
  conversation_id: string;
  sender_id: string;
  sender_numeric_id: number;
  sender_name: string;
  sender_kind: SenderKind;
  segments: MessageSegment[];
  status: MessageStatus;
  hop_count: number;
  origin_bot_id: string | null;
  timestamp: number;
  signature: string | null;
  edited_at?: number | null;
}

export interface MessageReaction {
  message_id: string;
  user_id: string;
  emoji: string;
  timestamp: number;
}

export interface ProtocolLogEntry {
  timestamp: number;
  bot_id: string;
  direction: ProtocolDirection;
  payload: string;
}

export type UpdateMode = 'auto_silent' | 'notify_only' | 'manual';

export interface AppSettings {
  theme_mode: 'system' | 'light' | 'dark' | string;
  notifications_enabled: boolean;
  close_to_tray: boolean;
  custom_relay_url: string;
  max_blob_cache_mb: number;
  auto_launch: boolean;
  start_minimized: boolean;
  sound_enabled: boolean;
  auto_check_updates: boolean;
  ignored_update_version: string;
  friend_approval_required: boolean;
  update_mode: UpdateMode;
  apply_update_on_exit: boolean;
  accepted_terms_version: string;
}

export interface PendingUpdateManifest {
  version: string;
  file_path: string;
  asset_name: string;
  sha256: string | null;
  release_name: string;
  release_notes: string;
  release_url: string;
  prepared_at: number;
}

export interface AppInfoDto {
  version: string;
  os: string;
  arch: string;
  repo_url: string;
  releases_url: string;
  license: string;
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_name: string;
  release_notes: string;
  published_at: string | null;
  release_url: string;
  asset_name: string | null;
  asset_size: number | null;
  download_url: string | null;
  sha256: string | null;
  target_platform: string;
}

export interface UpdateDownloadProgress {
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number;
  stage: 'downloading' | 'verifying' | 'completed' | 'cancelled' | 'error' | string;
}

export interface InitialSnapshotDto {
  profile: UserProfile;
  settings: AppSettings;
  conversations: Conversation[];
  contacts: Contact[];
  access_requests: AccessRequest[];
  my_contact_ticket: string | null;
  bots: [BotConfig, BotConnectionState][];
  messages_by_conv: Record<string, ChatMessage[]>;
  members_by_group: Record<string, GroupMember[]>;
  announcements_by_group: Record<string, GroupAnnouncement[]>;
  essences_by_group: Record<string, string[]>;
  whole_ban_by_group: Record<string, boolean>;
  reactions_by_msg: Record<string, MessageReaction[]>;
  group_tickets: Record<string, string>;
  media_base_url: string;
  transport_kind: string;
  node_id: string | null;
  total_blob_bytes: number;
}

export type MediaKind = 'image' | 'video' | 'audio' | 'file';

export interface BlobUploadDto {
  blob_hash: string;
  filename: string;
  mime: string | null;
  size: number;
  is_image: boolean;
  media_kind?: MediaKind;
}

export function plainPreview(segments: MessageSegment[]): string {
  let out = '';
  for (const seg of segments) {
    switch (seg.type) {
      case 'text':
        out += seg.text;
        break;
      case 'at':
        out += seg.is_all ? '@全体成员 ' : `@${seg.display || seg.target_id} `;
        break;
      case 'reply':
        out += '[回复] ';
        break;
      case 'image':
        out += '[图片]';
        break;
      case 'file':
        out += `[文件:${seg.filename}]`;
        break;
      case 'record':
        out += '[语音]';
        break;
      case 'video':
        out += '[视频]';
        break;
      case 'card':
        out += `[${seg.title || seg.card_type}]`;
        break;
      case 'face':
        out += `[表情:${seg.id}]`;
        break;
      case 'poke':
        out += '[戳一戳]';
        break;
      case 'forward':
        out += `[合并转发 ${seg.nodes.length} 条消息]`;
        break;
      case 'raw':
        out += `[${seg.kind}]`;
        break;
    }
  }
  return out.trim();
}

export function protocolBadge(p: BotProtocolMode): string {
  if (p === 'reverse_ws') return '反向 WS';
  if (p === 'forward_ws') return '正向 WS';
  return 'HTTP API';
}

const AVATAR_PALETTE = ['#0099ff', '#0ea5e9', '#10b981', '#6366f1', '#8b5cf6', '#f59e0b', '#ec4899', '#14b8a6'];

export function avatarColorFor(seed: string): string {
  let sum = 0;
  for (let i = 0; i < seed.length; i++) {
    sum = (sum * 31 + seed.charCodeAt(i)) >>> 0;
  }
  return AVATAR_PALETTE[sum % AVATAR_PALETTE.length];
}

export function formatTimeHM(tsMs: number): string {
  if (!tsMs) return '';
  const d = new Date(tsMs);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

export function formatTimeHMS(tsMs: number): string {
  if (!tsMs) return '';
  const d = new Date(tsMs);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}:${String(d.getSeconds()).padStart(2, '0')}`;
}

export function formatDateYMD(tsMs: number): string {
  const d = new Date(tsMs);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}
