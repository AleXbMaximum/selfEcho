//! Resolve a message through the core before reading local media. The Windows viewer receives
//! bounded images over the window pipe. The development WebView uses the `selfecho` scheme.

use crate::device::Shared;
use selfecho_core::api::{Content, FileKind, Here, SelfEcho, SelfEchoError};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

pub const SCHEME: &str = "selfecho";

/// The most one answer to a range carries. A player asks for the rest as it plays, so a large
/// video is never read whole into memory.
const CHUNK: u64 = 4 * 1024 * 1024;
/// Larger originals open in their own app.
const IMAGE_LIMIT: u64 = 256 * 1024 * 1024;

/// WebView2 reaches a custom scheme as an `http` host; WKWebView as the scheme itself.
pub fn base_url() -> String {
    if cfg!(windows) {
        "http://selfecho.localhost/".into()
    } else {
        "selfecho://localhost/".into()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Route {
    Preview(String),
    File(String),
}

fn route(path: &str) -> Option<Route> {
    let (kind, id) = path.strip_prefix('/')?.split_once('/')?;
    if id.is_empty() || id.contains('/') {
        return None;
    }
    match kind {
        "preview" => Some(Route::Preview(id.to_owned())),
        "file" => Some(Route::File(id.to_owned())),
        _ => None,
    }
}

pub fn serve<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let shared = context.app_handle().state::<Shared>().inner().clone();
    let route = (request.method() == Method::GET).then(|| route(request.uri().path())).flatten();
    let range = request
        .headers()
        .get(header::RANGE)
        .map(|value| value.to_str().map(str::to_owned).map_err(|_| ()));
    tauri::async_runtime::spawn_blocking(move || {
        responder.respond(answer(&shared, route, range));
    });
}

fn answer(
    shared: &Shared,
    route: Option<Route>,
    range: Option<Result<String, ()>>,
) -> Response<Vec<u8>> {
    let Some(route) = route else {
        return text(
            StatusCode::NOT_FOUND,
            "selfEcho serves only previews, images and videos here.",
        );
    };
    let Some(core) = shared.core() else {
        return text(StatusCode::SERVICE_UNAVAILABLE, "selfEcho has not started yet.");
    };
    match route {
        Route::Preview(id) => preview(&core, id),
        Route::File(id) => match range {
            Some(Err(())) => text(StatusCode::BAD_REQUEST, "The range asked for is not text."),
            Some(Ok(range)) => local_file(&core, id, Some(&range)),
            None => local_file(&core, id, None),
        },
    }
}

fn preview(core: &SelfEcho, id: String) -> Response<Vec<u8>> {
    match core.preview(id) {
        Ok(bytes) => match picture_type(&bytes) {
            Some(kind) => Response::builder()
                .header(header::CONTENT_TYPE, kind)
                // A message's preview never changes.
                .header(header::CACHE_CONTROL, "max-age=31536000, immutable")
                .body(bytes)
                .expect("a response with valid headers"),
            None => text(StatusCode::INTERNAL_SERVER_ERROR, "The preview is not a JPEG or PNG."),
        },
        Err(error) => failure(error),
    }
}

fn local_file(core: &SelfEcho, id: String, range: Option<&str>) -> Response<Vec<u8>> {
    let (path, kind) = match message_file(core, id) {
        Err(error) => return failure(error),
        Ok(MessageFile::Here { path, kind: kind @ (FileKind::Image | FileKind::Video) }) => {
            (path, kind)
        }
        Ok(MessageFile::Here { .. }) => {
            return text(StatusCode::NOT_FOUND, "Only images and videos are shown here.");
        }
        Ok(MessageFile::Away { .. }) => {
            return text(StatusCode::NOT_FOUND, "That file is not on this device.");
        }
        Ok(MessageFile::Text) => return text(StatusCode::NOT_FOUND, "That message is text."),
    };
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut file = match File::open(&path) {
        Ok(file) => file,
        Err(e) => return text(StatusCode::NOT_FOUND, &format!("Could not open {name}: {e}")),
    };
    let size = match file.metadata() {
        Ok(metadata) => metadata.len(),
        Err(e) => return text(StatusCode::NOT_FOUND, &format!("Could not read {name}: {e}")),
    };
    let span = match span(range, size, kind) {
        Ok(span) => span,
        Err(Refusal::Unsatisfiable) => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                .body(Vec::new())
                .expect("a response with valid headers");
        }
        Err(Refusal::TooLarge) => {
            let shown = IMAGE_LIMIT / (1024 * 1024);
            return text(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!(
                    "{name} is larger than {shown} MB, too large to show here. Open it instead."
                ),
            );
        }
    };
    let mut bytes = vec![0; span.len() as usize];
    let read = file.seek(SeekFrom::Start(span.start)).and_then(|_| file.read_exact(&mut bytes));
    if let Err(e) = read {
        return text(StatusCode::INTERNAL_SERVER_ERROR, &format!("Could not read {name}: {e}"));
    }
    let mut response = Response::builder()
        .header(header::CONTENT_TYPE, media_type(&path))
        .header(header::ACCEPT_RANGES, "bytes")
        // Cleanup can move the file away at any time.
        .header(header::CACHE_CONTROL, "no-store");
    if span.partial {
        response = response.status(StatusCode::PARTIAL_CONTENT).header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{size}", span.start, span.start + span.len() - 1),
        );
    }
    response.body(bytes).expect("a response with valid headers")
}

