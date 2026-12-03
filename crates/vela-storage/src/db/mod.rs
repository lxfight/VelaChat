mod access_requests;
mod contacts;
mod conversations;
mod governance;
mod identity;
mod messages;
mod onebot;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;
use vela_protocol::{
    BotConfig, BotProtocolMode, ChatMessage, Conversation, ConversationKind, GroupAnnouncement,
    GroupJoinPolicy, GroupMember, GroupMode, MemberRole, MessageSegment, MessageStatus, SenderKind,
    deterministic_numeric_id,
};

use crate::blobs::{BlobError, BlobStore};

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
                    edited_at INTEGER,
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

                CREATE TABLE IF NOT EXISTS contacts (
                    peer_id TEXT PRIMARY KEY,
                    numeric_id INTEGER NOT NULL,
                    conversation_id TEXT NOT NULL,
                    nickname TEXT NOT NULL,
                    bio TEXT NOT NULL DEFAULT '',
                    avatar_blob TEXT,
                    peer_addr TEXT NOT NULL,
                    remark TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS access_requests (
                    id TEXT PRIMARY KEY,
                    kind TEXT NOT NULL,
                    direction TEXT NOT NULL,
                    target_id TEXT NOT NULL,
                    target_title TEXT NOT NULL,
                    requester_id TEXT NOT NULL,
                    requester_numeric_id INTEGER NOT NULL,
                    requester_name TEXT NOT NULL,
                    requester_bio TEXT NOT NULL DEFAULT '',
                    requester_avatar TEXT,
                    requester_peer_addr TEXT NOT NULL,
                    reason TEXT NOT NULL DEFAULT '',
                    status TEXT NOT NULL DEFAULT 'pending',
                    reject_reason TEXT NOT NULL DEFAULT '',
                    responder_peer_addrs_json TEXT NOT NULL DEFAULT '[]',
                    granted_topic_hex TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_access_requests_status
                    ON access_requests(direction, status, updated_at DESC);

                INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('version', '8');
                ",
            )?;
            ensure_column(conn, "local_identity", "bio", "TEXT NOT NULL DEFAULT ''")?;
            ensure_column(conn, "local_identity", "presence", "TEXT NOT NULL DEFAULT 'online'")?;
            let added_init_col = ensure_column(
                conn,
                "local_identity",
                "profile_initialized",
                "INTEGER NOT NULL DEFAULT 0",
            )?;
            if added_init_col {
                // Smooth migration: existing users who already have a non-empty nickname stay initialized.
                conn.execute(
                    "UPDATE local_identity SET profile_initialized = 1 WHERE TRIM(nickname) != ''",
                    [],
                )?;
            }
            ensure_column(conn, "conversations", "description", "TEXT NOT NULL DEFAULT ''")?;
            ensure_column(conn, "conversations", "avatar_blob", "TEXT")?;
            ensure_column(conn, "conversations", "join_policy", "TEXT NOT NULL DEFAULT 'open'")?;
            ensure_column(conn, "messages", "edited_at", "INTEGER")?;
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

            // One-time v8 -> v9 cleanup: clear legacy auto-filled group cards that merely duplicated nickname.
            let prev_ver: Option<String> = conn
                .query_row(
                    "SELECT value FROM schema_meta WHERE key = 'card_cleanup_v9'",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            if prev_ver.is_none() {
                conn.execute(
                    "UPDATE group_members SET card = '' WHERE card = nickname",
                    [],
                )?;
                conn.execute(
                    "INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('card_cleanup_v9', '1')",
                    [],
                )?;
            }
            conn.execute(
                "INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('version', '9')",
                [],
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
) -> Result<bool, StorageError> {
    let pragma = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&pragma)?;
    let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for c in cols {
        if c? == column {
            return Ok(false);
        }
    }
    let alter = format!("ALTER TABLE {table} ADD COLUMN {column} {ddl_type}");
    conn.execute(&alter, [])?;
    Ok(true)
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
    let policy_s: String = row.get(15)?;
    Ok(Conversation {
        id: row.get(0)?,
        numeric_id: row.get(1)?,
        kind: str_to_enum::<ConversationKind>(&kind_s)?,
        title: row.get(3)?,
        description: row.get(4)?,
        announcement: row.get(5)?,
        avatar_blob: row.get(6)?,
        group_mode: str_to_enum::<GroupMode>(&mode_s)?,
        join_policy: str_to_enum::<GroupJoinPolicy>(&policy_s).unwrap_or_default(),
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
        edited_at: row.get(13)?,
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
                unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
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
