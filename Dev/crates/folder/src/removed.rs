//! Recently removed files: out of the folder, recoverable until they are deleted for good.

use crate::{
    io, name::safe_name, place, stat_of, Folder, FolderError, Result, Saved, Stat, HIDDEN_DIR,
    REMOVED_DIR,
};
use selfecho_model::id::FileHash;
use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    /// Moved. Holds where it is now, relative to the folder.
    Removed(PathBuf),
    /// Left where it is: its size or time is not what selfEcho wrote, so the user changed it.
    Changed,
    /// There is no file there any more.
    Gone,
}

impl Folder {
    /// Takes a file selfEcho wrote out of the folder, unless it changed since.
    pub fn remove(&self, path: &Path, hash: FileHash, expected: Stat) -> Result<Removal> {
        let outside = || FolderError::OutsidePath { path: path.to_path_buf() };
        let names = plain_components(path).ok_or_else(outside)?;
        if names.first().is_some_and(|first| first.eq_ignore_ascii_case(HIDDEN_DIR)) {
            return Err(outside());
        }

        let full = self.root.join(path);
        if names.len() > 1 {
            // A directory inside the folder may be a link to somewhere else.
            let parent = full.parent().ok_or_else(outside)?;
            let canonical = match fs::canonicalize(parent) {
                Ok(p) => p,
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Removal::Gone),
                Err(e) => return Err(io("read", parent)(e)),
            };
            let root = fs::canonicalize(&self.root).map_err(io("read", &self.root))?;
            if !canonical.starts_with(root) {
                return Err(outside());
            }
        }

        let meta = match fs::symlink_metadata(&full) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Removal::Gone),
            Err(e) => return Err(io("read", &full)(e)),
        };
        if !meta.is_file() || stat_of(&meta, &full)? != expected {
            return Ok(Removal::Changed);
        }

        let relative = PathBuf::from(REMOVED_DIR).join(hash.to_string());
        let target = self.root.join(&relative);
        // A leftover under this hash holds the same content, so replacing it loses nothing.
        fs::rename(&full, &target).map_err(io("move", &full))?;

        // The user may have saved over the file between the check and the move. If what was moved
        // is not what was checked, it goes straight back.
        let moved = fs::symlink_metadata(&target).map_err(io("read", &target))?;
        if !moved.is_file() || stat_of(&moved, &target)? != expected {
            let dir = full.parent().ok_or_else(outside)?;
            let name = full.file_name().and_then(|n| n.to_str()).ok_or_else(outside)?;
            place::move_into(dir, &target, name)?;
            return Ok(Removal::Changed);
        }
        Ok(Removal::Removed(relative))
    }

    /// Splits the full path of a removed file into its folder, which may no longer be the one in
    /// use, and its place there.
    pub fn of_removed(full: &Path) -> Option<(Self, PathBuf)> {
        let root = full.ancestors().nth(3)?;
        let place = full.strip_prefix(root).ok()?.to_path_buf();
        Some((Self { root: root.to_path_buf(), reserved: Default::default() }, place))
    }

    /// Every removed file that has not been deleted for good, by its hash.
    pub fn removed(&self) -> Result<Vec<(FileHash, PathBuf, Stat)>> {
        let dir = self.root.join(REMOVED_DIR);
        let mut found = Vec::new();
        for entry in fs::read_dir(&dir).map_err(io("read", &dir))? {
            let name = entry.map_err(io("read", &dir))?.file_name();
            let Some(hash) = name.to_str().and_then(|n| n.parse().ok()) else { continue };
            if let Some(stat) = crate::stat(&dir.join(&name))? {
                found.push((hash, Path::new(REMOVED_DIR).join(&name), stat));
            }
        }
        Ok(found)
    }

    /// Returns a removed file to the folder as `name`, or a free variation of it.
    pub fn put_back(&self, removed: &Path, name: &str) -> Result<Saved> {
        let from = self.removed_file(removed)?;
        // The rename keeps the modification time, so `place` reads the stat after the move.
        self.place(&from, &self.root, &safe_name(name))
    }

    /// Deletes a removed file for good. Deleting one that is already gone succeeds.
    pub fn delete_removed(&self, removed: &Path) -> Result<()> {
        let path = self.removed_file(removed)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io("delete", &path)(e)),
        }
    }

    /// `removed` must be exactly `.selfecho/removed/<file>`: nothing else may be moved or deleted
    /// through these calls.
    fn removed_file(&self, removed: &Path) -> Result<PathBuf> {
        let names = plain_components(removed);
        let ok =
            matches!(&names, Some(n) if n.len() == 3 && n[0] == HIDDEN_DIR && n[1] == "removed");
        if !ok {
            return Err(FolderError::OutsidePath { path: removed.to_path_buf() });
        }
        Ok(self.root.join(removed))
    }
}

