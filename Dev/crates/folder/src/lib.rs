//! The folder this device saves into, and what cleanup may take out of it. Knows nothing of
//! messages or devices.
//!
//! ```text
//! <folder>/                   what the user sees, under the names the senders used
//! <folder>/.selfecho/incoming  files still arriving, named by hash
//! <folder>/.selfecho/removed   cleaned-up files, recoverable for a while
//! ```
//!
//! Both hidden folders sit inside the folder so that finishing, removing and putting back are
//! renames on one volume: instant, and never half done.

pub mod cleanup;
pub mod hash;
pub mod incoming;
pub mod name;
mod place;
mod platform;
pub mod removed;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::UNIX_EPOCH,
};

#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error("{action} {path}: {source}", path = .path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The bytes that arrived are not the file that was announced.
    #[error("the file that arrived does not match what was sent")]
    Mismatch,
    #[error("not enough space: {needed} bytes needed, {free} free")]
    NoSpace { needed: u64, free: u64 },
    /// Another transfer of the same file is running in this folder.
    #[error("this file is already being received")]
    Busy,
    /// The file never stopped changing, so no hash of it can be trusted.
    #[error("{path} keeps changing, so it cannot be read reliably", path = .path.display())]
    Unsettled { path: PathBuf },
    /// A path that is not inside the folder, or not where this operation allows.
    #[error("{path} is not a place selfEcho may use", path = .path.display())]
    OutsidePath { path: PathBuf },
    /// Every numbered variation of the name is taken.
    #[error("no free name for {name}")]
    NoFreeName { name: String },
    /// The system kept no mark saying that a received file came from another device, so opening it
    /// would not warn before running a program in it.
    #[error(
        "it could not be marked as coming from another device, which some drives cannot store: \
         {source}"
    )]
    Unmarked {
        #[source]
        source: std::io::Error,
    },
}

pub(crate) fn io(action: &'static str, path: &Path) -> impl FnOnce(std::io::Error) -> FolderError {
    let path = path.to_path_buf();
    move |source| FolderError::Io { action, path, source }
}

pub type Result<T> = std::result::Result<T, FolderError>;

/// Size and modification time, which together say whether a file was changed since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub size: u64,
    pub modified_ms: u64,
}

/// A file selfEcho just wrote. `path` is relative to the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub path: PathBuf,
    pub stat: Stat,
}

#[derive(Debug, Clone)]
pub struct Folder {
    root: PathBuf,
    /// Bytes that files on their way still need. Shared by every clone, because each transfer
    /// alone would find the same free space.
    reserved: Arc<AtomicU64>,
}

pub(crate) const HIDDEN_DIR: &str = ".selfecho";
pub(crate) const INCOMING_DIR: &str = ".selfecho/incoming";
pub(crate) const REMOVED_DIR: &str = ".selfecho/removed";

impl Folder {
    /// Creates the folder and its hidden parts when missing.
    pub fn open(root: &Path) -> Result<Self> {
        for dir in [INCOMING_DIR, REMOVED_DIR] {
            let path = root.join(dir);
            fs::create_dir_all(&path).map_err(io("create", &path))?;
        }
        platform::hide(&root.join(HIDDEN_DIR)).map_err(io("hide", &root.join(HIDDEN_DIR)))?;
        Ok(Self { root: root.to_path_buf(), reserved: Arc::default() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Saves bytes that exist nowhere else yet, such as a screenshot.
    pub fn save(&self, name: &str, bytes: &[u8]) -> Result<Saved> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = self.root.join(INCOMING_DIR);
        let (mut file, temp) = loop {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let temp = dir.join(format!("save-{}-{n}", std::process::id()));
            match fs::OpenOptions::new().write(true).create_new(true).open(&temp) {
                Ok(file) => break (file, temp),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io("create", &temp)(e)),
            }
        };
        // `drop_unfinished` skips locked files, so it cannot delete this one mid-write.
        let written = (|| {
            place::lock(&file)?;
            file.write_all(bytes)?;
            file.sync_all()
        })();
        if let Err(e) = written {
            drop(file);
            let _ = fs::remove_file(&temp);
            return Err(io("write", &temp)(e));
        }
        let saved = self.place(&temp, &self.root, &name::safe_name(name));
        drop(file);
        if saved.is_err() {
            let _ = fs::remove_file(&temp);
        }
        saved
    }

    /// Moves `from` into `dir` (inside the folder) under a free variation of the safe `name`.
    pub(crate) fn place(&self, from: &Path, dir: &Path, name: &str) -> Result<Saved> {
        let placed = place::move_into(dir, from, name)?;
        let path = dir.join(&placed);
        let stat = stat(&path)?.ok_or_else(|| {
            io("read", &path)(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the file vanished",
            ))
        })?;
        let relative = path
            .strip_prefix(&self.root)
            .map_err(|_| FolderError::OutsidePath { path: path.clone() })?;
        Ok(Saved { path: relative.to_path_buf(), stat })
    }
}

/// `None` when there is no regular file at `path`. A symlink is not a regular file.
pub fn stat(path: &Path) -> Result<Option<Stat>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => stat_of(&meta, path).map(Some),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io("read", path)(e)),
    }
}

pub(crate) fn stat_of(meta: &fs::Metadata, path: &Path) -> Result<Stat> {
    let modified = meta.modified().map_err(io("read", path))?;
    let since_epoch = modified.duration_since(UNIX_EPOCH).map_err(|_| {
        io("read", path)(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "modified before 1970",
        ))
    })?;
    let modified_ms = u64::try_from(since_epoch.as_millis()).map_err(|_| {
        io("read", path)(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "modification time out of range",
        ))
    })?;
    Ok(Stat { size: meta.len(), modified_ms })
}
