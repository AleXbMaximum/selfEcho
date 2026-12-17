//! Where the content of each message is on this device, if it is here at all.

use crate::{hash_at, messages::SHOWN, path_text, Result, Store, StoreError};
use rusqlite::{params, types::Type, OptionalExtension, Row};
use selfecho_model::id::{DeviceId, FileHash};
use std::path::{Path, PathBuf};

/// Where a file lives. A path inside the folder is stored relative to it: on iPhone the app's
/// container, and with it every absolute path, changes when the app is updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    InFolder(PathBuf),
    Outside(PathBuf),
}

/// Whether cleanup may ever touch the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// selfEcho wrote it into the folder: received, or a screenshot or pasted image sent from here.
    Ours,
    /// The user's own file, sent from where it was.
    Theirs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    Here,
    /// Cleaned up and still recoverable. Holds its place among the removed files.
    Removed {
        at_ms: u64,
        place: PathBuf,
    },
    /// Cleaned up for good.
    Cleaned {
        at_ms: u64,
    },
    /// It was here, and the user moved, deleted or replaced it.
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFile {
    pub hash: FileHash,
    pub place: Place,
    pub origin: Origin,
    pub state: FileState,
    /// Size and modification time when selfEcho last knew the file to match its hash.
    pub size: u64,
    pub modified_ms: u64,
    pub stored_ms: u64,
}

/// Content automatic saving still has to bring here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsaved {
    pub hash: FileHash,
    /// As the newest message that carries it names it.
    pub name: String,
    pub size: u64,
}

/// A file cleanup may consider: `Ours`, `Here` and inside the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub file: LocalFile,
    /// Any message with this content is kept.
    pub kept: bool,
}

const FILE_COLUMNS: &str = "SELECT l.hash, l.in_folder, l.path, l.origin, l.state, l.state_at,
    l.removed_place, l.size, l.modified_ms, l.stored_ms";

fn conversion(index: usize, what: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, what.into())
}

fn file_row(row: &Row<'_>) -> rusqlite::Result<LocalFile> {
    let path = PathBuf::from(row.get::<_, String>(2)?);
    let place = if row.get::<_, bool>(1)? { Place::InFolder(path) } else { Place::Outside(path) };
    let origin = match row.get::<_, String>(3)?.as_str() {
        "ours" => Origin::Ours,
        "theirs" => Origin::Theirs,
        other => return Err(conversion(3, format!("unknown origin {other:?}"))),
    };
    let state = match row.get::<_, String>(4)?.as_str() {
        "here" => FileState::Here,
        "removed" => match (row.get(5)?, row.get::<_, Option<String>>(6)?) {
            (Some(at_ms), Some(place)) => FileState::Removed { at_ms, place: place.into() },
            _ => return Err(conversion(4, "a removed file without its time or place".into())),
        },
        "cleaned" => match row.get(5)? {
            Some(at_ms) => FileState::Cleaned { at_ms },
            None => return Err(conversion(4, "a cleaned file without its time".into())),
        },
        "gone" => FileState::Gone,
        other => return Err(conversion(4, format!("unknown file state {other:?}"))),
    };
    Ok(LocalFile {
        hash: hash_at(row, 0)?,
        place,
        origin,
        state,
        size: row.get(7)?,
        modified_ms: row.get(8)?,
        stored_ms: row.get(9)?,
    })
}

/// The columns `state`, `state_at` and `removed_place` hold for a state.
fn state_columns(state: &FileState) -> Result<(&'static str, Option<u64>, Option<&str>)> {
    Ok(match state {
        FileState::Here => ("here", None, None),
        FileState::Removed { at_ms, place } => ("removed", Some(*at_ms), Some(path_text(place)?)),
        FileState::Cleaned { at_ms } => ("cleaned", Some(*at_ms), None),
        FileState::Gone => ("gone", None, None),
    })
}

