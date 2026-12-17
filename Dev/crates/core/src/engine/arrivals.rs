//! What happens when another device says something.

use super::{failed, key, view::chunks, Engine, Result};
use crate::api::Event;
use selfecho_model::{
    clock::{now_ms, MAX_AHEAD_MS},
    entry::{shown_to, Body, Have, RawEntry},
    id::{DeviceId, FileHash},
};
use std::{collections::BTreeSet, net::SocketAddr, sync::Arc};

const REFRESHED: u32 = 100;

impl Engine {
    /// The store has taken these entries. Shows them, fetches their files and passes them on.
    pub(super) fn arrived(self: &Arc<Self>, entries: &[RawEntry]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut added = Vec::new();
        let mut recalled = Vec::new();
        let mut touched = BTreeSet::new();
        let (mut devices, mut retention) = (Vec::new(), false);
        for entry in entries {
            self.clock.observe(entry.at);
            self.check_clock(entry)?;
            match entry.decode().map_err(failed)? {
                // Read back through what this device shows, which leaves out a direct message
                // between two others.
                Some(Body::Text(_) | Body::DirectText { .. }) => added.push(entry.id),
                Some(Body::Recall(id)) => recalled.push(id.to_string()),
                Some(Body::File(file)) => {
                    added.push(entry.id);
                    if self.store.message(self.me, entry.id).map_err(failed)?.is_some() {
                        self.want_if_automatic(&file, entry.at)?;
                    }
                }
                Some(Body::DirectFile { to, file }) => {
                    added.push(entry.id);
                    if shown_to(entry.id.author, Some(to), self.me)
                        && self.store.message(self.me, entry.id).map_err(failed)?.is_some()
                    {
                        self.want_if_automatic(&file, entry.at)?;
                    }
                }
                Some(
                    Body::ImageText { target, .. }
                    | Body::ImageMarkdown { target, .. }
                    | Body::Keep { target, .. },
                ) => {
                    touched.insert(target);
                }
                Some(Body::DeviceAdded(device)) => devices.push(device.id),
                Some(Body::DeviceNamed { id, .. } | Body::DeviceRemoved(id)) => devices.push(id),
                Some(Body::MessageDays(_)) => retention = true,
                None => log::debug!("kept an entry of the unknown kind {:?}", entry.kind),
            }
        }
        // Before the entries are passed on: a device they remove must not get them.
        if !devices.is_empty() {
            self.membership_changed(&devices)?;
        }
        self.log_grew();

        // An added message may already be kept: what is shown is read back, not assembled.
        let added = self.views(added)?;
        for messages in chunks(added) {
            self.events.send(Event::Added { messages });
        }
        self.changed(touched)?;
        if !recalled.is_empty() {
            self.expired(recalled);
            let engine = Arc::clone(self);
            self.runtime.spawn_blocking(move || {
                engine.report(engine.clean_recalls());
            });
        }
        if retention {
            self.clean_soon();
        }
        self.start_transfers();
        self.clean_daily();
        Ok(())
    }

    fn check_clock(&self, entry: &RawEntry) -> Result<()> {
        let ahead = entry.at.ms().saturating_sub(now_ms());
        if ahead > MAX_AHEAD_MS && self.state().odd_clocks.insert(entry.id.author) {
            let name = self.store.device_name(entry.id.author).map_err(failed)?;
            self.problem(format!(
                "The clock of “{}” is {} days ahead of this device's. Check the date on both: until \
                 then messages can appear in the wrong order and expire at the wrong time.",
                name.as_deref().unwrap_or("another device"),
                ahead / (24 * 60 * 60 * 1000),
            ));
        }
        Ok(())
    }

