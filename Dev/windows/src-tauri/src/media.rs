//! What the window shows of files, on the `selfecho` scheme: image previews and video posters, and
//! the video files the viewer plays. Every request names a message, never a path, and the core
//! says which file that message has here. Other files open in their default app instead.

use crate::device::Shared;
use selfecho_core::api::{Content, Conversation, Filter, Here, SelfEcho, SelfEchoError};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

pub const SCHEME: &str = "selfecho";

/// The most of a video one answer carries. A player asks for the rest as it plays, so a large
/// video is never read whole into memory.
const CHUNK: u64 = 4 * 1024 * 1024;
/// Videos asked of the core at a time while looking for a message.
const PAGE: u32 = 60;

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
        return text(StatusCode::NOT_FOUND, "selfEcho serves only previews and videos here.");
    };
    let Some(core) = shared.core() else {
        return text(StatusCode::SERVICE_UNAVAILABLE, "selfEcho has not started yet.");
    };
    match route {
        Route::Preview(id) => preview(&core, id),
        Route::File(id) => match range {
            Some(Err(())) => text(StatusCode::BAD_REQUEST, "The range asked for is not text."),
            Some(Ok(range)) => local_file(&core, &id, Some(&range)),
            None => local_file(&core, &id, None),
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

fn local_file(core: &SelfEcho, id: &str, range: Option<&str>) -> Response<Vec<u8>> {
    let path = match local_file_path(core, id) {
        Ok(path) => path,
        Err(response) => return response,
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
    let Some(span) = span(range, size) else {
        return Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{size}"))
            .body(Vec::new())
            .expect("a response with valid headers");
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

/// The local file of an image or video message so the viewer can render full resolution images and
/// play videos.
fn local_file_path(core: &SelfEcho, id: &str) -> Result<PathBuf, Response<Vec<u8>>> {
    for filter in [Filter::Images, Filter::Videos] {
        let mut before = None;
        loop {
            let page =
                core.messages(Conversation::All, filter, before, PAGE).map_err(failure)?;
            if let Some(message) = page.messages.iter().find(|message| message.id == id) {
                return match &message.content {
                    Content::File { file } => match &file.here {
                        Here::Yes { path } => Ok(PathBuf::from(path)),
                        _ => Err(text(StatusCode::NOT_FOUND, "That file is not on this device.")),
                    },
                    Content::Text { .. } => {
                        Err(text(StatusCode::NOT_FOUND, "That message is text."))
                    }
                };
            }
            if !page.has_older {
                break;
            }
            before = page.messages.first().map(|message| message.id.clone());
        }
    }
    Err(text(StatusCode::NOT_FOUND, "That file is no longer here."))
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

/// What to send of a file of `size` bytes for a `Range` header, at most `CHUNK` of it; `None`
/// when the range cannot be served. One span only: a player never asks for several. Without a
/// range a small file goes whole, and a large one as if from its start, since only a player
/// asks for it.
fn span(range: Option<&str>, size: u64) -> Option<Span> {
    let Some(range) = range else {
        return Some(if size <= CHUNK {
            Span { start: 0, end: size, partial: false }
        } else {
            Span { start: 0, end: CHUNK, partial: true }
        });
    };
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

fn picture_type(bytes: &[u8]) -> Option<&'static str> {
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
    fn only_previews_and_videos_of_messages_are_served() {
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
        let large = 10 * CHUNK;
        let part = |start, end| Some(Span { start, end, partial: true });
        let cases = [
            (
                "no range, small file",
                None,
                1000,
                Some(Span { start: 0, end: 1000, partial: false }),
            ),
            ("no range, large file", None, large, part(0, CHUNK)),
            ("from the start", Some("bytes=0-"), 1000, part(0, 1000)),
            ("from the start of a large file", Some("bytes=0-"), large, part(0, CHUNK)),
            ("a closed range is inclusive", Some("bytes=100-199"), 1000, part(100, 200)),
            ("an end past the file", Some("bytes=900-5000"), 1000, part(900, 1000)),
            ("a seek near the end", Some("bytes=999-"), 1000, part(999, 1000)),
            ("the last bytes", Some("bytes=-100"), 1000, part(900, 1000)),
            ("more last bytes than the file has", Some("bytes=-5000"), 1000, part(0, 1000)),
            ("a range far into a large file", Some("bytes=7-"), large, part(7, 7 + CHUNK)),
            ("spaces", Some(" bytes= 5 - 9 "), 1000, part(5, 10)),
            ("past the end", Some("bytes=1000-"), 1000, None),
            ("backwards", Some("bytes=500-100"), 1000, None),
            ("an empty file", Some("bytes=0-"), 0, None),
            ("several ranges", Some("bytes=0-1,5-6"), 1000, None),
            ("another unit", Some("items=0-1"), 1000, None),
            ("no number", Some("bytes=-"), 1000, None),
            ("not a number", Some("bytes=a-b"), 1000, None),
        ];
        for (label, range, size, expected) in cases {
            assert_eq!(span(range, size), expected, "{label}");
        }
    }

    #[test]
    fn video_types() {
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
