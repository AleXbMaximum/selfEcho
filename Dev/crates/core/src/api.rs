//! What the Mac, iPhone and Windows apps see.
//!
//! Plain values and text ids, so the same types cross UniFFI and Tauri. Every decision is made
//! here: a shell shows what it is given and never works out what a state means.
//!
//! Names avoid those SwiftUI already uses (`Image`, `Settings`, `Preview`).
//!
//! Calls return quickly unless their comment says they block; those belong off the main thread.

use crate::engine::{failed, Engine};
use std::sync::Arc;

pub use crate::engine::Options;

pub use selfecho_model::entry::{MAX_PREVIEW_BYTES, MAX_TEXT_BYTES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub enum Platform {
    Mac,
    Windows,
    Iphone,
    /// One that only a newer version of selfEcho knows.
    Other,
}

/// How a device starts for the first time. Later starts use what the user has set since.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Setup {
    /// Private to the app: the database with the messages and this device's key.
    pub data_dir: String,
    pub folder: String,
    pub name: String,
    pub platform: Platform,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub is_this: bool,
    pub online: bool,
    /// This device's preferred IP, a connected peer's IP, or its last known IP while away.
    pub ip: Option<String>,
    /// Messages it does not have yet.
    pub behind: u64,
    /// When it was last connected. `None` for this device, and for one never reached.
    pub last_seen_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Message {
    pub id: String,
    /// Device id of the sender. The device may have left the group since.
    pub from: String,
    pub from_name: String,
    /// The one device it was written for, or `None` for everyone. A direct message is shown on
    /// its sender and its recipient only.
    pub to: Option<Recipient>,
    pub is_mine: bool,
    pub at_ms: i64,
    pub content: Content,
    /// Exempt from cleanup on every device.
    pub kept: bool,
    /// Device ids that do not have this message yet: of a direct message only its recipient.
    /// Always empty for a message from another device.
    pub waiting_for: Vec<String>,
}

/// Who a direct message is for, under the current name of that device.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Recipient {
    pub id: String,
    pub name: String,
}

// UniFFI exports enum fields by value, so `FileCard` cannot be boxed here.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")
)]
pub enum Content {
    Text { text: String },
    File { file: FileCard },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct FileCard {
    /// Identifies the content. Two messages with the same file share it.
    pub hash: String,
    pub name: String,
    pub size: u64,
    pub kind: FileKind,
    pub image: Option<ImageInfo>,
    pub video: Option<VideoInfo>,
    pub here: Here,
    /// Device ids of the other devices known to have it.
    pub holders: Vec<String>,
    /// Whether `get_file` can start right now, because a holder is connected.
    pub can_get: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
    /// JPEG or PNG bytes, shown until the file itself is here. The Tauri shell reads them with
    /// `preview` instead, so a page of messages stays small.
    #[cfg_attr(feature = "tauri", serde(skip))]
    pub preview: Vec<u8>,
    /// Text read from the image, once a device has read it.
    pub text: Option<String>,
    /// Structured Markdown read from the image, once a device has read it.
    pub markdown: Option<String>,
}

/// What the file is, by the one rule every device sorts by. `Image` has `image`; a `Video` has
/// `video` unless its sender could not make a poster, and is then known by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub enum FileKind {
    Image,
    Video,
    Pdf,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// A JPEG or PNG frame, shown until the file itself is here. The Tauri shell reads it with
    /// `preview` instead, so a page of messages stays small.
    #[cfg_attr(feature = "tauri", serde(skip))]
    pub poster: Vec<u8>,
}

/// Where a file is on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")
)]
pub enum Here {
    /// At this path.
    Yes { path: String },
    /// Being received. `Event::Progress` reports the rest.
    Arriving { done: u64 },
    /// Wanted, and it starts by itself when its turn comes or a device that has it connects.
    Waiting,
    /// Never saved here, because automatic saving is off or the file is over its limit.
    NotSaved,
    /// Cleaned up, and `put_back` returns it until then.
    Removed { deletes_at_ms: i64 },
    /// Cleaned up for good.
    Cleaned { at_ms: i64 },
    /// It was here, and someone moved, changed or deleted it.
    Gone,
}

/// Oldest first.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Page {
    pub messages: Vec<Message>,
    pub has_older: bool,
}