/// What the viewer, clipboard and text recognition can read on this device.
pub enum MessageFile {
    Here {
        path: PathBuf,
        kind: FileKind,
    },
    /// A file that is not on this device now.
    Away {
        kind: FileKind,
    },
    Text,
}

pub fn message_file(core: &SelfEcho, id: String) -> Result<MessageFile, SelfEchoError> {
    Ok(match core.message(id)?.content {
        Content::Text { .. } => MessageFile::Text,
        Content::File { file } => match file.here {
            Here::Yes { path } => MessageFile::Here { path: PathBuf::from(path), kind: file.kind },
            _ => MessageFile::Away { kind: file.kind },
        },
    })
}

impl MessageFile {
    pub fn local_path(self) -> Result<PathBuf, String> {
        match self {
            Self::Here { path, .. } => Ok(path),
            Self::Away { .. } => Err("Get the file on this device first.".into()),
            Self::Text => Err("That message has no file.".into()),
        }
    }

    pub fn image_path(self) -> Result<PathBuf, String> {
        match self {
            Self::Here { path, kind: FileKind::Image } => Ok(path),
            Self::Away { kind: FileKind::Image } => {
                Err("Get the image on this device first.".into())
            }
            _ => Err("That message is not an image.".into()),
        }
    }
}

#[cfg(windows)]
pub(crate) fn viewer_image(core: &SelfEcho, id: String) -> Result<Vec<u8>, String> {
    let path = message_file(core, id).map_err(|e| e.to_string())?.image_path()?;
    if path.metadata().map_err(|e| format!("Could not inspect the image. {e}"))?.len() > IMAGE_LIMIT
    {
        return Err("This image exceeds 256 MiB. Use Open to view it.".into());
    }
    display_png(read_image(&path)?)
}

#[cfg(any(windows, test))]
fn display_png(pixels: image::RgbaImage) -> Result<Vec<u8>, String> {
    use image::{codecs::png::PngEncoder, DynamicImage, ImageEncoder};
    // Leave room for base64 and the JSON envelope on the 64 MiB window pipe.
    const SIDE: u32 = 2560;
    let mut image = DynamicImage::ImageRgba8(pixels);
    if image.width().max(image.height()) > SIDE {
        image = image.thumbnail(SIDE, SIDE);
    }
    let mut output = Vec::new();
    PngEncoder::new(&mut output)
        .write_image(image.as_bytes(), image.width(), image.height(), image.color().into())
        .map_err(|e| format!("Could not prepare the image for display. {e}"))?;
    Ok(output)
}

