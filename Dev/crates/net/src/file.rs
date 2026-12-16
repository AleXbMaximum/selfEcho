//! The connection that carries file content, opened when a file is wanted and closed after it.
//!
//! One request, one answer, then the bytes from `offset` to the end. TLS protects them on the way
//! and the receiver checks the whole file against its hash, so chunks carry no hashes of their own.

use crate::{message, within, NetError, Result, Stream};
use selfecho_model::id::{DeviceId, FileHash};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, SeekFrom},
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub struct FileConn {
    pub peer: DeviceId,
    stream: Stream,
    /// Bytes still to come after [`Reply::Sending`]; `None` before it.
    remaining: Option<u64>,
    buffer: Vec<u8>,
}

/// What the serving side found for a request.
pub enum Source {
    File {
        path: PathBuf,
        size: u64,
    },
    /// This device has no copy any more.
    NotHere,
    /// The user changed the file after sending it.
    Changed,
}

pub enum Reply {
    /// The bytes follow; read them with [`FileConn::read`].
    Sending {
        size: u64,
    },
    NotHere,
    Changed,
}

const BLOCK: usize = 256 * 1024;
const MESSAGE_LIMIT: usize = 4 * 1024;
const REQUEST_LIMIT: Duration = Duration::from_secs(10);
const STALL_LIMIT: Duration = Duration::from_secs(30);
const REPORT_EVERY: Duration = Duration::from_millis(250);

const SENDING: &str = "sending";
const NOT_HERE: &str = "not-here";
const CHANGED: &str = "changed";

#[derive(Serialize, Deserialize)]
struct Request {
    hash: FileHash,
    offset: u64,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    status: String,
    /// The whole file's size; 0 unless `status` is "sending".
    size: u64,
}

impl FileConn {
    pub(crate) fn new(peer: DeviceId, stream: Stream) -> Self {
        Self { peer, stream, remaining: None, buffer: Vec::new() }
    }

    /// Serving side: the one request of this connection.
    pub async fn request(&mut self) -> Result<(FileHash, u64)> {
        let request: Option<Request> = within(REQUEST_LIMIT, async {
            message::read(&mut self.stream, MESSAGE_LIMIT, "a file request").await
        })
        .await?;
        let request = request.ok_or_else(|| {
            NetError::Malformed("it closed the connection without asking for a file".into())
        })?;
        Ok((request.hash, request.offset))
    }

