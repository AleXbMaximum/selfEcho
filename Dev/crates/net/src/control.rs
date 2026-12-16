//! The connection that stays open: small frames, sent the moment there is something to say.
//!
//! A frame is a big-endian `u32` length, a `u8` type and a MessagePack body with field names. A
//! reader skips types and fields it does not know. The length counts the type byte and the body,
//! and is at most [`MAX_FRAME`]. There is no heartbeat: TCP keepalive finds a peer that vanished
//! without waking this process, the engine expects a `Have` in reply to what it sends, and a
//! `Ping` goes out only after a wake or a network change.

use crate::{message::ended_early, within, NetError, Result, Stream};
use selfecho_model::{
    clock::Stamp,
    entry::{Batch, DeviceInfo, Have},
    id::{DeviceId, FileHash, GroupId},
};
use serde::{Deserialize, Serialize};
use std::{io, net::SocketAddr, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};

pub const PROTOCOL: u16 = 1;
/// A longer frame ends the connection.
pub const MAX_FRAME: usize = 1024 * 1024;
/// About how large the engine makes a `Batch`, so that one never reaches `MAX_FRAME`.
pub const BATCH_BYTES: usize = 384 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// The first frame in both directions.
    Hello(Hello),
    Entries(Batch),
    /// What the sender now has. Sent after storing a batch, so it doubles as the receipt.
    Have(Have),
    /// Asks for `author`'s log after `after`, because a batch did not connect.
    Need {
        author: DeviceId,
        after: u64,
    },
    /// Every file the sender can serve. Sent once, after `Hello`.
    Files(Vec<FileHash>),
    FilesChanged {
        added: Vec<FileHash>,
        removed: Vec<FileHash>,
    },
    /// The sender is closing on purpose: quitting, going to the background, or pausing.
    Bye,
    /// Asks whether the connection still works, after a wake or a network change. Never periodic.
    Ping,
    /// The answer to `Ping`.
    Pong,
    /// The receiver is no longer in the group. Sent to a device that was removed, right before
    /// closing, in place of or after `Hello`.
    Removed {
        /// When the receiver was removed, so that one that joined again since can tell that the
        /// sender has not heard of it yet.
        at: Stamp,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u16,
    pub group: GroupId,
    pub device: DeviceInfo,
    /// Where the sender listens, which is not the port it dialed from.
    pub port: u16,
    pub have: Have,
}

pub struct ControlConn {
    pub peer: DeviceId,
    /// The peer's end of the connection, on the dialing and the accepting side alike.
    pub address: SocketAddr,
    stream: Stream,
}

pub struct FrameReader {
    half: ReadHalf<Stream>,
    /// Bytes received but not yet returned as a frame. Kept across calls, so a `next` cancelled
    /// inside `select!` loses nothing.
    buffer: Vec<u8>,
}

pub struct FrameWriter {
    half: WriteHalf<Stream>,
}

const SEND_LIMIT: Duration = Duration::from_secs(10);
const READ_CHUNK: usize = 16 * 1024;
/// An idle connection keeps no more buffer than this after a large frame has passed.
const IDLE_BUFFER: usize = 64 * 1024;

const HELLO: u8 = 1;
const ENTRIES: u8 = 2;
const HAVE: u8 = 3;
const NEED: u8 = 4;
const FILES: u8 = 5;
const FILES_CHANGED: u8 = 6;
const BYE: u8 = 7;
const PING: u8 = 8;
const PONG: u8 = 9;
const REMOVED: u8 = 10;

#[derive(Serialize, Deserialize)]
struct HaveBody {
    have: Have,
}

#[derive(Serialize, Deserialize)]
struct NeedBody {
    author: DeviceId,
    after: u64,
}

#[derive(Serialize, Deserialize)]
struct FilesBody {
    files: Vec<FileHash>,
}

#[derive(Serialize, Deserialize)]
struct FilesChangedBody {
    added: Vec<FileHash>,
    removed: Vec<FileHash>,
}

#[derive(Serialize, Deserialize)]
struct RemovedBody {
    at: Stamp,
}

#[derive(Serialize, Deserialize)]
struct Empty {}

