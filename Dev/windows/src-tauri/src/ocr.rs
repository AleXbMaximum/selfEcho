//! Offline text recognition on Windows with WinRT `Windows.Media.Ocr`. Its positioned lines go to
//! the core, which lays them out as plain text and GitHub-Flavored Markdown.

use image::{DynamicImage, ImageDecoder, RgbaImage};
use selfecho_core::api::{OcrDocument, SelfEcho};
use serde::Serialize;
use std::path::Path;

/// The image crate's own default allocation limit, checked from the file's header so the user
/// hears why before any pixel is decoded.
const MAX_DECODED_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OcrLanguage {
    pub tag: String,
    pub name: String,
}

#[cfg(windows)]
pub fn available_languages() -> Result<Vec<OcrLanguage>, String> {
    use windows::Media::Ocr::OcrEngine;
    let failed = |e: windows::core::Error| {
        format!("Could not read the installed Windows OCR languages: {e}")
    };
    let languages = OcrEngine::AvailableRecognizerLanguages().map_err(failed)?;
    let mut out = Vec::new();
    for language in all(languages.Size(), |i| languages.GetAt(i)).map_err(failed)? {
        let tag = language.LanguageTag().map_err(failed)?.to_string();
        let name = language.DisplayName().map_err(failed)?.to_string();
        if !tag.is_empty() {
            out.push(OcrLanguage { tag, name });
        }
    }
    Ok(out)
}

#[cfg(not(windows))]
pub fn available_languages() -> Result<Vec<OcrLanguage>, String> {
    Ok(Vec::new())
}

/// Every item of a WinRT vector. Its iterator ends quietly at an item it fails to read, which
/// would pass a partial result as the whole.
#[cfg(windows)]
fn all<T>(
    size: windows::core::Result<u32>,
    at: impl Fn(u32) -> windows::core::Result<T>,
) -> windows::core::Result<Vec<T>> {
    (0..size?).map(at).collect()
}

/// The size that fits within `largest` on both sides, or `None` when the image already does.
#[cfg_attr(not(windows), allow(dead_code))]
fn fitted_size(width: u32, height: u32, largest: u32) -> Option<(u32, u32)> {
    let longest = width.max(height);
    if longest <= largest {
        return None;
    }
    let fit = |side: u32| (u64::from(side) * u64::from(largest) / u64::from(longest)).max(1) as u32;
    Some((fit(width), fit(height)))
}

