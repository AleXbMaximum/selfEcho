//! The app in the notification area: the tray, the main window that comes and goes, start at
//! login, and quitting.
//!
//! Closing the window destroys it, so WebView2 and its processes exit and what stays resident is
//! this process alone. Opening it again makes a new one.

use crate::device::{self, HostEvent, Place, Shared};
use selfecho_core::api::{Device, Event, SelfEcho};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder,
    WindowEvent, Wry,
};
use tauri_plugin_autostart::ManagerExt;

pub const MAIN: &str = "main";
const TRAY: &str = "main";
/// `pause` says goodbye to the others; a hung network must not keep selfEcho from quitting.
const QUIT_WAIT: Duration = Duration::from_secs(1);

const OPEN: &str = "open";
const ADD_DEVICE: &str = "add-device";
const SEND_CLIPBOARD: &str = "send-clipboard";
const OPEN_FOLDER: &str = "open-folder";
const PAUSE: &str = "pause";
const SETTINGS: &str = "settings";
const QUIT: &str = "quit";

pub struct Resident {
    window_focused: AtomicBool,
    /// Where the window was when it last closed, for the next one.
    frame: Mutex<Option<Frame>>,
    refresh: mpsc::Sender<()>,
    quitting: AtomicBool,
    exiting: AtomicBool,
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    position: PhysicalPosition<i32>,
    size: LogicalSize<f64>,
}

/// Puts the icon in the notification area. Runs once, on the main thread, before the device opens.
pub fn start(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let (refresh, requests) = mpsc::channel();
    app.manage(Resident {
        window_focused: AtomicBool::new(false),
        frame: Mutex::new(None),
        refresh,
        quitting: AtomicBool::new(false),
        exiting: AtomicBool::new(false),
    });
    let status = Status::read(&app.state::<Shared>());
    TrayIconBuilder::with_id(TRAY)
        .icon(Image::from_bytes(include_bytes!("../icons/32x32.png"))?)
        .tooltip(status.tooltip())
        .menu(&menu(app, &status)?)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => open_window(tray.app_handle()),
            // "away since" is worded relative to now; the pointer reaches the icon before a
            // right click opens the menu, which is then rebuilt with the current time.
            TrayIconEvent::Enter { .. } => self::refresh(tray.app_handle()),
            _ => {}
        })
        .on_menu_event(on_menu)
        .build(app)?;
    let handle = app.clone();
    std::thread::Builder::new().name("selfecho-tray".into()).spawn(move || {
        // Requests that arrive during a rebuild fold into the next one, which reads the latest.
        while requests.recv().is_ok() {
            while requests.try_recv().is_ok() {}
            if let Err(text) = rebuild(&handle) {
                problem(&handle, format!("Could not update the selfEcho icon. {text}"));
            }
        }
    })?;
    crate::notifier::start(app)?;
    Ok(())
}

/// On the core's thread, which this must not hold up.
pub fn on_core_event(app: &AppHandle, event: &Event) {
    match event {
        Event::Added { messages } => crate::notifier::added(app, messages),
        Event::Devices => refresh(app),
        _ => {}
    }
}

/// The device opened, or could not; `core` is `None` then.
pub fn opened(app: &AppHandle, core: Option<&Arc<SelfEcho>>) {
    refresh(app);
    match core {
        Some(core) => {
            if let Err(text) = crate::system::watch_network(core.clone()) {
                problem(app, text);
            }
        }
        // Started at login with no window, the user would not learn why it stopped.
        None => {
            if app.get_webview_window(MAIN).is_none() {
                open_window(app);
            }
        }
    }
}

pub fn paused_changed(app: &AppHandle) {
    refresh(app);
}

fn refresh(app: &AppHandle) {
    if app.state::<Resident>().refresh.send(()).is_err() {
        log::error!("The tray stopped updating.");
    }
}

