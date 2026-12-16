//! The few calls that differ by operating system.

use std::path::Path;

/// Bytes a normal process can still write on the volume holding the folder `dir`. Windows takes
/// only a folder here and fails with ERROR_DIRECTORY for a file.
#[cfg(unix)]
pub(crate) fn free_space(dir: &Path) -> std::io::Result<u64> {
    let c_path = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::CString::new(dir.as_os_str().as_bytes()).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "path contains a NUL byte")
        })?
    };
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `c_path` is NUL-terminated and `stats` is a valid out-pointer.
    if unsafe { libc::statvfs(c_path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: statvfs succeeded, so the struct is initialized.
    let stats = unsafe { stats.assume_init() };
    // The field widths differ per platform (u32 on Apple, u64 elsewhere).
    #[allow(clippy::unnecessary_cast)]
    Ok((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(windows)]
pub(crate) fn free_space(dir: &Path) -> std::io::Result<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide = wide(dir)?;
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated; the other two out-pointers may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(available)
}

/// Windows has no leading-dot rule, so `.selfecho` needs the attribute to stay out of sight.
#[cfg(windows)]
pub(crate) fn hide(path: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, INVALID_FILE_ATTRIBUTES,
    };
    let wide = wide(path)?;
    // SAFETY: `wide` is NUL-terminated.
    let attributes = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attributes == INVALID_FILE_ATTRIBUTES {
        return Err(std::io::Error::last_os_error());
    }
    if attributes & FILE_ATTRIBUTE_HIDDEN != 0 {
        return Ok(());
    }
    // SAFETY: as above.
    if unsafe { SetFileAttributesW(wide.as_ptr(), attributes | FILE_ATTRIBUTE_HIDDEN) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn hide(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Tells the system that `file`, open at `path`, came from another device, so that opening a
/// program, script or shortcut in it goes through Gatekeeper first.
///
/// Apple documents no format for the value, only `NSURLQuarantinePropertiesKey`, which would bring
/// Core Foundation and Launch Services into this crate. Through that key macOS 27.3 writes
/// `0081;<seconds since 1970 in hex>;<agent>;<event UUID>`, the layout Eclectic Light describes in
/// <https://eclecticlight.co/2017/12/11/xattr-com-apple-quarantine-the-quarantine-flag/>. 0x0001 is
/// `QTN_FLAG_DOWNLOAD` in WebKit's `Source/WebCore/PAL/pal/spi/mac/QuarantineSPI.h`; 0x0080 is what
/// macOS adds for an app outside the sandbox, which selfEcho is. The UUID names a row that only
/// Launch Services writes into its QuarantineEvents database, so it stays empty, as it does for
/// sandboxed apps. macOS reads this value back with its agent and time.
#[cfg(target_os = "macos")]
pub(crate) fn mark_received(file: &std::fs::File, _path: &Path) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let seconds = selfecho_model::clock::now_ms() / 1000;
    let value = format!("0081;{seconds:08x};selfEcho;");
    // SAFETY: the descriptor is open for as long as `file` lives, the name is NUL-terminated, and
    // `value` is valid for its length.
    let rc = unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            c"com.apple.quarantine".as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// The Mark of the Web, in the form "[MS-FSCC]: Zone.Identifier Stream Name" gives
/// (<https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-fscc/6e3f7352-d11c-4d76-8c39-2516a9df36e8>)
/// and Chromium writes itself (`SetInternetZoneIdentifierDirectly` in
/// `components/services/quarantine/quarantine_win.cc`). Zone 3 is the Internet, where SmartScreen
/// and the Attachment Manager ask before a program, script or shortcut runs. Only NTFS and ReFS
/// keep a second stream; FAT and exFAT refuse it.
#[cfg(windows)]
pub(crate) fn mark_received(_file: &std::fs::File, path: &Path) -> std::io::Result<()> {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n")
}

/// iOS opens no program from a file, and Linux has no mark that a desktop asks about.
#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn mark_received(_file: &std::fs::File, _path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// For the system's calls, ending in NUL. The prefix lifts their limit of 260 characters, which a
/// long file name in a deep folder passes; `std::fs` does the same for its own calls.
#[cfg(windows)]
pub(crate) fn wide(path: &Path) -> std::io::Result<Vec<u16>> {
    use std::{
        os::windows::ffi::OsStrExt,
        path::{Component, Prefix},
    };
    let path = std::path::absolute(path)?;
    let text = path.as_os_str().encode_wide();
    let (prefix, skip) = match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(_) => (r"\\?\", 0),
            // `\\server\share` becomes `\\?\UNC\server\share`.
            Prefix::UNC(..) => (r"\\?\UNC\", 2),
            _ => ("", 0),
        },
        _ => ("", 0),
    };
    Ok(prefix.encode_utf16().chain(text.skip(skip)).chain(Some(0)).collect())
}
