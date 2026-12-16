//! One length-prefixed MessagePack map, for the short exchanges at the start of a file or pairing
//! connection: a big-endian `u32` length and a body with field names.

use crate::{NetError, Result};
use serde::{de::DeserializeOwned, Serialize};
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub(crate) async fn write<T: Serialize>(
    stream: &mut (impl AsyncWrite + Unpin),
    value: &T,
) -> Result<()> {
    let body = rmp_serde::to_vec_named(value).map_err(io::Error::other)?;
    let length = u32::try_from(body.len()).map_err(io::Error::other)?;
    let mut buffer = Vec::with_capacity(4 + body.len());
    buffer.extend_from_slice(&length.to_be_bytes());
    buffer.extend_from_slice(&body);
    stream.write_all(&buffer).await?;
    stream.flush().await?;
    Ok(())
}

/// `None` when the peer closed cleanly before the first byte. Not cancellation safe.
pub(crate) async fn read<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    limit: usize,
    what: &str,
) -> Result<Option<T>> {
    let mut length = [0u8; 4];
    let mut filled = 0;
    while filled < length.len() {
        match stream.read(&mut length[filled..]).await? {
            0 if filled == 0 => return Ok(None),
            0 => return Err(ended_early()),
            n => filled += n,
        }
    }
    let length = u32::from_be_bytes(length) as usize;
    if length > limit {
        return Err(NetError::Malformed(format!(
            "{what} of {length} bytes, more than the {limit} allowed"
        )));
    }
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).await?;
    rmp_serde::from_slice(&body).map(Some).map_err(|e| NetError::Malformed(format!("{what}: {e}")))
}

pub(crate) fn ended_early() -> NetError {
    NetError::Io(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "the connection ended in the middle of a message",
    ))
}
