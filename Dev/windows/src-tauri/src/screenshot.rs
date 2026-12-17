//! Screenshot quality settings, encoding (native HiDPI vs 1x logical, lossless PNG vs tunable
//! JPEG), and interactive capture entry point.

use crate::clock::LocalTime;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageEncoder};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ScreenshotPreset {
    #[default]
    Lossless,
    High,
    Balanced,
    Compact,
    Custom,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotSettings {
    pub scale: ScreenshotScale,
    pub preset: ScreenshotPreset,
    pub jpeg_quality: u8,
    pub auto_ocr_screenshots: bool,
    pub auto_ocr_pasted_images: bool,
    /// Windows OCR BCP-47 language tag, or `None` for the user's Windows profile languages.
    pub ocr_language: Option<String>,
}

impl Default for ScreenshotSettings {
    fn default() -> Self {
        Self {
            scale: ScreenshotScale::Native,
            preset: ScreenshotPreset::Lossless,
            jpeg_quality: 92,
            auto_ocr_screenshots: true,
            auto_ocr_pasted_images: true,
            ocr_language: None,
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
impl ScreenshotSettings {
    pub fn is_lossless(&self) -> bool {
        self.preset == ScreenshotPreset::Lossless
    }

    pub fn effective_jpeg_quality(&self) -> u8 {
        match self.preset {
            ScreenshotPreset::High => 92,
            ScreenshotPreset::Balanced => 80,
            ScreenshotPreset::Compact => 65,
            ScreenshotPreset::Lossless | ScreenshotPreset::Custom => self.jpeg_quality.clamp(60, 100),
        }
    }

    pub fn extension(&self) -> &'static str {
        if self.is_lossless() {
            "png"
        } else {
            "jpg"
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(60..=100).contains(&self.jpeg_quality) {
            return Err("JPEG quality must be between 60 and 100.".into());
        }
        Ok(())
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
    pub width: u32,
    pub height: u32,
    pub extension: &'static str,
}

/// Encodes a captured image honoring native HiDPI vs 1x logical scale and PNG/JPEG quality.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn encode(
    image: &DynamicImage,
    dpi_scale: f32,
    settings: &ScreenshotSettings,
) -> Result<EncodedScreenshot, String> {
    let prepared = if settings.scale == ScreenshotScale::Logical1x && dpi_scale > 1.01 {
        let w = ((image.width() as f32 / dpi_scale).round() as u32).max(1);
        let h = ((image.height() as f32 / dpi_scale).round() as u32).max(1);
        image.resize_exact(w, h, FilterType::Lanczos3)
    } else {
        image.clone()
    };
    let rgb = prepared.to_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    let mut bytes = Vec::new();
    if settings.is_lossless() {
        PngEncoder::new(&mut bytes)
            .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
            .map_err(|e| format!("Could not encode PNG screenshot: {e}"))?;
    } else {
        JpegEncoder::new_with_quality(&mut bytes, settings.effective_jpeg_quality())
            .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
            .map_err(|e| format!("Could not encode JPEG screenshot: {e}"))?;
    }
    Ok(EncodedScreenshot { bytes, width, height, extension: settings.extension() })
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn filename(time: LocalTime, extension: &str) -> String {
    let LocalTime { year, month, day, hour, minute, second } = time;
    format!("Screenshot {year:04}-{month:02}-{day:02} at {hour:02}.{minute:02}.{second:02}.{extension}")
}

static STATE: Mutex<Option<(PathBuf, ScreenshotSettings)>> = Mutex::new(None);

pub fn init(dir: PathBuf) -> Result<(), String> {
    let path = dir.join("screenshot.json");
    let settings = ScreenshotSettings::read(&path).unwrap_or_default();
    *STATE.lock().expect("screenshot settings lock") = Some((path, settings));
    Ok(())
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
pub fn start_capture(app: &tauri::AppHandle) {
    native::start_capture(app);
}

#[cfg(not(windows))]
pub fn start_capture(app: &tauri::AppHandle) {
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
        assert!(defaults.is_lossless());
        assert_eq!(defaults.scale, ScreenshotScale::Native);
        defaults.save(&path).unwrap();
        assert_eq!(ScreenshotSettings::read(&path).unwrap(), defaults);

        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(400, 240, |x, y| {
            Rgb([((x * 7) % 255) as u8, ((y * 13) % 255) as u8, ((x + y) % 255) as u8])
        }));
        let native_png = encode(&img, 2.0, &defaults).unwrap();
        assert_eq!((native_png.width, native_png.height, native_png.extension), (400, 240, "png"));
        assert!(native_png.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        let logical = ScreenshotSettings { scale: ScreenshotScale::Logical1x, ..defaults.clone() };
        let half = encode(&img, 2.0, &logical).unwrap();
        assert_eq!((half.width, half.height), (200, 120));

        let high = ScreenshotSettings { preset: ScreenshotPreset::High, ..defaults.clone() };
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