/// The original pixels, upright, for the viewer, clipboard and OCR.
pub fn read_image(path: &Path) -> Result<image::RgbaImage, String> {
    use image::{DynamicImage, ImageDecoder};
    const MAX_DECODED_BYTES: u64 = 512 * 1024 * 1024;
    let reader = image::ImageReader::open(path)
        .map_err(|e| format!("Could not open image: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("Could not read image format: {e}"))?;
    let mut decoder = reader.into_decoder().map_err(|e| format!("Could not decode image: {e}"))?;
    let (width, height) = decoder.dimensions();
    // A grayscale source can grow fourfold when converted to clipboard or OCR pixels.
    if decoder.total_bytes() > MAX_DECODED_BYTES
        || u64::from(width) * u64::from(height) > MAX_DECODED_BYTES / 4
    {
        return Err(format!("The image is too large to decode ({width} × {height} pixels)."));
    }
    let orientation = decoder
        .orientation()
        .map_err(|e| format!("Could not read which way the image is turned: {e}"))?;
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("Could not decode image pixels: {e}"))?;
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}

/// Bytes `start..start + len` of the file, and whether that answers a range.
#[derive(Debug, PartialEq, Eq)]
struct Span {
    start: u64,
    end: u64,
    partial: bool,
}

impl Span {
    fn len(&self) -> u64 {
        self.end - self.start
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Unsatisfiable,
    TooLarge,
}

/// What to send of a file of `size` bytes. Without a `Range` header an image goes whole, since
/// `<img>` asks for none and shows nothing of a part; a video goes whole when small, else from its
/// start as if asked for, since only a player asks for it.
fn span(range: Option<&str>, size: u64, kind: FileKind) -> Result<Span, Refusal> {
    let whole = Span { start: 0, end: size, partial: false };
    match range {
        Some(range) => ranged(range, size).ok_or(Refusal::Unsatisfiable),
        None if kind == FileKind::Image => {
            if size <= IMAGE_LIMIT {
                Ok(whole)
            } else {
                Err(Refusal::TooLarge)
            }
        }
        None if size <= CHUNK => Ok(whole),
        None => Ok(Span { start: 0, end: CHUNK, partial: true }),
    }
}

/// At most `CHUNK` of what a `Range` header asks for; `None` when it cannot be served. One span
/// only: a player never asks for several.
fn ranged(range: &str, size: u64) -> Option<Span> {
    let (first, last) = range.trim().strip_prefix("bytes=")?.split_once('-')?;
    let (first, last) = (first.trim(), last.trim());
    let (start, end) = if first.is_empty() {
        let suffix: u64 = last.parse().ok()?;
        (size.saturating_sub(suffix), size)
    } else {
        let start: u64 = first.parse().ok()?;
        let end = if last.is_empty() { size } else { last.parse::<u64>().ok()?.saturating_add(1) };
        (start, end.min(size))
    };
    if start >= end {
        return None;
    }
    Some(Span { start, end: end.min(start + CHUNK), partial: true })
}

/// WebView2 displays images and plays videos it can decode whatever the type says; a wrong type
/// only costs a guess.
fn media_type(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg" | "jpe" | "jfif") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp" | "dib") => "image/bmp",
        Some("tif" | "tiff") => "image/tiff",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("avi") => "video/x-msvideo",
        Some("wmv") => "video/x-ms-wmv",
        _ => "application/octet-stream",
    }
}