/// `None` when the image has no text.
#[cfg(windows)]
pub fn recognize(
    image: &RgbaImage,
    language_tag: Option<&str>,
) -> Result<Option<OcrDocument>, String> {
    use image::imageops::FilterType;
    use selfecho_core::api::{read_ocr, OcrBox, OcrInput, OcrLine, OcrWord};
    use windows::{
        core::HSTRING,
        Globalization::Language,
        Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };

    if image.width() == 0 || image.height() == 0 {
        return Err("The image is empty, so it has no text to read.".into());
    }
    let largest = OcrEngine::MaxImageDimension()
        .map_err(|e| format!("Could not ask Windows OCR how large an image it reads: {e}"))?;
    // Three 4K displays side by side are wider than Windows OCR reads.
    let fitted;
    let image = match fitted_size(image.width(), image.height(), largest) {
        Some((width, height)) => {
            fitted = image::imageops::resize(image, width, height, FilterType::CatmullRom);
            &fitted
        }
        None => image,
    };
    let (width, height) = (image.width() as i32, image.height() as i32);

    let engine = match language_tag.map(str::trim).filter(|s| !s.is_empty()) {
        Some(tag) => {
            let lang = Language::CreateLanguage(&HSTRING::from(tag))
                .map_err(|e| format!("The OCR language '{tag}' is invalid: {e}"))?;
            OcrEngine::TryCreateFromLanguage(&lang).map_err(|_| {
                format!(
                    "Windows OCR for '{tag}' is not installed. Add that language in Windows \
                     Settings → Time & language → Language & region."
                )
            })?
        }
        None => OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| {
            "No Windows OCR language pack is installed. Add a language in Windows Settings → \
             Time & language → Language & region."
                .to_owned()
        })?,
    };

    let writer = DataWriter::new().map_err(|e| format!("Could not prepare image for OCR: {e}"))?;
    writer
        .WriteBytes(image.as_raw())
        .map_err(|e| format!("Could not copy image bytes for OCR: {e}"))?;
    let buffer = writer.DetachBuffer().map_err(|e| format!("Could not build OCR buffer: {e}"))?;
    let bitmap =
        SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Rgba8, width, height)
            .or_else(|_| {
                SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
                    &buffer,
                    BitmapPixelFormat::Rgba8,
                    width,
                    height,
                    BitmapAlphaMode::Ignore,
                )
            })
            .map_err(|e| format!("Could not create OCR bitmap: {e}"))?;

    let found = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("Could not start Windows OCR: {e}"))?
        .join()
        .map_err(|e| format!("Windows OCR failed: {e}"))?;

    let failed = |e: windows::core::Error| format!("Could not read what Windows OCR found: {e}");
    let raw_lines = found.Lines().map_err(failed)?;
    let mut lines = Vec::new();
    for raw_line in all(raw_lines.Size(), |i| raw_lines.GetAt(i)).map_err(failed)? {
        let text = raw_line.Text().map_err(failed)?.to_string();
        let raw_words = raw_line.Words().map_err(failed)?;
        let mut words = Vec::new();
        for raw_word in all(raw_words.Size(), |i| raw_words.GetAt(i)).map_err(failed)? {
            let rect = raw_word.BoundingRect().map_err(failed)?;
            words.push(OcrWord {
                text: raw_word.Text().map_err(failed)?.to_string(),
                bounds: OcrBox { x: rect.X, y: rect.Y, width: rect.Width, height: rect.Height },
            });
        }
        // Windows OCR places words only; a line's box is the one around them.
        let Some(first) = words.first().map(|word| word.bounds) else {
            if text.trim().is_empty() {
                continue;
            }
            return Err("Windows OCR found a line of text without the place of its words.".into());
        };
        let (mut left, mut top) = (first.x, first.y);
        let (mut right, mut bottom) = (first.x + first.width, first.y + first.height);
        for word in &words[1..] {
            left = left.min(word.bounds.x);
            top = top.min(word.bounds.y);
            right = right.max(word.bounds.x + word.bounds.width);
            bottom = bottom.max(word.bounds.y + word.bounds.height);
        }
        let bounds = OcrBox { x: left, y: top, width: right - left, height: bottom - top };
        lines.push(OcrLine { text, bounds, words });
    }

    let document = read_ocr(OcrInput::Lines { lines });
    if document.text.is_empty() && document.markdown.is_empty() {
        return Ok(None);
    }
    Ok(Some(document))
}

#[cfg(not(windows))]
pub fn recognize(_: &RgbaImage, _: Option<&str>) -> Result<Option<OcrDocument>, String> {
    Err("Windows OCR is only available on Windows.".into())
}

pub fn recognize_file(
    path: &Path,
    language_tag: Option<&str>,
) -> Result<Option<OcrDocument>, String> {
    let reader = image::ImageReader::open(path)
        .map_err(|e| format!("Could not open image for OCR: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("Could not read image format: {e}"))?;
    let mut decoder = reader.into_decoder().map_err(|e| format!("Could not decode image: {e}"))?;
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        let (width, height) = decoder.dimensions();
        return Err(format!(
            "The image is too large to read text from ({width} × {height} pixels)."
        ));
    }
    let orientation = decoder
        .orientation()
        .map_err(|e| format!("Could not read which way the image is turned: {e}"))?;
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("Could not decode image pixels: {e}"))?;
    image.apply_orientation(orientation);
    recognize(&image.into_rgba8(), language_tag)
}

/// Saves recognized text to an image message, which syncs it to the group.
pub fn save(core: &SelfEcho, message: String, document: OcrDocument) -> Result<(), String> {
    core.set_image_ocr(message, Some(document.text), Some(document.markdown))
        .map_err(|e| e.to_string())
}

/// Reads the text of an image message's picture and saves it; a picture without text saves
/// nothing.
pub fn add_text(
    core: &SelfEcho,
    message: String,
    image: &RgbaImage,
    language_tag: Option<&str>,
) -> Result<(), String> {
    match recognize(image, language_tag)? {
        Some(document) => save(core, message, document),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_images_shrink_to_what_windows_ocr_reads() {
        let cases = [
            ("fits", (1920, 1080), 8192, None),
            ("exactly the limit", (8192, 100), 8192, None),
            ("three 4K displays", (11520, 2160), 8192, Some((8192, 1536))),
            ("tall", (1000, 20000), 10000, Some((500, 10000))),
            ("a sliver keeps one pixel", (100_000, 1), 8192, Some((8192, 1))),
        ];
        for (label, (width, height), largest, expected) in cases {
            assert_eq!(fitted_size(width, height, largest), expected, "{label}");
        }
    }
}