    /// Serving side: answers, then streams from `offset`. `sent` is told how many bytes went out so
    /// far, at most a few times a second.
    pub async fn serve(
        mut self,
        source: Source,
        offset: u64,
        mut sent: impl FnMut(u64) + Send,
    ) -> Result<()> {
        let (path, size) = match source {
            Source::File { path, size } => (path, size),
            Source::NotHere => return self.answer_and_close(NOT_HERE).await,
            Source::Changed => return self.answer_and_close(CHANGED).await,
        };
        if offset > size {
            return Err(NetError::Malformed(format!(
                "it asked for the file from byte {offset}, but the file has {size}"
            )));
        }
        let mut file = tokio::fs::File::open(&path).await?;
        file.set_max_buf_size(BLOCK);
        file.seek(SeekFrom::Start(offset)).await?;
        self.answer(SENDING, size).await?;

        let mut block = vec![0u8; BLOCK];
        let (mut position, mut reported) = (offset, Instant::now());
        while position < size {
            let wanted = (size - position).min(BLOCK as u64) as usize;
            let read = file.read(&mut block[..wanted]).await?;
            if read == 0 {
                // Dropped without a TLS close, so the receiver cannot take the short file as whole.
                return Err(NetError::Io(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("the file became shorter while it was being sent: {size} bytes were announced, {position} were there"),
                )));
            }
            within(STALL_LIMIT, async { Ok(self.stream.write_all(&block[..read]).await?) }).await?;
            position += read as u64;
            if reported.elapsed() >= REPORT_EVERY {
                sent(position - offset);
                reported = Instant::now();
            }
        }
        within(STALL_LIMIT, async {
            self.stream.flush().await?;
            self.stream.shutdown().await?;
            Ok(())
        })
        .await?;
        sent(position - offset);
        Ok(())
    }

    async fn answer(&mut self, status: &str, size: u64) -> Result<()> {
        let answer = Answer { status: status.to_owned(), size };
        within(REQUEST_LIMIT, message::write(&mut self.stream, &answer)).await
    }

    async fn answer_and_close(mut self, status: &str) -> Result<()> {
        self.answer(status, 0).await?;
        within(REQUEST_LIMIT, async { Ok(self.stream.shutdown().await?) }).await
    }

    /// Receiving side.
    pub async fn ask(&mut self, hash: FileHash, offset: u64) -> Result<Reply> {
        within(REQUEST_LIMIT, message::write(&mut self.stream, &Request { hash, offset })).await?;
        let answer: Option<Answer> = within(STALL_LIMIT, async {
            message::read(&mut self.stream, MESSAGE_LIMIT, "an answer to a file request").await
        })
        .await?;
        let Answer { status, size } = answer.ok_or_else(|| {
            NetError::Malformed("it closed the connection without answering".into())
        })?;
        match status.as_str() {
            SENDING if size < offset => Err(NetError::Malformed(format!(
                "it offered a file of {size} bytes, but byte {offset} was asked for"
            ))),
            SENDING => {
                self.remaining = Some(size - offset);
                Ok(Reply::Sending { size })
            }
            NOT_HERE => Ok(Reply::NotHere),
            CHANGED => Ok(Reply::Changed),
            _ => Err(NetError::Malformed("an answer of an unknown kind to a file request".into())),
        }
    }

    /// Receiving side: the next bytes, up to 256 KiB. Empty at the end. Fails when nothing arrives
    /// for thirty seconds.
    pub async fn read(&mut self) -> Result<&[u8]> {
        let Some(remaining) = self.remaining else {
            return Err(NetError::Io(io::Error::other(
                "no file is being received on this connection",
            )));
        };
        if remaining == 0 {
            return Ok(&[]);
        }
        let wanted = remaining.min(BLOCK as u64) as usize;
        if self.buffer.len() < wanted {
            self.buffer.resize(wanted, 0);
        }
        let read =
            within(STALL_LIMIT, async { Ok(self.stream.read(&mut self.buffer[..wanted]).await?) })
                .await?;
        if read == 0 {
            return Err(NetError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("the file stopped {remaining} bytes before its end"),
            )));
        }
        self.remaining = Some(remaining - read as u64);
        Ok(&self.buffer[..read])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{file_pair, Device};

    async fn receive_all(conn: &mut FileConn) -> Result<Vec<u8>> {
        let mut received = Vec::new();
        loop {
            let chunk = conn.read().await?;
            if chunk.is_empty() {
                return Ok(received);
            }
            assert!(chunk.len() <= BLOCK);
            received.extend_from_slice(chunk);
        }
    }

    #[tokio::test]
    async fn a_file_arrives_whole_from_any_offset_or_the_reason_it_cannot() {
        let content: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("figure.bin");
        std::fs::write(&path, &content).unwrap();
        let size = content.len() as u64;
        let hash = FileHash(*blake3::hash(&content).as_bytes());
        let (a, b) = (Device::new().await, Device::new().await);

        for (label, offset, source) in [
            ("whole", 0, Some(size)),
            ("resumed", 300_001, Some(size)),
            ("already complete", size, Some(size)),
            ("not here", 0, None),
            ("changed", 0, Some(0)),
        ] {
            let (mut receiver, mut server) = file_pair(&a, &b).await;
            let serving = async {
                assert_eq!(server.request().await.unwrap(), (hash, offset), "{label}");
                let source = match source {
                    None => Source::NotHere,
                    Some(0) => Source::Changed,
                    Some(size) => Source::File { path: path.clone(), size },
                };
                let mut reports = Vec::new();
                server.serve(source, offset, |sent| reports.push(sent)).await.unwrap();
                reports
            };
            let receiving = async {
                let reply = receiver.ask(hash, offset).await.unwrap();
                let bytes = match &reply {
                    Reply::Sending { .. } => Some(receive_all(&mut receiver).await.unwrap()),
                    _ => None,
                };
                (reply, bytes)
            };
            let (reports, (reply, bytes)) = tokio::join!(serving, receiving);
            match (source, reply, bytes) {
                (Some(0), Reply::Changed, None) | (None, Reply::NotHere, None) => {}
                (Some(_), Reply::Sending { size: announced }, Some(bytes)) => {
                    assert_eq!(announced, size, "{label}");
                    assert!(bytes == content[offset as usize..], "{label}: wrong bytes");
                    assert_eq!(reports.last(), Some(&(size - offset)), "{label}");
                }
                _ => panic!("{label}: the wrong reply"),
            }
        }
    }

    #[tokio::test]
    async fn a_file_shorter_than_announced_or_a_bad_offset_fails_on_both_sides() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("shrunk.bin");
        std::fs::write(&path, vec![7u8; 300_000]).unwrap();
        let (a, b) = (Device::new().await, Device::new().await);
        for (label, announced, offset) in
            [("shrank", 900_000, 0), ("offset past the end", 300_000, 300_001)]
        {
            let (mut receiver, mut server) = file_pair(&a, &b).await;
            let serving = async {
                server.request().await.unwrap();
                server
                    .serve(Source::File { path: path.clone(), size: announced }, offset, |_| {})
                    .await
            };
            let receiving = async {
                match receiver.ask(FileHash([1; 32]), offset).await? {
                    Reply::Sending { .. } => receive_all(&mut receiver).await.map(|_| ()),
                    _ => Ok(()),
                }
            };
            let (served, received) = tokio::join!(serving, receiving);
            assert!(served.is_err(), "{label}: the server did not notice");
            assert!(received.is_err(), "{label}: the receiver took it as whole");
            if offset > 0 {
                assert!(matches!(served, Err(NetError::Malformed(_))), "{label}");
            }
        }
    }

    #[tokio::test]
    async fn reading_before_asking_is_an_error() {
        let (a, b) = (Device::new().await, Device::new().await);
        let (mut receiver, _server) = file_pair(&a, &b).await;
        assert!(receiver.read().await.is_err());
    }
}
