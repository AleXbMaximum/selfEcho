//! The selfEcho app for Windows. The core does the work; this host starts it, keeps it running in
//! the notification area, and shows the window on request.

mod clock;
mod device;
mod files;
mod firewall;
mod hotkeys;
mod ipc;
mod launch;
mod launchers;
mod logfile;
mod media;
#[cfg(windows)]
mod native;
mod notifier;
mod ocr;
mod pairing;
mod preview;
mod resident;
mod screenshot;
mod sending;
mod system;
mod video;

pub use ipc::export_bindings;

use device::Shared;
use launch::Launch;
use tauri::RunEvent;

pub fn run() {
    let launch = match Launch::parse(std::env::args().skip(1)) {
        Ok(launch) => launch,
        Err(text) => return system::fatal(&text),
    };
    let commands = ipc::commands();
    let shared = Shared::new();
    let mut builder = tauri::Builder::default();
    // First, so a second launch hands over before it sets anything up.
    if launch.single_instance() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            resident::open_window(app);
        }));
    }
    let app = builder
        .plugin(tauri_plugin_autostart::Builder::new().arg(launch::AT_LOGIN).build())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // The window opens nothing itself; links it shows would need a permission it lacks.
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        .register_asynchronous_uri_scheme_protocol(media::SCHEME, media::serve)
        .invoke_handler(commands.invoke_handler())
        .manage(shared.clone())
        .setup(move |app| {
            commands.mount_events(app);
            let handle = app.handle().clone();
            let data_dir = launch.data_dir(&handle)?;
            resident::start(&handle)?;
            screenshot::init(&handle, data_dir.clone());
            hotkeys::start(&handle, data_dir.clone())?;
            #[cfg(windows)]
            launchers::start(&handle, data_dir, launch.at_login)?;
            // Before the device opens: one that fails opens the window unless it exists.
            if !launch.at_login {
                resident::show_main(&handle)?;
            }
            let setup_handle = handle.clone();
            device::open(&handle, &shared, move || launch.setup(&setup_handle));
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(error) => return system::fatal(&format!("selfEcho could not start. {error}")),
    };
    app.run(|_, event| {
        // The last window closing leaves the app in the notification area; Quit passes a code.
        if let RunEvent::ExitRequested { code: None, api, .. } = event {
            api.prevent_exit();
        }
    });
}

/// Runs blocking work off the async workers and the main thread.
async fn background<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| format!("selfEcho stopped while working: {e}"))
}
