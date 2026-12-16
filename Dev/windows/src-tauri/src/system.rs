//! What the host asks of the operating system: this computer's name, word of network changes
//! and wakes, and a last message when the app cannot start.

use selfecho_core::api::SelfEcho;
use std::sync::Arc;

/// For a failure before there is a window or a tray icon. A release build has no console.
#[cfg(windows)]
pub fn fatal(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("selfEcho"));
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR)
    };
}

#[cfg(not(windows))]
pub fn fatal(text: &str) {
    eprintln!("{text}");
}

/// The name as the user typed it, which the other devices show.
#[cfg(windows)]
pub fn computer_name() -> Result<String, String> {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNameDnsHostname, GetComputerNameExW,
    };
    let failed = || format!("Could not read this PC's name: {}", std::io::Error::last_os_error());
    let mut length = 0u32;
    // Asked with no buffer, it fails and gives the length the name needs, its terminator included.
    unsafe { GetComputerNameExW(ComputerNameDnsHostname, std::ptr::null_mut(), &mut length) };
    let mut buffer = vec![0u16; length as usize];
    if unsafe { GetComputerNameExW(ComputerNameDnsHostname, buffer.as_mut_ptr(), &mut length) } == 0
    {
        return Err(failed());
    }
    buffer.truncate(length as usize);
    let name = String::from_utf16(&buffer).map_err(|_| failed())?;
    if name.is_empty() {
        return Err("This PC has no name. Give it one in Settings, System, About.".into());
    }
    Ok(name)
}

#[cfg(not(windows))]
pub fn computer_name() -> Result<String, String> {
    let mut buffer = [0u8; 256];
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return Err(format!("Could not read the host name: {}", std::io::Error::last_os_error()));
    }
    let end = buffer.iter().position(|&byte| byte == 0).unwrap_or(buffer.len());
    let host = std::str::from_utf8(&buffer[..end])
        .map_err(|_| "The host name is not valid UTF-8.".to_owned())?;
    let name = host.split_once('.').map_or(host, |(first, _)| first);
    if name.is_empty() {
        return Err("This computer has no host name.".into());
    }
    Ok(name.to_owned())
}

/// Tells the core when a network interface changes or the PC wakes, so it looks for the others at
/// once. Both registrations last as long as the process.
#[cfg(windows)]
pub fn watch_network(core: Arc<SelfEcho>) -> Result<(), String> {
    use std::ffi::c_void;
    use std::sync::mpsc;
    use windows_sys::Win32::Foundation::NO_ERROR;
    use windows_sys::Win32::NetworkManagement::IpHelper::NotifyIpInterfaceChange;
    use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;
    use windows_sys::Win32::System::Power::{
        PowerRegisterSuspendResumeNotification, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK;

    // One change brings several callbacks, from each interface and address family; they are told
    // to the core once, after they settle.
    const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);

    let (changed, changes) = mpsc::channel::<()>();
    std::thread::Builder::new()
        .name("selfecho-network".into())
        .spawn(move || {
            while changes.recv().is_ok() {
                std::thread::sleep(SETTLE);
                while changes.try_recv().is_ok() {}
                core.network_changed();
            }
        })
        .map_err(|e| format!("Could not start watching the network: {e}"))?;

    let changed: &'static mpsc::Sender<()> = Box::leak(Box::new(changed));
    let context = std::ptr::from_ref(changed).cast::<c_void>();
    let mut handle = std::ptr::null_mut();
    let status = unsafe {
        NotifyIpInterfaceChange(AF_UNSPEC, Some(interface_changed), context, false, &mut handle)
    };
    if status != NO_ERROR {
        return Err(format!(
            "Could not watch the network: {}",
            std::io::Error::from_raw_os_error(status as i32)
        ));
    }
    let subscription: &'static mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS =
        Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_changed),
            Context: context.cast_mut(),
        }));
    let mut registration = std::ptr::null_mut();
    let status = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            std::ptr::from_mut(subscription).cast(),
            &mut registration,
        )
    };
    if status != NO_ERROR {
        return Err(format!(
            "Could not watch for the PC waking up: {}",
            std::io::Error::from_raw_os_error(status as i32)
        ));
    }
    Ok(())
}

/// A test run on a Mac does without: the Mac app watches the network itself.
#[cfg(not(windows))]
pub fn watch_network(_core: Arc<SelfEcho>) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
fn report_change(context: *const std::ffi::c_void) {
    // SAFETY: the context is the sender `watch_network` leaked for these callbacks.
    let changed = unsafe { &*context.cast::<std::sync::mpsc::Sender<()>>() };
    if changed.send(()).is_err() {
        log::error!("The network watcher stopped; network changes go unnoticed.");
    }
}

#[cfg(windows)]
unsafe extern "system" fn interface_changed(
    context: *const std::ffi::c_void,
    _row: *const windows_sys::Win32::NetworkManagement::IpHelper::MIB_IPINTERFACE_ROW,
    _kind: windows_sys::Win32::NetworkManagement::IpHelper::MIB_NOTIFICATION_TYPE,
) {
    report_change(context);
}

#[cfg(windows)]
unsafe extern "system" fn power_changed(
    context: *const std::ffi::c_void,
    kind: u32,
    _setting: *const std::ffi::c_void,
) -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    };
    if kind == PBT_APMRESUMEAUTOMATIC || kind == PBT_APMRESUMESUSPEND {
        report_change(context);
    }
    windows_sys::Win32::Foundation::NO_ERROR
}
