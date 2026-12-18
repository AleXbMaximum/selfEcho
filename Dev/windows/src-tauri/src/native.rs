//! One WPF process per open window. Only inherited anonymous pipes connect it to this host.
//! The listener must never wait for a paint, a file dialog or a blocked pipe.
use crate::{device::Shared, ipc, resident};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
    Win32WindowHandle, WindowHandle,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    num::NonZeroIsize,
    process::{Command, Stdio},
    sync::{mpsc, Mutex},
};
use tauri::{
    ipc::{Channel, InvokeResponseBody},
    AppHandle, Manager,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetWindowThreadProcessId,
};

#[derive(Default)]
pub struct Desktop(Mutex<Session>);

#[derive(Default)]
struct Session {
    window: Option<Window>,
    bounds: Option<Bounds>,
}

struct Window {
    pid: u32,
    handle: Option<Owner>,
    output: mpsc::Sender<String>,
}

#[derive(Clone, Copy, Deserialize, serde::Serialize)]
struct Bounds {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

#[derive(Clone, Copy)]
pub struct Owner(pub NonZeroIsize);

impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
        // The child owns this HWND. It is only borrowed to parent native system dialogs.
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

pub fn owner(app: &AppHandle) -> Option<Owner> {
    app.state::<Desktop>().0.lock().expect("window lock").window.as_ref()?.handle
}

pub fn is_open(app: &AppHandle) -> bool {
    app.state::<Desktop>().0.lock().expect("window lock").window.is_some()
}

pub fn control(app: &AppHandle, message: Value) -> Result<(), String> {
    let desktop = app.state::<Desktop>();
    let session = desktop.0.lock().expect("window lock");
    let window = session.window.as_ref().ok_or("The chat window has closed.")?;
    window.output.send(message.to_string()).map_err(|_| "The chat window is closing.".into())
}

pub fn taskbar(app: &AppHandle, enabled: bool) -> Result<(), String> {
    control(app, json!({"kind": "taskbar", "enabled": enabled}))
}

pub fn show_main(app: &AppHandle) -> io::Result<()> {
    let desktop = app.state::<Desktop>();
    let mut session = desktop.0.lock().expect("window lock");
    if let Some(window) = session.window.as_ref() {
        // A tray click gives the host permission to bring its companion to the front.
        unsafe { AllowSetForegroundWindow(window.pid) };
        return window.output.send(json!({"kind": "show"}).to_string()).map_err(io::Error::other);
    }
    let exe = std::env::current_exe()?.with_extension("Window.exe");
    let mut child = Command::new(exe).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let pid = child.id();
    let mut input = child.stdin.take().expect("piped input");
    let reader = BufReader::new(child.stdout.take().expect("piped output"));
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in rx {
            if writeln!(input, "{line}").is_err() {
                // Closing stdin also tells a surviving window that its host went away.
                break;
            }
        }
    });
    let bounds = session.bounds;
    session.window = Some(Window { pid, handle: None, output: tx.clone() });
    drop(session);
    let handle = app.clone();
    std::thread::spawn(move || {
        let result = serve(&handle, reader, tx, pid, bounds);
        if result.is_err() {
            if let Err(error) = child.kill() {
                log::warn!("Could not close the disconnected window. {error}");
            }
        }
        let status = child.wait();
        let desktop = handle.state::<Desktop>();
        let mut session = desktop.0.lock().expect("window lock");
        session.window = None;
        resident::window_closed(&handle);
        drop(session);
        match (result, status) {
            (Err(error), _) => resident::problem(&handle, error),
            (_, Err(error)) => resident::problem(&handle, format!("Lost the window. {error}")),
            (_, Ok(status)) if !status.success() => resident::problem(
                &handle,
                format!("The native window closed unexpectedly ({status})."),
            ),
            _ => {}
        }
    });
    crate::launchers::main_changed(app, true).map_err(io::Error::other)
}

#[derive(Deserialize)]
struct Request {
    id: u64,
    command: String,
    args: Value,
}

