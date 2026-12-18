//! Screenshot quality settings, encoding (native HiDPI vs 1x logical, lossless PNG vs tunable
//! JPEG), and interactive capture entry point.

use crate::clock::LocalTime;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, RgbaImage};
use selfecho_core::api::{screenshot_jpeg_quality, ScreenshotPreset};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::AppHandle;

#[cfg(windows)]
mod native;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ScreenshotScale {
    /// Keep every physical pixel (125% / 150% / 200% HiDPI).
    #[default]
    Native,
    /// Downscale cleanly to 1x logical dimensions to shrink file size.
    Logical1x,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotSettings {
    pub scale: ScreenshotScale,
    pub preset: ScreenshotPreset,
    pub jpeg_quality: u8,
    pub auto_ocr_screenshots: bool,
    pub auto_ocr_pasted_images: bool,
    #[serde(default = "received_default")]
    pub auto_ocr_received_images: bool,
    /// Windows OCR BCP-47 language tag, or `None` for the user's Windows profile languages.
    pub ocr_language: Option<String>,
}

fn received_default() -> bool {
    true
}

impl Default for ScreenshotSettings {
    fn default() -> Self {
        Self {
            scale: ScreenshotScale::Native,
            preset: ScreenshotPreset::default(),
            // A custom quality starts at High's, as on the Mac.
            jpeg_quality: match screenshot_jpeg_quality(ScreenshotPreset::High, 0) {
                Ok(Some(quality)) => quality,
                other => unreachable!("High is JPEG at a quality of its own, not {other:?}"),
            },
            auto_ocr_screenshots: true,
            auto_ocr_pasted_images: true,
            auto_ocr_received_images: received_default(),
            ocr_language: None,
        }
    }
}

impl ScreenshotSettings {
    /// JPEG at this quality, or `None` for PNG.
    pub fn jpeg(&self) -> Result<Option<u8>, String> {
        screenshot_jpeg_quality(self.preset, self.jpeg_quality).map_err(|e| e.to_string())
    }

    /// The custom quality is checked under every preset: it is what choosing Custom starts from.
    pub fn validate(&self) -> Result<(), String> {
        screenshot_jpeg_quality(ScreenshotPreset::Custom, self.jpeg_quality)
            .map_err(|e| e.to_string())?;
        self.jpeg().map(|_| ())
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("Could not read screenshot settings. {e}")),
        };
        let saved: Self = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Could not read screenshot settings. {e}"))?;
        saved.validate()?;
        Ok(saved)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, bytes)
            .and_then(|()| std::fs::rename(temp, path))
            .map_err(|e| format!("Could not save screenshot settings. {e}"))
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub struct EncodedScreenshot {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
}

/// The size with one pixel per logical pixel, when the settings ask for 1x on a scaled display;
/// `None` keeps every physical pixel.
fn logical_size(
    width: u32,
    height: u32,
    dpi_scale: f32,
    scale: ScreenshotScale,
) -> Option<(u32, u32)> {
    if scale != ScreenshotScale::Logical1x || dpi_scale <= 1.01 {
        return None;
    }
    let shrink = |side: u32| ((side as f32 / dpi_scale).round() as u32).max(1);
    Some((shrink(width), shrink(height)))
}

/// The pixels at the scale the settings ask for, as Copy puts them on the clipboard.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn scaled(image: RgbaImage, dpi_scale: f32, scale: ScreenshotScale) -> RgbaImage {
    match logical_size(image.width(), image.height(), dpi_scale, scale) {
        Some((width, height)) => {
            image::imageops::resize(&image, width, height, FilterType::Lanczos3)
        }
        None => image,
    }
}

