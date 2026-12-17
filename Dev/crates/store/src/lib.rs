//! Everything selfEcho remembers, in one SQLite database that only this process opens.
//!
//! The log (`entries`) is the source of truth. Devices, kept marks, image text, recalls, settings
//! shared by the group and the search index are folded out of it in the transaction that stores an
//! entry, so they can never disagree with it. What belongs to this device alone (its key, where its
//! files are, its own settings, what peers have) sits beside the log and is never sent.

pub mod files;
mod fold;
pub mod log;
pub mod messages;
pub mod peers;
mod recalls;
mod schema;

use rusqlite::{types::Type, Connection, OptionalExtension, Row};
use selfecho_model::id::{DeviceId, FileHash};
use std::{
    path::Path,
    sync::{atomic::AtomicU64, Mutex, MutexGuard},
    time::Duration,
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the database failed: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("the database file could not be prepared: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    BadBody(#[from] selfecho_model::entry::BadBody),
    #[error(transparent)]
    BadId(#[from] selfecho_model::id::BadId),
    #[error("setting {key} could not be read: {detail}")]
    BadSetting { key: String, detail: String },
    #[error("this database was written by a newer version of selfEcho (schema {found})")]
    TooNew { found: i64 },
    #[error("a batch of messages from another device was refused: {detail}")]
    BadBatch { detail: String },
    #[error("there is no record of the file {0}")]
    NoSuchFile(FileHash),
    #[error("the path {0:?} cannot be stored because it is not valid text")]
    BadPath(std::path::PathBuf),
    #[error("the database contradicts itself: {0}")]
    Inconsistent(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Store {
    db: Mutex<Connection>,
    /// See [`Store::number_from`].
    first_number: AtomicU64,
    replaced_older: Option<i64>,
}

impl Store {
    /// Opens or creates the database. One that a later build wrote is refused, and one that an
    /// earlier build wrote is replaced with an empty one: there is no upgrade path while selfEcho
    /// is experimental. The file is readable by its owner only: it holds the device's private key.
    pub fn open(path: &Path) -> Result<Self> {
        let mut conn = connect(path)?;
        let mut replaced_older = None;
        match schema::version(&conn)? {
            found if found > schema::VERSION => return Err(StoreError::TooNew { found }),
            found if found > 0 && found < schema::VERSION => {
                drop(conn);
                delete_database(path)?;
                conn = connect(path)?;
                replaced_older = Some(found);
            }
            _ => {}
        }
        schema::create_if_new(&mut conn)?;
        Ok(Self { db: Mutex::new(conn), first_number: AtomicU64::new(1), replaced_older })
    }

    /// The version of the database that opening replaced, with the device's key and pairing.
    pub fn replaced_older(&self) -> Option<i64> {
        self.replaced_older
    }

    /// A value of this device alone. `None` when it was never set.
    pub fn setting<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let bytes: Option<Vec<u8>> = self
            .lock()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| row.get(0))
            .optional()?;
        bytes
            .map(|bytes| {
                rmp_serde::from_slice(&bytes).map_err(|e| StoreError::BadSetting {
                    key: key.to_owned(),
                    detail: e.to_string(),
                })
            })
            .transpose()
    }

    pub fn set_setting<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let bytes = rmp_serde::to_vec_named(value)
            .map_err(|e| StoreError::BadSetting { key: key.to_owned(), detail: e.to_string() })?;
        self.lock().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            (key, bytes),
        )?;
        Ok(())
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().expect("a thread panicked while using the database")
    }
}

fn connect(path: &Path) -> Result<Connection> {
    restrict_to_owner(path)?;
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    // journal_mode answers with a row, which execute_batch discards. NORMAL can lose the last
    // moments in a power failure, which peers send again; `append` asks for more. Without
    // fullfsync, Apple systems leave synced data in the drive's own cache.
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA fullfsync = ON;
         PRAGMA foreign_keys = ON;",
    )?;
    Ok(conn)
}

/// The database and SQLite's files beside it, which would otherwise be read into the new one.
fn delete_database(path: &Path) -> Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Creates the file with mode 0600 before SQLite sees it; SQLite gives `-wal` and `-shm` the mode
/// of the main file. An existing file with wider permissions is narrowed.
#[cfg(unix)]
fn restrict_to_owner(path: &Path) -> Result<()> {
    use std::{
        fs::{OpenOptions, Permissions},
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let file =
        OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path)?;
    if file.metadata()?.permissions().mode() & 0o077 != 0 {
        file.set_permissions(Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) -> Result<()> {
    Ok(())
}

fn blob_error(index: usize, error: selfecho_model::id::BadId) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, Type::Blob, Box::new(error))
}

pub(crate) fn device_at(row: &Row<'_>, index: usize) -> rusqlite::Result<DeviceId> {
    let bytes: Vec<u8> = row.get(index)?;
    DeviceId::from_slice(&bytes).map_err(|e| blob_error(index, e))
}

pub(crate) fn hash_at(row: &Row<'_>, index: usize) -> rusqlite::Result<FileHash> {
    let bytes: Vec<u8> = row.get(index)?;
    FileHash::from_slice(&bytes).map_err(|e| blob_error(index, e))
}

pub(crate) fn path_text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| StoreError::BadPath(path.to_path_buf()))
}
