use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;
use vela_protocol::{
    ActorProfileSync, AppSettings, AvatarPatch, BotConfig, BotProtocolMode, ChatMessage,
    Conversation, ConversationKind, GroupAnnouncement, GroupMember, GroupMode,
    GroupModerationState, IdentityBackup, LocalKeypair, MemberRole, MessageReaction,
    MessageSegment, MessageStatus, SenderKind, UserPresence, UserProfile, deterministic_numeric_id,
};

use crate::blobs::{BlobError, BlobMeta, BlobStore};

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("blob error: {0}")]
    Blob(#[from] BlobError),
    #[error("lock poisoned")]
    LockPoisoned,
}

#[derive(Debug, Clone)]
pub struct GroupP2pMeta {
    pub group_id: String,
    pub topic_hex: String,
    pub bootstrap_peers: Vec<String>,
    pub latest_ticket: String,
}

#[derive(Debug, Clone, Default)]
pub struct ActorSyncReport {
    pub affected_group_ids: Vec<String>,
    pub updated_dm_conversation: Option<Conversation>,
}

#[derive(Clone)]
pub struct Storage {
    conn: Arc<Mutex<Connection>>,
    blobs: BlobStore,
    data_dir: PathBuf,
}

impl Storage {
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, StorageError> {
        let data_dir = data_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&data_dir)?;
        let db_path = data_dir.join("vela.db");
        let conn = Connection::open(&db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;

        let blobs = BlobStore::open(data_dir.join("blobs"))?;
        let storage = Self {
            conn: Arc::new(Mutex::new(conn)),
            blobs,
            data_dir,
        };
        storage.migrate()?;
        Ok(storage)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn blob_store(&self) -> &BlobStore {
        &self.blobs
    }

    fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> Result<T, StorageError>) -> Result<T, StorageError> {
        let guard = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        f(&guard)
    }

