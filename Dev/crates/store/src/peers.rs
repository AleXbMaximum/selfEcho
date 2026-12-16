//! The devices in the group, and what each is known to have.

use crate::{device_at, hash_at, messages::SHOWN, Result, Store};
use rusqlite::{params, types::Type, OptionalExtension};
use selfecho_model::{
    clock::Stamp,
    entry::{DeviceInfo, Have, Platform},
    id::{DeviceId, FileHash, GroupId},
};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub info: DeviceInfo,
    pub last_seen_ms: Option<u64>,
    /// `ip:port` it was last reached at, for when Bonjour finds nothing.
    pub last_address: Option<String>,
}

impl Store {
    pub fn group(&self) -> Result<Option<GroupId>> {
        let bytes: Option<Vec<u8>> = self
            .lock()
            .query_row("SELECT value FROM group_id WHERE id = 1", [], |row| row.get(0))
            .optional()?;
        Ok(bytes.map(|bytes| GroupId::from_slice(&bytes)).transpose()?)
    }

    /// Adopts `group`, replacing any earlier one: a device that joins takes the group's id.
    pub fn set_group(&self, group: GroupId) -> Result<()> {
        self.lock().execute(
            "INSERT INTO group_id (id, value) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET value = excluded.value",
            [group.as_bytes()],
        )?;
        Ok(())
    }