fn serve(
    app: &AppHandle,
    mut reader: impl BufRead,
    tx: mpsc::Sender<String>,
    pid: u32,
    bounds: Option<Bounds>,
) -> Result<(), String> {
    let events = tx.clone();
    let channel = Channel::new(move |event| {
        let InvokeResponseBody::Json(body) = event else {
            return Err(io::Error::other("Expected a JSON window event.").into());
        };
        events.send(format!(r#"{{"event":{body}}}"#)).map_err(|_| {
            io::Error::new(io::ErrorKind::BrokenPipe, "The chat window closed.").into()
        })
    });
    let phase = app.state::<Shared>().subscribe(channel);
    tx.send(json!({"kind":"start", "phase":phase, "bounds": bounds}).to_string())
        .map_err(|_| "The native window did not start.")?;
    loop {
        let mut line = String::new();
        let size = reader
            .by_ref()
            .take(16 * 1024 * 1024)
            .read_line(&mut line)
            .map_err(|_| "Could not read from the native window.")?;
        if size == 0 {
            return Ok(());
        }
        if !line.ends_with('\n') {
            return Err("The native window sent an incomplete request.".into());
        }
        // Parser errors can contain the original input, including an invitation code.
        let request: Request = serde_json::from_str(&line)
            .map_err(|_| "The native window sent an invalid request.")?;
        let args = request.args;
        match request.command.as_str() {
            "handle" => {
                let hwnd: NonZeroIsize = argument(&args, "hwnd")?;
                let mut actual = 0;
                unsafe { GetWindowThreadProcessId(hwnd.get() as _, &mut actual) };
                if actual != pid {
                    return Err("Could not identify the native window.".into());
                }
                let desktop = app.state::<Desktop>();
                let mut session = desktop.0.lock().expect("window lock");
                if let Some(window) = session.window.as_mut() {
                    window.handle = Some(Owner(hwnd));
                }
            }
            "bounds" => {
                app.state::<Desktop>().0.lock().expect("window lock").bounds =
                    Some(argument(&args, "bounds")?);
            }
            "focus" => resident::focused(app, argument(&args, "active")?),
            command => {
                let ordered = matches!(
                    command,
                    "invite" | "stop_inviting" | "set_recording_shortcut" | "set_shortcuts"
                );
                let command = command.to_owned();
                let app = app.clone();
                let output = tx.clone();
                let work = async move {
                    let id = request.id;
                    let reply = match dispatch(app, &command, &args).await {
                        Ok(value) => json!({"id":id,"result":value}),
                        Err(error) => json!({"id":id,"error":error}),
                    };
                    // A pending read can outlive the window that requested it.
                    let _ = output.send(reply.to_string());
                };
                if ordered {
                    // The last invite and shortcut operation must finish before the close cleanup.
                    tauri::async_runtime::block_on(work);
                } else {
                    tauri::async_runtime::spawn(work);
                }
            }
        }
    }
}

fn argument<T: serde::de::DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    args.get(name)
        .cloned()
        .and_then(|arg| serde_json::from_value(arg).ok())
        .ok_or_else(|| format!("The window sent an invalid {name} argument."))
}