impl ControlConn {
    pub(crate) fn new(peer: DeviceId, address: SocketAddr, stream: Stream) -> Self {
        Self { peer, address, stream }
    }

    pub fn split(self) -> (FrameReader, FrameWriter) {
        let (read, write) = tokio::io::split(self.stream);
        (FrameReader { half: read, buffer: Vec::new() }, FrameWriter { half: write })
    }
}

enum Parsed {
    Frame(Frame),
    Skipped,
    /// The buffer holds part of a frame; `wanted` is its whole length once the header is known.
    Partial {
        wanted: Option<usize>,
    },
}

impl FrameReader {
    /// The next frame of a known type. `None` when the peer closed the connection cleanly.
    pub async fn next(&mut self) -> Result<Option<Frame>> {
        loop {
            let wanted = match self.parse()? {
                Parsed::Frame(frame) => return Ok(Some(frame)),
                Parsed::Skipped => continue,
                Parsed::Partial { wanted } => wanted,
            };
            let more = wanted.map_or(READ_CHUNK, |w| w - self.buffer.len()).min(READ_CHUNK);
            self.buffer.reserve(more);
            // `read_buf` is cancellation safe: bytes are either in `buffer` or still unread.
            if self.half.read_buf(&mut self.buffer).await? == 0 {
                return match self.buffer.is_empty() {
                    true => Ok(None),
                    false => Err(ended_early()),
                };
            }
        }
    }

    fn parse(&mut self) -> Result<Parsed> {
        let Some(header) = self.buffer.first_chunk::<4>() else {
            return Ok(Parsed::Partial { wanted: None });
        };
        let length = u32::from_be_bytes(*header) as usize;
        if length == 0 || length > MAX_FRAME {
            return Err(NetError::Malformed(format!(
                "a message of {length} bytes, outside the allowed 1 to {MAX_FRAME}"
            )));
        }
        let end = 4 + length;
        if self.buffer.len() < end {
            return Ok(Parsed::Partial { wanted: Some(end) });
        }
        let parsed = decode(self.buffer[4], &self.buffer[5..end]);
        self.buffer.drain(..end);
        if self.buffer.is_empty() && self.buffer.capacity() > IDLE_BUFFER {
            self.buffer = Vec::new();
        }
        Ok(match parsed? {
            Some(frame) => Parsed::Frame(frame),
            None => Parsed::Skipped,
        })
    }
}

fn decode(kind: u8, body: &[u8]) -> Result<Option<Frame>> {
    fn read<'a, T: Deserialize<'a>>(name: &str, body: &'a [u8]) -> Result<T> {
        rmp_serde::from_slice(body)
            .map_err(|e| NetError::Malformed(format!("a {name} message: {e}")))
    }
    Ok(Some(match kind {
        HELLO => Frame::Hello(read("hello", body)?),
        ENTRIES => Frame::Entries(read("entries", body)?),
        HAVE => Frame::Have(read::<HaveBody>("have", body)?.have),
        NEED => {
            let NeedBody { author, after } = read("need", body)?;
            Frame::Need { author, after }
        }
        FILES => Frame::Files(read::<FilesBody>("files", body)?.files),
        FILES_CHANGED => {
            let FilesChangedBody { added, removed } = read("files-changed", body)?;
            Frame::FilesChanged { added, removed }
        }
        BYE => read::<Empty>("bye", body).map(|_| Frame::Bye)?,
        PING => read::<Empty>("ping", body).map(|_| Frame::Ping)?,
        PONG => read::<Empty>("pong", body).map(|_| Frame::Pong)?,
        REMOVED => Frame::Removed { at: read::<RemovedBody>("removed", body)?.at },
        _ => return Ok(None),
    }))
}

