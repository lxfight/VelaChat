use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use vela_protocol::{
    AccessRequest, AccessRequestDirection, AccessRequestKind, AccessRequestStatus,
};

use super::{Storage, StorageError, enum_to_str, str_to_enum};

impl Storage {
    pub fn upsert_access_request(&self, req: &AccessRequest) -> Result<(), StorageError> {
        let kind_s = enum_to_str(&req.kind)?;
        let dir_s = enum_to_str(&req.direction)?;
        let status_s = enum_to_str(&req.status)?;
        let responders_json = serde_json::to_string(&req.responder_peer_addrs)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO access_requests (
                    id, kind, direction, target_id, target_title,
                    requester_id, requester_numeric_id, requester_name, requester_bio,
                    requester_avatar, requester_peer_addr, reason,
                    status, reject_reason, responder_peer_addrs_json, granted_topic_hex,
                    created_at, updated_at
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5,
                    ?6, ?7, ?8, ?9,
                    ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16,
                    ?17, ?18
                 )
                 ON CONFLICT(id) DO UPDATE SET
                    target_title = excluded.target_title,
                    requester_name = excluded.requester_name,
                    requester_bio = excluded.requester_bio,
                    requester_avatar = COALESCE(excluded.requester_avatar, access_requests.requester_avatar),
                    requester_peer_addr = excluded.requester_peer_addr,
                    reason = excluded.reason,
                    status = excluded.status,
                    reject_reason = excluded.reject_reason,
                    responder_peer_addrs_json = excluded.responder_peer_addrs_json,
                    granted_topic_hex = COALESCE(excluded.granted_topic_hex, access_requests.granted_topic_hex),
                    updated_at = excluded.updated_at",
                params![
                    req.id,
                    kind_s,
                    dir_s,
                    req.target_id,
                    req.target_title,
                    req.requester_id,
                    req.requester_numeric_id,
                    req.requester_name,
                    req.requester_bio,
                    req.requester_avatar,
                    req.requester_peer_addr,
                    req.reason,
                    status_s,
                    req.reject_reason,
                    responders_json,
                    req.granted_topic_hex,
                    req.created_at,
                    req.updated_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_access_request(&self, id: &str) -> Result<Option<AccessRequest>, StorageError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, kind, direction, target_id, target_title,
                        requester_id, requester_numeric_id, requester_name, requester_bio,
                        requester_avatar, requester_peer_addr, reason,
                        status, reject_reason, responder_peer_addrs_json, granted_topic_hex,
                        created_at, updated_at
                 FROM access_requests WHERE id = ?1",
                params![id],
                row_to_access_request,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn find_pending_access_request(
        &self,
        kind: AccessRequestKind,
        direction: AccessRequestDirection,
        target_id: &str,
        requester_id: &str,
    ) -> Result<Option<AccessRequest>, StorageError> {
        let kind_s = enum_to_str(&kind)?;
        let dir_s = enum_to_str(&direction)?;
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, kind, direction, target_id, target_title,
                        requester_id, requester_numeric_id, requester_name, requester_bio,
                        requester_avatar, requester_peer_addr, reason,
                        status, reject_reason, responder_peer_addrs_json, granted_topic_hex,
                        created_at, updated_at
                 FROM access_requests
                 WHERE kind = ?1 AND direction = ?2 AND target_id = ?3 AND requester_id = ?4 AND status = 'pending'
                 ORDER BY updated_at DESC LIMIT 1",
                params![kind_s, dir_s, target_id, requester_id],
                row_to_access_request,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    pub fn list_access_requests(&self) -> Result<Vec<AccessRequest>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, kind, direction, target_id, target_title,
                        requester_id, requester_numeric_id, requester_name, requester_bio,
                        requester_avatar, requester_peer_addr, reason,
                        status, reject_reason, responder_peer_addrs_json, granted_topic_hex,
                        created_at, updated_at
                 FROM access_requests
                 ORDER BY CASE status WHEN 'pending' THEN 0 ELSE 1 END, updated_at DESC",
            )?;
            let rows = stmt.query_map([], row_to_access_request)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn update_access_request_decision(
        &self,
        id: &str,
        status: AccessRequestStatus,
        reject_reason: &str,
        granted_topic_hex: Option<&str>,
    ) -> Result<Option<AccessRequest>, StorageError> {
        let status_s = enum_to_str(&status)?;
        let now = Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE access_requests
                 SET status = ?1,
                     reject_reason = ?2,
                     granted_topic_hex = COALESCE(?3, granted_topic_hex),
                     updated_at = ?4
                 WHERE id = ?5",
                params![status_s, reject_reason, granted_topic_hex, now, id],
            )?;
            conn.query_row(
                "SELECT id, kind, direction, target_id, target_title,
                        requester_id, requester_numeric_id, requester_name, requester_bio,
                        requester_avatar, requester_peer_addr, reason,
                        status, reject_reason, responder_peer_addrs_json, granted_topic_hex,
                        created_at, updated_at
                 FROM access_requests WHERE id = ?1",
                params![id],
                row_to_access_request,
            )
            .optional()
            .map_err(StorageError::from)
        })
    }
}

fn row_to_access_request(row: &rusqlite::Row<'_>) -> rusqlite::Result<AccessRequest> {
    let kind_s: String = row.get(1)?;
    let dir_s: String = row.get(2)?;
    let status_s: String = row.get(12)?;
    let responders_json: String = row.get(14)?;
    let responder_peer_addrs: Vec<String> =
        serde_json::from_str(&responders_json).unwrap_or_default();
    Ok(AccessRequest {
        id: row.get(0)?,
        kind: str_to_enum::<AccessRequestKind>(&kind_s)?,
        direction: str_to_enum::<AccessRequestDirection>(&dir_s)?,
        target_id: row.get(3)?,
        target_title: row.get(4)?,
        requester_id: row.get(5)?,
        requester_numeric_id: row.get(6)?,
        requester_name: row.get(7)?,
        requester_bio: row.get(8)?,
        requester_avatar: row.get(9)?,
        requester_peer_addr: row.get(10)?,
        reason: row.get(11)?,
        status: str_to_enum::<AccessRequestStatus>(&status_s)?,
        reject_reason: row.get(13)?,
        responder_peer_addrs,
        granted_topic_hex: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
    })
}
