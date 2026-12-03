use rusqlite::{OptionalExtension, params};
use vela_protocol::{ActorProfileSync, AvatarPatch, BotConfig, SenderKind};

use super::{
    ActorSyncReport, Storage, StorageError, enum_to_str, row_to_bot, row_to_conversation,
};

impl Storage {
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

            // 2. Sync `group_members` nickname and avatar_blob; preserve custom group cards
            //    while keeping unset cards strictly empty (`""`).
            let prev_name = sync.previous_name.as_deref();
            match &sync.avatar {
                AvatarPatch::Keep => {
                    tx.execute(
                        "UPDATE group_members
                         SET nickname = ?1,
                             card = CASE
                                 WHEN card = '' OR card = nickname OR (?2 IS NOT NULL AND card = ?2)
                                 THEN ''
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
                                 THEN ''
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
                                 THEN ''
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
                                    unread_count, has_mention, last_message_preview, last_message_at, created_at, join_policy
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

}