fn failure(error: SelfEchoError) -> Response<Vec<u8>> {
    match error {
        SelfEchoError::NotFound(_) | SelfEchoError::Invalid(_) => {
            text(StatusCode::NOT_FOUND, &error.to_string())
        }
        _ => text(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

fn text(status: StatusCode, text: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(text.as_bytes().to_vec())
        .expect("a response with valid headers")
}

pub(crate) fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copying_needs_the_original_on_this_device() {
        for (kind, image) in [
            (FileKind::Image, true),
            (FileKind::Video, false),
            (FileKind::Pdf, false),
            (FileKind::Other, false),
        ] {
            let path = PathBuf::from("original");
            let here = || MessageFile::Here { path: path.clone(), kind };
            assert_eq!(here().local_path(), Ok(path.clone()));
            assert_eq!(here().image_path().is_ok(), image);
            assert!(MessageFile::Away { kind }.local_path().is_err());
            assert!(MessageFile::Away { kind }.image_path().is_err());
        }
        assert!(MessageFile::Text.local_path().is_err());
        assert!(MessageFile::Text.image_path().is_err());
    }

    #[test]
    fn window_pixels_fit_the_pipe_without_enlarging_small_images() {
        for (size, expected) in
            [((10, 20), (10, 20)), ((5120, 64), (2560, 32)), ((32, 5120), (16, 2560))]
        {
            let source = image::RgbaImage::from_pixel(size.0, size.1, image::Rgba([1, 2, 3, 4]));
            let bytes = display_png(source).unwrap();
            let output = image::load_from_memory(&bytes).unwrap().into_rgba8();
            assert_eq!(output.dimensions(), expected);
            assert_eq!(output.get_pixel(0, 0).0, [1, 2, 3, 4]);
        }
    }

    #[test]
    fn clipboard_pixels_keep_the_original_size_and_alpha() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("image.png");
        let pixels = image::RgbaImage::from_pixel(900, 27, image::Rgba([22, 11, 33, 44]));
        pixels.save(&path).unwrap();
        assert_eq!(read_image(&path).unwrap(), pixels);
        std::fs::write(&path, b"no image").unwrap();
        assert!(read_image(&path).is_err());
    }

    #[test]
    fn only_previews_and_files_of_messages_are_served() {
        let paths = [
            ("/preview/0123abcd", Some(Route::Preview("0123abcd".into()))),
            ("/file/0123abcd", Some(Route::File("0123abcd".into()))),
            ("/preview/", None),
            ("/file/", None),
            ("/preview/a/b", None),
            ("/file/..%2Fsecret", Some(Route::File("..%2Fsecret".into()))),
            ("/file/C:/Users/me/video.mp4", None),
            ("/files/0123abcd", None),
            ("/", None),
        ];
        for (path, expected) in paths {
            assert_eq!(route(path), expected, "{path}");
        }
        let bytes: [(&str, &[u8], Option<&str>); 3] = [
            ("JPEG", &[0xFF, 0xD8, 0xFF, 0xE0], Some("image/jpeg")),
            ("PNG", b"\x89PNG\r\n\x1a\n\0\0", Some("image/png")),
            ("GIF", b"GIF89a", None),
        ];
        for (label, bytes, expected) in bytes {
            assert_eq!(picture_type(bytes), expected, "{label}");
        }
    }

    #[test]
    fn ranges() {
        use FileKind::{Image, Video};
        let large = 10 * CHUNK;
        let part = |start, end| Ok(Span { start, end, partial: true });
        let whole = |end| Ok(Span { start: 0, end, partial: false });
        let unsatisfiable = || Err(Refusal::Unsatisfiable);
        let cases = [
            ("no range, small video", None, 1000, Video, whole(1000)),
            ("no range, large video", None, large, Video, part(0, CHUNK)),
            ("no range, large image", None, large, Image, whole(large)),
            (
                "no range, image past the limit",
                None,
                IMAGE_LIMIT + 1,
                Image,
                Err(Refusal::TooLarge),
            ),
            ("a range of a large image", Some("bytes=0-"), large, Image, part(0, CHUNK)),
            ("from the start", Some("bytes=0-"), 1000, Video, part(0, 1000)),
            ("from the start of a large file", Some("bytes=0-"), large, Video, part(0, CHUNK)),
            ("a closed range is inclusive", Some("bytes=100-199"), 1000, Video, part(100, 200)),
            ("an end past the file", Some("bytes=900-5000"), 1000, Video, part(900, 1000)),
            ("a seek near the end", Some("bytes=999-"), 1000, Video, part(999, 1000)),
            ("the last bytes", Some("bytes=-100"), 1000, Video, part(900, 1000)),
            ("more last bytes than the file has", Some("bytes=-5000"), 1000, Video, part(0, 1000)),
            ("a range far into a large file", Some("bytes=7-"), large, Video, part(7, 7 + CHUNK)),
            ("spaces", Some(" bytes= 5 - 9 "), 1000, Video, part(5, 10)),
            ("past the end", Some("bytes=1000-"), 1000, Video, unsatisfiable()),
            ("backwards", Some("bytes=500-100"), 1000, Video, unsatisfiable()),
            ("an empty file", Some("bytes=0-"), 0, Video, unsatisfiable()),
            ("several ranges", Some("bytes=0-1,5-6"), 1000, Video, unsatisfiable()),
            ("another unit", Some("items=0-1"), 1000, Video, unsatisfiable()),
            ("no number", Some("bytes=-"), 1000, Video, unsatisfiable()),
            ("not a number", Some("bytes=a-b"), 1000, Video, unsatisfiable()),
        ];
        for (label, range, size, kind, expected) in cases {
            assert_eq!(span(range, size, kind), expected, "{label}");
        }
    }

    #[test]
    fn media_types() {
        let cases = [
            ("shot.png", "image/png"),
            ("photo.JPG", "image/jpeg"),
            ("clip.mp4", "video/mp4"),
            ("IMG_0412.MOV", "video/quicktime"),
            ("talk.webm", "video/webm"),
            ("film.mkv", "video/x-matroska"),
            ("noext", "application/octet-stream"),
        ];
        for (name, expected) in cases {
            assert_eq!(media_type(Path::new(name)), expected, "{name}");
        }
    }
}
