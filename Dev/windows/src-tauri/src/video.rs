//! The poster, size and length a video message carries, from what Windows already knows of the
//! file: its shell thumbnail and its property store, as Explorer shows them.
//!
//! A video Windows cannot describe goes as a plain file, and the core still calls it a video by
//! its name: a video without a poster is still a valid file, so this never fails a send.

use selfecho_core::api::VideoPreview;
use std::path::Path;

/// `None` when the file is not a video, or Windows cannot describe it; the reason for the second
/// goes to the log.
pub fn of_file(path: &Path) -> Option<VideoPreview> {
    match imp::of_file(path) {
        Ok(preview) => preview,
        Err(reason) => {
            log::warn!("{reason} It is sent as a plain file.");
            None
        }
    }
}

/// The frame size as the video plays. The property store gives the size as stored, and a phone
/// stores a portrait video on its side with a mark to turn it; the shell's thumbnail is already
/// turned, so its shape decides.
#[cfg_attr(not(windows), allow(dead_code))] // a test run on a Mac makes no posters
fn upright(stored: (u32, u32), poster: (u32, u32)) -> (u32, u32) {
    let (width, height) = stored;
    let turned = (width > height && poster.0 < poster.1) || (width < height && poster.0 > poster.1);
    if turned {
        (height, width)
    } else {
        stored
    }
}