/// Which messages a page holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")
)]
pub enum Conversation {
    /// Everything this device shows: the messages to everyone and its own direct messages.
    All,
    /// The direct messages between this device and `device`, both ways. Also for a device that was
    /// removed since.
    With { device: String },
}

/// Everything, or the files of one `FileKind`. The four kinds add up to all files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub enum Filter {
    Everything,
    Images,
    Videos,
    Pdfs,
    OtherFiles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct DeviceSettings {
    /// What the other devices call this one.
    pub name: String,
    pub folder: String,
    pub save_files: bool,
    /// Files over this size wait for `get_file`. `None` has no limit.
    pub save_limit: Option<u64>,
    /// `None` never cleans up a file for its age.
    pub file_days: Option<u32>,
    /// `None` puts no limit on the folder.
    pub folder_limit: Option<u64>,
    /// Shared by every device. `None` keeps messages for good.
    pub message_days: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Totals {
    /// Messages of each `FileKind` that this device shows.
    pub images: u64,
    pub videos: u64,
    pub pdfs: u64,
    pub other_files: u64,
    /// Bytes selfEcho saved in the folder. Files the user put there do not count.
    pub folder_bytes: u64,
    pub removed_files: u32,
    pub removed_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct RemovedFile {
    pub hash: String,
    pub name: String,
    pub size: u64,
    pub deletes_at_ms: i64,
}

/// What this device is doing for the group right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Activity {
    /// Files arriving from other devices.
    pub receiving: Flow,
    /// Files other devices are fetching from this one.
    pub sending: Flow,
    /// Messages of this device that a device they are for does not have yet.
    pub undelivered: u64,
}

/// Files moving one way, all of them together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Flow {
    pub files: u32,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

/// A code another device can join with.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Invitation {
    /// Six digits.
    pub code: String,
    /// The text of a QR code that carries the code and where to find this device.
    pub link: String,
    /// `ip:port` to type on a device that does not find this one by itself.
    pub address: Option<String>,
    pub ends_at_ms: i64,
}

/// A selfEcho device on this network that is not in the group.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct Nearby {
    pub id: String,
    pub name: String,
    /// It is showing a code right now.
    pub is_inviting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")
)]
pub enum Event {
    /// New messages from any device, this one included.
    Added { messages: Vec<Message> },
    /// Anything about these changed: delivery, the file's state, its text, the kept mark.
    Changed { messages: Vec<Message> },
    /// A received original became available without text. The local OCR preference applies.
    ImageReady { id: String },
    /// Gone from every view: expired, or recalled by any device.
    Expired { ids: Vec<String> },
    /// Read `devices` again.
    Devices,
    /// Read `nearby` again.
    Nearby,
    /// Read `totals` and `removed_files` again.
    Totals,
    /// At most a few times a second for each file.
    Progress { hash: String, done: u64, size: u64 },
    /// What `activity` says now. At most a few times a second, and only when it changed.
    Activity { activity: Activity },
    /// This device's invitation was used.
    Joined { device: Device },
    /// The invitation ended unused: it ran out, or too many wrong codes were tried.
    InvitationEnded { reason: String },
    /// Something the user should know, in words for the user.
    Problem { text: String },
}

/// Called from a background thread, one event at a time and in order. Must return at once.
#[cfg_attr(feature = "ffi", uniffi::export(with_foreign))]
pub trait Listener: Send + Sync {
    fn on_event(&self, event: Event);
}

/// The text of each case is written for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "ffi", derive(uniffi::Error), uniffi(flat_error))]
pub enum SelfEchoError {
    #[error("That code is not right. Check the six digits and try again.")]
    WrongCode,
    #[error("That device is not showing a code right now.")]
    NotInviting,
    #[error("{0}")]
    Unreachable(String),
    #[error("This device is already in a group. Remove the other devices here first.")]
    AlreadyInGroup,
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Failed(String),
}

type Result<T> = std::result::Result<T, SelfEchoError>;

/// One selfEcho device. Dropping it disconnects.
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct SelfEcho {
    engine: Arc<Engine>,
    /// Taken only when this is dropped.
    runtime: Option<tokio::runtime::Runtime>,
}

impl SelfEcho {
    pub fn open_with(
        setup: Setup,
        listener: Arc<dyn Listener>,
        options: Options,
    ) -> Result<Arc<Self>> {
        // Two threads, so that encrypting a large file never holds up a message. They sleep
        // while nothing arrives.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("selfecho")
            .enable_io()
            .enable_time()
            .build()
            .map_err(failed)?;
        let engine = Engine::open(&setup, listener, runtime.handle().clone(), options)?;
        Ok(Arc::new(Self { engine, runtime: Some(runtime) }))
    }

