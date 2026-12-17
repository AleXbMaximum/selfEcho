//! Offline OCR on Windows using WinRT `Windows.Media.Ocr.OcrEngine`, turning positioned lines
//! into plain text and structured GitHub-Flavored Markdown through `selfecho_core::ocr_layout`.

use image::ImageDecoder;
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OcrLanguage {
    pub tag: String,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    pub text: String,
    pub markdown: String,
}

#[cfg(windows)]
pub fn available_languages() -> Result<Vec<OcrLanguage>, String> {
    use windows::Media::Ocr::OcrEngine;
    let langs = OcrEngine::AvailableRecognizerLanguages()
        .map_err(|e| format!("Could not read installed Windows OCR languages: {e}"))?;
    let mut out = Vec::new();
    for lang in langs {
        let tag = lang.LanguageTag().map(|s| s.to_string()).unwrap_or_default();
        let name = lang.DisplayName().map(|s| s.to_string()).unwrap_or_else(|_| tag.clone());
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

#[cfg(windows)]
pub fn recognize_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    language_tag: Option<&str>,
) -> Result<Option<OcrResult>, String> {
    use selfecho_core::ocr_layout::{reconstruct, OcrBox, OcrLine, OcrWord};
    use windows::{
        core::HSTRING,
        Globalization::Language,
        Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };

    if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
        return Err("The image is empty or unreadable for OCR.".into());
    }
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(8192);
    if width > max_dim || height > max_dim {
        return Err(format!("The image is larger than Windows OCR supports ({max_dim} px)."));
    }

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
    writer.WriteBytes(rgba).map_err(|e| format!("Could not copy image bytes for OCR: {e}"))?;
    let buffer = writer.DetachBuffer().map_err(|e| format!("Could not build OCR buffer: {e}"))?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Rgba8,
        width as i32,
        height as i32,
    )
    .or_else(|_| {
        SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buffer,
            BitmapPixelFormat::Rgba8,
            width as i32,
            height as i32,
            BitmapAlphaMode::Ignore,
        )
    })
    .map_err(|e| format!("Could not create OCR bitmap: {e}"))?;

    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("Could not start Windows OCR: {e}"))?
        .join()
        .map_err(|e| format!("Windows OCR failed: {e}"))?;

    let raw_lines = result.Lines().map_err(|e| format!("Could not read OCR lines: {e}"))?;
    let mut lines: Vec<OcrLine> = Vec::new();
    for raw_line in raw_lines {
        let text = raw_line.Text().map(|s| s.to_string()).unwrap_or_default();
        let mut words = Vec::new();
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_r = f32::NEG_INFINITY;
        let mut max_b = f32::NEG_INFINITY;

        if let Ok(raw_words) = raw_line.Words() {
            for word in raw_words {
                let w_text = word.Text().map(|s| s.to_string()).unwrap_or_default();
                if let Ok(rect) = word.BoundingRect() {
                    min_x = min_x.min(rect.X);
                    min_y = min_y.min(rect.Y);
                    max_r = max_r.max(rect.X + rect.Width);
                    max_b = max_b.max(rect.Y + rect.Height);
                    words.push(OcrWord {
                        text: w_text,
                        bounds: OcrBox {
                            x: rect.X,
                            y: rect.Y,
                            width: rect.Width,
                            height: rect.Height,
                        },
                    });
                }
            }
        }
        if min_x.is_finite() && max_r > min_x && max_b > min_y {
            lines.push(OcrLine {
                text,
                bounds: OcrBox {
                    x: min_x,
                    y: min_y,
                    width: max_r - min_x,
                    height: max_b - min_y,
                },
                words,
            });
        }
    }

    let doc = reconstruct(&lines);
    if doc.text.is_empty() && doc.markdown.is_empty() {
        return Ok(None);
    }
    Ok(Some(OcrResult { text: doc.text, markdown: doc.markdown }))
}

#[cfg(not(windows))]
pub fn recognize_rgba(
    _width: u32,
    _height: u32,
    _rgba: &[u8],
    _language_tag: Option<&str>,
) -> Result<Option<OcrResult>, String> {
    Err("Windows OCR is only available on Windows.".into())
}

pub fn recognize_file(path: &Path, language_tag: Option<&str>) -> Result<Option<OcrResult>, String> {
    let reader = image::ImageReader::open(path)
        .map_err(|e| format!("Could not open image for OCR: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("Could not read image format: {e}"))?;
    let mut decoder = reader.into_decoder().map_err(|e| format!("Could not decode image: {e}"))?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut dynamic = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("Could not decode image pixels: {e}"))?;
    dynamic.apply_orientation(orientation);
    let rgba = dynamic.to_rgba8();
    recognize_rgba(rgba.width(), rgba.height(), rgba.as_raw(), language_tag)
}
