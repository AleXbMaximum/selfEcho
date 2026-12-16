//! Explorer, the default apps, the file and folder pickers, and copying text.

use crate::device::Shared;
use crate::resident::MAIN;
use std::path::Path;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder, FilePath};
use tauri_plugin_opener::OpenerExt;

/// Over the main window when there is one.
fn dialog(app: &AppHandle) -> FileDialogBuilder<Wry> {
    let dialog = app.dialog().file();
    match app.get_webview_window(MAIN) {
        Some(window) => dialog.set_parent(&window),
        None => dialog,
    }
}

/// Starts in the folder in use.
pub async fn pick_folder(app: &AppHandle) -> Result<Option<String>, String> {
    let mut dialog = dialog(app).set_title("Choose a folder for selfEcho");
    if let Some(core) = app.state::<Shared>().core() {
        dialog = dialog.set_directory(core.settings().map_err(|e| e.to_string())?.folder);
    }
    let folder = crate::background(move || dialog.blocking_pick_folder()).await?;
    folder.map(path_text).transpose()
}

/// Empty when the user cancels.
pub async fn pick_files(app: &AppHandle, title: String) -> Result<Vec<String>, String> {
    let dialog = dialog(app).set_title(title);
    let files = crate::background(move || dialog.blocking_pick_files()).await?;
    files.unwrap_or_default().into_iter().map(path_text).collect()
}

fn path_text(path: FilePath) -> Result<String, String> {
    let path = path.into_path().map_err(|e| format!("selfEcho cannot use that place: {e}"))?;
    crate::launch::text(path)
}

pub async fn open(app: &AppHandle, path: String) -> Result<(), String> {
    let app = app.clone();
    crate::background(move || {
        existing(&path)?;
        app.opener()
            .open_path(path.as_str(), None::<&str>)
            .map_err(|e| format!("Could not open {}: {e}", name(&path)))
    })
    .await?
}

/// Explorer with the file selected; Finder on a Mac.
pub async fn reveal(app: &AppHandle, path: String) -> Result<(), String> {
    let app = app.clone();
    crate::background(move || {
        existing(&path)?;
        app.opener()
            .reveal_item_in_dir(&path)
            .map_err(|e| format!("Could not show {}: {e}", name(&path)))
    })
    .await?
}

pub fn copy_text(app: &AppHandle, text: String) -> Result<(), String> {
    app.clipboard().write_text(text).map_err(|e| format!("Could not copy the text: {e}"))
}

/// Says which file is gone and where it was, as the Mac app does.
fn existing(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    match path.try_exists() {
        Ok(true) => Ok(()),
        Ok(false) => Err(match path.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            Some(folder) => format!("{} is no longer at {}.", name(path), folder.display()),
            None => format!("{} is no longer there.", name(path)),
        }),
        Err(e) => Err(format!("Could not reach {}: {e}", path.display())),
    }
}

fn name(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}
