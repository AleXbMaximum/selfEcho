//! Receiving a file: written under its hash in `incoming`, resumed after a break, checked as a
//! whole, marked as coming from another device, then renamed into the folder. Nothing unchecked or
//! unmarked is ever visible in the folder.

use crate::{
    hash::BUFFER, io, name::safe_name, place, platform, Folder, FolderError, Result, Saved,
    INCOMING_DIR,
};
use selfecho_model::id::FileHash;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

/// Kept free after a transfer so that receiving never fills the disk to the last byte.
const RESERVE_BYTES: u64 = 200 * 1024 * 1024;

pub struct Incoming {
    folder: Folder,
    file: File,
    path: PathBuf,
    hash: FileHash,
    size: u64,
    offset: u64,
    hasher: blake3::Hasher,
    reserved: Reserved,
}

/// A share of [`Folder`]'s `reserved` bytes, returned as the file is written or given up.
struct Reserved {
    total: Arc<AtomicU64>,
    bytes: u64,
}

impl Reserved {
    fn release(&mut self, bytes: u64) {
        self.total.fetch_sub(bytes, Ordering::AcqRel);
        self.bytes -= bytes;
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        self.release(self.bytes);
    }
}

impl Folder {
    /// Starts or resumes receiving `hash`. Bytes left by an earlier attempt are hashed again, so
    /// `offset()` is where the sender should continue. Fails early when the disk cannot hold it.
    pub fn receive(&self, hash: FileHash, size: u64) -> Result<Incoming> {
        let dir = self.root.join(INCOMING_DIR);
        let path = dir.join(hash.to_string());
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(io("open", &path))?;
        // Held until the Incoming is dropped. Without it two transfers of one hash would append
        // to the same file and each corrupt the other.
        place::lock(&file).map_err(|e| match e.kind() {
            std::io::ErrorKind::WouldBlock => FolderError::Busy,
            _ => io("lock", &path)(e),
        })?;

        let length = file.metadata().map_err(io("read", &path))?.len();
        let mut hasher = blake3::Hasher::new();
        let mut offset = 0;
        if length > size {
            file.set_len(0).map_err(io("write", &path))?;
        } else {
            let mut buffer = vec![0u8; BUFFER];
            let mut remaining = length;
            while remaining > 0 {
                let want = buffer.len().min(usize::try_from(remaining).unwrap_or(usize::MAX));
                let n = file.read(&mut buffer[..want]).map_err(io("read", &path))?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
                offset += n as u64;
                remaining -= n as u64;
            }
            // The file may have shrunk under us; what was hashed is what stays.
            file.set_len(offset).map_err(io("write", &path))?;
        }
        file.seek(SeekFrom::Start(offset)).map_err(io("write", &path))?;

        // Reserved before looking, so that of two that start together at least one sees the other.
        let needed = size - offset;
        let reserved = Reserved { total: self.reserved.clone(), bytes: needed };
        let others = self.reserved.fetch_add(needed, Ordering::AcqRel);
        let free = platform::free_space(&dir).map_err(io("read", &dir))?.saturating_sub(others);
        if free < needed.saturating_add(RESERVE_BYTES) {
            return Err(FolderError::NoSpace { needed, free });
        }
        Ok(Incoming { folder: self.clone(), file, path, hash, size, offset, hasher, reserved })
    }

    /// Deletes unfinished files whose hash is not in `wanted`.
    pub fn drop_unfinished(&self, wanted: &[FileHash]) -> Result<()> {
        let dir = self.root.join(INCOMING_DIR);
        for entry in fs::read_dir(&dir).map_err(io("read", &dir))? {
            let entry = entry.map_err(io("read", &dir))?;
            let path = entry.path();
            let is_wanted = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<FileHash>().ok())
                .is_some_and(|h| wanted.contains(&h));
            if is_wanted || !entry.file_type().map_err(io("read", &path))?.is_file() {
                continue;
            }
            remove_if_idle(&path)?;
        }
        Ok(())
    }

    /// A cancellation must leave other transfers and concurrent saves alone.
    pub fn discard_partial(&self, hash: FileHash) -> Result<()> {
        let path = self.root.join(INCOMING_DIR).join(hash.to_string());
        remove_if_idle(&path)
    }
}

