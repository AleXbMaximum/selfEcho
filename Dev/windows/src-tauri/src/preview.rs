//! The small picture a message carries, so an image shows before its file arrives.
//!
//! As the Mac's `ImagePreviewMaker`: a file counts as an image by its extension and is read by its
//! content. One this host cannot read, or will not decode for its size, goes as a plain file; one
//! it starts to read and cannot finish fails the send.

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageError, ImageFormat,
    ImageReader, Limits, Rgb, RgbImage, RgbaImage,
};
use selfecho_core::api::{ImagePreview, MAX_PREVIEW_BYTES};
use std::io::{BufRead, BufReader, Seek};
use std::path::Path;

const MAX_SIDE: u32 = 640;
const SMALLEST_SIDE: u32 = 80;
const JPEG_QUALITIES: [u8; 6] = [80, 70, 60, 50, 40, 30];
/// An image larger than this decoded is sent without a preview rather than exhaust memory.
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;
const EXTENSIONS: [&str; 11] =
    ["bmp", "dib", "gif", "jfif", "jpe", "jpeg", "jpg", "png", "tif", "tiff", "webp"];
const FORMATS: [ImageFormat; 6] = [
    ImageFormat::Bmp,
    ImageFormat::Gif,
    ImageFormat::Jpeg,
    ImageFormat::Png,
    ImageFormat::Tiff,
    ImageFormat::WebP,
];

/// `None` when the file is not an image this host reads.
pub fn of_file(path: &Path) -> Result<Option<ImagePreview>, String> {
    let extension = path.extension().and_then(|extension| extension.to_str());
    let is_image =
        extension.is_some_and(|ext| EXTENSIONS.iter().any(|known| ext.eq_ignore_ascii_case(known)));
    if !is_image {
        return Ok(None);
    }
    let name = path
        .file_name()
        .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
    let file = std::fs::File::open(path).map_err(|e| format!("Could not open {name}: {e}"))?;
    let reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(|e| format!("Could not read {name}: {e}"))?;
    decode(reader, &name)
}

fn decode<R: BufRead + Seek>(
    mut reader: ImageReader<R>,
    name: &str,
) -> Result<Option<ImagePreview>, String> {
    if !reader.format().is_some_and(|format| FORMATS.contains(&format)) {
        return Ok(None);
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    let mut decoder = match reader.into_decoder() {
        Ok(decoder) => decoder,
        Err(ImageError::IoError(e)) => return Err(format!("Could not read {name}: {e}")),
        Err(_) => return Ok(None),
    };
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || decoder.total_bytes() > MAX_DECODED_BYTES {
        return Ok(None);
    }
    let orientation = decoder.orientation().map_err(|_| unreadable(name))?;
    let mut image = match DynamicImage::from_decoder(decoder) {
        Ok(image) => image,
        Err(ImageError::Limits(_)) => return Ok(None),
        Err(_) => return Err(unreadable(name)),
    };
    image.apply_orientation(orientation);
    of_image(&image, name).map(Some)
}

fn unreadable(name: &str) -> String {
    format!("Could not read the image {name}.")
}

/// The preview of an image already decoded, such as a pasted one. `name` is for errors.
pub fn of_image(image: &DynamicImage, name: &str) -> Result<ImagePreview, String> {
    let largest = shrink(image, MAX_SIDE);
    let mut side = MAX_SIDE;
    while side >= SMALLEST_SIDE {
        let bytes = encode(&shrink(&largest, side))
            .map_err(|e| format!("Could not make a preview of {name}: {e}"))?;
        if let Some(bytes) = bytes {
            return Ok(ImagePreview { width: image.width(), height: image.height(), bytes });
        }
        side = side * 3 / 4;
    }
    Err(format!("Could not make a small enough preview of {name}."))
}

/// At most `side` pixels on its longer side, never enlarged, with 8-bit channels.
fn shrink(image: &DynamicImage, side: u32) -> DynamicImage {
    let fitted = if image.width().max(image.height()) > side {
        image.resize(side, side, FilterType::Triangle)
    } else {
        image.clone()
    };
    if fitted.color().has_alpha() {
        DynamicImage::ImageRgba8(fitted.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(fitted.to_rgb8())
    }
}

/// PNG keeps transparency when it fits; otherwise JPEG at falling quality.
fn encode(image: &DynamicImage) -> Result<Option<Vec<u8>>, ImageError> {
    if let DynamicImage::ImageRgba8(rgba) = image {
        if rgba.pixels().any(|pixel| pixel[3] < u8::MAX) {
            let png = png(rgba)?;
            if png.len() <= MAX_PREVIEW_BYTES {
                return Ok(Some(png));
            }
        }
    }
    let opaque = on_white(image);
    for quality in JPEG_QUALITIES {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality).write_image(
            opaque.as_raw(),
            opaque.width(),
            opaque.height(),
            ExtendedColorType::Rgb8,
        )?;
        if jpeg.len() <= MAX_PREVIEW_BYTES {
            return Ok(Some(jpeg));
        }
    }
    Ok(None)
}

fn png(rgba: &RgbaImage) -> Result<Vec<u8>, ImageError> {
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
        ExtendedColorType::Rgba8,
    )?;
    Ok(png)
}