fn encode(frame: &Frame) -> Result<Vec<u8>> {
    let mut buffer = vec![0u8; 4];
    let (kind, written) = match frame {
        Frame::Hello(hello) => (HELLO, write(&mut buffer, hello)),
        Frame::Entries(batch) => (ENTRIES, write(&mut buffer, batch)),
        Frame::Have(have) => (HAVE, write(&mut buffer, &HaveBody { have: have.clone() })),
        Frame::Need { author, after } => {
            (NEED, write(&mut buffer, &NeedBody { author: *author, after: *after }))
        }
        Frame::Files(files) => (FILES, write(&mut buffer, &FilesBody { files: files.clone() })),
        Frame::FilesChanged { added, removed } => (
            FILES_CHANGED,
            write(
                &mut buffer,
                &FilesChangedBody { added: added.clone(), removed: removed.clone() },
            ),
        ),
        Frame::Bye => (BYE, write(&mut buffer, &Empty {})),
        Frame::Ping => (PING, write(&mut buffer, &Empty {})),
        Frame::Pong => (PONG, write(&mut buffer, &Empty {})),
        Frame::Removed { at } => (REMOVED, write(&mut buffer, &RemovedBody { at: *at })),
    };
    written?;
    buffer[4] = kind;
    let length = buffer.len() - 4;
    if length > MAX_FRAME {
        return Err(NetError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("a message of {length} bytes is larger than the {MAX_FRAME} allowed"),
        )));
    }
    buffer[..4].copy_from_slice(&(length as u32).to_be_bytes());
    Ok(buffer)
}

fn write<T: Serialize>(buffer: &mut Vec<u8>, body: &T) -> Result<()> {
    buffer.push(0);
    rmp_serde::encode::write_named(buffer, body).map_err(|e| NetError::Io(io::Error::other(e)))
}

impl FrameWriter {
    /// Writes and flushes, within ten seconds. Not cancellation safe: after an error or a
    /// cancelled call the connection is unusable and should be dropped.
    pub async fn send(&mut self, frame: &Frame) -> Result<()> {
        let bytes = encode(frame)?;
        within(SEND_LIMIT, async {
            self.half.write_all(&bytes).await?;
            self.half.flush().await?;
            Ok(())
        })
        .await
    }