    /// Stands in for Bonjour where `Options::discovery` is off.
    pub fn found_at(&self, device: &str, address: std::net::SocketAddr) -> Result<()> {
        self.engine.found_at(device.parse().map_err(invalid)?, address);
        Ok(())
    }
}

impl Drop for SelfEcho {
    fn drop(&mut self) {
        self.engine.pause();
        if let Some(runtime) = self.runtime.take() {
            // Long enough for the goodbyes; never waits for a file on its way.
            runtime.shutdown_timeout(std::time::Duration::from_millis(500));
        }
    }
}

fn invalid(e: selfecho_model::id::BadId) -> SelfEchoError {
    SelfEchoError::Invalid(e.to_string())
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl SelfEcho {
    /// Opens the database and the folder. Connects to nothing until `start`.
    #[cfg_attr(feature = "ffi", uniffi::constructor)]
    pub fn open(setup: Setup, listener: Arc<dyn Listener>) -> Result<Arc<Self>> {
        Self::open_with(setup, listener, Options::default())
    }

    /// Listens, announces this device and connects to the others. Also ends a pause.
    pub fn start(&self) -> Result<()> {
        self.engine.start()
    }

    /// Tells the others goodbye and disconnects. Sending still works, and arrives after `start`.
    pub fn pause(&self) {
        self.engine.pause();
    }

    pub fn is_paused(&self) -> bool {
        self.engine.is_paused()
    }

    /// The network came back, changed, or the device woke up: look for the others at once.
    pub fn network_changed(&self) {
        self.engine.network_changed();
    }

    /// Up to `limit` messages of `conversation` and `filter` before `before`, or the newest.
    pub fn messages(
        &self,
        conversation: Conversation,
        filter: Filter,
        before: Option<String>,
        limit: u32,
    ) -> Result<Page> {
        let before = before.map(|id| id.parse().map_err(invalid)).transpose()?;
        self.engine.page(&conversation, filter, before, limit)
    }

    /// One message this device shows, by id.
    pub fn message(&self, id: String) -> Result<Message> {
        self.engine.message(id.parse().map_err(invalid)?)
    }

    /// Messages this device shows whose text, file name or image text contains every word, newest
    /// first.
    pub fn search(&self, words: String, limit: u32) -> Result<Vec<Message>> {
        self.engine.search(&words, limit)
    }

    /// The bytes an image or video message shows before its file is here: the same as its
    /// `ImageInfo::preview` or `VideoInfo::poster`.
    pub fn preview(&self, message: String) -> Result<Vec<u8>> {
        self.engine.preview(message.parse().map_err(invalid)?)
    }

    /// `to` is a device id for a direct message, `None` for everyone.
    pub fn send_text(&self, text: String, to: Option<String>) -> Result<Message> {
        self.engine.send_text(&text, to.as_deref())
    }

    /// Shares a file from where it is. The file is neither copied nor moved. `preview` makes it an
    /// image or a video. Blocks while the file is read once.
    pub fn send_file(
        &self,
        path: String,
        preview: Option<FilePreview>,
        to: Option<String>,
    ) -> Result<Message> {
        self.engine.send_file(&path, preview, to.as_deref())
    }

    /// Saves bytes that are not a file yet, such as a pasted image, into the folder and shares
    /// them. Blocks while writing.
    pub fn send_data(
        &self,
        name: String,
        bytes: Vec<u8>,
        preview: Option<FilePreview>,
        to: Option<String>,
    ) -> Result<Message> {
        self.engine.send_data(&name, &bytes, preview, to.as_deref())
    }

    /// Sends what `message` says again as a new message to `to`, or to everyone. A file goes by its
    /// content: nothing is copied, and it need not be here.
    pub fn forward(&self, message: String, to: Option<String>) -> Result<Message> {
        self.engine.forward(message.parse().map_err(invalid)?, to.as_deref())
    }

    /// Fetches a file that is not here, whatever its size.
    pub fn get_file(&self, hash: String) -> Result<()> {
        self.engine.get_file(hash.parse().map_err(invalid)?)
    }

    /// Stops receiving a file. What arrived so far is kept for the next `get_file`.
    pub fn stop_file(&self, hash: String) -> Result<()> {
        self.engine.stop_file(hash.parse().map_err(invalid)?)
    }

    /// Withdraws one visible message from the group. Every device deletes selfEcho's own unchanged
    /// copy of its file for good once no message there carries it; a file of the user's only
    /// stops being offered. File checks can block on disk.
    pub fn recall(&self, message: String) -> Result<()> {
        self.engine.recall(message.parse().map_err(invalid)?)
    }

    pub fn set_kept(&self, message: String, kept: bool) -> Result<()> {
        self.engine.set_kept(message.parse().map_err(invalid)?, kept)
    }

    /// Saves recognized plain text and/or structured Markdown for an image message and syncs it to
    /// the group. A value equal to the stored one is not written again.
    pub fn set_image_ocr(
        &self,
        message: String,
        text: Option<String>,
        markdown: Option<String>,
    ) -> Result<()> {
        self.engine.set_image_ocr(
            message.parse().map_err(invalid)?,
            text.as_deref(),
            markdown.as_deref(),
        )
    }

    pub fn removed_files(&self) -> Result<Vec<RemovedFile>> {
        self.engine.removed_files()
    }

    /// Puts the file back in the folder it was removed from, which may not be the one in use now.
    pub fn put_back(&self, hash: String) -> Result<()> {
        self.engine.put_back(hash.parse().map_err(invalid)?)
    }

    /// This device first, then the others by name.
    pub fn devices(&self) -> Result<Vec<Device>> {
        self.engine.devices()
    }

    /// Takes a device out of the group, on every device. Messages it sent stay.
    pub fn remove_device(&self, id: String) -> Result<()> {
        self.engine.remove_device(id.parse().map_err(invalid)?)
    }

    /// Shows a code until it is used, runs out or `stop_inviting` is called. Replaces an earlier one.
    pub fn invite(&self) -> Result<Invitation> {
        self.engine.invite()
    }

    pub fn stop_inviting(&self) {
        self.engine.stop_inviting();
    }

    pub fn nearby(&self) -> Result<Vec<Nearby>> {
        self.engine.nearby()
    }

    /// Joins the group of a nearby device. Blocks for up to about 20 seconds.
    pub fn join(&self, device: String, code: String) -> Result<Device> {
        self.engine.join_nearby(device.parse().map_err(invalid)?, &code)
    }

    /// The same by `ip` or `ip:port`, for a device that was not found.
    pub fn join_address(&self, address: String, code: String) -> Result<Device> {
        self.engine.join_address(&address, &code)
    }

    /// The same from the text of a scanned QR code.
    pub fn join_link(&self, link: String) -> Result<Device> {
        self.engine.join_link(&link)
    }

    /// Visible, unkept messages already older than the proposed retention period.
    pub fn expiring_count(&self, days: u32) -> Result<u64> {
        self.engine.expiring_count(days)
    }

    pub fn settings(&self) -> Result<DeviceSettings> {
        self.engine.settings()
    }

    /// Files already saved stay where they are when the folder changes. A stricter cleanup setting
    /// takes effect at once.
    pub fn change_settings(&self, settings: DeviceSettings) -> Result<()> {
        self.engine.change_settings(&settings)
    }

    pub fn totals(&self) -> Result<Totals> {
        self.engine.totals()
    }

    /// `Event::Activity` tells each change after this.
    pub fn activity(&self) -> Result<Activity> {
        self.engine.activity()
    }
}

/// What a shell knows about an image or a video before sending it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum FilePreview {
    Image(ImagePreview),
    Video(VideoPreview),
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ImagePreview {
    /// Of the full image, in pixels, after applying its orientation.
    pub width: u32,
    pub height: u32,
    /// A JPEG or PNG of at most 64 KB, about 640 pixels on its longer side.
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct VideoPreview {
    /// Of the video as it plays, in pixels.
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// A frame as JPEG or PNG of at most 64 KB, about 640 pixels on its longer side.
    pub poster: Vec<u8>,
}

/// A rectangle in pixels of the recognized image, origin at the top left. The layout's thresholds
/// are in pixels, so a recognizer that reports fractions of the image scales them first.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct OcrBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct OcrWord {
    pub text: String,
    pub bounds: OcrBox,
}

/// `words` may be empty; with them, a line that runs across columns is split where they part.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct OcrLine {
    pub text: String,
    pub bounds: OcrBox,
    pub words: Vec<OcrWord>,
}

