//! Offline text recognition on Windows with WinRT `Windows.Media.Ocr`. Its positioned lines go to
//! the core, which lays them out as plain text and GitHub-Flavored Markdown.

use image::RgbaImage;
use selfecho_core::api::{OcrDocument, SelfEcho};
use serde::Serialize;
use std::path::Path;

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
#[cfg(any(windows, test))]
fn fitted_size(width: u32, height: u32, largest: u32) -> Option<(u32, u32)> {
    let longest = width.max(height);
    if longest <= largest {
        return None;
    }
    let fit = |side: u32| (u64::from(side) * u64::from(largest) / u64::from(longest)).max(1) as u32;
    Some((fit(width), fit(height)))
}

#[cfg(any(windows, test))]
fn chinese_language(installed: &[OcrLanguage]) -> Option<&str> {
    installed
        .iter()
        .map(|lang| lang.tag.as_str())
        .filter(|tag| tag.split('-').next().is_some_and(|code| code.eq_ignore_ascii_case("zh")))
        .min_by_key(|tag| !tag.split('-').any(|part| part.eq_ignore_ascii_case("Hans")))
}

#[cfg(any(windows, test))]
fn contains_han(text: &str) -> bool {
    text.chars().any(|c| matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF))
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

    let for_language = |tag: &str| {
        let lang = Language::CreateLanguage(&HSTRING::from(tag))
            .map_err(|e| format!("The OCR language '{tag}' is invalid: {e}"))?;
        OcrEngine::TryCreateFromLanguage(&lang).map_err(|_| {
            format!(
                "Windows OCR for '{tag}' is not installed. Add that language in Windows \
                 Settings → Time & language → Language & region."
            )
        })
    };
    let language_tag = language_tag.map(str::trim).filter(|s| !s.is_empty());
    let engine = match language_tag {
        Some(tag) => for_language(tag)?,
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

    let failed = |e: windows::core::Error| format!("Could not read what Windows OCR found: {e}");
    let read = |engine: &OcrEngine| {
        engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| format!("Could not start Windows OCR: {e}"))?
            .join()
            .map_err(|e| format!("Windows OCR failed: {e}"))
    };
    // Windows chooses one profile language without looking at the image. An English result
    // can contain convincing English even when it missed all the Chinese on the same line.
    let mut chinese = None;
    if language_tag.is_none() {
        let profile = engine
            .RecognizerLanguage()
            .and_then(|lang| lang.LanguageTag())
            .map_err(|e| format!("Could not read the Windows OCR language: {e}"))?;
        if profile.to_string().split('-').next() == Some("en") {
            if let Some(tag) = chinese_language(&available_languages()?) {
                let result = read(&for_language(tag)?)?;
                if contains_han(&result.Text().map_err(failed)?.to_string()) {
                    chinese = Some(result);
                }
            }
        }
    }
    let found = match chinese {
        Some(result) => result,
        None => read(&engine)?,
    };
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
    recognize(&crate::media::read_image(path)?, language_tag)
}

/// Re-read the card after OCR since the sender can supply its text or recall it meanwhile.
pub fn read_queued(core: &SelfEcho, id: &str) -> Result<(), String> {
    use selfecho_core::api::{Content, Here, SelfEchoError};
    let unread = || -> Result<Option<String>, String> {
        let message = match core.message(id.to_owned()) {
            Ok(message) => message,
            Err(SelfEchoError::NotFound(_)) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let settings = crate::screenshot::current_settings();
        let enabled = if message.is_mine {
            settings.auto_ocr_pasted_images
        } else {
            settings.auto_ocr_received_images
        };
        if !enabled {
            return Ok(None);
        }
        let Content::File { file } = message.content else { return Ok(None) };
        let (Here::Yes { path }, Some(image)) = (file.here, file.image) else { return Ok(None) };
        Ok((image.text.is_none() && image.markdown.is_none()).then_some(path))
    };
    let Some(path) = unread()? else { return Ok(()) };
    let language = crate::screenshot::current_settings().ocr_language;
    let Some(document) = recognize_file(Path::new(&path), language.as_deref())? else {
        return Ok(());
    };
    if unread()?.as_ref() == Some(&path) {
        save(core, id.to_owned(), document)?;
    }
    Ok(())
}

/// Saves recognized text to an image message, which syncs it to the group.
pub fn save(core: &SelfEcho, message: String, document: OcrDocument) -> Result<(), String> {
    core.set_image_ocr(message, Some(document.text), Some(document.markdown))
        .map_err(|e| e.to_string())
}

/// Reads the text of an image message's picture and saves it; a picture without text saves
/// nothing.
#[cfg(windows)]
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
    fn chinese_ocr_uses_only_installed_languages_and_looks_for_han() {
        for (tags, expected) in [
            (vec!["en-US", "ja-JP"], None),
            (vec!["zh-Hant-TW"], Some("zh-Hant-TW")),
            (vec!["zh-Hant-TW", "zh-Hans-CN"], Some("zh-Hans-CN")),
        ] {
            let installed: Vec<_> = tags
                .into_iter()
                .map(|tag| OcrLanguage { tag: tag.into(), name: tag.into() })
                .collect();
            assert_eq!(chinese_language(&installed), expected);
        }
        for (text, expected) in
            [("Room 302", false), ("10：30 AM", false), ("Meeting 会议", true), ("檔案", true)]
        {
            assert_eq!(contains_han(text), expected);
        }
    }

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