/// Something the user should know that has no better place: in the window when one listens,
/// otherwise as a notification.
pub fn problem(app: &AppHandle, text: String) {
    if app.state::<Shared>().send(HostEvent::Problem { text: text.clone() }) {
        return;
    }
    if let Err(error) = crate::notifier::show(app, "selfEcho", &text) {
        log::error!("{text} It could not be shown either: {error}");
    }
}

pub fn window_in_front(app: &AppHandle) -> bool {
    app.state::<Resident>().window_focused.load(Ordering::SeqCst)
}

/// Off the caller's thread: on Windows, making a webview inside a tray, menu or window event
/// handler can deadlock (wry#583).
pub fn open_window(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = show_main(&app) {
            problem(&app, format!("Could not open the selfEcho window. {error}"));
        }
    });
}

pub fn show_main(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(MAIN) {
        window.unminimize()?;
        window.show()?;
        return window.set_focus();
    }
    let remembered = *app.state::<Resident>().frame.lock().expect("window frame lock");
    let frame = match remembered {
        Some(frame) if on_screen(app, &frame)? => Some(frame),
        Some(_) | None => None,
    };
    let builder = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("selfEcho")
        .min_inner_size(760.0, 500.0);
    let window = match frame {
        Some(frame) => {
            let window =
                builder.inner_size(frame.size.width, frame.size.height).visible(false).build()?;
            window.set_position(frame.position)?;
            window.show()?;
            window
        }
        None => builder.inner_size(1000.0, 720.0).center().build()?,
    };
    #[cfg(windows)]
    crate::launchers::main_changed(app, true)?;
    window.set_focus()?;
    let handle = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Focused(focused) => {
            handle.state::<Resident>().window_focused.store(*focused, Ordering::SeqCst);
        }
        WindowEvent::CloseRequested { .. } => {
            if let Err(error) = remember_frame(&handle) {
                log::warn!("Could not remember where the window was: {error}");
            }
        }
        WindowEvent::Destroyed => {
            handle.state::<Resident>().window_focused.store(false, Ordering::SeqCst);
            handle.state::<Shared>().window_closed();
            #[cfg(windows)]
            if !handle.state::<Resident>().quitting.load(Ordering::SeqCst) {
                if let Err(error) = crate::launchers::main_changed(&handle, false) {
                    problem(&handle, format!("Could not restore the taskbar icon. {error}"));
                }
            }
        }
        _ => {}
    });
    Ok(())
}

fn remember_frame(app: &AppHandle) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(MAIN) else {
        return Ok(());
    };
    // A maximized or minimized window's frame is not where the user put it.
    if window.is_maximized()? || window.is_minimized()? {
        return Ok(());
    }
    let frame = Frame {
        position: window.outer_position()?,
        size: window.inner_size()?.to_logical(window.scale_factor()?),
    };
    *app.state::<Resident>().frame.lock().expect("window frame lock") = Some(frame);
    Ok(())
}

/// A screen may have been unplugged since. The outer frame extends past the visible one on
/// Windows, so the test point lies a little inside it.
fn on_screen(app: &AppHandle, frame: &Frame) -> tauri::Result<bool> {
    let (x, y) = (i64::from(frame.position.x) + 16, i64::from(frame.position.y) + 16);
    Ok(app.available_monitors()?.iter().any(|monitor| {
        let area = monitor.work_area();
        let (left, top) = (i64::from(area.position.x), i64::from(area.position.y));
        let (width, height) = (i64::from(area.size.width), i64::from(area.size.height));
        (left..left + width).contains(&x) && (top..top + height).contains(&y)
    }))
}

/// Opens the window there. A new window's page learns the place once it subscribes.
pub fn go(app: &AppHandle, place: Place) {
    open_window(app);
    app.state::<Shared>().go(place);
}

pub fn start_at_login(app: &AppHandle) -> Result<bool, String> {
    app.autolaunch()
        .is_enabled()
        .map_err(|e| format!("Could not read whether selfEcho starts when you sign in: {e}"))
}

