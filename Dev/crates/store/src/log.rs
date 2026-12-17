//! The append-only log, one sequence per author.

use crate::{
    device_at,
    fold::{fold, have_of, overridden_by},
    messages::SHOWN,
    Result, Store, StoreError,
};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use selfecho_model::{
    clock::Stamp,
    entry::{Batch, Body, Have, RawEntry},
    id::{DeviceId, EntryId},
};
use std::sync::atomic::Ordering;

#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    /// Stored. Holds only what was new here; entries already stored are skipped.
    New(Vec<RawEntry>),
    /// Not stored: the batch starts after something this device is missing. Ask the sender for
    /// everything of this author after `have`.
    Gap { have: u64 },
}

/// What an entry costs in a batch beyond its kind and body: id, stamp and framing.
const ENTRY_OVERHEAD: usize = 64;

impl Store {
    /// New entries get at least this number. Pass the time in milliseconds at every start.
    ///
    /// A database that was restored from a backup has forgotten its last entries, but its peers
    /// have them. If it gave their numbers out again, the peers would take the new entries for the
    /// old ones, confirm them and drop them.
    pub fn number_from(&self, first: u64) {
        self.first_number.store(first, Ordering::Release);
    }

    /// Writes this device's next entry and folds it in.
    ///
    /// State is stamped above what it overrides, whatever `at` says. A device whose clock runs
    /// days ahead could otherwise not be removed until real time passed its entries.
    pub fn append(&self, me: DeviceId, at: Stamp, body: &Body) -> Result<RawEntry> {
        let mut conn = self.lock();
        // What the user wrote survives a power failure, even before any peer has it.
        conn.execute_batch("PRAGMA synchronous = FULL")?;
        let first = self.first_number.load(Ordering::Acquire);
        let entry = write_next(&mut conn, me, first, at, body);
        conn.execute_batch("PRAGMA synchronous = NORMAL")?;
        entry
    }

    /// Stores a batch from a peer, all or nothing. Afterwards this device has the author's log up
    /// to `batch.upto`, holes included.
    pub fn apply(&self, batch: &Batch) -> Result<Applied> {
        check_shape(batch)?;
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let have = have_of(&tx, batch.author)?;
        if batch.after > have {
            return Ok(Applied::Gap { have });
        }
        let mut stored = Vec::new();
        for entry in batch.entries.iter().filter(|entry| entry.id.seq > have) {
            let body = entry.decode()?;
            insert(&tx, entry)?;
            if let Some(body) = body {
                fold(&tx, entry, &body)?;
            }
            stored.push(entry.clone());
        }
        if batch.upto > have {
            set_have(&tx, batch.author, batch.upto)?;
        }
        tx.commit()?;
        Ok(Applied::New(stored))
    }

