use crate::{Announcement, DiscoveryError, Sighting};

pub struct System;

impl System {
    pub fn start(
        _me: Announcement,
        _seen: Box<dyn FnMut(Sighting) + Send>,
    ) -> Result<Self, DiscoveryError> {
        Err(DiscoveryError::Unsupported)
    }

    pub fn announce(&self, _me: Announcement) -> Result<(), DiscoveryError> {
        Err(DiscoveryError::Unsupported)
    }
}