pub fn set_start_at_login(app: &AppHandle, on: bool) -> Result<(), String> {
    let autolaunch = app.autolaunch();
    let changed = if on { autolaunch.enable() } else { autolaunch.disable() };
    changed.map_err(|e| format!("Could not change whether selfEcho starts when you sign in: {e}"))
}

/// What the tray shows, read afresh each time it is rebuilt.
enum Status {
    Starting,
    Failed,
    Paused,
    Running(Result<Vec<Device>, String>),
}

impl Status {
    fn read(shared: &Shared) -> Self {
        let Some(core) = shared.core() else {
            return if shared.failed() { Self::Failed } else { Self::Starting };
        };
        if core.is_paused() {
            return Self::Paused;
        }
        Self::Running(core.devices().map_err(|e| e.to_string()))
    }

    fn ready(&self) -> bool {
        matches!(self, Self::Paused | Self::Running(_))
    }

    fn alone(&self) -> bool {
        matches!(self, Self::Running(Ok(devices)) if devices.iter().all(|device| device.is_this))
    }

    /// As the Mac's status menu words them.
    fn lines(&self) -> Vec<String> {
        match self {
            Self::Starting => vec!["Starting…".into()],
            Self::Failed => vec!["selfEcho could not start. Open it to see why.".into()],
            Self::Paused => vec!["Paused. Messages you send go out when you resume.".into()],
            Self::Running(Err(text)) => vec![format!("Could not read the devices. {text}")],
            Self::Running(Ok(devices)) => {
                let others: Vec<String> = devices
                    .iter()
                    .filter(|device| !device.is_this)
                    .map(|device| device_line(device).unwrap_or_else(|text| text))
                    .collect();
                if others.is_empty() {
                    vec!["No other devices yet".into()]
                } else {
                    others
                }
            }
        }
    }

    fn tooltip(&self) -> String {
        match self {
            Self::Starting => "selfEcho is starting".into(),
            Self::Failed => "selfEcho could not start".into(),
            Self::Paused => "selfEcho is paused".into(),
            Self::Running(Err(_)) => "selfEcho".into(),
            Self::Running(Ok(devices)) => group_summary(devices),
        }
    }
}

/// The name, then the Mac app's `Format.deviceStatus` in lower case: "iPhone away, 2 to catch up".
fn device_line(device: &Device) -> Result<String, String> {
    let catch_up =
        if device.behind > 0 { format!(", {} to catch up", device.behind) } else { String::new() };
    let status = if device.online {
        format!("online{catch_up}")
    } else if device.behind > 0 {
        format!("away{catch_up}")
    } else {
        match device.last_seen_ms {
            None => "not connected yet".into(),
            Some(seen) => {
                format!("away since {}", crate::clock::moment(seen, crate::clock::now_ms()?)?)
            }
        }
    };
    // A menu takes `&` as the mark of a keyboard shortcut; `&&` shows one.
    Ok(format!("{} {status}", device.name.replace('&', "&&")))
}

/// As the Mac app's `Format.groupSummary`, counting this device.
fn group_summary(devices: &[Device]) -> String {
    if devices.iter().all(|device| device.is_this) {
        return "selfEcho: no other devices yet".into();
    }
    let online = devices.iter().filter(|device| device.is_this || device.online).count();
    format!("selfEcho: {} devices, {online} online", devices.len())
}

fn menu(app: &AppHandle, status: &Status) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    for line in status.lines() {
        menu.append(&MenuItem::new(app, line, false, None::<&str>)?)?;
    }
    if status.alone() {
        menu.append(&MenuItem::with_id(app, ADD_DEVICE, "Add a device…", true, None::<&str>)?)?;
    }
    let ready = status.ready();
    let pause =
        if matches!(status, Status::Paused) { "Resume receiving" } else { "Pause receiving" };
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, OPEN, "Open selfEcho", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, SEND_CLIPBOARD, "Send clipboard", ready, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, OPEN_FOLDER, "Open folder", ready, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, PAUSE, pause, ready, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, SETTINGS, "Settings…", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, QUIT, "Quit selfEcho", true, None::<&str>)?)?;
    Ok(menu)
}

