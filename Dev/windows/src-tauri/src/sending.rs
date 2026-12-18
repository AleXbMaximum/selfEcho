//! Sending files, and what is on the clipboard.

use crate::clock::{self, LocalTime};
use crate::device::{AsOf, Shared};
use image::codecs::png::PngEncoder;
use image::{DynamicImage, RgbaImage};
use selfecho_core::api::{FilePreview, Message, SelfEcho};
use std::path::Path;
use tauri::AppHandle;

/// `to` is the one device a direct message goes to, `None` for everyone.
pub fn send_files(
    core: &SelfEcho,
    shared: &Shared,
    paths: Vec<String>,
    to: Option<&str>,
) -> Result<Vec<AsOf<Message>>, String> {
    share_files(core, shared, paths, to, |_| {})
}

fn share_files(
    core: &SelfEcho,
    shared: &Shared,
    paths: Vec<String>,
    to: Option<&str>,
    on_sent: impl Fn(&Message),
) -> Result<Vec<AsOf<Message>>, String> {
    let send = |path: String| -> Result<_, String> {
        let preview = match crate::preview::of_file(Path::new(&path))? {
            Some(image) => Some(FilePreview::Image(image)),
            None => crate::video::of_file(Path::new(&path)).map(FilePreview::Video),
        };
        let as_of = shared.last_event();
        let message =
            core.send_file(path, preview, to.map(str::to_owned)).map_err(|e| e.to_string())?;
        Ok(AsOf { value: message, as_of })
    };
    let total = paths.len();
    let mut sent = Vec::with_capacity(total);
    for path in paths {
        match send(path) {
            Ok(message) => {
                on_sent(&message.value);
                sent.push(message);
            }
            Err(reason) if sent.is_empty() => return Err(reason),
            Err(reason) => return Err(format!("Sent {} of {total} files. {reason}", sent.len())),
        }
    }
    Ok(sent)
}

/// What becomes of plain text on the clipboard.
pub enum Text {
    /// Sent as a message, as the tray's Send clipboard does.
    Send,
    /// Left for the message field, where Ctrl+V pastes it.
    Leave,
}

/// Files copied in Explorer, otherwise an image, which goes into the folder as a PNG, otherwise
/// text when `text` says so.
pub fn send_clipboard(
    app: &AppHandle,
    core: &SelfEcho,
    shared: &Shared,
    text: Text,
    to: Option<&str>,
) -> Result<Vec<AsOf<Message>>, String> {
    let confirm = |what: &str| -> Result<bool, String> {
        if matches!(text, Text::Send) {
            return Ok(true);
        }
        let recipient = match to {
            None => "everyone".to_string(),
            Some(id) => {
                let device = core
                    .devices()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|d| d.id == id)
                    .ok_or("That device is no longer in the group.")?;
                format!("{} · {:.8}", device.name, device.id)
            }
        };
        Ok(crate::files::confirm_send(app, what, &recipient))
    };
    let mut clipboard = arboard::Clipboard::new().map_err(clipboard_error)?;
    match clipboard.get().file_list() {
        Ok(files) if !files.is_empty() => {
            let count = files.len();
            let paths = files.into_iter().map(crate::launch::text).collect::<Result<_, _>>()?;
            if !confirm(&format!("{count} pasted file(s)"))? {
                return Ok(Vec::new());
            }
            return share_files(core, shared, paths, to, |message| {
                if matches!(&message.content, selfecho_core::api::Content::File { file } if file.image.is_some())
                {
                    queue_paste(shared, message);
                }
            });
        }
        Ok(_) | Err(arboard::Error::ContentNotAvailable) => {}
        Err(e) => return Err(clipboard_error(e)),
    }
    let pasted = match clipboard.get_image() {
        Ok(pasted) => pasted,
        Err(arboard::Error::ContentNotAvailable) => {
            return match text {
                Text::Leave => Err("There is no image or file on the clipboard.".into()),
                Text::Send => send_clipboard_text(core, shared, &mut clipboard, to),
            };
        }
        Err(e) => return Err(clipboard_error(e)),
    };
    if !confirm("the pasted image")? {
        return Ok(Vec::new());
    }
    let too_large = || "The image on the clipboard is too large.".to_owned();
    let width = u32::try_from(pasted.width).map_err(|_| too_large())?;
    let height = u32::try_from(pasted.height).map_err(|_| too_large())?;
    let rgba = RgbaImage::from_raw(width, height, pasted.bytes.into_owned())
        .ok_or("The image on the clipboard is damaged.")?;
    let image = DynamicImage::ImageRgba8(rgba);
    let preview = crate::preview::of_image(&image, "the pasted image")?;
    let png = png_file(&image)?;
    let name = pasted_image_name(clock::local(clock::now_ms()?)?);
    let as_of = shared.last_event();
    let preview = Some(FilePreview::Image(preview));
    let message =
        core.send_data(name, png, preview, to.map(str::to_owned)).map_err(|e| e.to_string())?;
    queue_paste(shared, &message);
    Ok(vec![AsOf { value: message, as_of }])
}

fn queue_paste(shared: &Shared, message: &Message) {
    if crate::screenshot::current_settings().auto_ocr_pasted_images {
        shared.queue_image(&message.id);
    }
}

fn send_clipboard_text(
    core: &SelfEcho,
    shared: &Shared,
    clipboard: &mut arboard::Clipboard,
    to: Option<&str>,
) -> Result<Vec<AsOf<Message>>, String> {
    let text = match clipboard.get_text() {
        Ok(text) if !text.trim().is_empty() => text,
        Ok(_) | Err(arboard::Error::ContentNotAvailable) => {
            return Err("The clipboard is empty.".into());
        }
        Err(e) => return Err(clipboard_error(e)),
    };
    let as_of = shared.last_event();
    let message = core.send_text(text, to.map(str::to_owned)).map_err(|e| e.to_string())?;
    Ok(vec![AsOf { value: message, as_of }])
}

fn clipboard_error(error: arboard::Error) -> String {
    match error {
        arboard::Error::ClipboardOccupied => {
            "Another app is using the clipboard. Try again in a moment.".into()
        }
        other => format!("Could not read the clipboard: {other}"),
    }
}

/// Without alpha when every pixel is opaque, as in a screenshot, which makes a smaller file.
fn png_file(image: &DynamicImage) -> Result<Vec<u8>, String> {
    let opaque =
        image.as_rgba8().is_some_and(|rgba| rgba.pixels().all(|pixel| pixel[3] == u8::MAX));
    let mut png = Vec::new();
    let written = if opaque {
        DynamicImage::ImageRgb8(image.to_rgb8()).write_with_encoder(PngEncoder::new(&mut png))
    } else {
        image.write_with_encoder(PngEncoder::new(&mut png))
    };
    written.map_err(|e| format!("Could not save the pasted image: {e}"))?;
    Ok(png)
}

/// As the Mac names one: "Pasted image 2026-12-16 at 14.03.22.png".
fn pasted_image_name(time: LocalTime) -> String {
    let LocalTime { year, month, day, hour, minute, second } = time;
    format!("Pasted image {year:04}-{month:02}-{day:02} at {hour:02}.{minute:02}.{second:02}.png")
}
