//! Recalled messages: what a recall takes out of the log, and the files it leaves to clean up.

use crate::{device_at, fold, hash_at, messages::SHOWN, Result, Store};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use selfecho_model::id::{DeviceId, EntryId, FileHash};

pub(crate) fn is_recalled(conn: &Connection, id: EntryId) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM recalls WHERE author = ?1 AND seq = ?2)",
        params![id.author.as_bytes(), id.seq],
        |row| row.get(0),
    )?)
}

/// Folds a recall: the message, its search text and preview go, with every entry that names it,
/// and a copy that arrives later is dropped.
///
/// Only a message stored here names the content to clean up, never the recall. The store does not
/// know which device it runs on, so a file is marked pending whenever the message had one, and
/// [`Store::pending_recalls`] finishes those that leave nothing to do here.
pub(crate) fn withdraw(tx: &Transaction<'_>, id: EntryId) -> Result<()> {
    let key = params![id.author.as_bytes(), id.seq];
    tx.execute(
        "INSERT OR IGNORE INTO recalls (author, seq, file_hash, to_device, pending)
         SELECT author, seq, file_hash, to_device, file_hash IS NOT NULL
         FROM messages WHERE author = ?1 AND seq = ?2",
        key,
    )?;
    tx.execute("INSERT OR IGNORE INTO recalls (author, seq) VALUES (?1, ?2)", key)?;
    tx.execute(
        "DELETE FROM search
         WHERE rowid IN (SELECT id FROM messages WHERE author = ?1 AND seq = ?2)",
        key,
    )?;
    // A recall that names an entry other than a message deletes nothing from the log.
    if tx.execute("DELETE FROM messages WHERE author = ?1 AND seq = ?2", key)? != 0 {
        tx.execute("DELETE FROM entries WHERE author = ?1 AND seq = ?2", key)?;
    }
    fold::drop_image_text(tx, id)?;
    fold::drop_keep_marks(tx, id)
}

impl Store {
    /// Recalled content this device still has to clean up: content of a message it showed, or
    /// content it holds and may stop offering. Any other recall, such as one of a direct message
    /// between two other devices that it never fetched, is finished on the way.
    pub fn pending_recalls(&self, me: DeviceId) -> Result<Vec<(EntryId, FileHash)>> {
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            &format!(
                "UPDATE recalls AS m SET pending = 0
                 WHERE pending = 1 AND NOT {SHOWN}
                   AND NOT EXISTS (SELECT 1 FROM local_files l
                                   WHERE l.hash = m.file_hash AND l.state = 'here')"
            ),
            [me.as_bytes()],
        )?;
        let pending = {
            let mut stmt =
                tx.prepare("SELECT author, seq, file_hash FROM recalls WHERE pending = 1")?;
            let rows = stmt.query_map([], |row| {
                let id = EntryId { author: device_at(row, 0)?, seq: row.get(1)? };
                Ok((id, hash_at(row, 2)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.commit()?;
        Ok(pending)
    }

    /// A second recall of the same content may have arrived during the file check.
    pub fn finish_recall(&self, id: EntryId) -> Result<()> {
        self.lock().execute(
            "UPDATE recalls SET pending = 0 WHERE author = ?1 AND seq = ?2",
            params![id.author.as_bytes(), id.seq],
        )?;
        Ok(())
    }

    /// Whether a message this device showed with this content was recalled.
    pub fn was_recalled(&self, me: DeviceId, hash: FileHash) -> Result<bool> {
        Ok(self.lock().query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM recalls m WHERE m.file_hash = ?2 AND {SHOWN})"),
            params![me.as_bytes(), hash.as_bytes()],
            |row| row.get(0),
        )?)
    }
}
