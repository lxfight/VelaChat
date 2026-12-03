use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use vela_protocol::{AppSettings, IdentityBackup, LocalKeypair, SenderKind, UserPresence, UserProfile};

use super::{Storage, StorageError, enum_to_str, resolve_numeric_id_inner, str_to_enum};

impl Storage {
    pub fn load_or_create_identity(
        &self,
        default_nickname: Option<&str>,
    ) -> Result<(LocalKeypair, UserProfile), StorageError> {
        self.with_conn(|conn| {
            let existing = conn
                .query_row(
                    "SELECT public_hex, secret_hex, numeric_id, nickname, bio, presence, avatar_blob, profile_initialized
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
                        let initialized: bool = row.get::<_, i32>(7)? != 0;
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
                                profile_initialized: initialized,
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
            let initial_nick = default_nickname.map(str::trim).unwrap_or("");
            let initialized = !initial_nick.is_empty();
            conn.execute(
                "INSERT INTO local_identity (singleton, public_hex, secret_hex, numeric_id, nickname, bio, presence, avatar_blob, profile_initialized, created_at)
                 VALUES (1, ?1, ?2, ?3, ?4, '', 'online', NULL, ?5, ?6)",
                params![
                    keypair.public_hex,
                    keypair.secret_hex,
                    numeric_id,
                    initial_nick,
                    initialized as i32,
                    now
                ],
            )?;
            let profile = UserProfile {
                id: keypair.public_hex.clone(),
                numeric_id,
                nickname: initial_nick.to_string(),
                bio: String::new(),
                presence: UserPresence::Online,
                avatar_blob: None,
                kind: SenderKind::Human,
                online: true,
                profile_initialized: initialized,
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
        let mark_init = !nickname.trim().is_empty();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE local_identity
                 SET nickname = ?1,
                     bio = ?2,
                     presence = ?3,
                     avatar_blob = CASE WHEN ?4 IS NULL THEN avatar_blob WHEN ?4 = '' THEN NULL ELSE ?4 END,
                     profile_initialized = CASE WHEN ?5 != 0 THEN 1 ELSE profile_initialized END
                 WHERE singleton = 1",
                params![nickname, bio, presence_str, avatar_blob, mark_init as i32],
            )?;
            let profile = conn.query_row(
                "SELECT public_hex, numeric_id, nickname, bio, presence, avatar_blob, profile_initialized
                 FROM local_identity WHERE singleton = 1",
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
                        profile_initialized: row.get::<_, i32>(6)? != 0,
                    })
                },
            )?;
            Ok(profile)
        })
    }

    pub fn update_nickname(&self, nickname: &str) -> Result<UserProfile, StorageError> {
        let cur = self.load_or_create_identity(Some(nickname))?.1;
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


    pub fn replace_identity(&self, backup: &IdentityBackup) -> Result<UserProfile, StorageError> {
        self.with_conn(|conn| {
            let numeric_id = resolve_numeric_id_inner(conn, "user", &backup.keypair.public_hex)?;
            let now = Utc::now().timestamp_millis();
            let initialized = !backup.nickname.trim().is_empty();
            conn.execute(
                "INSERT INTO local_identity (singleton, public_hex, secret_hex, numeric_id, nickname, bio, presence, avatar_blob, profile_initialized, created_at)
                 VALUES (1, ?1, ?2, ?3, ?4, '', 'online', NULL, ?5, ?6)
                 ON CONFLICT(singleton) DO UPDATE SET
                    public_hex = excluded.public_hex,
                    secret_hex = excluded.secret_hex,
                    numeric_id = excluded.numeric_id,
                    nickname = excluded.nickname,
                    profile_initialized = excluded.profile_initialized",
                params![
                    backup.keypair.public_hex,
                    backup.keypair.secret_hex,
                    numeric_id,
                    backup.nickname,
                    initialized as i32,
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
                profile_initialized: initialized,
            })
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