    fn migrate(&self) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS schema_meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS local_identity (
                    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                    public_hex TEXT NOT NULL,
                    secret_hex TEXT NOT NULL,
                    numeric_id INTEGER NOT NULL,
                    nickname TEXT NOT NULL,
                    bio TEXT NOT NULL DEFAULT '',
                    presence TEXT NOT NULL DEFAULT 'online',
                    avatar_blob TEXT,
                    created_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS id_mappings (
                    namespace TEXT NOT NULL,
                    raw_id TEXT NOT NULL,
                    numeric_id INTEGER NOT NULL,
                    PRIMARY KEY (namespace, raw_id),
                    UNIQUE (namespace, numeric_id)
                );

                CREATE TABLE IF NOT EXISTS conversations (
                    id TEXT PRIMARY KEY,
                    numeric_id INTEGER NOT NULL UNIQUE,
                    kind TEXT NOT NULL,
                    title TEXT NOT NULL,
                    description TEXT NOT NULL DEFAULT '',
                    announcement TEXT NOT NULL DEFAULT '',
                    avatar_blob TEXT,
                    group_mode TEXT NOT NULL DEFAULT 'local',
                    pinned INTEGER NOT NULL DEFAULT 0,
                    muted INTEGER NOT NULL DEFAULT 0,
                    unread_count INTEGER NOT NULL DEFAULT 0,
                    has_mention INTEGER NOT NULL DEFAULT 0,
                    last_message_preview TEXT NOT NULL DEFAULT '',
                    last_message_at INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS group_members (
                    group_id TEXT NOT NULL,
                    user_id TEXT NOT NULL,
                    numeric_id INTEGER NOT NULL,
                    nickname TEXT NOT NULL,
                    card TEXT NOT NULL DEFAULT '',
                    kind TEXT NOT NULL,
                    role TEXT NOT NULL,
                    online INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (group_id, user_id),
                    FOREIGN KEY (group_id) REFERENCES conversations(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS message_seq (
                    seq INTEGER PRIMARY KEY AUTOINCREMENT
                );

                CREATE TABLE IF NOT EXISTS messages (
                    id TEXT PRIMARY KEY,
                    numeric_id INTEGER NOT NULL UNIQUE,
                    conversation_id TEXT NOT NULL,
                    sender_id TEXT NOT NULL,
                    sender_numeric_id INTEGER NOT NULL,
                    sender_name TEXT NOT NULL,
                    sender_kind TEXT NOT NULL,
                    segments_json TEXT NOT NULL,
                    plain_text TEXT NOT NULL,
                    status TEXT NOT NULL,
                    hop_count INTEGER NOT NULL DEFAULT 0,
                    origin_bot_id TEXT,
                    timestamp INTEGER NOT NULL,
                    signature TEXT,
                    FOREIGN KEY (conversation_id) REFERENCES conversations(id) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_messages_conv_ts
                    ON messages(conversation_id, timestamp DESC);

                CREATE TABLE IF NOT EXISTS bots (
                    id TEXT PRIMARY KEY,
                    numeric_id INTEGER NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    bio TEXT NOT NULL DEFAULT '',
                    avatar_blob TEXT,
                    protocol_mode TEXT NOT NULL DEFAULT 'reverse_ws',
                    ws_url TEXT NOT NULL,
                    access_token TEXT,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    stream_enabled INTEGER NOT NULL DEFAULT 1,
                    heartbeat_interval_ms INTEGER NOT NULL DEFAULT 15000
                );

                CREATE TABLE IF NOT EXISTS app_settings (
                    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                    settings_json TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS blobs (
                    hash TEXT PRIMARY KEY,
                    filename TEXT,
                    mime TEXT,
                    size INTEGER NOT NULL,
                    created_at INTEGER NOT NULL,
                    last_accessed_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS group_p2p_meta (
                    group_id TEXT PRIMARY KEY,
                    topic_hex TEXT NOT NULL,
                    bootstrap_peers_json TEXT NOT NULL DEFAULT '[]',
                    latest_ticket TEXT NOT NULL DEFAULT '',
                    FOREIGN KEY (group_id) REFERENCES conversations(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS message_reactions (
                    message_id TEXT NOT NULL,
                    user_id TEXT NOT NULL,
                    emoji TEXT NOT NULL,
                    timestamp INTEGER NOT NULL,
                    PRIMARY KEY (message_id, user_id, emoji),
                    FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS group_moderation (
                    group_id TEXT NOT NULL,
                    user_id TEXT NOT NULL,
                    muted_until INTEGER NOT NULL DEFAULT 0,
                    kicked INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (group_id, user_id),
                    FOREIGN KEY (group_id) REFERENCES conversations(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS essence_messages (
                    group_id TEXT NOT NULL,
                    message_id TEXT NOT NULL,
                    operator_id TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    PRIMARY KEY (group_id, message_id),
                    FOREIGN KEY (group_id) REFERENCES conversations(id) ON DELETE CASCADE,
                    FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS group_announcements (
                    id TEXT PRIMARY KEY,
                    group_id TEXT NOT NULL,
                    content TEXT NOT NULL,
                    author_id TEXT NOT NULL,
                    author_name TEXT NOT NULL,
                    pinned INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    FOREIGN KEY (group_id) REFERENCES conversations(id) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_group_announcements_grp
                    ON group_announcements(group_id, pinned DESC, updated_at DESC);

                CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                    message_id UNINDEXED,
                    conversation_id UNINDEXED,
                    sender_name,
                    plain_text
                );

                INSERT OR IGNORE INTO schema_meta (key, value) VALUES ('version', '5');
                ",
            )?;
            ensure_column(conn, "local_identity", "bio", "TEXT NOT NULL DEFAULT ''")?;
            ensure_column(conn, "local_identity", "presence", "TEXT NOT NULL DEFAULT 'online'")?;
            ensure_column(conn, "conversations", "description", "TEXT NOT NULL DEFAULT ''")?;
            ensure_column(conn, "conversations", "avatar_blob", "TEXT")?;
            ensure_column(conn, "bots", "bio", "TEXT NOT NULL DEFAULT ''")?;
            ensure_column(conn, "bots", "avatar_blob", "TEXT")?;
            ensure_column(conn, "bots", "protocol_mode", "TEXT NOT NULL DEFAULT 'reverse_ws'")?;
            ensure_column(conn, "bots", "http_post_url", "TEXT")?;
            // Idempotent migration: promote legacy single `conversations.announcement` into `group_announcements`
            conn.execute(
                "INSERT INTO group_announcements (id, group_id, content, author_id, author_name, pinned, created_at, updated_at)
                 SELECT 'legacy-' || c.id, c.id, c.announcement, COALESCE(li.public_hex, 'system'), COALESCE(li.nickname, '群主'), 1, c.created_at, COALESCE(NULLIF(c.last_message_at, 0), c.created_at)
                 FROM conversations c
                 LEFT JOIN local_identity li ON li.singleton = 1
                 WHERE c.kind = 'group'
                   AND TRIM(c.announcement) != ''
                   AND NOT EXISTS (SELECT 1 FROM group_announcements ga WHERE ga.group_id = c.id)",
                [],
            )?;
            ensure_column(conn, "bots", "stream_enabled", "INTEGER NOT NULL DEFAULT 1")?;
            ensure_column(conn, "group_members", "avatar_blob", "TEXT")?;
            Ok(())
        })
    }

    pub fn load_or_create_identity(
        &self,
        default_nickname: &str,
    ) -> Result<(LocalKeypair, UserProfile), StorageError> {
        self.with_conn(|conn| {
            let existing = conn
                .query_row(
                    "SELECT public_hex, secret_hex, numeric_id, nickname, bio, presence, avatar_blob
                     FROM local_identity WHERE singleton = 1",
                    [],
                    |row| {
                        let public_hex: String = row.get(0)?;
                        let secret_hex: String = row.get(1)?;
                        let numeric_id: i64 = row.get(2)?;
                        let nickname: String = row.get(3)?;
                        let bio: String = row.get(4)?;
                        let presence_s: String = row.get(5)?;
                        let avatar_blob: Option<String> = row.get(6)?;
                        Ok((
                            LocalKeypair {
                                secret_hex,
                                public_hex: public_hex.clone(),
                            },
                            UserProfile {
                                id: public_hex,
                                numeric_id,
                                nickname,
                                bio,
                                presence: str_to_enum::<UserPresence>(&presence_s)
                                    .unwrap_or(UserPresence::Online),
                                avatar_blob,
                                kind: SenderKind::Human,
                                online: true,
                            },
                        ))
                    },
                )
                .optional()?;

            if let Some(pair) = existing {
                return Ok(pair);
            }

            let keypair = LocalKeypair::generate();
            let numeric_id = resolve_numeric_id_inner(conn, "user", &keypair.public_hex)?;
            let now = Utc::now().timestamp_millis();
            conn.execute(
                "INSERT INTO local_identity (singleton, public_hex, secret_hex, numeric_id, nickname, bio, presence, avatar_blob, created_at)
                 VALUES (1, ?1, ?2, ?3, ?4, '', 'online', NULL, ?5)",
                params![keypair.public_hex, keypair.secret_hex, numeric_id, default_nickname, now],
            )?;
            let profile = UserProfile {
                id: keypair.public_hex.clone(),
                numeric_id,
                nickname: default_nickname.to_string(),
                bio: String::new(),
                presence: UserPresence::Online,
                avatar_blob: None,
                kind: SenderKind::Human,
                online: true,
            };
            Ok((keypair, profile))
        })
    }

    pub fn update_profile(
        &self,
        nickname: &str,
        bio: &str,
        presence: UserPresence,
        avatar_blob: Option<&str>,
    ) -> Result<UserProfile, StorageError> {
        let presence_str = enum_to_str(&presence)?;
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE local_identity
                 SET nickname = ?1,
                     bio = ?2,
                     presence = ?3,
                     avatar_blob = CASE WHEN ?4 IS NULL THEN avatar_blob WHEN ?4 = '' THEN NULL ELSE ?4 END
                 WHERE singleton = 1",
                params![nickname, bio, presence_str, avatar_blob],
            )?;
            let profile = conn.query_row(
                "SELECT public_hex, numeric_id, nickname, bio, presence, avatar_blob FROM local_identity WHERE singleton = 1",
                [],
                |row| {
                    let presence_s: String = row.get(4)?;
                    Ok(UserProfile {
                        id: row.get(0)?,
                        numeric_id: row.get(1)?,
                        nickname: row.get(2)?,
                        bio: row.get(3)?,
                        presence: str_to_enum::<UserPresence>(&presence_s)
                            .unwrap_or(UserPresence::Online),
                        avatar_blob: row.get(5)?,
                        kind: SenderKind::Human,
                        online: true,
                    })
                },
            )?;
            Ok(profile)
        })
    }

    pub fn update_nickname(&self, nickname: &str) -> Result<UserProfile, StorageError> {
        let cur = self.load_or_create_identity(nickname)?.1;
        self.update_profile(nickname, &cur.bio, cur.presence, cur.avatar_blob.as_deref())
    }

    pub fn resolve_numeric_id(&self, namespace: &str, raw_id: &str) -> Result<i64, StorageError> {
        self.with_conn(|conn| resolve_numeric_id_inner(conn, namespace, raw_id))
    }

    pub fn resolve_raw_id_by_numeric(
        &self,
        namespace: &str,
        numeric_id: i64,
    ) -> Result<Option<String>, StorageError> {
        self.with_conn(|conn| {
            let raw = conn
                .query_row(
                    "SELECT raw_id FROM id_mappings WHERE namespace = ?1 AND numeric_id = ?2",
                    params![namespace, numeric_id],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(raw)
        })
    }

    pub fn upsert_conversation(&self, conv: &Conversation) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO conversations
                 (id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted, unread_count, has_mention, last_message_preview, last_message_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    description = excluded.description,
                    announcement = excluded.announcement,
                    avatar_blob = COALESCE(excluded.avatar_blob, conversations.avatar_blob),
                    group_mode = excluded.group_mode,
                    pinned = excluded.pinned,
                    muted = excluded.muted,
                    unread_count = excluded.unread_count,
                    has_mention = excluded.has_mention,
                    last_message_preview = excluded.last_message_preview,
                    last_message_at = excluded.last_message_at",
                params![
                    conv.id,
                    conv.numeric_id,
                    enum_to_str(&conv.kind)?,
                    conv.title,
                    conv.description,
                    conv.announcement,
                    conv.avatar_blob,
                    enum_to_str(&conv.group_mode)?,
                    conv.pinned as i32,
                    conv.muted as i32,
                    conv.unread_count,
                    conv.has_mention as i32,
                    conv.last_message_preview,
                    conv.last_message_at,
                    conv.created_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_conversation(&self, id: &str) -> Result<Option<Conversation>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                        unread_count, has_mention, last_message_preview, last_message_at, created_at
                 FROM conversations WHERE id = ?1",
                params![id],
                row_to_conversation,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn get_conversation_by_numeric_id(
        &self,
        numeric_id: i64,
    ) -> Result<Option<Conversation>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                        unread_count, has_mention, last_message_preview, last_message_at, created_at
                 FROM conversations WHERE numeric_id = ?1",
                params![numeric_id],
                row_to_conversation,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn list_conversations(&self) -> Result<Vec<Conversation>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                        unread_count, has_mention, last_message_preview, last_message_at, created_at
                 FROM conversations
                 ORDER BY pinned DESC, last_message_at DESC, created_at DESC",
            )?;
            let rows = stmt.query_map([], row_to_conversation)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn mark_conversation_read(&self, id: &str) -> Result<Option<Conversation>, StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE conversations SET unread_count = 0, has_mention = 0 WHERE id = ?1",
                params![id],
            )?;
            conn.query_row(
                "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                        unread_count, has_mention, last_message_preview, last_message_at, created_at
                 FROM conversations WHERE id = ?1",
                params![id],
                row_to_conversation,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn upsert_group_member(&self, member: &GroupMember) -> Result<(), StorageError> {
        let normalized_avatar = member.avatar_blob.as_deref().filter(|s| !s.is_empty());
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO group_members
                 (group_id, user_id, numeric_id, nickname, card, avatar_blob, kind, role, online)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(group_id, user_id) DO UPDATE SET
                    numeric_id = excluded.numeric_id,
                    nickname = excluded.nickname,
                    card = excluded.card,
                    avatar_blob = excluded.avatar_blob,
                    role = excluded.role,
                    online = excluded.online",
                params![
                    member.group_id,
                    member.user_id,
                    member.numeric_id,
                    member.nickname,
                    member.card,
                    normalized_avatar,
                    enum_to_str(&member.kind)?,
                    enum_to_str(&member.role)?,
                    member.online as i32,
                ],
            )?;
            Ok(())
        })
    }

    pub fn remove_group_member(&self, group_id: &str, user_id: &str) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM group_members WHERE group_id = ?1 AND user_id = ?2",
                params![group_id, user_id],
            )?;
            Ok(())
        })
    }

    pub fn list_group_members(&self, group_id: &str) -> Result<Vec<GroupMember>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT group_id, user_id, numeric_id, nickname, card, avatar_blob, kind, role, online
                 FROM group_members WHERE group_id = ?1
                 ORDER BY CASE role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END, nickname ASC",
            )?;
            let rows = stmt.query_map(params![group_id], row_to_group_member)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    /// Inserts a message idempotently by `message.id`.
    /// Returns `(inserted, assigned_numeric_id)`.
    pub fn insert_message(
        &self,
        msg: &ChatMessage,
        increment_unread: bool,
        mentions_me: bool,
    ) -> Result<(bool, i32), StorageError> {
        self.with_conn(|conn| {
            let existing: Option<i32> = conn
                .query_row(
                    "SELECT numeric_id FROM messages WHERE id = ?1",
                    params![msg.id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(num_id) = existing {
                return Ok((false, num_id));
            }

            let numeric_id = if msg.numeric_id > 0 {
                msg.numeric_id
            } else {
                conn.execute("INSERT INTO message_seq DEFAULT VALUES", [])?;
                (conn.last_insert_rowid() as i32).max(1)
            };

            let segments_json = serde_json::to_string(&msg.segments)?;
            let plain_text = MessageSegment::plain_preview(&msg.segments);

            conn.execute(
                "INSERT INTO messages
                 (id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name, sender_kind,
                  segments_json, plain_text, status, hop_count, origin_bot_id, timestamp, signature)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    msg.id,
                    numeric_id,
                    msg.conversation_id,
                    msg.sender_id,
                    msg.sender_numeric_id,
                    msg.sender_name,
                    enum_to_str(&msg.sender_kind)?,
                    segments_json,
                    plain_text,
                    enum_to_str(&msg.status)?,
                    msg.hop_count as i32,
                    msg.origin_bot_id,
                    msg.timestamp,
                    msg.signature,
                ],
            )?;

            conn.execute(
                "INSERT INTO messages_fts (message_id, conversation_id, sender_name, plain_text)
                 VALUES (?1, ?2, ?3, ?4)",
                params![msg.id, msg.conversation_id, msg.sender_name, plain_text],
            )?;

            let preview = if plain_text.is_empty() {
                "[消息]".to_string()
            } else {
                plain_text
            };
            let unread_delta = if increment_unread { 1 } else { 0 };
            let mention_flag = if mentions_me { 1 } else { 0 };

            conn.execute(
                "UPDATE conversations
                 SET last_message_preview = ?1,
                     last_message_at = MAX(last_message_at, ?2),
                     unread_count = unread_count + ?3,
                     has_mention = MAX(has_mention, ?4)
                 WHERE id = ?5",
                params![preview, msg.timestamp, unread_delta, mention_flag, msg.conversation_id],
            )?;

            Ok((true, numeric_id))
        })
    }

    pub fn update_message_status(
        &self,
        message_id: &str,
        status: MessageStatus,
    ) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE messages SET status = ?1 WHERE id = ?2",
                params![enum_to_str(&status)?, message_id],
            )?;
            Ok(())
        })
    }

    pub fn update_message_content(
        &self,
        message_id: &str,
        segments: &[MessageSegment],
        status: MessageStatus,
    ) -> Result<Option<ChatMessage>, StorageError> {
        let segments_json = serde_json::to_string(segments)?;
        let plain_text = MessageSegment::plain_preview(segments);
        let status_s = enum_to_str(&status)?;
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE messages SET segments_json = ?1, plain_text = ?2, status = ?3 WHERE id = ?4",
                params![segments_json, plain_text, status_s, message_id],
            )?;
            let updated = conn
                .query_row(
                    "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                            sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                     FROM messages WHERE id = ?1",
                    params![message_id],
                    row_to_message,
                )
                .optional()?;
            if let Some(ref msg) = updated {
                conn.execute(
                    "DELETE FROM messages_fts WHERE message_id = ?1",
                    params![msg.id],
                )?;
                conn.execute(
                    "INSERT INTO messages_fts (message_id, conversation_id, sender_name, plain_text)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![msg.id, msg.conversation_id, msg.sender_name, plain_text],
                )?;
                let preview = if plain_text.is_empty() {
                    "[消息]".to_string()
                } else {
                    plain_text.clone()
                };
                conn.execute(
                    "UPDATE conversations SET last_message_preview = ?1 WHERE id = ?2 AND last_message_at <= ?3",
                    params![preview, msg.conversation_id, msg.timestamp],
                )?;
            }
            Ok(updated)
        })
    }

    pub fn clear_conversation_messages(&self, conversation_id: &str) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM messages_fts WHERE conversation_id = ?1",
                params![conversation_id],
            )?;
            conn.execute(
                "DELETE FROM messages WHERE conversation_id = ?1",
                params![conversation_id],
            )?;
            conn.execute(
                "UPDATE conversations SET last_message_preview = '', unread_count = 0, has_mention = 0 WHERE id = ?1",
                params![conversation_id],
            )?;
            Ok(())
        })
    }

    pub fn delete_conversation(&self, conversation_id: &str) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM messages_fts WHERE conversation_id = ?1",
                params![conversation_id],
            )?;
            conn.execute(
                "DELETE FROM conversations WHERE id = ?1",
                params![conversation_id],
            )?;
            Ok(())
        })
    }

    pub fn get_message(&self, message_id: &str) -> Result<Option<ChatMessage>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                 FROM messages WHERE id = ?1",
                params![message_id],
                row_to_message,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn get_message_by_numeric_id(
        &self,
        numeric_id: i32,
    ) -> Result<Option<ChatMessage>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                 FROM messages WHERE numeric_id = ?1",
                params![numeric_id],
                row_to_message,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn list_messages(
        &self,
        conversation_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                 FROM messages
                 WHERE conversation_id = ?1
                 ORDER BY timestamp DESC, numeric_id DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![conversation_id, limit as i64], row_to_message)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            out.reverse();
            Ok(out)
        })
    }

    pub fn list_messages_before(
        &self,
        conversation_id: &str,
        before_timestamp: i64,
        before_numeric_id: i32,
        limit: usize,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                 FROM messages
                 WHERE conversation_id = ?1
                   AND (timestamp < ?2 OR (timestamp = ?2 AND numeric_id < ?3))
                 ORDER BY timestamp DESC, numeric_id DESC
                 LIMIT ?4",
            )?;
            let rows = stmt.query_map(
                params![
                    conversation_id,
                    before_timestamp,
                    before_numeric_id,
                    limit as i64
                ],
                row_to_message,
            )?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            out.reverse();
            Ok(out)
        })
    }

    pub fn list_messages_before_numeric_id(
        &self,
        conversation_id: &str,
        before_numeric_id: Option<i32>,
        limit: usize,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        let limit = limit.clamp(1, 200) as i64;
        self.with_conn(|conn| {
            let mut out = Vec::new();
            if let Some(seq) = before_numeric_id.filter(|&s| s > 0) {
                let mut stmt = conn.prepare(
                    "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                            sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                     FROM messages
                     WHERE conversation_id = ?1 AND numeric_id < ?2
                     ORDER BY numeric_id DESC
                     LIMIT ?3",
                )?;
                let rows = stmt.query_map(params![conversation_id, seq, limit], row_to_message)?;
                for item in rows {
                    out.push(item?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                            sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                     FROM messages
                     WHERE conversation_id = ?1
                     ORDER BY numeric_id DESC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![conversation_id, limit], row_to_message)?;
                for item in rows {
                    out.push(item?);
                }
            }
            out.reverse();
            Ok(out)
        })
    }

    pub fn list_group_ids_for_member(&self, user_id: &str) -> Result<Vec<String>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT group_id FROM group_members WHERE user_id = ?1",
            )?;
            let rows = stmt.query_map(params![user_id], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn find_actor_display_by_numeric_id(
        &self,
        numeric_id: i64,
    ) -> Result<Option<(String, String)>, StorageError> {
        self.with_conn(|conn| {
            if let Some(pair) = conn
                .query_row(
                    "SELECT id, name FROM bots WHERE numeric_id = ?1 LIMIT 1",
                    params![numeric_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?
            {
                return Ok(Some(pair));
            }
            if let Some(pair) = conn
                .query_row(
                    "SELECT user_id, nickname FROM group_members WHERE numeric_id = ?1 LIMIT 1",
                    params![numeric_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?
            {
                return Ok(Some(pair));
            }
            if let Some(pair) = conn
                .query_row(
                    "SELECT public_hex, nickname FROM local_identity WHERE numeric_id = ?1 LIMIT 1",
                    params![numeric_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?
            {
                return Ok(Some(pair));
            }
            Ok(None)
        })
    }

    pub fn list_reactions_for_message(
        &self,
        message_id: &str,
    ) -> Result<Vec<MessageReaction>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT message_id, user_id, emoji, timestamp
                 FROM message_reactions WHERE message_id = ?1 ORDER BY timestamp ASC",
            )?;
            let rows = stmt.query_map(params![message_id], |row| {
                Ok(MessageReaction {
                    message_id: row.get(0)?,
                    user_id: row.get(1)?,
                    emoji: row.get(2)?,
                    timestamp: row.get(3)?,
                })
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn set_essence_message(
        &self,
        group_id: &str,
        message_id: &str,
        operator_id: &str,
        add: bool,
    ) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            if add {
                let now = Utc::now().timestamp_millis();
                conn.execute(
                    "INSERT OR REPLACE INTO essence_messages (group_id, message_id, operator_id, created_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![group_id, message_id, operator_id, now],
                )?;
            } else {
                conn.execute(
                    "DELETE FROM essence_messages WHERE group_id = ?1 AND message_id = ?2",
                    params![group_id, message_id],
                )?;
            }
            Ok(())
        })
    }

    pub fn list_essence_messages(
        &self,
        group_id: &str,
    ) -> Result<Vec<(ChatMessage, String, i64)>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT m.id, m.numeric_id, m.conversation_id, m.sender_id, m.sender_numeric_id, m.sender_name,
                        m.sender_kind, m.segments_json, m.status, m.hop_count, m.origin_bot_id, m.timestamp, m.signature,
                        e.operator_id, e.created_at
                 FROM essence_messages e
                 JOIN messages m ON m.id = e.message_id
                 WHERE e.group_id = ?1
                 ORDER BY e.created_at DESC",
            )?;
            let rows = stmt.query_map(params![group_id], |row| {
                let msg = row_to_message(row)?;
                let op: String = row.get(13)?;
                let ts: i64 = row.get(14)?;
                Ok((msg, op, ts))
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn list_essence_message_ids(&self, group_id: &str) -> Result<Vec<String>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT message_id FROM essence_messages WHERE group_id = ?1 ORDER BY created_at DESC",
            )?;
            let rows = stmt.query_map(params![group_id], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn is_group_whole_banned(&self, group_id: &str) -> Result<bool, StorageError> {
        let now_ms = Utc::now().timestamp_millis();
        Ok(self
            .get_moderation(group_id, "__all__")?
            .map(|m| m.muted_until > now_ms)
            .unwrap_or(false))
    }

    pub fn list_group_announcements(
        &self,
        group_id: &str,
    ) -> Result<Vec<GroupAnnouncement>, StorageError> {
        self.with_conn(|conn| query_group_announcements_inner(conn, group_id))
    }

    pub fn create_group_announcement(
        &self,
        ann: &GroupAnnouncement,
    ) -> Result<(Vec<GroupAnnouncement>, Option<Conversation>), StorageError> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            if ann.pinned {
                tx.execute(
                    "UPDATE group_announcements SET pinned = 0 WHERE group_id = ?1",
                    params![ann.group_id],
                )?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO group_announcements
                 (id, group_id, content, author_id, author_name, pinned, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    ann.id,
                    ann.group_id,
                    ann.content,
                    ann.author_id,
                    ann.author_name,
                    ann.pinned as i32,
                    ann.created_at,
                    ann.updated_at,
                ],
            )?;
            let conv = sync_conversation_announcement_summary(&tx, &ann.group_id)?;
            let list = query_group_announcements_inner(&tx, &ann.group_id)?;
            tx.commit()?;
            Ok((list, conv))
        })
    }

    pub fn update_group_announcement(
        &self,
        group_id: &str,
        announcement_id: &str,
        content: &str,
    ) -> Result<(Vec<GroupAnnouncement>, Option<Conversation>), StorageError> {
        let now = Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "UPDATE group_announcements SET content = ?1, updated_at = ?2 WHERE group_id = ?3 AND id = ?4",
                params![content, now, group_id, announcement_id],
            )?;
            let conv = sync_conversation_announcement_summary(&tx, group_id)?;
            let list = query_group_announcements_inner(&tx, group_id)?;
            tx.commit()?;
            Ok((list, conv))
        })
    }

    pub fn pin_group_announcement(
        &self,
        group_id: &str,
        announcement_id: &str,
        pinned: bool,
    ) -> Result<(Vec<GroupAnnouncement>, Option<Conversation>), StorageError> {
        let now = Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            if pinned {
                tx.execute(
                    "UPDATE group_announcements SET pinned = 0 WHERE group_id = ?1",
                    params![group_id],
                )?;
            }
            tx.execute(
                "UPDATE group_announcements SET pinned = ?1, updated_at = ?2 WHERE group_id = ?3 AND id = ?4",
                params![pinned as i32, now, group_id, announcement_id],
            )?;
            let conv = sync_conversation_announcement_summary(&tx, group_id)?;
            let list = query_group_announcements_inner(&tx, group_id)?;
            tx.commit()?;
            Ok((list, conv))
        })
    }

    pub fn delete_group_announcement(
        &self,
        group_id: &str,
        announcement_id: &str,
    ) -> Result<(Vec<GroupAnnouncement>, Option<Conversation>), StorageError> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "DELETE FROM group_announcements WHERE group_id = ?1 AND id = ?2",
                params![group_id, announcement_id],
            )?;
            let conv = sync_conversation_announcement_summary(&tx, group_id)?;
            let list = query_group_announcements_inner(&tx, group_id)?;
            tx.commit()?;
            Ok((list, conv))
        })
    }

    pub fn upsert_bot(&self, bot: &BotConfig) -> Result<(), StorageError> {
        let normalized_avatar = bot
            .avatar_blob
            .as_deref()
            .filter(|s| !s.is_empty());
        let normalized_post_url = bot
            .http_post_url
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bots
                 (id, numeric_id, name, bio, avatar_blob, protocol_mode, ws_url, http_post_url, access_token, enabled, stream_enabled, heartbeat_interval_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                    numeric_id = excluded.numeric_id,
                    name = excluded.name,
                    bio = excluded.bio,
                    avatar_blob = excluded.avatar_blob,
                    protocol_mode = excluded.protocol_mode,
                    ws_url = excluded.ws_url,
                    http_post_url = excluded.http_post_url,
                    access_token = excluded.access_token,
                    enabled = excluded.enabled,
                    stream_enabled = excluded.stream_enabled,
                    heartbeat_interval_ms = excluded.heartbeat_interval_ms",
                params![
                    bot.id,
                    bot.numeric_id,
                    bot.name,
                    bot.bio,
                    normalized_avatar,
                    enum_to_str(&bot.protocol_mode)?,
                    bot.ws_url,
                    normalized_post_url,
                    bot.access_token,
                    bot.enabled as i32,
                    bot.stream_enabled as i32,
                    bot.heartbeat_interval_ms as i64,
                ],
            )?;
            Ok(())
        })
    }

    pub fn delete_bot(&self, bot_id: &str) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute("DELETE FROM bots WHERE id = ?1", params![bot_id])?;
            conn.execute("DELETE FROM group_members WHERE user_id = ?1", params![bot_id])?;
            Ok(())
        })
    }

    pub fn get_bot(&self, bot_id: &str) -> Result<Option<BotConfig>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, numeric_id, name, bio, avatar_blob, protocol_mode, ws_url, http_post_url, access_token,
                        enabled, stream_enabled, heartbeat_interval_ms
                 FROM bots WHERE id = ?1",
                params![bot_id],
                row_to_bot,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn list_bots(&self) -> Result<Vec<BotConfig>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, numeric_id, name, bio, avatar_blob, protocol_mode, ws_url, http_post_url, access_token,
                        enabled, stream_enabled, heartbeat_interval_ms
                 FROM bots ORDER BY name ASC",
            )?;
            let rows = stmt.query_map([], row_to_bot)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    /// Atomically synchronizes an actor's (Human or Bot) canonical profile across
    /// `id_mappings`, `group_members`, historical `messages` + `messages_fts`, and DM `conversations`.
    pub fn sync_actor_profile(
        &self,
        sync: &ActorProfileSync,
    ) -> Result<ActorSyncReport, StorageError> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;

            let affected_group_ids: Vec<String> = {
                let mut stmt =
                    tx.prepare("SELECT group_id FROM group_members WHERE user_id = ?1")?;
                let rows = stmt.query_map(params![sync.actor_id], |row| row.get::<_, String>(0))?;
                let mut out = Vec::new();
                for g in rows {
                    out.push(g?);
                }
                out
            };

            // 1. Sync `id_mappings` & `group_members.numeric_id` if numeric_id is provided and non-conflicting.
            if let Some(num) = sync.numeric_id.filter(|&n| n > 0) {
                let conflict: Option<String> = tx
                    .query_row(
                        "SELECT raw_id FROM id_mappings WHERE namespace = 'user' AND numeric_id = ?1 AND raw_id != ?2",
                        params![num, sync.actor_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                if conflict.is_none() {
                    tx.execute(
                        "INSERT INTO id_mappings (namespace, raw_id, numeric_id)
                         VALUES ('user', ?1, ?2)
                         ON CONFLICT(namespace, raw_id) DO UPDATE SET numeric_id = excluded.numeric_id",
                        params![sync.actor_id, num],
                    )?;
                }
                tx.execute(
                    "UPDATE group_members SET numeric_id = ?1 WHERE user_id = ?2",
                    params![num, sync.actor_id],
                )?;
            }

            // 2. Sync `group_members` nickname, default card, and avatar_blob.
            let prev_name = sync.previous_name.as_deref();
            match &sync.avatar {
                AvatarPatch::Keep => {
                    tx.execute(
                        "UPDATE group_members
                         SET nickname = ?1,
                             card = CASE
                                 WHEN card = '' OR card = nickname OR (?2 IS NOT NULL AND card = ?2)
                                 THEN ?1
                                 ELSE card
                             END
                         WHERE user_id = ?3",
                        params![sync.display_name, prev_name, sync.actor_id],
                    )?;
                }
                AvatarPatch::Clear => {
                    tx.execute(
                        "UPDATE group_members
                         SET nickname = ?1,
                             card = CASE
                                 WHEN card = '' OR card = nickname OR (?2 IS NOT NULL AND card = ?2)
                                 THEN ?1
                                 ELSE card
                             END,
                             avatar_blob = NULL
                         WHERE user_id = ?3",
                        params![sync.display_name, prev_name, sync.actor_id],
                    )?;
                }
                AvatarPatch::Set(hash) => {
                    tx.execute(
                        "UPDATE group_members
                         SET nickname = ?1,
                             card = CASE
                                 WHEN card = '' OR card = nickname OR (?2 IS NOT NULL AND card = ?2)
                                 THEN ?1
                                 ELSE card
                             END,
                             avatar_blob = ?3
                         WHERE user_id = ?4",
                        params![sync.display_name, prev_name, hash, sync.actor_id],
                    )?;
                }
            }

            // 3. Sync historical `messages.sender_name` (+ `sender_numeric_id`) and `messages_fts`.
            if let Some(num) = sync.numeric_id.filter(|&n| n > 0) {
                tx.execute(
                    "UPDATE messages SET sender_name = ?1, sender_numeric_id = ?2 WHERE sender_id = ?3",
                    params![sync.display_name, num, sync.actor_id],
                )?;
            } else {
                tx.execute(
                    "UPDATE messages SET sender_name = ?1 WHERE sender_id = ?2",
                    params![sync.display_name, sync.actor_id],
                )?;
            }
            tx.execute(
                "DELETE FROM messages_fts WHERE message_id IN (SELECT id FROM messages WHERE sender_id = ?1)",
                params![sync.actor_id],
            )?;
            tx.execute(
                "INSERT INTO messages_fts (message_id, conversation_id, sender_name, plain_text)
                 SELECT id, conversation_id, sender_name, plain_text FROM messages WHERE sender_id = ?1",
                params![sync.actor_id],
            )?;

            // 4. For Bots, sync their private DM conversation (`dm:{bot.id}`).
            let mut updated_dm_conversation = None;
            if sync.kind == SenderKind::Bot {
                let dm_id = format!("dm:{}", sync.actor_id);
                let exists: bool = tx
                    .query_row(
                        "SELECT 1 FROM conversations WHERE id = ?1",
                        params![dm_id],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();

                if exists {
                    if let Some(num) = sync.numeric_id.filter(|&n| n > 0) {
                        let num_conflict: Option<String> = tx
                            .query_row(
                                "SELECT id FROM conversations WHERE numeric_id = ?1 AND id != ?2",
                                params![num, dm_id],
                                |row| row.get(0),
                            )
                            .optional()?;
                        if num_conflict.is_none() {
                            tx.execute(
                                "UPDATE conversations SET numeric_id = ?1 WHERE id = ?2",
                                params![num, dm_id],
                            )?;
                        }
                    }

                    let bio_opt = sync.bio.as_deref();
                    match &sync.avatar {
                        AvatarPatch::Keep => {
                            tx.execute(
                                "UPDATE conversations
                                 SET title = ?1,
                                     description = COALESCE(?2, description)
                                 WHERE id = ?3",
                                params![sync.display_name, bio_opt, dm_id],
                            )?;
                        }
                        AvatarPatch::Clear => {
                            tx.execute(
                                "UPDATE conversations
                                 SET title = ?1,
                                     description = COALESCE(?2, description),
                                     avatar_blob = NULL
                                 WHERE id = ?3",
                                params![sync.display_name, bio_opt, dm_id],
                            )?;
                        }
                        AvatarPatch::Set(hash) => {
                            tx.execute(
                                "UPDATE conversations
                                 SET title = ?1,
                                     description = COALESCE(?2, description),
                                     avatar_blob = ?3
                                 WHERE id = ?4",
                                params![sync.display_name, bio_opt, hash, dm_id],
                            )?;
                        }
                    }

                    updated_dm_conversation = tx
                        .query_row(
                            "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                                    unread_count, has_mention, last_message_preview, last_message_at, created_at
                             FROM conversations WHERE id = ?1",
                            params![dm_id],
                            row_to_conversation,
                        )
                        .optional()?;
                }
            }

            tx.commit()?;
            Ok(ActorSyncReport {
                affected_group_ids,
                updated_dm_conversation,
            })
        })
    }

    pub fn put_blob_bytes(
        &self,
        bytes: &[u8],
        filename: Option<String>,
        mime: Option<String>,
    ) -> Result<BlobMeta, StorageError> {
        let meta = self.blobs.put_bytes(bytes, filename, mime)?;
        let now = Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO blobs (hash, filename, mime, size, created_at, last_accessed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                 ON CONFLICT(hash) DO UPDATE SET last_accessed_at = excluded.last_accessed_at",
                params![meta.hash, meta.filename, meta.mime, meta.size as i64, now],
            )?;
            Ok(())
        })?;
        Ok(meta)
    }

    pub fn put_blob_file(&self, path: impl AsRef<Path>) -> Result<BlobMeta, StorageError> {
        let meta = self.blobs.put_file(path)?;
        let now = Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO blobs (hash, filename, mime, size, created_at, last_accessed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                 ON CONFLICT(hash) DO UPDATE SET last_accessed_at = excluded.last_accessed_at",
                params![meta.hash, meta.filename, meta.mime, meta.size as i64, now],
            )?;
            Ok(())
        })?;
        Ok(meta)
    }

    pub fn get_blob_meta(&self, hash: &str) -> Result<Option<BlobMeta>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT hash, filename, mime, size FROM blobs WHERE hash = ?1",
                params![hash],
                |row| {
                    Ok(BlobMeta {
                        hash: row.get(0)?,
                        filename: row.get(1)?,
                        mime: row.get(2)?,
                        size: row.get::<_, i64>(3)? as u64,
                    })
                },
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn get_blob_bytes(&self, hash: &str) -> Result<Vec<u8>, StorageError> {
        let now = Utc::now().timestamp_millis();
        let _ = self.with_conn(|conn| {
            conn.execute(
                "UPDATE blobs SET last_accessed_at = ?1 WHERE hash = ?2",
                params![now, hash],
            )?;
            Ok(())
        });
        Ok(self.blobs.get_bytes(hash)?)
    }

    pub fn has_blob(&self, hash: &str) -> bool {
        self.blobs
            .blob_path(hash)
            .map(|p| p.is_file())
            .unwrap_or(false)
    }

    pub fn list_messages_since(
        &self,
        conversation_id: &str,
        since_timestamp: i64,
        limit: usize,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                 FROM messages
                 WHERE conversation_id = ?1 AND timestamp >= ?2
                 ORDER BY timestamp ASC, numeric_id ASC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![conversation_id, since_timestamp, limit as i64],
                row_to_message,
            )?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn upsert_group_p2p_meta(&self, meta: &GroupP2pMeta) -> Result<(), StorageError> {
        let peers_json = serde_json::to_string(&meta.bootstrap_peers)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO group_p2p_meta (group_id, topic_hex, bootstrap_peers_json, latest_ticket)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(group_id) DO UPDATE SET
                    topic_hex = excluded.topic_hex,
                    bootstrap_peers_json = excluded.bootstrap_peers_json,
                    latest_ticket = excluded.latest_ticket",
                params![meta.group_id, meta.topic_hex, peers_json, meta.latest_ticket],
            )?;
            Ok(())
        })
    }

    pub fn get_group_p2p_meta(&self, group_id: &str) -> Result<Option<GroupP2pMeta>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT group_id, topic_hex, bootstrap_peers_json, latest_ticket
                 FROM group_p2p_meta WHERE group_id = ?1",
                params![group_id],
                row_to_p2p_meta,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn list_group_p2p_metas(&self) -> Result<Vec<GroupP2pMeta>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT group_id, topic_hex, bootstrap_peers_json, latest_ticket FROM group_p2p_meta",
            )?;
            let rows = stmt.query_map([], row_to_p2p_meta)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn add_group_bootstrap_peer(
        &self,
        group_id: &str,
        peer_addr: &str,
    ) -> Result<(), StorageError> {
        if let Some(mut meta) = self.get_group_p2p_meta(group_id)? {
            if !meta.bootstrap_peers.iter().any(|p| p == peer_addr) {
                meta.bootstrap_peers.push(peer_addr.to_string());
                if meta.bootstrap_peers.len() > 16 {
                    let excess = meta.bootstrap_peers.len() - 16;
                    meta.bootstrap_peers.drain(0..excess);
                }
                self.upsert_group_p2p_meta(&meta)?;
            }
        }
        Ok(())
    }

    pub fn replace_identity(&self, backup: &IdentityBackup) -> Result<UserProfile, StorageError> {
        self.with_conn(|conn| {
            let numeric_id = resolve_numeric_id_inner(conn, "user", &backup.keypair.public_hex)?;
            let now = Utc::now().timestamp_millis();
            conn.execute(
                "INSERT INTO local_identity (singleton, public_hex, secret_hex, numeric_id, nickname, bio, presence, avatar_blob, created_at)
                 VALUES (1, ?1, ?2, ?3, ?4, '', 'online', NULL, ?5)
                 ON CONFLICT(singleton) DO UPDATE SET
                    public_hex = excluded.public_hex,
                    secret_hex = excluded.secret_hex,
                    numeric_id = excluded.numeric_id,
                    nickname = excluded.nickname",
                params![
                    backup.keypair.public_hex,
                    backup.keypair.secret_hex,
                    numeric_id,
                    backup.nickname,
                    now
                ],
            )?;
            Ok(UserProfile {
                id: backup.keypair.public_hex.clone(),
                numeric_id,
                nickname: backup.nickname.clone(),
                bio: String::new(),
                presence: UserPresence::Online,
                avatar_blob: None,
                kind: SenderKind::Human,
                online: true,
            })
        })
    }

    pub fn set_conversation_flags(
        &self,
        conv_id: &str,
        pinned: Option<bool>,
        muted: Option<bool>,
    ) -> Result<Option<Conversation>, StorageError> {
        self.with_conn(|conn| {
            if let Some(p) = pinned {
                conn.execute(
                    "UPDATE conversations SET pinned = ?1 WHERE id = ?2",
                    params![p as i32, conv_id],
                )?;
            }
            if let Some(m) = muted {
                conn.execute(
                    "UPDATE conversations SET muted = ?1 WHERE id = ?2",
                    params![m as i32, conv_id],
                )?;
            }
            conn.query_row(
                "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                        unread_count, has_mention, last_message_preview, last_message_at, created_at
                 FROM conversations WHERE id = ?1",
                params![conv_id],
                row_to_conversation,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn update_group_info(
        &self,
        group_id: &str,
        title: Option<&str>,
        description: Option<&str>,
        announcement: Option<&str>,
        avatar_blob: Option<&str>,
    ) -> Result<Option<Conversation>, StorageError> {
        self.with_conn(|conn| {
            if let Some(t) = title {
                conn.execute(
                    "UPDATE conversations SET title = ?1 WHERE id = ?2",
                    params![t, group_id],
                )?;
            }
            if let Some(d) = description {
                conn.execute(
                    "UPDATE conversations SET description = ?1 WHERE id = ?2",
                    params![d, group_id],
                )?;
            }
            if let Some(a) = announcement {
                conn.execute(
                    "UPDATE conversations SET announcement = ?1 WHERE id = ?2",
                    params![a, group_id],
                )?;
            }
            if let Some(av) = avatar_blob {
                let val: Option<&str> = if av.is_empty() { None } else { Some(av) };
                conn.execute(
                    "UPDATE conversations SET avatar_blob = ?1 WHERE id = ?2",
                    params![val, group_id],
                )?;
            }
            conn.query_row(
                "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                        unread_count, has_mention, last_message_preview, last_message_at, created_at
                 FROM conversations WHERE id = ?1",
                params![group_id],
                row_to_conversation,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn delete_message_local(&self, message_id: &str) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute("DELETE FROM messages_fts WHERE message_id = ?1", params![message_id])?;
            conn.execute("DELETE FROM messages WHERE id = ?1", params![message_id])?;
            Ok(())
        })
    }

    /// Searches messages via SQLite FTS5, with automatic substring fallback for CJK queries.
    pub fn search_messages(
        &self,
        query: &str,
        conversation_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let capped = limit.clamp(1, 200) as i64;
        self.with_conn(|conn| {
            let escaped_fts = format!("\"{}\"", trimmed.replace('"', "\"\""));
            let mut results = Vec::new();
            let fts_res: rusqlite::Result<Vec<ChatMessage>> = if let Some(cid) = conversation_id {
                let mut stmt = conn.prepare(
                    "SELECT m.id, m.numeric_id, m.conversation_id, m.sender_id, m.sender_numeric_id, m.sender_name,
                            m.sender_kind, m.segments_json, m.status, m.hop_count, m.origin_bot_id, m.timestamp, m.signature
                     FROM messages_fts f
                     JOIN messages m ON m.id = f.message_id
                     WHERE messages_fts MATCH ?1 AND m.conversation_id = ?2
                     ORDER BY m.timestamp DESC LIMIT ?3",
                )?;
                let rows = stmt.query_map(params![escaped_fts, cid, capped], row_to_message)?;
                rows.collect()
            } else {
                let mut stmt = conn.prepare(
                    "SELECT m.id, m.numeric_id, m.conversation_id, m.sender_id, m.sender_numeric_id, m.sender_name,
                            m.sender_kind, m.segments_json, m.status, m.hop_count, m.origin_bot_id, m.timestamp, m.signature
                     FROM messages_fts f
                     JOIN messages m ON m.id = f.message_id
                     WHERE messages_fts MATCH ?1
                     ORDER BY m.timestamp DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![escaped_fts, capped], row_to_message)?;
                rows.collect()
            };

            if let Ok(list) = fts_res {
                results = list;
            }

            // Fallback for CJK substrings not segmented by unicode61 whitespace tokenizer.
            if results.is_empty() {
                let like_pattern = format!("%{trimmed}%");
                if let Some(cid) = conversation_id {
                    let mut stmt = conn.prepare(
                        "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                                sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                         FROM messages
                         WHERE conversation_id = ?1 AND (plain_text LIKE ?2 OR sender_name LIKE ?2)
                         ORDER BY timestamp DESC LIMIT ?3",
                    )?;
                    let rows = stmt.query_map(params![cid, like_pattern, capped], row_to_message)?;
                    for item in rows {
                        results.push(item?);
                    }
                } else {
                    let mut stmt = conn.prepare(
                        "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                                sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature
                         FROM messages
                         WHERE plain_text LIKE ?1 OR sender_name LIKE ?1
                         ORDER BY timestamp DESC LIMIT ?2",
                    )?;
                    let rows = stmt.query_map(params![like_pattern, capped], row_to_message)?;
                    for item in rows {
                        results.push(item?);
                    }
                }
            }
            Ok(results)
        })
    }

    pub fn set_reaction(
        &self,
        message_id: &str,
        user_id: &str,
        emoji: &str,
        add: Option<bool>,
    ) -> Result<(bool, Vec<MessageReaction>), StorageError> {
        self.with_conn(|conn| {
            let exists: bool = conn
                .query_row(
                    "SELECT 1 FROM message_reactions WHERE message_id = ?1 AND user_id = ?2 AND emoji = ?3",
                    params![message_id, user_id, emoji],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();

            let should_add = add.unwrap_or(!exists);
            if should_add {
                let now = Utc::now().timestamp_millis();
                conn.execute(
                    "INSERT OR REPLACE INTO message_reactions (message_id, user_id, emoji, timestamp)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![message_id, user_id, emoji, now],
                )?;
            } else {
                conn.execute(
                    "DELETE FROM message_reactions WHERE message_id = ?1 AND user_id = ?2 AND emoji = ?3",
                    params![message_id, user_id, emoji],
                )?;
            }

            let mut stmt = conn.prepare(
                "SELECT message_id, user_id, emoji, timestamp
                 FROM message_reactions WHERE message_id = ?1 ORDER BY timestamp ASC",
            )?;
            let rows = stmt.query_map(params![message_id], |row| {
                Ok(MessageReaction {
                    message_id: row.get(0)?,
                    user_id: row.get(1)?,
                    emoji: row.get(2)?,
                    timestamp: row.get(3)?,
                })
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok((should_add, out))
        })
    }

    pub fn list_reactions_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<HashMap<String, Vec<MessageReaction>>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT r.message_id, r.user_id, r.emoji, r.timestamp
                 FROM message_reactions r
                 JOIN messages m ON m.id = r.message_id
                 WHERE m.conversation_id = ?1
                 ORDER BY r.timestamp ASC",
            )?;
            let rows = stmt.query_map(params![conversation_id], |row| {
                Ok(MessageReaction {
                    message_id: row.get(0)?,
                    user_id: row.get(1)?,
                    emoji: row.get(2)?,
                    timestamp: row.get(3)?,
                })
            })?;
            let mut map: HashMap<String, Vec<MessageReaction>> = HashMap::new();
            for item in rows {
                let r = item?;
                map.entry(r.message_id.clone()).or_default().push(r);
            }
            Ok(map)
        })
    }

    pub fn upsert_moderation(&self, state: &GroupModerationState) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO group_moderation (group_id, user_id, muted_until, kicked)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(group_id, user_id) DO UPDATE SET
                    muted_until = excluded.muted_until,
                    kicked = excluded.kicked",
                params![
                    state.group_id,
                    state.user_id,
                    state.muted_until,
                    state.kicked as i32
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_moderation(
        &self,
        group_id: &str,
        user_id: &str,
    ) -> Result<Option<GroupModerationState>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT group_id, user_id, muted_until, kicked
                 FROM group_moderation WHERE group_id = ?1 AND user_id = ?2",
                params![group_id, user_id],
                |row| {
                    Ok(GroupModerationState {
                        group_id: row.get(0)?,
                        user_id: row.get(1)?,
                        muted_until: row.get(2)?,
                        kicked: row.get::<_, i32>(3)? != 0,
                    })
                },
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    /// Evicts oldest-accessed cached blobs from disk and SQLite until total size <= `max_total_bytes`.
    pub fn prune_blobs_lru(&self, max_total_bytes: u64) -> Result<usize, StorageError> {
        let to_delete: Vec<String> = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT hash, size FROM blobs ORDER BY last_accessed_at ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })?;
            let mut entries = Vec::new();
            let mut total: u64 = 0;
            for item in rows {
                let (h, sz) = item?;
                total = total.saturating_add(sz);
                entries.push((h, sz));
            }
            let mut evict = Vec::new();
            for (h, sz) in entries {
                if total <= max_total_bytes {
                    break;
                }
                total = total.saturating_sub(sz);
                evict.push(h);
            }
            for h in &evict {
                conn.execute("DELETE FROM blobs WHERE hash = ?1", params![h])?;
            }
            Ok(evict)
        })?;

        for h in &to_delete {
            if let Ok(path) = self.blobs.blob_path(h) {
                let _ = std::fs::remove_file(path);
            }
        }
        Ok(to_delete.len())
    }

    pub fn total_blob_bytes(&self) -> Result<u64, StorageError> {
        self.with_conn(|conn| {
            let sum: i64 = conn.query_row(
                "SELECT COALESCE(SUM(size), 0) FROM blobs",
                [],
                |row| row.get(0),
            )?;
            Ok(sum.max(0) as u64)
        })
    }

    pub fn load_settings(&self) -> Result<AppSettings, StorageError> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT settings_json FROM app_settings WHERE singleton = 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            match raw {
                Some(json_str) => Ok(serde_json::from_str(&json_str).unwrap_or_default()),
                None => Ok(AppSettings::default()),
            }
        })
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), StorageError> {
        let json_str = serde_json::to_string(settings)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO app_settings (singleton, settings_json) VALUES (1, ?1)
                 ON CONFLICT(singleton) DO UPDATE SET settings_json = excluded.settings_json",
                params![json_str],
            )?;
            Ok(())
        })
    }
}

