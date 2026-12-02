use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use vela_protocol::Contact;

use super::{Storage, StorageError};

impl Storage {
    pub fn upsert_contact(&self, contact: &Contact) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO contacts
                 (peer_id, numeric_id, conversation_id, nickname, bio, avatar_blob, peer_addr, remark, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(peer_id) DO UPDATE SET
                   numeric_id = excluded.numeric_id,
                   conversation_id = excluded.conversation_id,
                   nickname = excluded.nickname,
                   bio = excluded.bio,
                   avatar_blob = excluded.avatar_blob,
                   peer_addr = excluded.peer_addr,
                   remark = CASE WHEN TRIM(contacts.remark) != '' THEN contacts.remark ELSE excluded.remark END,
                   updated_at = excluded.updated_at",
                params![
                    contact.peer_id,
                    contact.numeric_id,
                    contact.conversation_id,
                    contact.nickname,
                    contact.bio,
                    contact.avatar_blob,
                    contact.peer_addr,
                    contact.remark,
                    contact.created_at,
                    contact.updated_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_contact(&self, peer_id: &str) -> Result<Option<Contact>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT peer_id, numeric_id, conversation_id, nickname, bio, avatar_blob, peer_addr, remark, created_at, updated_at
                 FROM contacts WHERE peer_id = ?1",
                params![peer_id],
                row_to_contact,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn list_contacts(&self) -> Result<Vec<Contact>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT peer_id, numeric_id, conversation_id, nickname, bio, avatar_blob, peer_addr, remark, created_at, updated_at
                 FROM contacts
                 ORDER BY updated_at DESC, nickname ASC",
            )?;
            let rows = stmt.query_map([], row_to_contact)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn update_contact_remark(
        &self,
        peer_id: &str,
        remark: &str,
    ) -> Result<Option<Contact>, StorageError> {
        let now = Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE contacts SET remark = ?1, updated_at = ?2 WHERE peer_id = ?3",
                params![remark, now, peer_id],
            )?;
            conn.query_row(
                "SELECT peer_id, numeric_id, conversation_id, nickname, bio, avatar_blob, peer_addr, remark, created_at, updated_at
                 FROM contacts WHERE peer_id = ?1",
                params![peer_id],
                row_to_contact,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn delete_contact(&self, peer_id: &str) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute("DELETE FROM contacts WHERE peer_id = ?1", params![peer_id])?;
            Ok(())
        })
    }
}

fn row_to_contact(row: &rusqlite::Row<'_>) -> rusqlite::Result<Contact> {
    Ok(Contact {
        peer_id: row.get(0)?,
        numeric_id: row.get(1)?,
        conversation_id: row.get(2)?,
        nickname: row.get(3)?,
        bio: row.get(4)?,
        avatar_blob: row.get(5)?,
        peer_addr: row.get(6)?,
        remark: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}