#[cfg(windows)]
mod imp {
    use super::upright;
    use image::{DynamicImage, Rgb, RgbImage};
    use selfecho_core::api::VideoPreview;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, SIZE};
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
    };
    use windows::Win32::Storage::EnhancedStorage::{
        PKEY_Media_Duration, PKEY_Video_FrameHeight, PKEY_Video_FrameWidth,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PropVariantClear, PropVariantToUInt32, PropVariantToUInt64, PROPVARIANT,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::System::Variant::VT_EMPTY;
    use windows::Win32::UI::Shell::Common::PERCEIVED_TYPE_VIDEO;
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreFromParsingName, GPS_DEFAULT,
    };
    use windows::Win32::UI::Shell::{
        AssocGetPerceivedType, IShellItemImageFactory, SHCreateItemFromParsingName,
        SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
    };

    /// Asked of the shell; `preview::of_image` brings it within the preview's bounds.
    const POSTER_SIDE: i32 = 640;
    /// A cached thumbnail can be larger than asked for; one beyond this is not a thumbnail.
    const MAX_POSTER_SIDE: u32 = 4096;
    /// `PKEY_Media_Duration` counts in units of 100 ns.
    const DURATION_UNITS_PER_MS: u64 = 10_000;

    pub fn of_file(path: &Path) -> Result<Option<VideoPreview>, String> {
        let Some(extension) = path.extension() else {
            return Ok(None);
        };
        let name = path
            .file_name()
            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let _com = Com::start()?;
        // What Explorer files under Videos, as each installed app registered it.
        let dotted = wide([".".as_ref(), extension]);
        let mut perceived = Default::default();
        let mut flags = 0u32;
        let known = unsafe {
            AssocGetPerceivedType(PCWSTR(dotted.as_ptr()), &mut perceived, &mut flags, None)
        };
        if known.is_err() || perceived != PERCEIVED_TYPE_VIDEO {
            return Ok(None);
        }
        let path = wide([path.as_os_str()]);
        let (stored, duration_ms) = properties(&path)
            .map_err(|e| format!("Windows could not tell the size and length of {name}: {e}"))?;
        let frame = thumbnail(&path)
            .map_err(|e| format!("Windows made no picture of the video {name}: {e}"))?;
        let poster = crate::preview::of_image(&frame, &name)?;
        let (width, height) = upright(stored, (frame.width(), frame.height()));
        Ok(Some(VideoPreview { width, height, duration_ms, poster: poster.bytes }))
    }

    fn wide<'a>(parts: impl IntoIterator<Item = &'a std::ffi::OsStr>) -> Vec<u16> {
        parts.into_iter().flat_map(|part| part.encode_wide()).chain([0]).collect()
    }

    fn properties(path: &[u16]) -> Result<((u32, u32), u64), String> {
        let store: IPropertyStore =
            unsafe { SHGetPropertyStoreFromParsingName(PCWSTR(path.as_ptr()), None, GPS_DEFAULT) }
                .map_err(|e| e.message())?;
        let width = number(&store, &PKEY_Video_FrameWidth, |v| unsafe { PropVariantToUInt32(v) })?;
        let height =
            number(&store, &PKEY_Video_FrameHeight, |v| unsafe { PropVariantToUInt32(v) })?;
        let duration = number(&store, &PKEY_Media_Duration, |v| unsafe { PropVariantToUInt64(v) })?;
        match (width, height, duration) {
            (Some(w), Some(h), Some(d)) if w > 0 && h > 0 && d > 0 => {
                Ok(((w, h), (d / DURATION_UNITS_PER_MS).max(1)))
            }
            _ => Err("it has no frame size or no length".into()),
        }
    }

    /// `None` when the file has no such property.
    fn number<T>(
        store: &IPropertyStore,
        key: &windows::Win32::Foundation::PROPERTYKEY,
        read: impl FnOnce(*const PROPVARIANT) -> windows::core::Result<T>,
    ) -> Result<Option<T>, String> {
        let mut value = unsafe { store.GetValue(key) }.map_err(|e| e.message())?;
        let empty = unsafe { value.Anonymous.Anonymous.vt } == VT_EMPTY;
        let result = if empty {
            Ok(None)
        } else {
            read(&value as *const PROPVARIANT).map(Some).map_err(|e| e.message())
        };
        // Numbers own nothing to free; clearing keeps that true for any other type.
        let _ = unsafe { PropVariantClear(&mut value) };
        result
    }

    fn thumbnail(path: &[u16]) -> Result<DynamicImage, String> {
        let factory: IShellItemImageFactory =
            unsafe { SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None) }
                .map_err(|e| e.message())?;
        let size = SIZE { cx: POSTER_SIDE, cy: POSTER_SIDE };
        // Only a frame of the video: without THUMBNAILONLY the shell falls back to the app's icon.
        let bitmap = unsafe { factory.GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK) }
            .map_err(|e| e.message())?;
        let bitmap = Bitmap(bitmap);
        bitmap.pixels()
    }

    struct Bitmap(HBITMAP);

    impl Bitmap {
        /// The shell's 32-bit bitmap as an opaque picture; a video frame has no transparency.
        fn pixels(&self) -> Result<DynamicImage, String> {
            let mut info = BITMAP::default();
            let filled = unsafe {
                GetObjectW(
                    HGDIOBJ(self.0 .0),
                    std::mem::size_of::<BITMAP>() as i32,
                    Some((&mut info as *mut BITMAP).cast::<c_void>()),
                )
            };
            if filled == 0 {
                return Err("the picture could not be read".into());
            }
            let width = info.bmWidth.unsigned_abs();
            let height = info.bmHeight.unsigned_abs();
            if width == 0 || height == 0 || width.max(height) > MAX_POSTER_SIDE {
                return Err(format!("the picture is {width} by {height} pixels"));
            }
            let mut header = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    // Negative: the rows from the top down.
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bgra = vec![0u8; width as usize * height as usize * 4];
            let lines = unsafe {
                let screen = GetDC(None);
                let lines = GetDIBits(
                    screen,
                    self.0,
                    0,
                    height,
                    Some(bgra.as_mut_ptr().cast::<c_void>()),
                    &mut header,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(None, screen);
                lines
            };
            if lines != height as i32 {
                return Err("the picture's pixels could not be read".into());
            }
            let rgb = RgbImage::from_fn(width, height, |x, y| {
                let at = (y as usize * width as usize + x as usize) * 4;
                Rgb([bgra[at + 2], bgra[at + 1], bgra[at]])
            });
            Ok(DynamicImage::ImageRgb8(rgb))
        }
    }

    impl Drop for Bitmap {
        fn drop(&mut self) {
            let _ = unsafe { DeleteObject(HGDIOBJ(self.0 .0)) };
        }
    }

    /// COM on this thread while the value lives.
    struct Com {
        /// False when the thread already had COM in the other threading model, which serves as
        /// well and is not this value's to end.
        started: bool,
    }

    impl Com {
        fn start() -> Result<Self, String> {
            // Single-threaded, as the shell's thumbnail handlers expect of their callers.
            let result =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            if result == RPC_E_CHANGED_MODE {
                return Ok(Self { started: false });
            }
            result.ok().map_err(|e| format!("Could not start COM to read a video: {e}"))?;
            Ok(Self { started: true })
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.started {
                unsafe { CoUninitialize() };
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    //! A test build on a Mac sends videos as plain files.

    use selfecho_core::api::VideoPreview;
    use std::path::Path;

    pub fn of_file(_path: &Path) -> Result<Option<VideoPreview>, String> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_poster_decides_which_way_up() {
        let cases = [
            ("landscape stays", (1920, 1080), (640, 360), (1920, 1080)),
            ("a portrait phone video stored on its side", (1920, 1080), (360, 640), (1080, 1920)),
            ("portrait stays", (1080, 1920), (360, 640), (1080, 1920)),
            ("a square poster cannot tell", (1920, 1080), (640, 640), (1920, 1080)),
            ("a square video stays", (1080, 1080), (360, 640), (1080, 1080)),
        ];
        for (label, stored, poster, expected) in cases {
            assert_eq!(upright(stored, poster), expected, "{label}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_windows_does_not_call_a_video_stays_plain() {
        let folder = tempfile::tempdir().expect("a scratch folder");
        for name in ["notes.txt", "photo.jpg", "no extension"] {
            let path = folder.path().join(name);
            std::fs::write(&path, b"not a video").expect("write the file");
            assert_eq!(imp::of_file(&path), Ok(None), "{name}");
        }
    }

    /// Reads a real video through the shell, so it needs one: set `SELFECHO_SAMPLE_VIDEO` to the
    /// path of a short video, and `SELFECHO_SAMPLE_VIDEO_SIZE` to its frame size as `WIDTHxHEIGHT`.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs a sample video named by SELFECHO_SAMPLE_VIDEO"]
    fn poster_size_and_length_of_a_video() {
        use selfecho_core::api::MAX_PREVIEW_BYTES;
        let path = std::env::var_os("SELFECHO_SAMPLE_VIDEO")
            .expect("SELFECHO_SAMPLE_VIDEO names a short video");
        let size = std::env::var("SELFECHO_SAMPLE_VIDEO_SIZE")
            .expect("SELFECHO_SAMPLE_VIDEO_SIZE gives its frame size as WIDTHxHEIGHT");
        let (width, height) = size.split_once('x').expect("WIDTHxHEIGHT");
        let expected: (u32, u32) =
            (width.parse().expect("a width"), height.parse().expect("a height"));
        let preview = imp::of_file(Path::new(&path))
            .unwrap_or_else(|e| panic!("{e}"))
            .expect("Windows calls the sample a video");
        assert_eq!((preview.width, preview.height), expected, "size");
        assert!(preview.duration_ms > 0, "length");
        assert!(preview.poster.len() <= MAX_PREVIEW_BYTES, "poster bytes");
        let poster = image::load_from_memory(&preview.poster).expect("a readable poster");
        assert!(poster.width().max(poster.height()) <= 640, "poster side");
        assert_eq!(poster.width() > poster.height(), expected.0 > expected.1, "poster shape");
        println!(
            "{}x{}, {} ms, poster {}x{} in {} bytes",
            preview.width,
            preview.height,
            preview.duration_ms,
            poster.width(),
            poster.height(),
            preview.poster.len()
        );
    }
}