fn remove_if_idle(path: &Path) -> Result<()> {
    let file = match OpenOptions::new().read(true).write(true).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io("open", path)(e)),
    };
    match place::lock(&file) {
        Ok(()) => {}
        // A transfer or save is using it right now.
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
        Err(e) => return Err(io("lock", path)(e)),
    }
    // Deleted while the lock is held: a transfer that starts now must not get this file.
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io("delete", path)(e)),
    }
    Ok(())
}

impl Incoming {
    /// The announced size.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Bytes on disk and hashed so far; it grows with every accepted `write`, so
    /// `offset() == size()` means every byte arrived. Dropping without `finish` keeps the file
    /// for the next `receive`.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Appends at `offset()`. Bytes beyond the announced size are refused and nothing is written.
    /// After an error, drop this and call `receive` again: the file on disk is the truth.
    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let end = self
            .offset
            .checked_add(bytes.len() as u64)
            .filter(|&end| end <= self.size)
            .ok_or(FolderError::Mismatch)?;
        if let Err(e) = self.file.write_all(bytes) {
            return Err(io("write", &self.path)(e));
        }
        self.hasher.update(bytes);
        self.offset = end;
        self.reserved.release(bytes.len() as u64);
        Ok(())
    }

    /// Checks size and hash, then moves the file into the folder as `name`, or a free variation of
    /// it. On a mismatch the bytes are deleted, so the next attempt starts over.
    pub fn finish(self, name: &str) -> Result<Saved> {
        if self.offset != self.size || FileHash(*self.hasher.finalize().as_bytes()) != self.hash {
            let Incoming { file, path, .. } = self;
            drop(file);
            fs::remove_file(&path).map_err(io("delete", &path))?;
            return Err(FolderError::Mismatch);
        }
        // Without the sync a crash could leave a correctly named file with unwritten blocks.
        self.file.sync_all().map_err(io("write", &self.path))?;
        // Before the rename, so that the file is never in the folder without its mark.
        platform::mark_received(&self.file, &self.path)
            .map_err(|source| FolderError::Unmarked { source })?;
        let saved = self.folder.place(&self.path, &self.folder.root, &safe_name(name))?;
        drop(self.file);
        Ok(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash_of(data: &[u8]) -> FileHash {
        FileHash(*blake3::hash(data).as_bytes())
    }

    fn open() -> (tempfile::TempDir, Folder) {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::open(&dir.path().join("Received")).unwrap();
        (dir, folder)
    }

    fn receive_all(folder: &Folder, data: &[u8], name: &str) -> Result<Saved> {
        let mut incoming = folder.receive(hash_of(data), data.len() as u64)?;
        let from = incoming.offset() as usize;
        incoming.write(&data[from..])?;
        incoming.finish(name)
    }

    fn incoming_names(folder: &Folder) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder.root().join(INCOMING_DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn transfers_at_the_same_time_do_not_count_on_the_same_free_space() {
        let (_dir, folder) = open();
        let free = platform::free_space(folder.root()).unwrap();
        let most = free / 10 * 7;
        let first = folder.receive(FileHash([1; 32]), most).unwrap();
        assert!(matches!(
            folder.clone().receive(FileHash([2; 32]), most),
            Err(FolderError::NoSpace { .. })
        ));
        drop(first);
        folder.receive(FileHash([2; 32]), most).unwrap();
    }

    #[test]
    fn receives_checks_and_saves() {
        let (_dir, folder) = open();
        let data = b"hello world".repeat(1000);
        let saved = receive_all(&folder, &data, "../evil/note.txt").unwrap();
        assert_eq!(saved.path, PathBuf::from("note.txt"));
        assert_eq!(fs::read(folder.root().join(&saved.path)).unwrap(), data);
        assert_eq!(saved.stat, crate::stat(&folder.root().join("note.txt")).unwrap().unwrap());
        assert!(incoming_names(&folder).is_empty());
    }

    #[cfg(target_os = "macos")]
    fn quarantine(path: &std::path::Path) -> Option<String> {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        let mut value = [0u8; 256];
        // SAFETY: both names are NUL-terminated and `value` is writable for its length.
        let n = unsafe {
            libc::getxattr(
                path.as_ptr(),
                c"com.apple.quarantine".as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                0,
            )
        };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            assert_eq!(err.raw_os_error(), Some(libc::ENOATTR), "{err}");
            return None;
        }
        Some(String::from_utf8(value[..n as usize].to_vec()).unwrap())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_received_file_is_quarantined() {
        let (_dir, folder) = open();
        let seconds = || selfecho_model::clock::now_ms() / 1000;
        let before = seconds();
        let received = receive_all(&folder, b"#!/bin/sh\n", "run.command").unwrap();
        let after = seconds();
        let made_here = folder.save("note.txt", b"made on this device").unwrap();

        let value = quarantine(&folder.root().join(&received.path)).unwrap();
        let fields: Vec<&str> = value.split(';').collect();
        let [flags, time, agent, event] = fields[..] else { panic!("{value}") };
        assert_eq!((flags, agent, event), ("0081", "selfEcho", ""), "{value}");
        assert_eq!(time.len(), 8, "{value}");
        let time = u64::from_str_radix(time, 16).unwrap();
        assert!((before..=after).contains(&time), "{time:x} outside {before:x}..={after:x}");
        assert_eq!(quarantine(&folder.root().join(&made_here.path)), None);
    }

    #[cfg(windows)]
    fn zone_identifier(path: &std::path::Path) -> Option<String> {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        match fs::read_to_string(stream) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => panic!("{e}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn only_a_received_file_carries_the_mark_of_the_web() {
        let (_dir, folder) = open();
        let received = receive_all(&folder, b"MZ", "setup.exe").unwrap();
        let made_here = folder.save("note.txt", b"made on this device").unwrap();
        assert_eq!(
            zone_identifier(&folder.root().join(&received.path)).as_deref(),
            Some("[ZoneTransfer]\r\nZoneId=3\r\n")
        );
        assert_eq!(zone_identifier(&folder.root().join(&made_here.path)), None);
    }

    #[test]
    fn an_empty_file_can_be_received() {
        let (_dir, folder) = open();
        let saved = receive_all(&folder, b"", "empty").unwrap();
        assert_eq!(saved.stat.size, 0);
    }

    #[test]
    fn resumes_after_a_break() {
        let (_dir, folder) = open();
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut first = folder.receive(hash_of(&data), data.len() as u64).unwrap();
        assert_eq!((first.offset(), first.size()), (0, data.len() as u64));
        first.write(&data[..70_000]).unwrap();
        drop(first);

        let mut second = folder.receive(hash_of(&data), data.len() as u64).unwrap();
        assert_eq!(second.offset(), 70_000);
        second.write(&data[70_000..]).unwrap();
        let saved = second.finish("big.bin").unwrap();
        assert_eq!(fs::read(folder.root().join(saved.path)).unwrap(), data);
    }

    #[test]
    fn a_leftover_longer_than_announced_is_discarded() {
        let (_dir, folder) = open();
        let data = b"short";
        let leftover = folder.root().join(INCOMING_DIR).join(hash_of(data).to_string());
        fs::write(&leftover, b"much longer than the announced size").unwrap();
        let incoming = folder.receive(hash_of(data), data.len() as u64).unwrap();
        assert_eq!(incoming.offset(), 0);
        assert_eq!(fs::metadata(&leftover).unwrap().len(), 0);
    }

    #[test]
    fn a_wrong_hash_deletes_the_bytes_and_saves_nothing() {
        let (_dir, folder) = open();
        let mut incoming = folder.receive(hash_of(b"expected"), 8).unwrap();
        incoming.write(b"tampered").unwrap();
        assert!(matches!(incoming.finish("x.txt"), Err(FolderError::Mismatch)));
        assert!(incoming_names(&folder).is_empty());
        assert!(!folder.root().join("x.txt").exists());
    }

    #[test]
    fn too_few_bytes_is_a_mismatch() {
        let (_dir, folder) = open();
        let mut incoming = folder.receive(hash_of(b"abcdef"), 6).unwrap();
        incoming.write(b"abc").unwrap();
        assert!(matches!(incoming.finish("x"), Err(FolderError::Mismatch)));
        assert!(incoming_names(&folder).is_empty());
    }

    #[test]
    fn more_bytes_than_announced_are_refused() {
        let (_dir, folder) = open();
        let mut incoming = folder.receive(hash_of(b"abcd"), 4).unwrap();
        incoming.write(b"ab").unwrap();
        assert!(matches!(incoming.write(b"cdE"), Err(FolderError::Mismatch)));
        assert_eq!(incoming.offset(), 2);
        incoming.write(b"cd").unwrap();
        incoming.finish("x").unwrap();
    }

    #[test]
    fn two_transfers_of_one_hash_cannot_overlap() {
        let (_dir, folder) = open();
        let first = folder.receive(hash_of(b"data"), 4).unwrap();
        assert!(matches!(folder.receive(hash_of(b"data"), 4), Err(FolderError::Busy)));
        drop(first);
        folder.receive(hash_of(b"data"), 4).unwrap();
    }

    #[test]
    fn refuses_a_file_the_disk_cannot_hold() {
        let (_dir, folder) = open();
        let err = folder.receive(hash_of(b"x"), u64::MAX / 2).err().unwrap();
        assert!(matches!(err, FolderError::NoSpace { .. }), "{err:?}");
    }

    #[test]
    fn same_name_never_overwrites() {
        let (_dir, folder) = open();
        let a = receive_all(&folder, b"first", "photo.png").unwrap();
        let b = receive_all(&folder, b"second", "photo.png").unwrap();
        let c = receive_all(&folder, b"third", "photo.png").unwrap();
        assert_eq!(
            [a.path, b.path, c.path],
            [
                PathBuf::from("photo.png"),
                PathBuf::from("photo (2).png"),
                PathBuf::from("photo (3).png")
            ]
        );
        assert_eq!(fs::read(folder.root().join("photo.png")).unwrap(), b"first");
        assert_eq!(fs::read(folder.root().join("photo (2).png")).unwrap(), b"second");
        assert_eq!(fs::read(folder.root().join("photo (3).png")).unwrap(), b"third");
    }

    #[test]
    fn a_user_file_with_the_name_survives() {
        let (_dir, folder) = open();
        fs::write(folder.root().join("mine.txt"), "user's own").unwrap();
        let saved = receive_all(&folder, b"received", "mine.txt").unwrap();
        assert_eq!(saved.path, PathBuf::from("mine (2).txt"));
        assert_eq!(fs::read_to_string(folder.root().join("mine.txt")).unwrap(), "user's own");
    }

    #[test]
    fn two_threads_finishing_one_name_keep_both_files() {
        for round in 0..20 {
            let (_dir, folder) = open();
            let (a, b) =
                (format!("alpha {round}").into_bytes(), format!("bravo {round}").into_bytes());
            let paths = std::thread::scope(|scope| {
                let ta = scope.spawn(|| receive_all(&folder, &a, "same.txt").unwrap().path);
                let tb = scope.spawn(|| receive_all(&folder, &b, "same.txt").unwrap().path);
                [ta.join().unwrap(), tb.join().unwrap()]
            });
            assert_ne!(paths[0], paths[1]);
            let mut contents: Vec<Vec<u8>> =
                paths.iter().map(|p| fs::read(folder.root().join(p)).unwrap()).collect();
            contents.sort();
            let mut want = vec![a, b];
            want.sort();
            assert_eq!(contents, want);
        }
    }

    #[test]
    fn save_stores_bytes_under_a_safe_name() {
        let (_dir, folder) = open();
        let one = folder.save("Screenshot: 1.png", b"png").unwrap();
        let two = folder.save("Screenshot: 1.png", b"png2").unwrap();
        assert_eq!(one.path, PathBuf::from("Screenshot_ 1.png"));
        assert_eq!(two.path, PathBuf::from("Screenshot_ 1 (2).png"));
        assert!(incoming_names(&folder).is_empty());
    }

    #[test]
    fn drop_unfinished_keeps_wanted_and_busy_files() {
        let (_dir, folder) = open();
        let (wanted, other, busy) = (hash_of(b"w"), hash_of(b"o"), hash_of(b"b"));
        for h in [wanted, other] {
            let mut incoming = folder.receive(h, 10).unwrap();
            incoming.write(b"ab").unwrap();
        }
        let _active = folder.receive(busy, 10).unwrap();
        fs::write(folder.root().join(INCOMING_DIR).join("save-stale"), b"x").unwrap();
        folder.discard_partial(other).unwrap();
        folder.discard_partial(busy).unwrap();
        assert_eq!(incoming_names(&folder).len(), 3);
        folder.drop_unfinished(&[wanted]).unwrap();
        let mut want = vec![wanted.to_string(), busy.to_string()];
        want.sort();
        assert_eq!(incoming_names(&folder), want);
    }
}
