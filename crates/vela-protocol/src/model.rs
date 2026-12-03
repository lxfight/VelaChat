use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SenderKind {
    Human,
    Bot,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Private,
    Group,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupMode {
    Local,
    P2p,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberRole {
    Owner,
    Admin,
    Member,
}

impl MemberRole {
    pub fn as_onebot_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserPresence {
    #[default]
    Online,
    Busy,
    Away,
}

impl UserPresence {
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Online => "在线",
            Self::Busy => "忙碌",
            Self::Away => "离开",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: String,
    pub numeric_id: i64,
    pub nickname: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub presence: UserPresence,
    pub avatar_blob: Option<String>,
    pub kind: SenderKind,
    pub online: bool,
    #[serde(default = "default_true")]
    pub profile_initialized: bool,
}

/// Explicit tri-state avatar update patch avoiding sentinel empty-string ambiguity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", content = "blob_hash", rename_all = "snake_case")]
pub enum AvatarPatch {
    Keep,
    Clear,
    Set(String),
}

impl AvatarPatch {
    /// Parses a wire/command `Option<String>` where `None` preserves existing,
    /// `Some("")` clears to default, and `Some(hash)` sets a new blob hash.
    pub fn from_wire(raw: Option<String>) -> Self {
        match raw {
            None => Self::Keep,
            Some(s) if s.trim().is_empty() => Self::Clear,
            Some(s) => Self::Set(s),
        }
    }

    /// Parses a full entity snapshot `Option<String>` where `None` or `Some("")` clears.
    pub fn from_snapshot(raw: Option<String>) -> Self {
        match raw {
            Some(s) if !s.trim().is_empty() => Self::Set(s),
            _ => Self::Clear,
        }
    }
}

/// Canonical actor profile synchronization descriptor shared across Human users and Bots.
/// Keeps `group_members`, DM `conversations`, `id_mappings`, `messages`, and `messages_fts`
/// atomically consistent whenever an actor's profile changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorProfileSync {
    pub actor_id: String,
    pub kind: SenderKind,
    pub numeric_id: Option<i64>,
    pub display_name: String,
    pub previous_name: Option<String>,
    pub bio: Option<String>,
    pub avatar: AvatarPatch,
}

impl ActorProfileSync {
    pub fn from_user(
        profile: &UserProfile,
        previous_name: Option<String>,
        avatar: AvatarPatch,
    ) -> Self {
        Self {
            actor_id: profile.id.clone(),
            kind: SenderKind::Human,
            numeric_id: Some(profile.numeric_id),
            display_name: profile.nickname.clone(),
            previous_name,
            bio: Some(profile.bio.clone()),
            avatar,
        }
    }

    pub fn from_bot(bot: &crate::bot::BotConfig, previous_name: Option<String>) -> Self {
        Self {
            actor_id: bot.id.clone(),
            kind: SenderKind::Bot,
            numeric_id: Some(bot.numeric_id),
            display_name: bot.name.clone(),
            previous_name,
            bio: Some(bot.bio.clone()),
            avatar: AvatarPatch::from_snapshot(bot.avatar_blob.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupJoinPolicy {
    #[default]
    Open,
    ApprovalRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessRequestKind {
    GroupJoin,
    Friend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessRequestDirection {
    Incoming,
    Outgoing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessRequestStatus {
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessRequest {
    pub id: String,
    pub kind: AccessRequestKind,
    pub direction: AccessRequestDirection,
    pub target_id: String,
    pub target_title: String,
    pub requester_id: String,
    pub requester_numeric_id: i64,
    pub requester_name: String,
    #[serde(default)]
    pub requester_bio: String,
    #[serde(default)]
    pub requester_avatar: Option<String>,
    pub requester_peer_addr: String,
    #[serde(default)]
    pub reason: String,
    pub status: AccessRequestStatus,
    #[serde(default)]
    pub reject_reason: String,
    #[serde(default)]
    pub responder_peer_addrs: Vec<String>,
    #[serde(default)]
    pub granted_topic_hex: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub numeric_id: i64,
    pub kind: ConversationKind,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub announcement: String,
    #[serde(default)]
    pub avatar_blob: Option<String>,
    pub group_mode: GroupMode,
    #[serde(default)]
    pub join_policy: GroupJoinPolicy,
    pub pinned: bool,
    pub muted: bool,
    pub unread_count: u32,
    pub has_mention: bool,
    pub last_message_preview: String,
    pub last_message_at: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMember {
    pub group_id: String,
    pub user_id: String,
    pub numeric_id: i64,
    pub nickname: String,
    pub card: String,
    #[serde(default)]
    pub avatar_blob: Option<String>,
    pub kind: SenderKind,
    pub role: MemberRole,
    pub online: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForwardNode {
    pub sender_name: String,
    pub sender_numeric_id: i64,
    pub content: Vec<MessageSegment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageReaction {
    pub message_id: String,
    pub user_id: String,
    pub emoji: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupAnnouncement {
    pub id: String,
    pub group_id: String,
    pub content: String,
    pub author_id: String,
    pub author_name: String,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub peer_id: String,
    pub numeric_id: i64,
    pub conversation_id: String,
    pub nickname: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub avatar_blob: Option<String>,
    pub peer_addr: String,
    #[serde(default)]
    pub remark: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupSyncGovernance {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub avatar_blob: Option<String>,
    #[serde(default)]
    pub announcements: Vec<GroupAnnouncement>,
    #[serde(default)]
    pub essence_message_ids: Vec<String>,
    #[serde(default)]
    pub whole_banned: bool,
    #[serde(default)]
    pub join_policy: Option<GroupJoinPolicy>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupModerationState {
    pub group_id: String,
    pub user_id: String,
    pub muted_until: i64,
    pub kicked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityBackup {
    pub version: u32,
    pub keypair: crate::identity::LocalKeypair,
    pub nickname: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMode {
    #[default]
    AutoSilent,
    NotifyOnly,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub theme_mode: String,
    pub notifications_enabled: bool,
    pub close_to_tray: bool,
    pub custom_relay_url: String,
    pub max_blob_cache_mb: u64,
    #[serde(default)]
    pub auto_launch: bool,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default = "default_true")]
    pub sound_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub ignored_update_version: String,
    #[serde(default = "default_true")]
    pub friend_approval_required: bool,
    #[serde(default)]
    pub update_mode: UpdateMode,
    #[serde(default = "default_true")]
    pub apply_update_on_exit: bool,
    #[serde(default)]
    pub accepted_terms_version: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_mode: "system".to_string(),
            notifications_enabled: true,
            close_to_tray: true,
            custom_relay_url: String::new(),
            max_blob_cache_mb: 1024,
            auto_launch: false,
            start_minimized: false,
            sound_enabled: true,
            auto_check_updates: true,
            ignored_update_version: String::new(),
            friend_approval_required: true,
            update_mode: UpdateMode::AutoSilent,
            apply_update_on_exit: true,
            accepted_terms_version: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageSegment {
    Text {
        text: String,
    },
    At {
        target_id: String,
        target_numeric_id: Option<i64>,
        display: Option<String>,
        is_all: bool,
    },
    Reply {
        message_id: String,
        numeric_id: Option<i32>,
    },
    Image {
        blob_hash: Option<String>,
        url: Option<String>,
        filename: Option<String>,
        mime: Option<String>,
    },
    File {
        blob_hash: Option<String>,
        filename: String,
        size: u64,
    },
    Record {
        blob_hash: Option<String>,
        url: Option<String>,
        filename: Option<String>,
        mime: Option<String>,
        #[serde(default)]
        duration_secs: Option<u32>,
    },
    Video {
        blob_hash: Option<String>,
        url: Option<String>,
        filename: Option<String>,
        mime: Option<String>,
    },
    Card {
        card_type: String,
        title: String,
        #[serde(default)]
        content: Option<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        image_url: Option<String>,
        #[serde(default)]
        raw: Value,
    },
    Face {
        id: String,
    },
    Poke {
        target_id: Option<String>,
    },
    Forward {
        nodes: Vec<ForwardNode>,
    },
    Raw {
        kind: String,
        data: Value,
    },
}

impl MessageSegment {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn plain_preview(segments: &[MessageSegment]) -> String {
        let mut out = String::new();
        for seg in segments {
            match seg {
                Self::Text { text } => out.push_str(text),
                Self::At {
                    display,
                    target_id,
                    is_all,
                    ..
                } => {
                    if *is_all {
                        out.push_str("@全体成员 ");
                    } else {
                        out.push('@');
                        out.push_str(display.as_deref().unwrap_or(target_id));
                        out.push(' ');
                    }
                }
                Self::Reply { .. } => out.push_str("[回复] "),
                Self::Image { .. } => out.push_str("[图片]"),
                Self::File { filename, .. } => {
                    out.push_str("[文件:");
                    out.push_str(filename);
                    out.push(']');
                }
                Self::Record { .. } => out.push_str("[语音]"),
                Self::Video { .. } => out.push_str("[视频]"),
                Self::Card { title, card_type, .. } => {
                    out.push('[');
                    out.push_str(if title.trim().is_empty() { card_type } else { title });
                    out.push(']');
                }
                Self::Face { id } => {
                    out.push_str("[表情:");
                    out.push_str(id);
                    out.push(']');
                }
                Self::Poke { .. } => out.push_str("[戳一戳]"),
                Self::Forward { nodes } => {
                    out.push_str(&format!("[合并转发 {} 条消息]", nodes.len()));
                }
                Self::Raw { kind, .. } => {
                    out.push('[');
                    out.push_str(kind);
                    out.push(']');
                }
            }
        }
        out.trim().to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    Sending,
    Streaming,
    Sent,
    Failed,
    Recalled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub numeric_id: i32,
    pub conversation_id: String,
    pub sender_id: String,
    pub sender_numeric_id: i64,
    pub sender_name: String,
    pub sender_kind: SenderKind,
    pub segments: Vec<MessageSegment>,
    pub status: MessageStatus,
    pub hop_count: u8,
    pub origin_bot_id: Option<String>,
    pub timestamp: i64,
    pub signature: Option<String>,
    #[serde(default)]
    pub edited_at: Option<i64>,
}