async fn dispatch(app: AppHandle, command: &str, args: &Value) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    macro_rules! arg {
        ($name:ident) => {
            argument(args, stringify!($name))?
        };
    }
    // Keep the UI transport separate from validation and core operations in ipc.
    macro_rules! call {
        ($name:ident $(, $param:expr)*) => {{
            let value = ipc::$name($($param),*).await?;
            serde_json::to_value(value).map_err(|_| "Could not encode the window response.".into())
        }};
    }
    match command {
        "messages" => {
            call!(messages, shared, arg!(conversation), arg!(filter), arg!(before), arg!(limit))
        }
        "search" => call!(search, shared, arg!(words), arg!(limit)),
        "send_text" => call!(send_text, shared, arg!(text), arg!(to)),
        "send_files" => call!(send_files, shared, arg!(paths), arg!(to)),
        "send_clipboard" => call!(send_clipboard, shared, arg!(to)),
        "forward" => call!(forward, shared, arg!(message), arg!(to)),
        "get_file" => call!(get_file, shared, arg!(hash)),
        "stop_file" => call!(stop_file, shared, arg!(hash)),
        "set_kept" => call!(set_kept, shared, arg!(message), arg!(kept)),
        "recall" => call!(recall, shared, arg!(message)),
        "removed_files" => call!(removed_files, shared),
        "put_back" => call!(put_back, shared, arg!(hash)),
        "devices" => call!(devices, shared),
        "remove_device" => call!(remove_device, shared, arg!(id)),
        "invite" => call!(invite, shared),
        "stop_inviting" => call!(stop_inviting, shared),
        "nearby" => call!(nearby, shared),
        "join" => call!(join, shared, arg!(device), arg!(code)),
        "join_address" => call!(join_address, shared, arg!(address), arg!(code)),
        "settings" => call!(settings, shared),
        "change_settings" => call!(change_settings, shared, arg!(settings)),
        "expiring_count" => call!(expiring_count, shared, arg!(days)),
        "pick_folder" => call!(pick_folder, app),
        "pick_files" => call!(pick_files, app.clone(), shared, arg!(to)),
        "totals" => call!(totals, shared),
        "activity" => call!(activity, shared),
        "set_paused" => call!(set_paused, app.clone(), shared, arg!(paused)),
        "quit" => {
            ipc::quit(app).await;
            Ok(Value::Null)
        }
        "start_at_login" => call!(start_at_login, app),
        "set_start_at_login" => call!(set_start_at_login, app, arg!(on)),
        "launchers" => call!(launchers, app),
        "set_launchers" => call!(set_launchers, app, arg!(locations)),
        "shortcuts" => call!(shortcuts, app),
        "set_shortcuts" => call!(set_shortcuts, app, arg!(preferences)),
        "set_recording_shortcut" => call!(set_recording_shortcut, app, arg!(recording)),
        "screenshot_settings" => call!(screenshot_settings),
        "set_screenshot_settings" => call!(set_screenshot_settings, arg!(settings)),
        "ocr_languages" => call!(ocr_languages),
        "capture_screenshot" => call!(capture_screenshot, app),
        "recognize_image" => call!(recognize_image, shared, arg!(message)),
        "open_folder" => call!(open_folder, app.clone(), shared),
        "open_file" => call!(open_file, app.clone(), shared, arg!(message)),
        "save_as" => call!(save_as, app.clone(), shared, arg!(message)),
        "drag_file" => call!(drag_file, app.clone(), shared, arg!(message)),
        "reveal" => call!(reveal, app, arg!(path)),
        "copy_text" => call!(copy_text, app, arg!(text)),
        "copy_files" => call!(copy_files, shared, arg!(messages)),
        "copy_image" => call!(copy_image, shared, arg!(message)),
        "firewall_state" => call!(firewall_state),
        "allow_firewall" => call!(allow_firewall),
        "preview" | "picture" => {
            use base64::prelude::*;
            let id = arg!(message);
            let core = crate::device::core(&shared)?;
            let original = command == "picture";
            crate::background(move || {
                if original {
                    return crate::media::viewer_image(&core, id)
                        .map(|bytes| Value::String(BASE64_STANDARD.encode(bytes)));
                }
                let bytes = core.preview(id).map_err(|e| e.to_string())?;
                if crate::media::picture_type(&bytes).is_none() {
                    return Err("The preview is not a JPEG or PNG.".to_string());
                }
                let (width, height) = image::ImageReader::new(std::io::Cursor::new(&bytes))
                    .with_guessed_format()
                    .map_err(|_| "Could not read the preview format.")?
                    .into_dimensions()
                    .map_err(|_| "Could not read the preview dimensions.")?;
                if width.max(height) > 4096 {
                    return Err("The preview is too large to display.".into());
                }
                Ok(Value::String(BASE64_STANDARD.encode(bytes)))
            })
            .await?
        }
        _ => Err("This command is unavailable in the native window.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_distinguish_null_from_missing_and_redact_invalid_values() {
        let args = json!({"to": null, "code": "invalid input"});
        assert_eq!(argument::<Option<String>>(&args, "to"), Ok(None));
        assert!(argument::<Option<String>>(&args, "missing").is_err());
        assert_eq!(
            argument::<u32>(&args, "code"),
            Err("The window sent an invalid code argument.".into())
        );
    }
}