fn ensure_column(
    conn: &Connection,
    table: &str,
    column: &str,
    ddl_type: &str,
) -> Result<(), StorageError> {
    let pragma = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&pragma)?;
    let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for c in cols {
        if c? == column {
            return Ok(());
        }
    }
    let alter = format!("ALTER TABLE {table} ADD COLUMN {column} {ddl_type}");
    conn.execute(&alter, [])?;
    Ok(())
}

fn resolve_numeric_id_inner(
    conn: &Connection,
    namespace: &str,
    raw_id: &str,
) -> Result<i64, StorageError> {
    let existing: Option<i64> = conn
        .query_row(
            "SELECT numeric_id FROM id_mappings WHERE namespace = ?1 AND raw_id = ?2",
            params![namespace, raw_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }

    let mut candidate = deterministic_numeric_id(namespace, raw_id);
    loop {
        let collision: Option<String> = conn
            .query_row(
                "SELECT raw_id FROM id_mappings WHERE namespace = ?1 AND numeric_id = ?2",
                params![namespace, candidate],
                |row| row.get(0),
            )
            .optional()?;
        if collision.is_none() {
            conn.execute(
                "INSERT INTO id_mappings (namespace, raw_id, numeric_id) VALUES (?1, ?2, ?3)",
                params![namespace, raw_id, candidate],
            )?;
            return Ok(candidate);
        }
        candidate += 1;
    }
}

fn enum_to_str<T: serde::Serialize>(val: &T) -> Result<String, StorageError> {
    let s = serde_json::to_string(val)?;
    Ok(s.trim_matches('"').to_string())
}

fn str_to_enum<T: serde::de::DeserializeOwned>(raw: &str) -> rusqlite::Result<T> {
    let quoted = format!("\"{raw}\"");
    serde_json::from_str(&quoted).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn row_to_conversation(row: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
    let kind_s: String = row.get(2)?;
    let mode_s: String = row.get(7)?;
    Ok(Conversation {
        id: row.get(0)?,
        numeric_id: row.get(1)?,
        kind: str_to_enum::<ConversationKind>(&kind_s)?,
        title: row.get(3)?,
        description: row.get(4)?,
        announcement: row.get(5)?,
        avatar_blob: row.get(6)?,
        group_mode: str_to_enum::<GroupMode>(&mode_s)?,
        pinned: row.get::<_, i32>(8)? != 0,
        muted: row.get::<_, i32>(9)? != 0,
        unread_count: row.get::<_, u32>(10)?,
        has_mention: row.get::<_, i32>(11)? != 0,
        last_message_preview: row.get(12)?,
        last_message_at: row.get(13)?,
        created_at: row.get(14)?,
    })
}

fn row_to_group_member(row: &rusqlite::Row<'_>) -> rusqlite::Result<GroupMember> {
    let kind_s: String = row.get(6)?;
    let role_s: String = row.get(7)?;
    Ok(GroupMember {
        group_id: row.get(0)?,
        user_id: row.get(1)?,
        numeric_id: row.get(2)?,
        nickname: row.get(3)?,
        card: row.get(4)?,
        avatar_blob: row.get(5)?,
        kind: str_to_enum::<SenderKind>(&kind_s)?,
        role: str_to_enum::<MemberRole>(&role_s)?,
        online: row.get::<_, i32>(8)? != 0,
    })
}

fn row_to_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatMessage> {
    let sender_kind_s: String = row.get(6)?;
    let segments_json: String = row.get(7)?;
    let status_s: String = row.get(8)?;
    let segments: Vec<MessageSegment> = serde_json::from_str(&segments_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(ChatMessage {
        id: row.get(0)?,
        numeric_id: row.get(1)?,
        conversation_id: row.get(2)?,
        sender_id: row.get(3)?,
        sender_numeric_id: row.get(4)?,
        sender_name: row.get(5)?,
        sender_kind: str_to_enum::<SenderKind>(&sender_kind_s)?,
        segments,
        status: str_to_enum::<MessageStatus>(&status_s)?,
        hop_count: row.get::<_, i32>(9)? as u8,
        origin_bot_id: row.get(10)?,
        timestamp: row.get(11)?,
        signature: row.get(12)?,
    })
}

fn row_to_p2p_meta(row: &rusqlite::Row<'_>) -> rusqlite::Result<GroupP2pMeta> {
    let peers_json: String = row.get(2)?;
    let bootstrap_peers: Vec<String> = serde_json::from_str(&peers_json).unwrap_or_default();
    Ok(GroupP2pMeta {
        group_id: row.get(0)?,
        topic_hex: row.get(1)?,
        bootstrap_peers,
        latest_ticket: row.get(3)?,
    })
}

fn query_group_announcements_inner(
    conn: &Connection,
    group_id: &str,
) -> Result<Vec<GroupAnnouncement>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT id, group_id, content, author_id, author_name, pinned, created_at, updated_at
         FROM group_announcements
         WHERE group_id = ?1
         ORDER BY pinned DESC, updated_at DESC, created_at DESC",
    )?;
    let rows = stmt.query_map(params![group_id], |row| {
        Ok(GroupAnnouncement {
            id: row.get(0)?,
            group_id: row.get(1)?,
            content: row.get(2)?,
            author_id: row.get(3)?,
            author_name: row.get(4)?,
            pinned: row.get::<_, i32>(5)? != 0,
            created_at: row.get(6)?,
            updated_at: row.get(7)?,
        })
    })?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item?);
    }
    Ok(out)
}