/// What a recognizer found: positioned lines, whose structure `read_ocr` works out, or the blocks
/// of a recognizer that found the structure itself, in reading order.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")
)]
pub enum OcrInput {
    Lines { lines: Vec<OcrLine> },
    Blocks { blocks: Vec<OcrBlock> },
}

/// Text may hold line breaks between the rows the image shows. Plain text keeps the rows of a
/// paragraph or list item, and Markdown joins them, as it does those of a heading.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")
)]
pub enum OcrBlock {
    /// The title of the page: `#` in Markdown.
    Title {
        text: String,
    },
    /// A section heading: `##`.
    Heading {
        text: String,
    },
    Paragraph {
        text: String,
    },
    List {
        items: Vec<OcrListItem>,
    },
    /// The first row is the header. Short rows are padded with empty cells.
    Table {
        rows: Vec<Vec<String>>,
    },
    /// As they read, with their indentation.
    Code {
        lines: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct OcrListItem {
    /// 0 at the top level. An item is nested at most one level below the one before it.
    pub depth: u32,
    pub ordered: bool,
    /// As recognized, such as `•` or `3.`. An ordered item keeps its number in Markdown.
    pub marker: String,
    pub text: String,
}

/// Both readings of recognized image text, as `set_image_ocr` stores them. Empty when nothing was
/// recognized.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct OcrDocument {
    /// One line for each row the image shows, so an address or a verse keeps its line breaks.
    pub text: String,
    /// GitHub-Flavored Markdown.
    pub markdown: String,
}

/// The plain text and Markdown of recognized image text. Every shell reads it here, so the same
/// image reads the same everywhere.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn read_ocr(input: OcrInput) -> OcrDocument {
    crate::ocr::read(input)
}