    /// Ends the connection with a TLS close, which the peer reads as a clean end.
    pub async fn close(mut self) {
        // The connection is being given up either way; a peer that stopped reading only delays it.
        let _ = tokio::time::timeout(SEND_LIMIT, self.half.shutdown()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{control_pair, Device};
    use selfecho_model::{
        entry::{Platform, RawEntry},
        id::EntryId,
    };

    async fn raw(writer: &mut FrameWriter, bytes: &[u8]) {
        writer.half.write_all(bytes).await.unwrap();
        writer.half.flush().await.unwrap();
    }

    fn framed(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut bytes = ((body.len() + 1) as u32).to_be_bytes().to_vec();
        bytes.push(kind);
        bytes.extend_from_slice(body);
        bytes
    }

    #[tokio::test]
    async fn every_frame_survives_the_wire() {
        let (a, b) = (Device::new().await, Device::new().await);
        let ((mut reader, _), (_, mut writer)) = {
            let (dialed, accepted) = control_pair(&a, &b).await;
            (dialed.split(), accepted.split())
        };
        let author = a.id();
        let hash = FileHash([3; 32]);
        let frames = [
            Frame::Hello(Hello {
                protocol: PROTOCOL + 98,
                group: GroupId([9; 16]),
                device: DeviceInfo { id: b.id(), name: "Mac".into(), platform: Platform::Mac },
                port: 47651,
                have: vec![(author, 12)],
            }),
            Frame::Entries(Batch {
                author,
                after: 3,
                upto: 5,
                entries: vec![RawEntry {
                    id: EntryId { author, seq: 4 },
                    at: Stamp(77),
                    kind: "text".into(),
                    body: vec![0xa2, b'h', b'i'],
                }],
            }),
            Frame::Have(vec![(author, 5), (b.id(), 0)]),
            Frame::Need { author, after: 3 },
            Frame::Files(vec![hash]),
            Frame::FilesChanged { added: vec![hash], removed: vec![] },
            Frame::Bye,
            Frame::Ping,
            Frame::Pong,
            Frame::Removed { at: Stamp::from_ms(1_765_000_000_000) },
        ];
        for frame in &frames {
            writer.send(frame).await.unwrap();
        }
        for frame in frames {
            assert_eq!(reader.next().await.unwrap(), Some(frame));
        }
    }

    #[tokio::test]
    async fn a_bad_length_is_refused_before_anything_is_allocated() {
        for (label, header) in
            [("too long", u32::MAX), ("one past the limit", MAX_FRAME as u32 + 1), ("empty", 0)]
        {
            let (a, b) = (Device::new().await, Device::new().await);
            let (dialed, accepted) = control_pair(&a, &b).await;
            let ((mut reader, _), (_, mut writer)) = (dialed.split(), accepted.split());
            raw(&mut writer, &[&header.to_be_bytes()[..], &[HAVE, 0x80]].concat()).await;
            let refused = reader.next().await;
            assert!(matches!(refused, Err(NetError::Malformed(_))), "{label}: {refused:?}");
            assert!(
                reader.buffer.capacity() <= 2 * READ_CHUNK,
                "{label}: {}",
                reader.buffer.capacity()
            );
        }
    }

    #[tokio::test]
    async fn a_cancelled_read_loses_nothing() {
        let (a, b) = (Device::new().await, Device::new().await);
        let (dialed, accepted) = control_pair(&a, &b).await;
        let ((mut reader, _), (_, mut writer)) = (dialed.split(), accepted.split());
        let first = Frame::Need { author: a.id(), after: 41 };
        let bytes = [encode(&first).unwrap(), encode(&Frame::Bye).unwrap()].concat();
        let (head, tail) = bytes.split_at(7);
        raw(&mut writer, head).await;
        for _ in 0..3 {
            let waited = tokio::time::timeout(Duration::from_millis(30), reader.next()).await;
            assert!(waited.is_err(), "half a frame was returned");
        }
        raw(&mut writer, tail).await;
        assert_eq!(reader.next().await.unwrap(), Some(first));
        assert_eq!(reader.next().await.unwrap(), Some(Frame::Bye));
    }

    #[tokio::test]
    async fn unknown_types_and_fields_are_skipped() {
        #[derive(Serialize)]
        struct NewerNeed {
            author: DeviceId,
            urgent: bool,
            after: u64,
        }
        let (a, b) = (Device::new().await, Device::new().await);
        let (dialed, accepted) = control_pair(&a, &b).await;
        let ((mut reader, _), (_, mut writer)) = (dialed.split(), accepted.split());
        let newer =
            rmp_serde::to_vec_named(&NewerNeed { author: a.id(), urgent: true, after: 8 }).unwrap();
        let bytes =
            [framed(200, &[0xc1, 0xc1, 0xc1]), framed(NEED, &newer), framed(0, &[])].concat();
        raw(&mut writer, &bytes).await;
        writer.send(&Frame::Pong).await.unwrap();
        assert_eq!(reader.next().await.unwrap(), Some(Frame::Need { author: a.id(), after: 8 }));
        assert_eq!(reader.next().await.unwrap(), Some(Frame::Pong));
    }

    #[tokio::test]
    async fn only_a_clean_close_between_frames_ends_without_an_error() {
        for ending in ["close", "close mid-frame", "end without close_notify"] {
            let (a, b) = (Device::new().await, Device::new().await);
            let (dialed, mut accepted) = control_pair(&a, &b).await;
            let (mut reader, _keep) = dialed.split();
            if ending == "end without close_notify" {
                accepted.stream.get_mut().0.shutdown().await.unwrap();
                let read = reader.next().await;
                assert!(read.is_err(), "{ending}: {read:?}");
                continue;
            }
            let (_, mut writer) = accepted.split();
            writer.send(&Frame::Ping).await.unwrap();
            if ending == "close mid-frame" {
                raw(&mut writer, &encode(&Frame::Pong).unwrap()[..5]).await;
            }
            writer.close().await;
            assert_eq!(reader.next().await.unwrap(), Some(Frame::Ping), "{ending}");
            let read = reader.next().await;
            match ending {
                "close" => assert!(matches!(read, Ok(None)), "{ending}: {read:?}"),
                _ => assert!(read.is_err(), "{ending}: {read:?}"),
            }
        }
    }
}
