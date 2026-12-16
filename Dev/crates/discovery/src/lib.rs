//! Finds selfEcho devices through the operating system's own Bonjour service, so nothing here polls
//! and the system answers for us while the app sleeps.
//!
//! What is found is a hint, not proof: anyone on the network can announce anything. The TLS
//! handshake in `selfecho_net` decides who a device is.

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod devices;
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[path = "apple.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(not(any(target_os = "macos", target_os = "ios", windows)))]
#[path = "unsupported.rs"]
mod system;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod txt;

use selfecho_model::{entry::Platform, id::DeviceId};
use std::net::SocketAddr;

pub const SERVICE: &str = "_selfecho._tcp";

/// What this device announces. `accepting` is set while it shows a pairing code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    pub id: DeviceId,
    pub name: String,
    pub platform: Platform,
    pub port: u16,
    pub accepting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: DeviceId,
    pub name: String,
    /// `None` from a version that did not announce it.
    pub platform: Option<Platform>,
    pub accepting: bool,
    /// Where to try, best first. Link-local IPv6 addresses carry their scope.
    pub addresses: Vec<SocketAddr>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sighting {
    /// New, or changed since it was last reported.
    Up(Found),
    Down(DeviceId),
    /// The system reported a failure after `start` returned, for example when the user denies
    /// local network access while the app runs. Finding devices may be incomplete until it clears;
    /// nothing reports the clearing except the sightings that follow.
    Failed(DiscoveryError),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiscoveryError {
    #[error("the system's Bonjour service refused ({code})")]
    System { code: i32 },
    /// iOS and macOS 15 ask the user first.
    #[error("selfEcho is not allowed to find devices on the local network")]
    NotAllowed,
    #[error("finding devices is not available on this system yet")]
    Unsupported,
}

/// Announces and browses until dropped.
pub struct Discovery {
    system: system::System,
}

impl Discovery {
    /// `seen` is called from one background thread, never for this device itself.
    pub fn start(
        me: Announcement,
        seen: impl FnMut(Sighting) + Send + 'static,
    ) -> Result<Self, DiscoveryError> {
        Ok(Self { system: system::System::start(me, Box::new(seen))? })
    }

    /// Replaces what is announced, for a new name or when pairing opens or closes.
    pub fn announce(&self, me: Announcement) -> Result<(), DiscoveryError> {
        self.system.announce(me)
    }
}
