use std::collections::HashMap;
use std::path::Path;

use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use vela_protocol::{ChatMessage, MessageReaction, MessageSegment, MessageStatus};

use crate::blobs::BlobMeta;

use super::{Storage, StorageError, enum_to_str, row_to_message};

impl Storage {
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
                  segments_json, plain_text, status, hop_count, origin_bot_id, timestamp, signature, edited_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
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
                    msg.edited_at,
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
                            sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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

    pub fn update_message_edited(
        &self,
        message_id: &str,
        segments: &[MessageSegment],
        edited_at: i64,
    ) -> Result<Option<ChatMessage>, StorageError> {
        let segments_json = serde_json::to_string(segments)?;
        let plain_text = MessageSegment::plain_preview(segments);
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE messages SET segments_json = ?1, plain_text = ?2, edited_at = ?3 WHERE id = ?4",
                params![segments_json, plain_text, edited_at, message_id],
            )?;
            let updated = conn
                .query_row(
                    "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                            sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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


    pub fn get_message(&self, message_id: &str) -> Result<Option<ChatMessage>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, numeric_id, conversation_id, sender_id, sender_numeric_id, sender_name,
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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
                            sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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
                            sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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
                        sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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
                            m.sender_kind, m.segments_json, m.status, m.hop_count, m.origin_bot_id, m.timestamp, m.signature, m.edited_at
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
                            m.sender_kind, m.segments_json, m.status, m.hop_count, m.origin_bot_id, m.timestamp, m.signature, m.edited_at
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
                                sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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
                                sender_kind, segments_json, status, hop_count, origin_bot_id, timestamp, signature, edited_at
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

}
