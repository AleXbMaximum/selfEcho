//! Hashing a file that another program may still be writing.

use crate::{io, stat_of, FolderError, Result, Stat};
use selfecho_model::id::FileHash;
use std::{fs::File, io::Read, path::Path};

/// Reads after the first, when the file changed underneath.
const RETRIES: usize = 3;
pub(crate) const BUFFER: usize = 1 << 20;

/// Hashes the file and returns the stat the hash belongs to. Reads it again, a bounded number of
/// times, when it changed underneath; an error says so when it never settles.
pub fn hash_file(path: &Path) -> Result<(FileHash, Stat)> {
    for _ in 0..=RETRIES {
        if let Some(settled) = hash_once(path)? {
            return Ok(settled);
        }
    }
    Err(FolderError::Unsettled { path: path.to_path_buf() })
}

pub fn hash_bytes(bytes: &[u8]) -> FileHash {
    FileHash(*blake3::hash(bytes).as_bytes())
}

/// `None` when the file changed while it was read.
fn hash_once(path: &Path) -> Result<Option<(FileHash, Stat)>> {
    let mut file = File::open(path).map_err(io("open", path))?;
    let before_meta = file.metadata().map_err(io("read", path))?;
    if !before_meta.is_file() {
        return Err(io("read", path)(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        )));
    }
    let before = stat_of(&before_meta, path)?;

    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; BUFFER];
    let mut read_total = 0u64;
    // Reading only what the first stat announced keeps a file that grows faster than it can be
    // read from holding this loop open; the second stat then reports the growth.
    while read_total < before.size {
        let want =
            buffer.len().min(usize::try_from(before.size - read_total).unwrap_or(usize::MAX));
        let n = file.read(&mut buffer[..want]).map_err(io("read", path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        read_total += n as u64;
    }

    let after = stat_of(&file.metadata().map_err(io("read", path))?, path)?;
    if after != before || read_total != before.size {
        return Ok(None);
    }
    Ok(Some((FileHash(*hasher.finalize().as_bytes()), after)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn hashes_content_and_reports_its_stat() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        let data = vec![7u8; BUFFER * 2 + 5];
        std::fs::write(&path, &data).unwrap();
        let (hash, stat) = hash_file(&path).unwrap();
        assert_eq!(hash, FileHash(*blake3::hash(&data).as_bytes()));
        assert_eq!(stat.size, data.len() as u64);
        assert_eq!(crate::stat(&path).unwrap(), Some(stat));
    }

    #[test]
    fn empty_file_and_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty");
        std::fs::write(&path, b"").unwrap();
        assert_eq!(hash_file(&path).unwrap().0, FileHash(*blake3::hash(b"").as_bytes()));
        assert!(hash_file(dir.path()).is_err());
        assert!(hash_file(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn a_file_that_keeps_growing_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("growing");
        std::fs::write(&path, vec![1u8; BUFFER * 4]).unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    file.write_all(&[2u8; 4096]).unwrap();
                    // Without a pause the file outgrows the reader and fills gigabytes of disk.
                    std::thread::sleep(std::time::Duration::from_micros(100));
                }
            });
            let result = hash_file(&path);
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            assert!(matches!(result, Err(FolderError::Unsettled { .. })), "{result:?}");
        });
    }
}
