//! Connections between two devices: who the peer is, what they say, and file content.
//!
//! One listening port serves three purposes, told apart by ALPN. Every connection is TLS 1.3 with
//! a certificate from both sides. A certificate is accepted whoever made it, and its hash is the
//! peer's [`DeviceId`]; the caller then decides by membership. Pairing is the only conversation
//! open to a device that is not a member.

pub mod control;
pub mod file;
pub mod identity;
mod message;
pub mod pairing;
#[cfg(test)]
mod testing;
pub mod tls;

use std::{future::Future, time::Duration};

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("the connection failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("the secure connection failed: {0}")]
    Tls(#[from] rustls::Error),
    #[error("this device's key could not be used: {0}")]
    Identity(String),
    /// The address answered, but as another device than the one it was said to be.
    #[error("a different device answered")]
    WrongDevice,
    #[error("the other device sent something that could not be read: {0}")]
    Malformed(String),
    #[error("the other device did not answer in time")]
    TimedOut,
    #[error("the other device speaks a newer version of selfEcho")]
    Incompatible,
    #[error("that code is not right")]
    WrongCode,
    /// The other side ended pairing: the code expired, was used up, or the window was closed.
    #[error("the other device is not accepting a new device right now")]
    NotAccepting,
}

pub type Result<T> = std::result::Result<T, NetError>;

pub(crate) type Stream = tokio_rustls::TlsStream<tokio::net::TcpStream>;

pub(crate) async fn within<T>(limit: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(limit, work).await.map_err(|_| NetError::TimedOut)?
}
