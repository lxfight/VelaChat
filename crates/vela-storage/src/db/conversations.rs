use rusqlite::{OptionalExtension, params};
use vela_protocol::{Conversation, GroupJoinPolicy};

use super::{
    GroupP2pMeta, Storage, StorageError, enum_to_str, row_to_conversation, row_to_p2p_meta,
};

impl Storage {
    pub fn upsert_conversation(&self, conv: &Conversation) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO conversations
                 (id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted, unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    description = excluded.description,
                    announcement = excluded.announcement,
                    avatar_blob = COALESCE(excluded.avatar_blob, conversations.avatar_blob),
                    group_mode = excluded.group_mode,
                    join_policy = excluded.join_policy,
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
                    enum_to_str(&conv.join_policy)?,
                ],
            )?;
            Ok(())
        })
    }

    pub fn set_group_join_policy(
        &self,
        group_id: &str,
        policy: GroupJoinPolicy,
    ) -> Result<Option<Conversation>, StorageError> {
        let policy_s = enum_to_str(&policy)?;
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE conversations SET join_policy = ?1 WHERE id = ?2",
                params![policy_s, group_id],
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
        })
    }

    pub fn get_conversation(&self, id: &str) -> Result<Option<Conversation>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                        unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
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
                        unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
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
                        unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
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
                        unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
                 FROM conversations WHERE id = ?1",
                params![id],
                row_to_conversation,
            )
            .optional()
            .map_err(StorageError::from)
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
        if let Some(mut meta) = self.get_group_p2p_meta(group_id)?
            && !meta.bootstrap_peers.iter().any(|p| p == peer_addr) {
                meta.bootstrap_peers.push(peer_addr.to_string());
                if meta.bootstrap_peers.len() > 16 {
                    let excess = meta.bootstrap_peers.len() - 16;
                    meta.bootstrap_peers.drain(0..excess);
                }
                self.upsert_group_p2p_meta(&meta)?;
            }
        Ok(())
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
                        unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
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
                        unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
                 FROM conversations WHERE id = ?1",
                params![group_id],
                row_to_conversation,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

}