fn sync_conversation_announcement_summary(
    conn: &Connection,
    group_id: &str,
) -> Result<Option<Conversation>, StorageError> {
    let summary: String = conn
        .query_row(
            "SELECT content FROM group_announcements
             WHERE group_id = ?1
             ORDER BY pinned DESC, updated_at DESC, created_at DESC
             LIMIT 1",
            params![group_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_default();
    conn.execute(
        "UPDATE conversations SET announcement = ?1 WHERE id = ?2",
        params![summary, group_id],
    )?;
    conn.query_row(
        "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                unread_count, has_mention, last_message_preview, last_message_at, created_at
         FROM conversations WHERE id = ?1",
        params![group_id],
        row_to_conversation,
    )
    .optional()
    .map_err(StorageError::from)
}

fn row_to_bot(row: &rusqlite::Row<'_>) -> rusqlite::Result<BotConfig> {
    let proto_s: String = row.get(5)?;
    Ok(BotConfig {
        id: row.get(0)?,
        numeric_id: row.get(1)?,
        name: row.get(2)?,
        bio: row.get(3)?,
        avatar_blob: row.get(4)?,
        protocol_mode: str_to_enum::<BotProtocolMode>(&proto_s)
            .unwrap_or(BotProtocolMode::ReverseWs),
        ws_url: row.get(6)?,
        http_post_url: row.get(7)?,
        access_token: row.get(8)?,
        enabled: row.get::<_, i32>(9)? != 0,
        stream_enabled: row.get::<_, i32>(10)? != 0,
        heartbeat_interval_ms: row.get::<_, i64>(11)? as u64,
    })
}