/// Off the main thread: building menu items waits for it.
fn rebuild(app: &AppHandle) -> Result<(), String> {
    let status = Status::read(&app.state::<Shared>());
    let tray = app.tray_by_id(TRAY).ok_or("The icon is gone from the notification area.")?;
    let menu = menu(app, &status).map_err(|e| e.to_string())?;
    tray.set_menu(Some(menu)).map_err(|e| e.to_string())?;
    tray.set_tooltip(Some(status.tooltip())).map_err(|e| e.to_string())
}

fn on_menu(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        OPEN => open_window(app),
        ADD_DEVICE => go(app, Place::AddDevice),
        SEND_CLIPBOARD => run(app, |app| async move {
            let shared = app.state::<Shared>().inner().clone();
            let core = device::core(&shared)?;
            crate::background(move || {
                crate::sending::send_clipboard(&core, &shared, crate::sending::Text::Send, None)
            })
            .await??;
            Ok(())
        }),
        OPEN_FOLDER => run(app, |app| async move {
            let core = device::core(&app.state::<Shared>())?;
            let folder = core.settings().map_err(|e| e.to_string())?.folder;
            crate::files::open(&app, folder).await
        }),
        PAUSE => run(app, |app| async move {
            let shared = app.state::<Shared>().inner().clone();
            let pause = !device::core(&shared)?.is_paused();
            let paused = device::set_paused(&app, &shared, pause).await?;
            shared.send(HostEvent::Paused { paused });
            Ok(())
        }),
        SETTINGS => go(app, Place::Settings),
        QUIT => quit(app),
        _ => {}
    }
}

/// A tray action, off the main thread; its failure goes to the user.
fn run<F>(app: &AppHandle, action: impl FnOnce(AppHandle) -> F)
where
    F: Future<Output = Result<(), String>> + Send + 'static,
{
    let app = app.clone();
    let work = action(app.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(text) = work.await {
            problem(&app, text);
        }
    });
}

pub(crate) fn quit(app: &AppHandle) {
    if app.state::<Resident>().quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(core) = app.state::<Shared>().core() else {
        exit(app);
        return;
    };
    let handle = app.clone();
    std::thread::spawn(move || {
        core.pause();
        exit(&handle);
    });
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(QUIT_WAIT);
        exit(&handle);
    });
}

fn exit(app: &AppHandle) {
    if !app.state::<Resident>().exiting.swap(true, Ordering::SeqCst) {
        app.exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use selfecho_core::api::Platform;

    fn device(name: &str, online: bool, behind: u64, last_seen_ms: Option<i64>) -> Device {
        Device {
            id: name.into(),
            name: name.into(),
            platform: Platform::Iphone,
            is_this: false,
            online,
            ip: None,
            behind,
            last_seen_ms,
        }
    }

    #[test]
    fn device_lines() {
        let cases = [
            ("online", device("iPhone", true, 0, Some(1)), "iPhone online"),
            ("online, behind", device("iPhone", true, 2, Some(1)), "iPhone online, 2 to catch up"),
            ("away, behind", device("iPhone", false, 2, Some(1)), "iPhone away, 2 to catch up"),
            ("never reached", device("Mac", false, 0, None), "Mac not connected yet"),
            ("an ampersand", device("Q&A PC", true, 0, None), "Q&&A PC online"),
        ];
        for (label, device, expected) in cases {
            assert_eq!(device_line(&device), Ok(expected.to_owned()), "{label}");
        }
        let away = device_line(&device("iPhone", false, 0, Some(0))).expect("a line");
        assert!(away.starts_with("iPhone away since "), "away since: {away}");
    }
}