impl Store {
    pub fn local_file(&self, hash: FileHash) -> Result<Option<LocalFile>> {
        let found = self
            .lock()
            .query_row(
                &format!("{FILE_COLUMNS} FROM local_files l WHERE l.hash = ?1"),
                [hash.as_bytes()],
                file_row,
            )
            .optional()?;
        Ok(found)
    }

    /// Inserts or replaces the record for `file.hash`.
    pub fn put_local_file(&self, file: &LocalFile) -> Result<()> {
        let (in_folder, path) = match &file.place {
            Place::InFolder(path) => (true, path_text(path)?),
            Place::Outside(path) => (false, path_text(path)?),
        };
        let origin = match file.origin {
            Origin::Ours => "ours",
            Origin::Theirs => "theirs",
        };
        let (state, state_at, removed_place) = state_columns(&file.state)?;
        self.lock().execute(
            "INSERT OR REPLACE INTO local_files
                 (hash, in_folder, path, origin, state, state_at, removed_place,
                  size, modified_ms, stored_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                file.hash.as_bytes(),
                in_folder,
                path,
                origin,
                state,
                state_at,
                removed_place,
                file.size,
                file.modified_ms,
                file.stored_ms
            ],
        )?;
        Ok(())
    }

    pub fn set_file_state(&self, hash: FileHash, state: &FileState) -> Result<()> {
        let (name, state_at, removed_place) = state_columns(state)?;
        let changed = self.lock().execute(
            "UPDATE local_files SET state = ?2, state_at = ?3, removed_place = ?4 WHERE hash = ?1",
            params![hash.as_bytes(), name, state_at, removed_place],
        )?;
        if changed == 0 {
            return Err(StoreError::NoSuchFile(hash));
        }
        Ok(())
    }

    /// Drops the record of a copy deleted for good, so that a message that carries the content
    /// again fetches it as new.
    pub fn forget_local_file(&self, hash: FileHash) -> Result<()> {
        self.lock().execute("DELETE FROM local_files WHERE hash = ?1", [hash.as_bytes()])?;
        Ok(())
    }

    /// Changes the state only if it still is `from`. False when something else changed it first.
    pub fn change_file_state(
        &self,
        hash: FileHash,
        from: &FileState,
        to: &FileState,
    ) -> Result<bool> {
        let (before, before_at, _) = state_columns(from)?;
        let (name, state_at, removed_place) = state_columns(to)?;
        let changed = self.lock().execute(
            "UPDATE local_files SET state = ?2, state_at = ?3, removed_place = ?4
             WHERE hash = ?1 AND state = ?5 AND state_at IS ?6",
            params![hash.as_bytes(), name, state_at, removed_place, before, before_at],
        )?;
        Ok(changed == 1)
    }