/// JPEG has no alpha; transparent parts would turn black, so they go on white.
fn on_white(image: &DynamicImage) -> RgbImage {
    let DynamicImage::ImageRgba8(rgba) = image else {
        return image.to_rgb8();
    };
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let a = u32::from(a);
        let blend = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
        Rgb([blend(r), blend(g), blend(b)])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    enum Expect {
        Plain,
        Preview { width: u32, height: u32, format: ImageFormat },
        Fails(&'static str),
    }

    fn noise(width: u32, height: u32) -> RgbImage {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        RgbImage::from_fn(width, height, |_, _| {
            let mut next = || {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (state >> 56) as u8
            };
            Rgb([next(), next(), next()])
        })
    }

    fn jpeg(image: &RgbImage, exif_orientation: Option<u16>) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
        if let Some(orientation) = exif_orientation {
            // A big-endian TIFF header and one IFD entry: tag 0x0112, SHORT, count 1.
            let mut exif = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
            exif.extend_from_slice(&orientation.to_be_bytes());
            exif.extend_from_slice(&[0; 6]);
            encoder.set_exif_metadata(exif).expect("EXIF");
        }
        encoder
            .write_image(image.as_raw(), image.width(), image.height(), ExtendedColorType::Rgb8)
            .expect("JPEG");
        bytes
    }

    /// A BMP header that claims 30000 by 30000 pixels, without the pixels.
    fn huge_bmp() -> Vec<u8> {
        let mut bytes = b"BM".to_vec();
        for field in [0u32, 0, 54, 40, 30_000, 30_000] {
            bytes.extend_from_slice(&field.to_le_bytes());
        }
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&24u16.to_le_bytes());
        bytes.extend_from_slice(&[0; 24]);
        bytes
    }

    #[test]
    fn previews_of_files() {
        let transparent = RgbaImage::from_fn(200, 100, |x, _| Rgba([200, 30, 30, (x % 256) as u8]));
        let mut broken = png(&DynamicImage::ImageRgb8(noise(300, 300)).to_rgba8()).expect("PNG");
        broken.truncate(broken.len() / 2);
        let cases = [
            (
                "a large photo fits the bounds",
                "photo.JPG",
                jpeg(&noise(1600, 1000), None),
                Expect::Preview { width: 1600, height: 1000, format: ImageFormat::Jpeg },
            ),
            (
                "EXIF orientation 6 turns the picture",
                "turned.jpg",
                jpeg(&noise(300, 200), Some(6)),
                Expect::Preview { width: 200, height: 300, format: ImageFormat::Jpeg },
            ),
            (
                "transparency stays PNG",
                "logo.png",
                png(&transparent).expect("PNG"),
                Expect::Preview { width: 200, height: 100, format: ImageFormat::Png },
            ),
            ("a document is a plain file", "notes.txt", b"hello".to_vec(), Expect::Plain),
            ("an image name on other content", "fake.jpg", b"not an image".to_vec(), Expect::Plain),
            ("too large to decode", "huge.bmp", huge_bmp(), Expect::Plain),
            (
                "cut short",
                "broken.png",
                broken,
                Expect::Fails("Could not read the image broken.png."),
            ),
        ];
        let folder = tempfile::tempdir().expect("a scratch folder");
        for (label, name, bytes, expect) in cases {
            let path = folder.path().join(name);
            std::fs::write(&path, &bytes).expect("write the file");
            let result = of_file(&path);
            match expect {
                Expect::Plain => assert_eq!(result, Ok(None), "{label}"),
                Expect::Fails(text) => assert_eq!(result, Err(text.to_owned()), "{label}"),
                Expect::Preview { width, height, format } => {
                    let preview = result
                        .unwrap_or_else(|e| panic!("{label}: {e}"))
                        .unwrap_or_else(|| panic!("{label}: no preview"));
                    assert_eq!((preview.width, preview.height), (width, height), "{label}: size");
                    assert!(preview.bytes.len() <= MAX_PREVIEW_BYTES, "{label}: bytes");
                    assert_eq!(image::guess_format(&preview.bytes).ok(), Some(format), "{label}");
                    let shown =
                        image::load_from_memory(&preview.bytes).expect("a readable preview");
                    assert!(shown.width().max(shown.height()) <= MAX_SIDE, "{label}: longer side");
                    assert_eq!(shown.width() > shown.height(), width > height, "{label}: shape");
                }
            }
        }
    }
}