/// The components of a relative path made only of names; `None` for `..`, `.`, a root or a
/// drive prefix, and for an empty path.
fn plain_components(path: &Path) -> Option<Vec<&str>> {
    let names = path
        .components()
        .map(|c| match c {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!names.is_empty()).then_some(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn open() -> (tempfile::TempDir, Folder) {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::open(&dir.path().join("Received")).unwrap();
        (dir, folder)
    }

    fn hash(n: u8) -> FileHash {
        FileHash([n; 32])
    }

    fn written(folder: &Folder, name: &str, data: &str) -> Stat {
        folder.save(name, data.as_bytes()).unwrap().stat
    }

    #[test]
    fn remove_and_put_back_round_trip() {
        let (_dir, folder) = open();
        let stat = written(&folder, "doc.txt", "hello");
        let Removal::Removed(removed) = folder.remove(Path::new("doc.txt"), hash(1), stat).unwrap()
        else {
            panic!("not removed");
        };
        assert_eq!(removed, Path::new(".selfecho/removed").join(hash(1).to_string()));
        assert_eq!(folder.removed().unwrap(), [(hash(1), removed.clone(), stat)]);
        let (found, place) = Folder::of_removed(&folder.root().join(&removed)).unwrap();
        assert_eq!((found.root(), &place), (folder.root(), &removed));
        assert!(!folder.root().join("doc.txt").exists());

        // The user saved something under the old name meanwhile.
        fs::write(folder.root().join("doc.txt"), "newer").unwrap();
        let saved = folder.put_back(&removed, "doc.txt").unwrap();
        assert_eq!(saved.path, PathBuf::from("doc (2).txt"));
        assert_eq!(saved.stat, stat);
        assert_eq!(fs::read_to_string(folder.root().join("doc.txt")).unwrap(), "newer");
        assert_eq!(fs::read_to_string(folder.root().join("doc (2).txt")).unwrap(), "hello");
        assert!(!folder.root().join(&removed).exists());
    }

    #[test]
    fn a_changed_file_stays_where_it_is() {
        let (_dir, folder) = open();
        let stat = written(&folder, "a.txt", "hello");
        let path = folder.root().join("a.txt");

        let other_size = Stat { size: stat.size + 1, ..stat };
        assert_eq!(
            folder.remove(Path::new("a.txt"), hash(1), other_size).unwrap(),
            Removal::Changed
        );

        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(stat.modified_ms + 5000))
            .unwrap();
        drop(file);
        assert_eq!(folder.remove(Path::new("a.txt"), hash(1), stat).unwrap(), Removal::Changed);
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello");
    }

    #[test]
    fn missing_is_gone() {
        let (_dir, folder) = open();
        let stat = Stat { size: 1, modified_ms: 1 };
        assert_eq!(folder.remove(Path::new("nope.txt"), hash(1), stat).unwrap(), Removal::Gone);
        assert_eq!(
            folder.remove(Path::new("nodir/nope.txt"), hash(1), stat).unwrap(),
            Removal::Gone
        );
    }

    #[test]
    fn a_directory_is_changed() {
        let (_dir, folder) = open();
        fs::create_dir(folder.root().join("sub")).unwrap();
        let stat = Stat { size: 0, modified_ms: 0 };
        assert_eq!(folder.remove(Path::new("sub"), hash(1), stat).unwrap(), Removal::Changed);
        assert!(folder.root().join("sub").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_changed_and_its_target_untouched() {
        let (dir, folder) = open();
        let outside = dir.path().join("precious.txt");
        fs::write(&outside, "keep me").unwrap();
        let stat = crate::stat(&outside).unwrap().unwrap();
        std::os::unix::fs::symlink(&outside, folder.root().join("link.txt")).unwrap();
        assert_eq!(folder.remove(Path::new("link.txt"), hash(1), stat).unwrap(), Removal::Changed);
        assert!(folder.root().join("link.txt").symlink_metadata().is_ok());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep me");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_through_a_linked_directory_is_refused() {
        let (dir, folder) = open();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("f.txt"), "x").unwrap();
        let stat = crate::stat(&elsewhere.join("f.txt")).unwrap().unwrap();
        std::os::unix::fs::symlink(&elsewhere, folder.root().join("jump")).unwrap();
        let err = folder.remove(Path::new("jump/f.txt"), hash(1), stat).unwrap_err();
        assert!(matches!(err, FolderError::OutsidePath { .. }), "{err:?}");
        assert!(elsewhere.join("f.txt").exists());
    }

    #[test]
    fn paths_that_escape_are_refused() {
        let (dir, folder) = open();
        fs::write(dir.path().join("secret.txt"), "x").unwrap();
        let stat = crate::stat(&dir.path().join("secret.txt")).unwrap().unwrap();
        let absolute = dir.path().join("secret.txt");
        let cases: Vec<&Path> = vec![
            Path::new("../secret.txt"),
            Path::new("a/../../secret.txt"),
            Path::new("./a.txt"),
            Path::new(""),
            Path::new(".selfecho/removed/x"),
            &absolute,
        ];
        for path in cases {
            let err = folder.remove(path, hash(1), stat).unwrap_err();
            assert!(matches!(err, FolderError::OutsidePath { .. }), "{path:?}: {err:?}");
        }
        assert!(dir.path().join("secret.txt").exists());
        for bad in [
            "../x",
            "doc.txt",
            ".selfecho/incoming/x",
            ".selfecho/removed",
            ".selfecho/removed/a/b",
        ] {
            assert!(folder.put_back(Path::new(bad), "n").is_err(), "{bad}");
            assert!(folder.delete_removed(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_leftover_under_the_hash_is_replaced() {
        let (_dir, folder) = open();
        let leftover = folder.root().join(REMOVED_DIR).join(hash(2).to_string());
        fs::write(&leftover, "old copy").unwrap();
        let stat = written(&folder, "b.txt", "same content");
        assert!(matches!(
            folder.remove(Path::new("b.txt"), hash(2), stat).unwrap(),
            Removal::Removed(_)
        ));
        assert_eq!(fs::read_to_string(&leftover).unwrap(), "same content");
    }

    #[test]
    fn delete_removed_is_idempotent() {
        let (_dir, folder) = open();
        let stat = written(&folder, "c.txt", "x");
        let Removal::Removed(removed) = folder.remove(Path::new("c.txt"), hash(3), stat).unwrap()
        else {
            panic!("not removed");
        };
        folder.delete_removed(&removed).unwrap();
        assert!(!folder.root().join(&removed).exists());
        folder.delete_removed(&removed).unwrap();
        assert!(folder.put_back(&removed, "c.txt").is_err());
    }
}