    /// Everything `Here`, of either origin. This is what a device tells its peers it can serve.
    pub fn held(&self) -> Result<Vec<FileHash>> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT hash FROM local_files WHERE state = 'here' ORDER BY hash")?;
        let held = stmt.query_map([], |row| hash_at(row, 0))?.collect::<rusqlite::Result<_>>()?;
        Ok(held)
    }

    pub fn stored_files(&self, me: DeviceId) -> Result<Vec<Stored>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(&format!(
            "{FILE_COLUMNS}, EXISTS (
                 SELECT 1 FROM messages m
                 JOIN keeps k ON k.target_author = m.author AND k.target_seq = m.seq
                 WHERE m.file_hash = l.hash AND k.keep = 1 AND {SHOWN})
             FROM local_files l
             WHERE l.origin = 'ours' AND l.state = 'here' AND l.in_folder = 1
             ORDER BY l.stored_ms, l.hash"
        ))?;
        let stored = stmt
            .query_map([me.as_bytes()], |row| {
                Ok(Stored { file: file_row(row)?, kept: row.get(10)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(stored)
    }

    /// Files in `FileState::Removed`, most recently removed first, with the name they were shared under.
    ///
    /// When every message that named the file has expired, the name is the one it had on disk.
    pub fn removed_files(&self, me: DeviceId) -> Result<Vec<(LocalFile, String)>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(&format!(
            "{FILE_COLUMNS}, (SELECT m.file_name FROM messages m WHERE m.file_hash = l.hash
                             AND {SHOWN} ORDER BY m.at DESC, m.author DESC, m.seq DESC LIMIT 1)
             FROM local_files l
             WHERE l.state = 'removed' ORDER BY l.state_at DESC, l.hash"
        ))?;
        let removed = stmt
            .query_map([me.as_bytes()], |row| {
                let file = file_row(row)?;
                Ok((file, row.get::<_, Option<String>>(10)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        removed
            .into_iter()
            .map(|(file, name)| {
                let name = match (name, &file.place) {
                    (Some(name), _) => name,
                    (None, Place::InFolder(path) | Place::Outside(path)) => path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .ok_or_else(|| StoreError::BadPath(path.clone()))?
                        .to_owned(),
                };
                Ok((file, name))
            })
            .collect()
    }

    /// The summed size of the files cleanup may consider: `Ours`, `Here` and inside the folder.
    pub fn folder_bytes(&self) -> Result<u64> {
        Ok(self.lock().query_row(
            "SELECT COALESCE(SUM(size), 0) FROM local_files
             WHERE origin = 'ours' AND state = 'here' AND in_folder = 1",
            [],
            |row| row.get(0),
        )?)
    }

    /// Stops offering content that no stored message carries any more: `Here` becomes `Gone`, in
    /// one step with the check, so that a message that arrives meanwhile keeps it offered. False
    /// when a message still carries it or it was not here.
    pub fn stop_offering_uncarried(&self, hash: FileHash) -> Result<bool> {
        let changed = self.lock().execute(
            "UPDATE local_files SET state = 'gone', state_at = NULL, removed_place = NULL
             WHERE hash = ?1 AND state = 'here'
               AND NOT EXISTS (SELECT 1 FROM messages WHERE file_hash = ?1)",
            [hash.as_bytes()],
        )?;
        Ok(changed == 1)
    }

    /// What automatic saving still has to bring here, newest first: content that messages shown to
    /// `me` and newer than `since_ms` carry, of which this device has no record. `only` narrows it
    /// to one content. Settings and the user's own choices are the caller's.
    pub fn unsaved(
        &self,
        me: DeviceId,
        since_ms: u64,
        only: Option<FileHash>,
    ) -> Result<Vec<Unsaved>> {
        // A stamp keeps milliseconds above 16 counter bits; the database holds at most i64.
        let since = since_ms.saturating_mul(1 << 16).min(i64::MAX as u64);
        let conn = self.lock();
        // With MAX, SQLite reads the other columns from the row that has the maximum.
        let mut stmt = conn.prepare(&format!(
            "SELECT m.file_hash, m.file_name, m.file_size, MAX(m.at) FROM messages m
             WHERE m.file_hash IS NOT NULL AND m.at >= ?2 AND {SHOWN}
               AND (?3 IS NULL OR m.file_hash = ?3)
               AND NOT EXISTS (SELECT 1 FROM local_files l WHERE l.hash = m.file_hash)
             GROUP BY m.file_hash ORDER BY MAX(m.at) DESC, m.file_hash"
        ))?;
        let only = only.as_ref().map(FileHash::as_bytes);
        let unsaved = stmt
            .query_map(params![me.as_bytes(), since, only], |row| {
                Ok(Unsaved { hash: hash_at(row, 0)?, name: row.get(1)?, size: row.get(2)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(unsaved)
    }

    /// The folder moved: turns every `InFolder` place into `Outside` under `old_root`. Cleanup
    /// then leaves those files alone.
    pub fn detach_folder(&self, old_root: &Path) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let inside = {
            let mut stmt = tx.prepare("SELECT hash, path FROM local_files WHERE in_folder = 1")?;
            let rows = stmt
                .query_map([], |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, String>(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (hash, relative) in inside {
            let absolute = old_root.join(relative);
            tx.execute(
                "UPDATE local_files SET in_folder = 0, path = ?2 WHERE hash = ?1",
                params![hash, path_text(&absolute)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