    /// How far this device has each author's log.
    pub fn have(&self) -> Result<Have> {
        let conn = self.lock();
        let mut stmt = conn.prepare("SELECT author, upto FROM have ORDER BY author")?;
        let have = stmt
            .query_map([], |row| Ok((device_at(row, 0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Have>>()?;
        Ok(have)
    }

    /// The next stretch of `author`'s log after `after`, about `max_bytes` long but always at
    /// least one entry. `None` when there is nothing after it. When everything left has expired,
    /// the batch is empty and its `upto` says so.
    pub fn batch_after(
        &self,
        author: DeviceId,
        after: u64,
        max_bytes: usize,
    ) -> Result<Option<Batch>> {
        let conn = self.lock();
        let have = have_of(&conn, author)?;
        if have <= after {
            return Ok(None);
        }
        let mut stmt = conn.prepare(
            "SELECT seq, at, kind, body FROM entries WHERE author = ?1 AND seq > ?2 ORDER BY seq",
        )?;
        let mut rows = stmt.query(params![author.as_bytes(), after])?;
        let (mut entries, mut bytes, mut upto) = (Vec::new(), 0usize, have);
        while let Some(row) = rows.next()? {
            let entry = RawEntry {
                id: EntryId { author, seq: row.get(0)? },
                at: Stamp(row.get(1)?),
                kind: row.get(2)?,
                body: row.get(3)?,
            };
            let cost = entry.kind.len() + entry.body.len() + ENTRY_OVERHEAD;
            if !entries.is_empty() && bytes + cost > max_bytes {
                upto = entries.last().map_or(after, |last: &RawEntry| last.id.seq);
                break;
            }
            bytes += cost;
            entries.push(entry);
        }
        Ok(Some(Batch { author, after, upto, entries }))
    }

    /// The newest stamp stored, to restart the clock from. An empty log gives the zero stamp.
    pub fn newest(&self) -> Result<Stamp> {
        let newest: Option<u64> =
            self.lock().query_row("SELECT MAX(at) FROM entries", [], |row| row.get(0))?;
        Ok(Stamp(newest.unwrap_or(0)))
    }

    /// Deletes messages stamped before `before`, with their image text and search rows, unless
    /// they are kept. State entries stay for good, and `have` never changes. Returns the messages
    /// deleted that `me` shows, oldest first; image text entries swept along with them are not
    /// listed.
    ///
    /// Image text whose message is gone is deleted too, including text that reached this device
    /// after its message expired. A message that has not arrived yet is not "gone": its sequence
    /// number is beyond what this device has.
    pub fn expire_messages(&self, me: DeviceId, before: Stamp) -> Result<Vec<EntryId>> {
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let expired = {
            let mut stmt = tx.prepare(&format!(
                "SELECT m.id, m.author, m.seq, {SHOWN} FROM messages m
                 LEFT JOIN keeps k ON k.target_author = m.author AND k.target_seq = m.seq
                 WHERE m.at < ?2 AND COALESCE(k.keep, 0) = 0
                 ORDER BY m.at, m.author, m.seq"
            ))?;
            let rows = stmt.query_map(params![me.as_bytes(), before.0], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    EntryId { author: device_at(row, 1)?, seq: row.get(2)? },
                    row.get::<_, bool>(3)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (rowid, id, _) in &expired {
            tx.execute("DELETE FROM search WHERE rowid = ?1", [rowid])?;
            tx.execute("DELETE FROM messages WHERE id = ?1", [rowid])?;
            delete_entry(&tx, *id)?;
        }
        sweep_image_text(&tx)?;
        tx.commit()?;
        Ok(expired.into_iter().filter(|(_, _, shown)| *shown).map(|(_, id, _)| id).collect())
    }
}

fn insert(tx: &Transaction<'_>, entry: &RawEntry) -> Result<()> {
    tx.execute(
        "INSERT INTO entries (author, seq, at, kind, body) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![entry.id.author.as_bytes(), entry.id.seq, entry.at.0, entry.kind, entry.body],
    )?;
    Ok(())
}

fn set_have(tx: &Transaction<'_>, author: DeviceId, upto: u64) -> Result<()> {
    tx.execute(
        "INSERT INTO have (author, upto) VALUES (?1, ?2)
         ON CONFLICT (author) DO UPDATE SET upto = excluded.upto",
        params![author.as_bytes(), upto],
    )?;
    Ok(())
}

fn delete_entry(tx: &Transaction<'_>, id: EntryId) -> Result<()> {
    tx.execute(
        "DELETE FROM entries WHERE author = ?1 AND seq = ?2",
        params![id.author.as_bytes(), id.seq],
    )?;
    tx.execute(
        "DELETE FROM image_text WHERE target_author = ?1 AND target_seq = ?2",
        params![id.author.as_bytes(), id.seq],
    )?;
    tx.execute(
        "DELETE FROM image_markdown WHERE target_author = ?1 AND target_seq = ?2",
        params![id.author.as_bytes(), id.seq],
    )?;
    Ok(())
}

pub(crate) fn sweep_image_text(tx: &Transaction<'_>) -> Result<()> {
    let candidates = {
        let mut stmt = tx.prepare(
            "SELECT author, seq, kind, body FROM entries WHERE kind IN ('image-text', 'image-markdown')",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                EntryId { author: device_at(row, 0)?, seq: row.get(1)? },
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, kind, body) in candidates {
        let target = match Body::decode(&kind, &body)? {
            Some(Body::ImageText { target, .. } | Body::ImageMarkdown { target, .. }) => target,
            _ => continue,
        };
        if !message_exists(tx, target)?
            && (target.seq <= have_of(tx, target.author)?
                || tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM recalls WHERE author=?1 AND seq=?2)",
                    params![target.author.as_bytes(), target.seq],
                    |row| row.get::<_, bool>(0),
                )?)
        {
            delete_entry(tx, id)?;
            tx.execute(
                "DELETE FROM image_text WHERE target_author = ?1 AND target_seq = ?2",
                params![target.author.as_bytes(), target.seq],
            )?;
            tx.execute(
                "DELETE FROM image_markdown WHERE target_author = ?1 AND target_seq = ?2",
                params![target.author.as_bytes(), target.seq],
            )?;
        }
    }
    Ok(())
}

fn message_exists(conn: &Connection, id: EntryId) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages WHERE author = ?1 AND seq = ?2)",
        params![id.author.as_bytes(), id.seq],
        |row| row.get(0),
    )?)
}

fn write_next(
    conn: &mut Connection,
    me: DeviceId,
    first: u64,
    at: Stamp,
    body: &Body,
) -> Result<RawEntry> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let seq = (have_of(&tx, me)? + 1).max(first);
    let at = overridden_by(&tx, body)?.map_or(at, |old| at.max(Stamp(old.0 + 1)));
    let entry = RawEntry::new(EntryId { author: me, seq }, at, body);
    insert(&tx, &entry)?;
    fold(&tx, &entry, body)?;
    set_have(&tx, me, seq)?;
    tx.commit()?;
    Ok(entry)
}

fn check_shape(batch: &Batch) -> Result<()> {
    let refuse = |detail: String| Err(StoreError::BadBatch { detail });
    if batch.upto < batch.after {
        return refuse(format!("it ends at {} before it starts at {}", batch.upto, batch.after));
    }
    let mut previous = batch.after;
    for entry in &batch.entries {
        if entry.id.author != batch.author {
            return refuse(format!("entry {} is not from the author the batch names", entry.id));
        }
        if entry.id.seq <= previous {
            return refuse(format!("entry {} is out of order or repeated", entry.id));
        }
        previous = entry.id.seq;
    }
    if previous > batch.upto {
        return refuse(format!(
            "entry {previous} lies beyond the end of the batch ({})",
            batch.upto
        ));
    }
    Ok(())
}