    /// A peer says what it has: delivery marks on this device's messages may change.
    pub(super) fn confirmed(&self, peer: DeviceId, have: &Have) -> Result<()> {
        let before = self.store.peer_have(peer).map_err(failed)?;
        let upto =
            |have: &Have, author| have.iter().find(|(a, _)| *a == author).map_or(0, |(_, n)| *n);
        self.store.peer_has(peer, have).map_err(failed)?;
        if have.iter().any(|(author, n)| *n > upto(&before, *author)) {
            self.events.send(Event::Devices);
        }
        let (old, new) = (upto(&before, self.me), upto(have, self.me));
        if new > old {
            let mine = self.store.messages_by(self.me, self.me, old, new).map_err(failed)?;
            for messages in chunks(self.show(mine)?) {
                self.events.send(Event::Changed { messages });
            }
            self.activity_changed();
        }
        Ok(())
    }

    pub(super) fn peer_files(self: &Arc<Self>, peer: DeviceId, hashes: &[FileHash]) -> Result<()> {
        let changed = self.store.set_peer_files(peer, hashes).map_err(failed)?;
        self.holders_changed(&changed)
    }

    pub(super) fn peer_files_changed(
        self: &Arc<Self>,
        peer: DeviceId,
        added: &[FileHash],
        removed: &[FileHash],
    ) -> Result<()> {
        self.store.change_peer_files(peer, added, removed).map_err(failed)?;
        self.holders_changed(&[added, removed].concat())
    }

    fn holders_changed(self: &Arc<Self>, hashes: &[FileHash]) -> Result<()> {
        self.start_transfers();
        for part in hashes.chunks(100) {
            self.files_look_different(part)?;
        }
        Ok(())
    }

    pub(super) fn link_up(self: &Arc<Self>, peer: DeviceId, address: SocketAddr) {
        self.report(self.saw(peer, Some(address)));
        self.events.send(Event::Devices);
        self.transfers.forgive();
        self.start_transfers();
        self.refresh_files_only_there(peer);
        self.clean_daily();
    }

    pub(super) fn link_down(self: &Arc<Self>, peer: DeviceId, address: SocketAddr) {
        self.report(self.saw(peer, Some(address)));
        self.events.send(Event::Devices);
        self.refresh_files_only_there(peer);
    }

    /// Whether these can be fetched changes with the connection, and their cards say so. Only the
    /// newest, or a phone would redraw a year of files each time it is picked up. An older card is
    /// read again when the user pages to it.
    fn refresh_files_only_there(&self, peer: DeviceId) {
        let missing = self.store.missing_from(self.me, peer, REFRESHED).map_err(failed);
        self.report(missing.and_then(|hashes| self.files_look_different(&hashes)));
    }

    fn saw(&self, peer: DeviceId, address: Option<SocketAddr>) -> Result<()> {
        self.store.saw(peer, now_ms(), address.map(|a| a.to_string()).as_deref()).map_err(failed)
    }

    /// Messages this device sent and `peer` never got stop saying that they wait for it.
    pub(super) fn no_longer_waiting_for(&self, peer: DeviceId) -> Result<()> {
        let have = self.store.peer_have(peer).map_err(failed)?;
        let upto = have.iter().find(|(author, _)| *author == self.me).map_or(0, |(_, n)| *n);
        let waiting =
            self.store.messages_by(self.me, self.me, upto, i64::MAX as u64).map_err(failed)?;
        for messages in chunks(self.show(waiting)?) {
            self.events.send(Event::Changed { messages });
        }
        Ok(())
    }

    /// Another device removed this one. What is here stays; nothing syncs until it joins again.
    pub(super) fn left_the_group(&self) {
        if self.has_left() {
            return;
        }
        if self.report(self.store.set_setting(key::LEFT, &true).map_err(failed)).is_none() {
            return;
        }
        for link in self.state().links.values() {
            let _ = link.out.send(super::Out::Close);
        }
        for peer in self.report(self.store.members().map_err(failed)).into_iter().flatten() {
            self.report(self.no_longer_waiting_for(peer.info.id));
        }
        self.activity_changed();
        self.events.send(Event::Devices);
        self.problem(
            "This device was removed from the group. Its messages and files stay here. \
             To use it with the others again, add it from one of them.",
        );
    }
}
