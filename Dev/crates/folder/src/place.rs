//! Moving a finished file into a directory without ever replacing what is already there.

use crate::{io, name::numbered, FolderError, Result};
use std::{fs, io::ErrorKind, path::Path};

const MAX_VARIATIONS: u32 = 10_000;

/// Moves `from` to `dir/name`, or to the first free `name (2)`, `name (3)`, ... Returns the name
/// used. Another process may take a name at any moment, so a name is claimed by the move itself,
/// never by looking first.
pub(crate) fn move_into(dir: &Path, from: &Path, name: &str) -> Result<String> {
    for n in 1..=MAX_VARIATIONS {
        let candidate = if n == 1 { name.to_owned() } else { numbered(name, n) };
        let to = dir.join(&candidate);
        if move_exclusive(from, &to).map_err(io("move", &to))? {
            return Ok(candidate);
        }
    }
    Err(FolderError::NoFreeName { name: name.to_owned() })
}

/// `Ok(false)` when `to` exists. Never replaces it.
fn move_exclusive(from: &Path, to: &Path) -> std::io::Result<bool> {
    match rename_no_replace(from, to)? {
        Attempt::Moved => Ok(true),
        Attempt::Taken => Ok(false),
        Attempt::Unsupported => reserve_then_rename(from, to),
    }
}

enum Attempt {
    Moved,
    Taken,
    /// The volume cannot rename exclusively (exFAT, some network shares).
    Unsupported,
}

/// For volumes without an exclusive rename: claim the name by creating an empty file with
/// `create_new`, which every filesystem makes atomic, then rename over our own placeholder. A
/// crash between the two leaves an empty file, never a lost one; only a program that overwrites
/// the placeholder inside that gap would lose anything, and it would lose nothing but our
/// zero bytes.
fn reserve_then_rename(from: &Path, to: &Path) -> std::io::Result<bool> {
    match fs::OpenOptions::new().write(true).create_new(true).open(to) {
        Ok(placeholder) => drop(placeholder),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e),
    }
    if let Err(e) = fs::rename(from, to) {
        let _ = fs::remove_file(to);
        return Err(e);
    }
    Ok(true)
}

/// An exclusive lock that fails at once, not blocks, when another handle holds it.
pub(crate) fn lock(file: &fs::File) -> std::io::Result<()> {
    file.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => std::io::Error::new(ErrorKind::WouldBlock, "locked"),
        fs::TryLockError::Error(e) => e,
    })
}

#[cfg(target_vendor = "apple")]
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<Attempt> {
    let (from, to) = (cstring(from)?, cstring(to)?);
    // SAFETY: both pointers are valid NUL-terminated strings that outlive the call.
    let rc = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if rc == 0 {
        return Ok(Attempt::Moved);
    }
    let err = std::io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::EEXIST) => Ok(Attempt::Taken),
        Some(libc::ENOTSUP | libc::EINVAL) => Ok(Attempt::Unsupported),
        _ => Err(err),
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<Attempt> {
    const RENAME_NOREPLACE: libc::c_uint = 1;
    let (from, to) = (cstring(from)?, cstring(to)?);
    // SAFETY: both pointers are valid NUL-terminated strings that outlive the call.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        return Ok(Attempt::Moved);
    }
    let err = std::io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::EEXIST) => Ok(Attempt::Taken),
        Some(libc::ENOSYS | libc::EINVAL | libc::ENOTSUP) => Ok(Attempt::Unsupported),
        _ => Err(err),
    }
}

/// A hard link fails when the name exists, which is the exclusivity; the old name goes after.
#[cfg(all(
    unix,
    not(target_vendor = "apple"),
    not(any(target_os = "linux", target_os = "android"))
))]
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<Attempt> {
    match fs::hard_link(from, to) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(Attempt::Taken),
        Err(e) if matches!(e.raw_os_error(), Some(libc::EPERM | libc::ENOTSUP | libc::ENOSYS)) => {
            return Ok(Attempt::Unsupported)
        }
        Err(e) => return Err(e),
    }
    if let Err(e) = fs::remove_file(from) {
        let _ = fs::remove_file(to);
        return Err(e);
    }
    Ok(Attempt::Moved)
}

#[cfg(unix)]
fn cstring(path: &Path) -> std::io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(ErrorKind::InvalidInput, "path contains a NUL byte"))
}

/// `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` fails when the target exists.
#[cfg(windows)]
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<Attempt> {
    use crate::platform::wide;
    use windows_sys::Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_INVALID_FUNCTION,
            ERROR_NOT_SUPPORTED,
        },
        Storage::FileSystem::MoveFileExW,
    };
    let (from, to_wide) = (wide(from)?, wide(to)?);
    // SAFETY: both buffers are NUL-terminated and outlive the call.
    if unsafe { MoveFileExW(from.as_ptr(), to_wide.as_ptr(), 0) } != 0 {
        return Ok(Attempt::Moved);
    }
    let err = std::io::Error::last_os_error();
    match err.raw_os_error().map(|code| code as u32) {
        Some(ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS) => Ok(Attempt::Taken),
        // Windows reports a target that is a directory or read-only as access denied.
        Some(ERROR_ACCESS_DENIED) if fs::symlink_metadata(to).is_ok() => Ok(Attempt::Taken),
        Some(ERROR_NOT_SUPPORTED | ERROR_INVALID_FUNCTION) => Ok(Attempt::Unsupported),
        _ => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_move_never_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        assert!(!move_exclusive(&from, &to).unwrap());
        assert_eq!(fs::read_to_string(&to).unwrap(), "old");
        assert!(from.exists());
        fs::remove_file(&to).unwrap();
        assert!(move_exclusive(&from, &to).unwrap());
        assert_eq!(fs::read_to_string(&to).unwrap(), "new");
    }

    #[test]
    fn reservation_fallback_never_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        assert!(!reserve_then_rename(&from, &to).unwrap());
        assert_eq!(fs::read_to_string(&to).unwrap(), "old");
        fs::remove_file(&to).unwrap();
        assert!(reserve_then_rename(&from, &to).unwrap());
        assert_eq!(fs::read_to_string(&to).unwrap(), "new");
        assert!(!from.exists());
    }
}