    /// Every device in the group, this one included once it is in one.
    pub fn members(&self) -> Result<Vec<Member>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT g.id, g.name, g.platform, l.last_seen_ms, l.last_address
             FROM members g LEFT JOIN device_local l ON l.device = g.id
             ORDER BY g.name, g.id",
        )?;
        let members = stmt
            .query_map([], |row| {
                let platform: String = row.get(2)?;
                Ok(Member {
                    info: DeviceInfo {
                        id: device_at(row, 0)?,
                        name: row.get(1)?,
                        platform: platform_from(&platform).ok_or_else(|| {
                            rusqlite::Error::FromSqlConversionFailure(
                                2,
                                Type::Text,
                                format!("unknown platform {platform:?}").into(),
                            )
                        })?,
                    },
                    last_seen_ms: row.get(3)?,
                    last_address: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(members)
    }

    /// The current name of a device, including one that was removed from the group, so that its
    /// old messages keep a name. `None` for a device no entry has ever named.
    pub fn device_name(&self, id: DeviceId) -> Result<Option<String>> {
        let conn = self.lock();
        let named: Option<String> = conn
            .query_row("SELECT name FROM known_devices WHERE id = ?1", [id.as_bytes()], |row| {
                row.get(0)
            })
            .optional()?;
        if named.is_some() {
            return Ok(named);
        }
        Ok(conn
            .query_row("SELECT name FROM device_named WHERE device = ?1", [id.as_bytes()], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn is_member(&self, id: DeviceId) -> Result<bool> {
        Ok(self.lock().query_row(
            "SELECT EXISTS (SELECT 1 FROM members WHERE id = ?1)",
            [id.as_bytes()],
            |row| row.get(0),
        )?)
    }

    /// When `id` was last added. Says nothing about whether it was removed since.
    pub fn added_at(&self, id: DeviceId) -> Result<Option<Stamp>> {
        self.stamp_of("SELECT stamp FROM device_added WHERE device = ?1", id)
    }

    /// When `id` was last removed. Says nothing about whether it was added since.
    pub fn removed_at(&self, id: DeviceId) -> Result<Option<Stamp>> {
        self.stamp_of("SELECT stamp FROM device_removed WHERE device = ?1", id)
    }

    fn stamp_of(&self, query: &str, id: DeviceId) -> Result<Option<Stamp>> {
        let conn = self.lock();
        let found = conn.query_row(query, [id.as_bytes()], |row| row.get(0)).optional()?;
        Ok(found.map(Stamp))
    }

    /// Records when and where `id` was last reached. Without an address, the old one stays.
    pub fn saw(&self, id: DeviceId, at_ms: u64, address: Option<&str>) -> Result<()> {
        self.lock().execute(
            "INSERT INTO device_local (device, last_seen_ms, last_address) VALUES (?1, ?2, ?3)
             ON CONFLICT (device) DO UPDATE SET
                 last_seen_ms = excluded.last_seen_ms,
                 last_address = COALESCE(excluded.last_address, device_local.last_address)",
            params![id.as_bytes(), at_ms, address],
        )?;
        Ok(())
    }

    /// Raises what `peer` is known to have. Never lowers it.
    pub fn peer_has(&self, peer: DeviceId, have: &Have) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        for (author, upto) in have {
            tx.execute(
                "INSERT INTO peer_have (peer, author, upto) VALUES (?1, ?2, ?3)
                 ON CONFLICT (peer, author) DO UPDATE SET upto = max(upto, excluded.upto)",
                params![peer.as_bytes(), author.as_bytes(), upto],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn peer_have(&self, peer: DeviceId) -> Result<Have> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT author, upto FROM peer_have WHERE peer = ?1 ORDER BY author")?;
        let have = stmt
            .query_map([peer.as_bytes()], |row| Ok((device_at(row, 0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Have>>()?;
        Ok(have)
    }

    /// Messages that both this device and `peer` show, which this device has and `peer` is not
    /// known to have.
    pub fn behind(&self, me: DeviceId, peer: DeviceId) -> Result<u64> {
        // A peer with no row for an author is known to have none of it: zero is the fact. Counted
        // per author, so that the index skips everything the peer has.
        Ok(self.lock().query_row(
            "SELECT COALESCE(SUM((
                 SELECT COUNT(*) FROM messages m WHERE m.author = h.author AND m.seq > COALESCE(
                     (SELECT p.upto FROM peer_have p WHERE p.peer = ?2 AND p.author = h.author), 0)
                   AND (m.to_device IS NULL
                        OR (m.author = ?1 AND m.to_device = ?2)
                        OR (m.author = ?2 AND m.to_device = ?1))
             )), 0) FROM have h",
            params![me.as_bytes(), peer.as_bytes()],
            |row| row.get(0),
        )?)
    }

    /// Messages of `me` that a member they were written for is not known to have.
    pub fn undelivered(&self, me: DeviceId) -> Result<u64> {
        // `?1` must stay `me`: the prefilter on the lowest `upto` keeps the count to the tail of
        // the log that some member still lacks. With no other member it is NULL and nothing counts.
        Ok(self.lock().query_row(
            "SELECT COUNT(*) FROM messages m
             WHERE m.author = ?1
               AND m.seq > (SELECT MIN(COALESCE(p.upto, 0)) FROM members g
                            LEFT JOIN peer_have p ON p.peer = g.id AND p.author = ?1
                            WHERE g.id <> ?1)
               AND EXISTS (
                   SELECT 1 FROM members g
                   WHERE g.id <> ?1 AND (m.to_device IS NULL OR m.to_device = g.id)
                     AND m.seq > COALESCE(
                         (SELECT p.upto FROM peer_have p WHERE p.peer = g.id AND p.author = ?1), 0))",
            [me.as_bytes()],
            |row| row.get(0),
        )?)
    }

    /// Replaces the files `peer` is known to hold. Returns those it gained or lost by that.
    pub fn set_peer_files(&self, peer: DeviceId, hashes: &[FileHash]) -> Result<Vec<FileHash>> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let before: HashSet<FileHash> = tx
            .prepare("SELECT hash FROM peer_files WHERE peer = ?1")?
            .query_map([peer.as_bytes()], |row| hash_at(row, 0))?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute("DELETE FROM peer_files WHERE peer = ?1", [peer.as_bytes()])?;
        add_files(&tx, peer, hashes)?;
        tx.commit()?;
        let after: HashSet<FileHash> = hashes.iter().copied().collect();
        Ok(before.symmetric_difference(&after).copied().collect())
    }

    /// Content that `peer` holds and this device does not have, from the newest messages first.
    pub fn missing_from(&self, me: DeviceId, peer: DeviceId, limit: u32) -> Result<Vec<FileHash>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(&format!(
            "SELECT m.file_hash FROM messages m
             JOIN peer_files f ON f.peer = ?2 AND f.hash = m.file_hash
             WHERE {SHOWN} AND NOT EXISTS (
                 SELECT 1 FROM local_files l WHERE l.hash = m.file_hash AND l.state = 'here')
             GROUP BY m.file_hash ORDER BY MAX(m.at) DESC LIMIT ?3"
        ))?;
        let missing = stmt
            .query_map(params![me.as_bytes(), peer.as_bytes(), limit], |row| hash_at(row, 0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(missing)
    }

    pub fn change_peer_files(
        &self,
        peer: DeviceId,
        added: &[FileHash],
        removed: &[FileHash],
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        add_files(&tx, peer, added)?;
        for hash in removed {
            tx.execute(
                "DELETE FROM peer_files WHERE peer = ?1 AND hash = ?2",
                params![peer.as_bytes(), hash.as_bytes()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Members, other than this device, known to hold the file.
    pub fn holders(&self, hash: FileHash) -> Result<Vec<DeviceId>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT f.peer FROM peer_files f JOIN members g ON g.id = f.peer
             WHERE f.hash = ?1 ORDER BY f.peer",
        )?;
        let holders = stmt
            .query_map([hash.as_bytes()], |row| device_at(row, 0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(holders)
    }
}

fn add_files(tx: &rusqlite::Transaction<'_>, peer: DeviceId, hashes: &[FileHash]) -> Result<()> {
    let mut stmt = tx.prepare("INSERT OR IGNORE INTO peer_files (peer, hash) VALUES (?1, ?2)")?;
    for hash in hashes {
        stmt.execute(params![peer.as_bytes(), hash.as_bytes()])?;
    }
    Ok(())
}

fn platform_from(text: &str) -> Option<Platform> {
    [Platform::Mac, Platform::Windows, Platform::Iphone, Platform::Other]
        .into_iter()
        .find(|platform| crate::fold::platform_text(*platform) == text)
}
