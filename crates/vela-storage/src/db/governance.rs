use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use vela_protocol::{
    ChatMessage, Conversation, GroupAnnouncement, GroupMember, GroupModerationState,
    GroupSyncGovernance,
};

use super::{
    Storage, StorageError, enum_to_str, query_group_announcements_inner, row_to_conversation,
    row_to_group_member, row_to_message, sync_conversation_announcement_summary,
};

impl Storage {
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
                        m.sender_kind, m.segments_json, m.status, m.hop_count, m.origin_bot_id, m.timestamp, m.signature, m.edited_at,
                        e.operator_id, e.created_at
                 FROM essence_messages e
                 JOIN messages m ON m.id = e.message_id
                 WHERE e.group_id = ?1
                 ORDER BY e.created_at DESC",
            )?;
            let rows = stmt.query_map(params![group_id], |row| {
                let msg = row_to_message(row)?;
                let op: String = row.get(14)?;
                let ts: i64 = row.get(15)?;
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

    /// Applies a P2P catch-up governance snapshot (group metadata, multi-announcements,
    /// essence message IDs, and whole-group ban state) atomically to local storage.
    pub fn apply_p2p_governance_snapshot(
        &self,
        group_id: &str,
        gov: &GroupSyncGovernance,
    ) -> Result<Option<Conversation>, StorageError> {
        let now = Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            if let Some(ref title) = gov.title
                && !title.trim().is_empty() {
                    tx.execute(
                        "UPDATE conversations SET title = ?1 WHERE id = ?2",
                        params![title, group_id],
                    )?;
                }
            if let Some(ref desc) = gov.description {
                tx.execute(
                    "UPDATE conversations SET description = ?1 WHERE id = ?2",
                    params![desc, group_id],
                )?;
            }
            if let Some(ref av) = gov.avatar_blob {
                tx.execute(
                    "UPDATE conversations SET avatar_blob = ?1 WHERE id = ?2",
                    params![av, group_id],
                )?;
            }
            if let Some(policy) = gov.join_policy {
                let policy_s = enum_to_str(&policy)?;
                tx.execute(
                    "UPDATE conversations SET join_policy = ?1 WHERE id = ?2",
                    params![policy_s, group_id],
                )?;
            }

            if !gov.announcements.is_empty() {
                tx.execute(
                    "DELETE FROM group_announcements WHERE group_id = ?1",
                    params![group_id],
                )?;
                let mut has_pinned = false;
                for ann in &gov.announcements {
                    let pin_flag = if ann.pinned && !has_pinned {
                        has_pinned = true;
                        1i32
                    } else {
                        0i32
                    };
                    tx.execute(
                        "INSERT OR REPLACE INTO group_announcements
                         (id, group_id, content, author_id, author_name, pinned, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![
                            ann.id,
                            group_id,
                            ann.content,
                            ann.author_id,
                            ann.author_name,
                            pin_flag,
                            ann.created_at,
                            ann.updated_at,
                        ],
                    )?;
                }
            }

            tx.execute(
                "DELETE FROM essence_messages WHERE group_id = ?1",
                params![group_id],
            )?;
            for mid in &gov.essence_message_ids {
                let exists: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM messages WHERE id = ?1",
                    params![mid],
                    |r| r.get(0),
                )?;
                if exists > 0 {
                    tx.execute(
                        "INSERT OR REPLACE INTO essence_messages (group_id, message_id, operator_id, created_at)
                         VALUES (?1, ?2, 'p2p_sync', ?3)",
                        params![group_id, mid, now],
                    )?;
                }
            }

            let muted_until = if gov.whole_banned { i64::MAX / 2 } else { 0 };
            tx.execute(
                "INSERT INTO group_moderation (group_id, user_id, muted_until, kicked)
                 VALUES (?1, '__all__', ?2, 0)
                 ON CONFLICT(group_id, user_id) DO UPDATE SET muted_until = excluded.muted_until",
                params![group_id, muted_until],
            )?;

            let updated_conv = if !gov.announcements.is_empty() {
                sync_conversation_announcement_summary(&tx, group_id)?
            } else {
                tx.query_row(
                    "SELECT id, numeric_id, kind, title, description, announcement, avatar_blob, group_mode, pinned, muted,
                            unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
                     FROM conversations WHERE id = ?1",
                    params![group_id],
                    row_to_conversation,
                )
                .optional()?
            };

            tx.commit()?;
            Ok(updated_conv)
        })
    }
}