/// Encodes a captured image honoring native HiDPI vs 1x logical scale and PNG/JPEG quality.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn encode(
    image: &DynamicImage,
    dpi_scale: f32,
    settings: &ScreenshotSettings,
) -> Result<EncodedScreenshot, String> {
    let jpeg = settings.jpeg()?;
    let rgb = match logical_size(image.width(), image.height(), dpi_scale, settings.scale) {
        Some((width, height)) => {
            image.resize_exact(width, height, FilterType::Lanczos3).into_rgb8()
        }
        None => image.to_rgb8(),
    };
    let (width, height) = (rgb.width(), rgb.height());
    let mut bytes = Vec::new();
    let extension = match jpeg {
        None => {
            PngEncoder::new(&mut bytes)
                .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
                .map_err(|e| format!("Could not encode PNG screenshot: {e}"))?;
            "png"
        }
        Some(quality) => {
            JpegEncoder::new_with_quality(&mut bytes, quality)
                .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
                .map_err(|e| format!("Could not encode JPEG screenshot: {e}"))?;
            "jpg"
        }
    };
    Ok(EncodedScreenshot { bytes, extension })
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn filename(time: LocalTime, extension: &str) -> String {
    let LocalTime { year, month, day, hour, minute, second } = time;
    format!(
        "Screenshot {year:04}-{month:02}-{day:02} at {hour:02}.{minute:02}.{second:02}.{extension}"
    )
}

static STATE: Mutex<Option<(PathBuf, ScreenshotSettings)>> = Mutex::new(None);

pub fn init(app: &AppHandle, dir: PathBuf) {
    let path = dir.join("screenshot.json");
    let settings = ScreenshotSettings::read(&path).unwrap_or_else(|error| {
        crate::resident::problem(app, format!("{error} Using the default screenshot settings."));
        ScreenshotSettings::default()
    });
    *STATE.lock().expect("screenshot settings lock") = Some((path, settings));
}

pub fn current_settings() -> ScreenshotSettings {
    STATE
        .lock()
        .expect("screenshot settings lock")
        .as_ref()
        .map_or_else(ScreenshotSettings::default, |(_, s)| s.clone())
}

pub fn update_settings(next: ScreenshotSettings) -> Result<ScreenshotSettings, String> {
    next.validate()?;
    let mut guard = STATE.lock().expect("screenshot settings lock");
    if let Some((path, current)) = guard.as_mut() {
        next.save(path)?;
        *current = next.clone();
    }
    Ok(next)
}

#[cfg(windows)]
pub fn start_capture(app: &AppHandle) {
    native::start_capture(app);
}

#[cfg(not(windows))]
pub fn start_capture(app: &AppHandle) {
    crate::resident::problem(app, "Screenshot capture is available on Windows.".into());
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn settings_and_encoding_honor_scale_and_quality() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("screenshot.json");
        let defaults = ScreenshotSettings::read(&path).unwrap();
        assert_eq!(defaults.jpeg(), Ok(None));
        assert_eq!(defaults.scale, ScreenshotScale::Native);
        defaults.save(&path).unwrap();
        assert_eq!(ScreenshotSettings::read(&path).unwrap(), defaults);

        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(400, 240, |x, y| {
            Rgb([((x * 7) % 255) as u8, ((y * 13) % 255) as u8, ((x + y) % 255) as u8])
        }));
        let size = |shot: &EncodedScreenshot| {
            let decoded = image::load_from_memory(&shot.bytes).unwrap();
            (decoded.width(), decoded.height())
        };
        let native_png = encode(&img, 2.0, &defaults).unwrap();
        assert_eq!((size(&native_png), native_png.extension), ((400, 240), "png"));
        assert!(native_png.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        let logical = ScreenshotSettings { scale: ScreenshotScale::Logical1x, ..defaults.clone() };
        let half = encode(&img, 2.0, &logical).unwrap();
        assert_eq!(size(&half), (200, 120));

        let high = ScreenshotSettings { preset: ScreenshotPreset::High, ..defaults.clone() };
        let unusable = ScreenshotSettings { jpeg_quality: 5, ..high.clone() };
        assert!(unusable.validate().is_err(), "a custom quality out of range under another preset");
        let compact = ScreenshotSettings { preset: ScreenshotPreset::Compact, ..defaults };
        let j_high = encode(&img, 2.0, &high).unwrap();
        let j_compact = encode(&img, 2.0, &compact).unwrap();
        assert_eq!(j_high.extension, "jpg");
        assert!(j_high.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert!(j_compact.bytes.len() <= j_high.bytes.len());
        let name = filename(
            LocalTime { year: 2026, month: 12, day: 16, hour: 18, minute: 30, second: 12 },
            "png",
        );
        assert_eq!(name, "Screenshot 2026-12-16 at 18.30.12.png");
    }
}
