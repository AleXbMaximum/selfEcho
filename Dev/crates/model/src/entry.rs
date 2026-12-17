//! Log entries. Each device appends to its own log and every device keeps a copy of all of them.
//!
//! An entry travels and is stored as [`RawEntry`]: its kind and its still-encoded body. A device
//! that does not know a kind keeps the entry and passes it on unread, so an older app never drops
//! what a newer one wrote.

use crate::{
    clock::Stamp,
    id::{DeviceId, EntryId, FileHash},
};
use serde::{Deserialize, Serialize};

/// Keeps an entry, and the batch that carries it, inside one control frame.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
pub const MAX_PREVIEW_BYTES: usize = 64 * 1024;

/// Names that make a file a video when its sender could not make a poster for it.
const VIDEO_EXTENSIONS: [&str; 6] = ["mp4", "mov", "m4v", "webm", "mkv", "avi"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Mac,
    Windows,
    Iphone,
    /// One that a newer version knows. Its entries must still be readable, or its whole log would
    /// stop at this device.
    #[serde(other)]
    Other,
}

impl Platform {
    /// The word entries write for it, which announcements and invitation links use too.
    pub fn word(self) -> &'static str {
        match self {
            Platform::Mac => "mac",
            Platform::Windows => "windows",
            Platform::Iphone => "iphone",
            Platform::Other => "other",
        }
    }

    /// `Other` for a word that only a newer version knows.
    pub fn from_word(word: &str) -> Self {
        [Platform::Mac, Platform::Windows, Platform::Iphone]
            .into_iter()
            .find(|platform| platform.word() == word)
            .unwrap_or(Platform::Other)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub platform: Platform,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedFile {
    pub hash: FileHash,
    /// As the sender named it. Only `selfecho_folder` may turn it into a name on disk.
    pub name: String,
    pub size: u64,
    pub image: Option<SharedImage>,
    /// Newer than the first entries: those have none, and a file without one is written as they
    /// were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<SharedVideo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedImage {
    pub width: u32,
    pub height: u32,
    /// A JPEG or PNG of at most [`MAX_PREVIEW_BYTES`], so the image shows before its file arrives.
    #[serde(with = "serde_bytes")]
    pub preview: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedVideo {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// A JPEG or PNG frame of at most [`MAX_PREVIEW_BYTES`], so the video shows before its file
    /// arrives.
    #[serde(with = "serde_bytes")]
    pub poster: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    Image,
    Video,
    Pdf,
    Other,
}

impl FileKind {
    /// The one rule every device and shell sorts files by. A name makes a video only of a file
    /// whose sender could make no poster for it.
    pub fn of(name: &str, image: bool, video: bool) -> Self {
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);
        let named = |wanted: &str| extension.is_some_and(|e| e.eq_ignore_ascii_case(wanted));
        if image {
            FileKind::Image
        } else if video || VIDEO_EXTENSIONS.into_iter().any(named) {
            FileKind::Video
        } else if named("pdf") {
            FileKind::Pdf
        } else {
            FileKind::Other
        }
    }
}

impl SharedFile {
    pub fn kind(&self) -> FileKind {
        FileKind::of(&self.name, self.image.is_some(), self.video.is_some())
    }
}

/// Whether `device` shows a message that `author` wrote to `to`: one to everyone, or one it wrote
/// or receives.
pub fn shown_to(author: DeviceId, to: Option<DeviceId>, device: DeviceId) -> bool {
    to.is_none_or(|to| to == device || author == device)
}

/// What an entry says.
///
/// `Text`, `File` and their direct forms are messages, which expire. A `Recall` takes a message,
/// and everything that names it, out of the log for good. The rest is state: the store folds it
/// into tables as it arrives, the newest stamp wins, and it goes only with the message it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Text(String),
    File(SharedFile),
    /// A message for `to` alone. Every member stores and passes it on like any other entry, so the
    /// log stays whole and a third device can carry it while its author sleeps; only `to` and its
    /// author show it. Its own kind, so that an app older than it never shows it to everyone.
    DirectText {
        to: DeviceId,
        text: String,
    },
    DirectFile {
        to: DeviceId,
        file: SharedFile,
    },
    /// Text read from the image in `target`, by whichever device read it first.
    ImageText {
        target: EntryId,
        text: String,
    },
    /// Structured Markdown read from the image in `target`, alongside its plain text.
    ImageMarkdown {
        target: EntryId,
        markdown: String,
    },
    /// Withdraws exactly one send, even when several sends have the same content.
    Recall(EntryId),
    /// Exempts a message and its file from cleanup on every device, or ends that.
    Keep {
        target: EntryId,
        keep: bool,
    },
    /// Adds a device to the group. Both sides of a pairing write it for both of them, so each has
    /// it from the start. A removed device cannot add itself back with it, because
    /// members that know of the removal do not read its log.
    DeviceAdded(DeviceInfo),
    DeviceNamed {
        id: DeviceId,
        name: String,
    },
    DeviceRemoved(DeviceId),
    /// How long every device keeps messages. `None` keeps them for good.
    MessageDays(Option<u32>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawEntry {
    pub id: EntryId,
    pub at: Stamp,
    pub kind: String,
    #[serde(with = "serde_bytes")]
    pub body: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
#[error("a {kind} entry could not be read: {source}")]
pub struct BadBody {
    pub kind: String,
    #[source]
    pub source: rmp_serde::decode::Error,
}

#[derive(Serialize, Deserialize)]
struct Targeted<T> {
    target: EntryId,
    value: T,
}

#[derive(Serialize, Deserialize)]
struct Named {
    id: DeviceId,
    name: String,
}

#[derive(Serialize, Deserialize)]
struct ToText<T> {
    to: DeviceId,
    text: T,
}

#[derive(Serialize, Deserialize)]
struct ToFile<T> {
    to: DeviceId,
    file: T,
}

impl Body {
    /// The stored and sent name of each kind. Renaming one orphans every entry already written.
    pub fn kind(&self) -> &'static str {
        match self {
            Body::Text(_) => "text",
            Body::File(_) => "file",
            Body::DirectText { .. } => "direct-text",
            Body::DirectFile { .. } => "direct-file",
            Body::ImageText { .. } => "image-text",
            Body::ImageMarkdown { .. } => "image-markdown",
            Body::Recall(_) => "recall",
            Body::Keep { .. } => "keep",
            Body::DeviceAdded(_) => "device-added",
            Body::DeviceNamed { .. } => "device-named",
            Body::DeviceRemoved(_) => "device-removed",
            Body::MessageDays(_) => "message-days",
        }
    }

    pub fn is_message(&self) -> bool {
        matches!(
            self,
            Body::Text(_) | Body::File(_) | Body::DirectText { .. } | Body::DirectFile { .. }
        )
    }

    pub fn encode(&self) -> Vec<u8> {
        match self {
            Body::Text(text) => pack(text),
            Body::File(file) => pack(file),
            Body::DirectText { to, text } => pack(&ToText { to: *to, text }),
            Body::DirectFile { to, file } => pack(&ToFile { to: *to, file }),
            Body::ImageText { target, text } => pack(&Targeted { target: *target, value: text }),
            Body::ImageMarkdown { target, markdown } => {
                pack(&Targeted { target: *target, value: markdown })
            }
            Body::Recall(id) => pack(id),
            Body::Keep { target, keep } => pack(&Targeted { target: *target, value: keep }),
            Body::DeviceAdded(device) => pack(device),
            Body::DeviceNamed { id, name } => pack(&Named { id: *id, name: name.clone() }),
            Body::DeviceRemoved(id) => pack(id),
            Body::MessageDays(days) => pack(days),
        }
    }

    /// `None` when a newer version of the app wrote a kind this one does not know.
    pub fn decode(kind: &str, bytes: &[u8]) -> Result<Option<Body>, BadBody> {
        let body = match kind {
            "text" => unpack(bytes).map(Body::Text),
            "file" => unpack(bytes).map(Body::File),
            "direct-text" => unpack(bytes).map(|ToText { to, text }| Body::DirectText { to, text }),
            "direct-file" => unpack(bytes).map(|ToFile { to, file }| Body::DirectFile { to, file }),
            "image-text" => unpack(bytes)
                .map(|Targeted { target, value }| Body::ImageText { target, text: value }),
            "image-markdown" => unpack(bytes)
                .map(|Targeted { target, value }| Body::ImageMarkdown { target, markdown: value }),
            "recall" => unpack(bytes).map(Body::Recall),
            "keep" => {
                unpack(bytes).map(|Targeted { target, value }| Body::Keep { target, keep: value })
            }
            "device-added" => unpack(bytes).map(Body::DeviceAdded),
            "device-named" => {
                unpack(bytes).map(|Named { id, name }| Body::DeviceNamed { id, name })
            }
            "device-removed" => unpack(bytes).map(Body::DeviceRemoved),
            "message-days" => unpack(bytes).map(Body::MessageDays),
            _ => return Ok(None),
        };
        body.map(Some).map_err(|source| BadBody { kind: kind.to_owned(), source })
    }
}

impl RawEntry {
    pub fn new(id: EntryId, at: Stamp, body: &Body) -> Self {
        Self { id, at, kind: body.kind().to_owned(), body: body.encode() }
    }

    pub fn decode(&self) -> Result<Option<Body>, BadBody> {
        Body::decode(&self.kind, &self.body)
    }
}

/// Every entry of `author` that the sender still has with `after < seq <= upto`, in order.
///
/// Expired messages leave holes, so `upto` can pass the last entry, and a batch can be empty. The
/// receiver applies it only when it already has everything up to `after`; that is what lets one
/// number per author describe what a device has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub author: DeviceId,
    pub after: u64,
    pub upto: u64,
    pub entries: Vec<RawEntry>,
}

/// How far a device has each author's log.
pub type Have = Vec<(DeviceId, u64)>;

fn pack<T: Serialize>(value: &T) -> Vec<u8> {
    rmp_serde::to_vec_named(value).expect("log bodies hold only plain data")
}

fn unpack<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, rmp_serde::decode::Error> {
    rmp_serde::from_slice(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_survives_the_wire() {
        let device = DeviceId([7; 32]);
        let target = EntryId { author: device, seq: 3 };
        let video = SharedFile {
            hash: FileHash([3; 32]),
            name: "scan.MOV".into(),
            size: 80 << 20,
            image: None,
            video: Some(SharedVideo {
                width: 1920,
                height: 1080,
                duration_ms: 12_480,
                poster: vec![0x89, 0x50],
            }),
        };
        for body in [
            Body::Text("改成 mm".into()),
            Body::File(SharedFile {
                hash: FileHash([1; 32]),
                name: "图 2.png".into(),
                size: 5 << 30,
                image: Some(SharedImage { width: 1336, height: 720, preview: vec![0xff, 0xd8] }),
                video: None,
            }),
            Body::File(video.clone()),
            Body::DirectText { to: DeviceId([8; 32]), text: "只给实验室".into() },
            Body::DirectFile { to: DeviceId([8; 32]), file: video },
            Body::ImageText { target, text: "Depth (mm)".into() },
            Body::ImageMarkdown { target, markdown: "# Depth (mm)\n\n- 14.20".into() },
            Body::Recall(target),
            Body::Keep { target, keep: true },
            Body::DeviceAdded(DeviceInfo {
                id: device,
                name: "Windows PC".into(),
                platform: Platform::Windows,
            }),
            Body::DeviceNamed { id: device, name: "Lab PC".into() },
            Body::DeviceRemoved(device),
            Body::MessageDays(Some(365)),
            Body::MessageDays(None),
        ] {
            let sent = RawEntry::new(target, Stamp(9), &body);
            let wire = rmp_serde::to_vec_named(&sent).unwrap();
            let received: RawEntry = rmp_serde::from_slice(&wire).unwrap();
            assert_eq!(received.decode().unwrap(), Some(body));
        }
    }

    /// Bodies as the first version wrote them, which devices hold and keep sending.
    #[test]
    fn bodies_already_written_read_and_write_the_same() {
        let device = DeviceId([7; 32]);
        let target = EntryId { author: device, seq: 3 };
        let hex = |text: &str| -> Vec<u8> {
            (0..text.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
                .collect()
        };
        let cases = [
            ("a9e694b9e68890206d6d", Body::Text("改成 mm".into())),
            (
                "84a468617368c4200101010101010101010101010101010101010101010101010101010101010101\
                 a46e616d65a9e59bbe20322e706e67a473697a65cf0000000140000000a5696d61676583a5776964\
                 7468cd0538a6686569676874cd02d0a770726576696577c402ffd8",
                Body::File(SharedFile {
                    hash: FileHash([1; 32]),
                    name: "图 2.png".into(),
                    size: 5 << 30,
                    image: Some(SharedImage {
                        width: 1336,
                        height: 720,
                        preview: vec![0xff, 0xd8],
                    }),
                    video: None,
                }),
            ),
            (
                "84a468617368c4200202020202020202020202020202020202020202020202020202020202020202\
                 a46e616d65a973776565702e6d6174a473697a65cd0138a5696d616765c0",
                Body::File(SharedFile {
                    hash: FileHash([2; 32]),
                    name: "sweep.mat".into(),
                    size: 312,
                    image: None,
                    video: None,
                }),
            ),
            (
                "82a674617267657482a6617574686f72c42007070707070707070707070707070707070707070707\
                 07070707070707070707a373657103a576616c7565aa446570746820286d6d29",
                Body::ImageText { target, text: "Depth (mm)".into() },
            ),
            (
                "82a674617267657482a6617574686f72c42007070707070707070707070707070707070707070707\
                 07070707070707070707a373657103a576616c7565c3",
                Body::Keep { target, keep: true },
            ),
            (
                "82a674617267657482a6617574686f72c42007070707070707070707070707070707070707070707\
                 07070707070707070707a373657103a576616c7565ac2320446570746820286d6d29",
                Body::ImageMarkdown { target, markdown: "# Depth (mm)".into() },
            ),
            (
                "82a6617574686f72c420070707070707070707070707070707070707070707070707070707070707\
                 0707a373657103",
                Body::Recall(target),
            ),
            (
                "83a26964c4200707070707070707070707070707070707070707070707070707070707070707a46e\
                 616d65aa57696e646f7773205043a8706c6174666f726da777696e646f7773",
                Body::DeviceAdded(DeviceInfo {
                    id: device,
                    name: "Windows PC".into(),
                    platform: Platform::Windows,
                }),
            ),
            (
                "82a26964c4200707070707070707070707070707070707070707070707070707070707070707a46e\
                 616d65a64c6162205043",
                Body::DeviceNamed { id: device, name: "Lab PC".into() },
            ),
            (
                "c4200707070707070707070707070707070707070707070707070707070707070707",
                Body::DeviceRemoved(device),
            ),
            ("cd016d", Body::MessageDays(Some(365))),
            ("c0", Body::MessageDays(None)),
        ];
        for (written, body) in cases {
            let written = hex(&written.split_whitespace().collect::<String>());
            assert_eq!(Body::decode(body.kind(), &written).unwrap().as_ref(), Some(&body));
            assert_eq!(body.encode(), written, "{}", body.kind());
        }
    }

    #[test]
    fn files_are_sorted_into_kinds_by_one_rule() {
        let cases = [
            ("an image preview decides", "photo.mov", true, false, FileKind::Image),
            ("video info decides", "clip.bin", false, true, FileKind::Video),
            ("a video name without a poster", "IMG_0042.MOV", false, false, FileKind::Video),
            ("every video name", "a.mp4 b.m4v c.webm d.mkv e.avi", false, false, FileKind::Video),
            ("a PDF in any case", "Fig2.PdF", false, false, FileKind::Pdf),
            ("only the last extension counts", "notes.pdf.zip", false, false, FileKind::Other),
            ("no extension", "pdf", false, false, FileKind::Other),
            ("a name that ends in a dot", "report.", false, false, FileKind::Other),
            ("anything else", "sweep.mat", false, false, FileKind::Other),
        ];
        for (label, names, image, video, expected) in cases {
            for name in names.split(' ') {
                assert_eq!(FileKind::of(name, image, video), expected, "{label}: {name}");
            }
        }
    }

    #[test]
    fn an_unknown_kind_is_not_an_error_and_a_broken_body_is() {
        assert_eq!(Body::decode("poll", &[0xc1]).unwrap(), None);
        assert!(Body::decode("file", &[0xc1]).is_err());
    }

    #[test]
    fn a_platform_of_a_newer_version_does_not_make_an_entry_unreadable() {
        #[derive(Serialize)]
        struct Newer {
            id: DeviceId,
            name: &'static str,
            platform: &'static str,
            color: u8,
        }
        let newer = Newer { id: DeviceId([7; 32]), name: "Tablet", platform: "android", color: 3 };
        let Some(Body::DeviceAdded(read)) = Body::decode("device-added", &pack(&newer)).unwrap()
        else {
            panic!("not read as an added device")
        };
        assert_eq!((read.name.as_str(), read.platform), ("Tablet", Platform::Other));
    }
}