/// How a screenshot is encoded before it is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, serde::Deserialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub enum ScreenshotPreset {
    /// PNG.
    #[default]
    Lossless,
    High,
    Balanced,
    Compact,
    /// At a quality the user picks within `custom_jpeg_quality_range`.
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(
    feature = "tauri",
    derive(serde::Serialize, specta::Type),
    serde(rename_all = "camelCase")
)]
pub struct JpegQualityRange {
    pub lowest: u8,
    pub highest: u8,
}

const CUSTOM_JPEG_QUALITY: std::ops::RangeInclusive<u8> = 60..=100;

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn custom_jpeg_quality_range() -> JpegQualityRange {
    JpegQualityRange { lowest: *CUSTOM_JPEG_QUALITY.start(), highest: *CUSTOM_JPEG_QUALITY.end() }
}

/// JPEG quality a preset encodes at, or None for lossless PNG; an out-of-range custom value is an
/// error, never clamped. `custom` is read only for `Custom`.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn screenshot_jpeg_quality(preset: ScreenshotPreset, custom: u8) -> Result<Option<u8>> {
    Ok(match preset {
        ScreenshotPreset::Lossless => None,
        ScreenshotPreset::High => Some(92),
        ScreenshotPreset::Balanced => Some(80),
        ScreenshotPreset::Compact => Some(65),
        ScreenshotPreset::Custom if CUSTOM_JPEG_QUALITY.contains(&custom) => Some(custom),
        ScreenshotPreset::Custom => {
            return Err(SelfEchoError::Invalid(format!(
                "JPEG quality must be between {} and {}.",
                CUSTOM_JPEG_QUALITY.start(),
                CUSTOM_JPEG_QUALITY.end()
            )))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_presets_encode_at_their_quality() {
        let invalid =
            Err(SelfEchoError::Invalid("JPEG quality must be between 60 and 100.".into()));
        for (preset, custom, expected) in [
            (ScreenshotPreset::Lossless, 0, Ok(None)),
            (ScreenshotPreset::High, 0, Ok(Some(92))),
            (ScreenshotPreset::Balanced, 0, Ok(Some(80))),
            (ScreenshotPreset::Compact, 0, Ok(Some(65))),
            (ScreenshotPreset::Custom, 60, Ok(Some(60))),
            (ScreenshotPreset::Custom, 100, Ok(Some(100))),
            (ScreenshotPreset::Custom, 59, invalid.clone()),
            (ScreenshotPreset::Custom, 101, invalid),
        ] {
            assert_eq!(screenshot_jpeg_quality(preset, custom), expected, "{preset:?} {custom}");
        }
    }
}
