//! Explorer, the default apps, the file and folder pickers, and the clipboard.

use crate::device::Shared;
use crate::resident::MAIN;
use std::path::{Path, PathBuf};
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

/// Keep the OS download mark and refuse to replace an existing file, including the source.
fn save_copy(path: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide = |p: &Path| p.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
        let from = wide(path);
        let to = wide(destination);
        if unsafe {
            windows_sys::Win32::Storage::FileSystem::CopyFileW(from.as_ptr(), to.as_ptr(), 1)
        } == 0
        {
            return Err(format!(
                "Could not save a new copy of {}. {}",
                name(path),
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let mut from =
            std::fs::File::open(path).map_err(|e| format!("Could not read {}: {e}", name(path)))?;
        let mut to = std::fs::File::create_new(destination)
            .map_err(|e| format!("Could not create a new copy: {e}"))?;
        std::io::copy(&mut from, &mut to).map_err(|e| format!("The copy is incomplete: {e}"))?;
        Ok(())
    }
}

pub fn save_as(
    app: &AppHandle,
    core: &selfecho_core::api::SelfEcho,
    id: String,
) -> Result<(), String> {
    let resolve =
        || crate::media::message_file(core, id.clone()).map_err(|e| e.to_string())?.local_path();
    let original = resolve()?;
    let Some(file) = dialog(app)
        .set_title("Save a new copy")
        .set_file_name(name(&original))
        .blocking_save_file()
    else {
        return Ok(());
    };
    let destination = path_text(file)?;
    let current = resolve()?;
    if current != original {
        return Err("The file changed. Choose Save As again.".into());
    }
    save_copy(&current, Path::new(&destination))
}

#[cfg(windows)]
pub fn drag_file(app: &AppHandle, path: PathBuf) -> Result<(), String> {
    use windows::{
        core::HSTRING,
        Win32::{
            System::{Com::IDataObject, Ole::DROPEFFECT_COPY},
            UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop},
        },
    };
    let window = app.get_webview_window(MAIN).ok_or("The chat window is closed.")?;
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as usize;
    let (tx, rx) = std::sync::mpsc::channel();
    // The window thread owns the OLE apartment. Only offer Copy to the destination.
    app.run_on_main_thread(move || {
        let drag = || -> windows::core::Result<()> {
            unsafe {
                let item: IShellItem =
                    SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
                let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
                SHDoDragDrop(
                    Some(windows::Win32::Foundation::HWND(owner as _)),
                    &data,
                    None,
                    DROPEFFECT_COPY,
                )?;
            }
            Ok(())
        };
        let _ = tx.send(drag().map_err(|e| format!("Could not drag the file: {e}")));
    })
    .map_err(|e| e.to_string())?;
    rx.recv().map_err(|_| "The drag session ended unexpectedly.")?
}

#[cfg(not(windows))]
pub fn drag_file(_: &AppHandle, _: PathBuf) -> Result<(), String> {
    Err("Dragging to Explorer requires Windows.".into())
}

pub fn confirm_send(app: &AppHandle, what: &str, recipient: &str) -> bool {
    use tauri_plugin_dialog::MessageDialogButtons;
    let mut question = app
        .dialog()
        .message(format!(
            "Send {what} to {recipient} now? Your typed draft stays in the conversation."
        ))
        .title("Send attachment")
        .buttons(MessageDialogButtons::OkCancelCustom("Send".into(), "Cancel".into()));
    if let Some(window) = app.get_webview_window(MAIN) {
        question = question.parent(&window);
    }
    question.blocking_show()
}

pub fn copy_files(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("Choose a file to copy.".into());
    }
    #[cfg(windows)]
    {
        let paths = paths
            .iter()
            .map(|path| path.to_str().ok_or("Could not read a file name."))
            .collect::<Result<Vec<_>, _>>()?;
        let _clipboard = clipboard_win::Clipboard::new_attempts(10)
            .map_err(|e| format!("Could not open the clipboard: {e}"))?;
        clipboard_win::empty().map_err(|e| format!("Could not clear the clipboard: {e}"))?;
        clipboard_win::raw::set_file_list(&paths)
            .map_err(|e| format!("Could not copy the files: {e}"))
    }
    #[cfg(not(windows))]
    {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| format!("Could not open the clipboard: {e}"))?;
        clipboard.set().file_list(paths).map_err(|e| format!("Could not copy the files: {e}"))
    }
}

pub fn copy_pixels(rgba: image::RgbaImage) -> Result<(), String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Could not open the clipboard: {e}"))?;
    clipboard
        .set_image(arboard::ImageData {
            width: rgba.width() as usize,
            height: rgba.height() as usize,
            bytes: std::borrow::Cow::Owned(rgba.into_raw()),
        })
        .map_err(|e| format!("Could not copy the image: {e}"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn save_as_preserves_the_source_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("original.txt");
        let target = dir.path().join("copy.txt");
        fs::write(&source, "original").unwrap();
        #[cfg(windows)]
        fs::write(
            dir.path().join("original.txt:Zone.Identifier"),
            "[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .unwrap();
        save_copy(&source, &target).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        #[cfg(windows)]
        assert_eq!(
            fs::read_to_string(dir.path().join("copy.txt:Zone.Identifier")).unwrap(),
            "[ZoneTransfer]\r\nZoneId=3\r\n"
        );
        fs::write(&target, "edited").unwrap();
        for destination in [&source, &target] {
            assert!(save_copy(&source, destination).is_err());
        }
        assert_eq!(fs::read_to_string(&source).unwrap(), "original");
        assert_eq!(fs::read_to_string(&target).unwrap(), "edited");
    }
}
