//! Who belongs to the group, and how a device joins it.

use super::{addresses, failed, key, links::Out, Engine, Result};
use crate::api::{Device, Event, Invitation, SelfEchoError};
use selfecho_model::{
    clock::{now_ms, Stamp},
    entry::{Body, DeviceInfo, Platform},
    id::DeviceId,
};
use selfecho_net::{
    pairing::{self, PairConn, Welcome},
    NetError,
};
use std::{net::SocketAddr, sync::Arc, time::Duration};

const INVITATION: Duration = Duration::from_secs(5 * 60);
/// With a million codes, five guesses leave one chance in 200,000.
const ATTEMPTS: u32 = 5;
const LINK: &str = "selfecho://join";

/// What a Windows PC that others cannot reach usually has wrong. selfEcho on that PC checks its
/// firewall and offers to allow itself.
pub(super) const WINDOWS_FIREWALL: &str =
    "Windows Firewall on that PC may be blocking selfEcho. Open selfEcho on that PC: it offers to \
     allow it.";

/// `platform` is what this device knows about the one it could not reach, if anything.
fn unreachable(platform: Option<Platform>) -> SelfEchoError {
    SelfEchoError::Unreachable(match platform {
        Some(Platform::Windows) => format!("Could not reach that PC. {WINDOWS_FIREWALL}"),
        _ => "Could not reach that device. Check that both are on the same network.".into(),
    })
}

/// An invitation on show.
pub struct Open {
    code: String,
    attempts: u32,
    /// Tells the timer of a replaced invitation that it is not its own.
    number: u64,
}

impl Engine {
    pub(super) fn has_left(&self) -> bool {
        self.report(self.store.setting::<bool>(key::LEFT).map_err(failed)).flatten() == Some(true)
    }

    /// Every other device this one may talk to.
    pub(super) fn peers(&self) -> Result<Vec<DeviceId>> {
        if self.has_left() {
            return Ok(Vec::new());
        }
        let members = self.store.members().map_err(failed)?;
        Ok(members.into_iter().map(|m| m.info.id).filter(|id| *id != self.me).collect())
    }

    /// An error counts as no: it is reported, and nobody is let in on the strength of it.
    pub(super) fn is_peer(&self, id: DeviceId) -> bool {
        id != self.me
            && !self.has_left()
            && self.report(self.store.is_member(id).map_err(failed)) == Some(true)
    }

    /// `None` for a member, a stranger, and for anyone while this device has no say itself.
    pub(super) fn removed_at(&self, id: DeviceId) -> Option<Stamp> {
        if self.has_left() || self.is_peer(id) {
            return None;
        }
        self.report(self.store.removed_at(id).map_err(failed)).flatten()
    }

    /// Entries about these devices were stored.
    ///
    /// An entry that removes this device does not count here: a device that joined again reads its
    /// old removal before the entry that adds it back. `Frame::Removed` is what tells it.
    pub(super) fn membership_changed(self: &Arc<Self>, ids: &[DeviceId]) -> Result<()> {
        for id in ids.iter().filter(|id| **id != self.me) {
            if self.is_peer(*id) {
                self.connect(*id);
            } else {
                self.tell(*id, Out::Dismiss);
                self.removals.notify_waiters();
                self.no_longer_waiting_for(*id)?;
            }
        }
        self.events.send(Event::Devices);
        self.events.send(Event::Nearby);
        Ok(())
    }

    pub fn remove_device(self: &Arc<Self>, id: DeviceId) -> Result<()> {
        if id == self.me {
            return Err(SelfEchoError::Invalid(
                "Remove this device from one of the others.".into(),
            ));
        }
        if !self.is_peer(id) {
            return Err(SelfEchoError::NotFound("That device is not in the group.".into()));
        }
        self.write(&Body::DeviceRemoved(id))?;
        self.membership_changed(&[id])
    }

    pub fn invite(self: &Arc<Self>) -> Result<Invitation> {
        let Some(port) = self.state().online.as_ref().map(|o| o.port) else {
            return Err(SelfEchoError::Invalid("selfEcho is paused. Resume it first.".into()));
        };
        // Made anyway, it would carry no address to type or scan, and not say why.
        let addresses = addresses::own(port).map_err(|e| {
            SelfEchoError::Failed(format!(
                "The network addresses of this device could not be read: {e}."
            ))
        })?;
        let code = pairing::new_code().map_err(failed)?;
        static NUMBER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        {
            // A removal that races this call must either prevent the code or revoke it.
            let mut state = self.state();
            if self.has_left() {
                return Err(SelfEchoError::Invalid(
                    "This device was removed from the group. Add it again from one of the others."
                        .into(),
                ));
            }
            state.invitation = Some(Open { code: code.clone(), attempts: ATTEMPTS, number });
        }
        self.announce_again();
        self.later(INVITATION, move |engine| {
            let ran_out =
                engine.state().invitation.as_ref().is_some_and(|open| open.number == number);
            if ran_out {
                engine.end_invitation("The code ran out.");
            }
        });
        let at = addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        Ok(Invitation {
            link: format!("{LINK}?code={code}&id={}&at={at}&os={}", self.me, self.platform.word()),
            code,
            address: addresses.first().map(ToString::to_string),
            ends_at_ms: (now_ms() + INVITATION.as_millis() as u64) as i64,
        })
    }

    pub fn stop_inviting(&self) -> bool {
        let stopped = self.state().invitation.take().is_some();
        if stopped {
            self.announce_again();
        }
        stopped
    }

    pub(super) fn end_invitation(&self, reason: &str) {
        if self.stop_inviting() {
            self.events.send(Event::InvitationEnded { reason: reason.into() });
        }
    }

    /// Another device wants to join.
    pub(super) async fn invited(self: Arc<Self>, conn: PairConn) {
        let open = self.state().invitation.as_ref().map(|open| (open.number, open.code.clone()));
        let Some((number, code)) = open else {
            if let Err(e) = conn.refuse().await {
                log::debug!("a device that wanted to join could not be answered: {e}");
            }
            return;
        };
        let welcome = match self.welcome() {
            Ok(welcome) => welcome,
            Err(e) => return self.problem(e.to_string()),
        };
        let may_try = || {
            let mut state = self.state();
            let open = state.invitation.as_mut().filter(|open| open.number == number);
            open.and_then(|open| {
                open.attempts = open.attempts.checked_sub(1)?;
                Some(())
            })
            .is_some()
        };
        match conn.host(&code, self.me, &welcome, may_try).await {
            Ok(device) => {
                self.report(self.admit(device));
            }
            Err(NetError::WrongCode) => {
                let used_up = |open: &Open| open.number == number && open.attempts == 0;
                if self.state().invitation.as_ref().is_some_and(used_up) {
                    self.end_invitation("Too many wrong codes were typed.");
                }
            }
            Err(e) => log::debug!("a device stopped joining: {e}"),
        }
    }

    fn welcome(&self) -> Result<Welcome> {
        let hello = self.hello()?;
        Ok(Welcome { group: hello.group, host: hello.device, port: hello.port })
    }

    fn admit(self: &Arc<Self>, device: DeviceInfo) -> Result<()> {
        self.stop_inviting();
        // Removal can arrive after the code was checked, while the peer sends its details.
        if self.has_left() {
            return Err(SelfEchoError::NotInviting);
        }
        let id = device.id;
        self.add_myself()?;
        self.write(&Body::DeviceAdded(device))?;
        self.membership_changed(&[id])?;
        if let Some(device) = self.devices()?.into_iter().find(|d| d.id == id.to_string()) {
            self.events.send(Event::Joined { device });
        }
        Ok(())
    }

    /// The first device of a group has nobody else to add it.
    fn add_myself(&self) -> Result<()> {
        if !self.store.is_member(self.me).map_err(failed)? {
            let me = DeviceInfo { id: self.me, name: self.name()?, platform: self.platform };
            self.write(&Body::DeviceAdded(me))?;
        }
        Ok(())
    }

    pub fn join_nearby(self: &Arc<Self>, id: DeviceId, code: &str) -> Result<Device> {
        let found = self.state().seen.get(&id).map(|f| (f.addresses.clone(), f.platform));
        let (addresses, platform) = found.ok_or_else(|| unreachable(None))?;
        self.join(Some(id), &addresses, platform, code)
    }

    pub fn join_address(self: &Arc<Self>, address: &str, code: &str) -> Result<Device> {
        let typed = addresses::typed(address)?;
        let platform = self.state().seen.values().find_map(|found| {
            found.addresses.iter().any(|a| a.ip() == typed.ip()).then_some(found.platform)?
        });
        self.join(None, &[typed], platform, code)
    }

    pub fn join_link(self: &Arc<Self>, link: &str) -> Result<Device> {
        let read = read_link(link)
            .ok_or_else(|| SelfEchoError::Invalid("That is not a selfEcho code.".into()))?;
        let seen = self.state().seen.get(&read.id).and_then(|found| found.platform);
        self.join(Some(read.id), &read.at, read.platform.or(seen), &read.code)
    }

    fn join(
        self: &Arc<Self>,
        id: Option<DeviceId>,
        addresses: &[SocketAddr],
        platform: Option<Platform>,
        code: &str,
    ) -> Result<Device> {
        let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(SelfEchoError::Invalid("The code has six digits.".into()));
        }
        if self.is_paused() {
            return Err(SelfEchoError::Invalid("selfEcho is paused. Resume it first.".into()));
        }
        if !self.peers()?.is_empty() {
            return Err(SelfEchoError::AlreadyInGroup);
        }
        let me = DeviceInfo { id: self.me, name: self.name()?, platform: self.platform };
        let (address, welcome) = self
            .runtime
            .block_on(async {
                let conn = self.tls.pair(id, addresses).await?;
                let address = conn.address;
                Ok((address, conn.join(&code, &me).await?))
            })
            .map_err(|e| match e {
                NetError::WrongCode => SelfEchoError::WrongCode,
                NetError::NotAccepting => SelfEchoError::NotInviting,
                NetError::Io(_) | NetError::TimedOut => unreachable(platform),
                other => failed(other),
            })?;
        // The log of the old group would come along and bring its members into the new one.
        let mine = self.store.group().map_err(failed)?;
        if self.has_left() && mine != Some(welcome.group) {
            return Err(SelfEchoError::Invalid(
                "This device still has the messages of another group, so it can only join that one again."
                    .into(),
            ));
        }
        let host = welcome.host.id;
        self.store.set_group(welcome.group).map_err(failed)?;
        self.store.set_setting(key::LEFT, &false).map_err(failed)?;
        // The host's own log, which says the same, is out of reach until it is trusted.
        self.write(&Body::DeviceAdded(welcome.host))?;
        self.write(&Body::DeviceAdded(me))?;
        let listens = SocketAddr::new(address.ip(), welcome.port).to_string();
        self.store.saw(host, now_ms(), Some(&listens)).map_err(failed)?;
        self.membership_changed(&[host])?;
        let joined = self.devices()?.into_iter().find(|d| d.id == host.to_string());
        joined.ok_or_else(|| failed("the group could not be joined"))
    }
}

struct Link {
    id: DeviceId,
    at: Vec<SocketAddr>,
    code: String,
    /// Links of the first version do not say.
    platform: Option<Platform>,
}

fn read_link(link: &str) -> Option<Link> {
    let (mut id, mut at, mut code, mut platform) = (None, Vec::new(), None, None);
    for pair in link.trim().strip_prefix(LINK)?.strip_prefix('?')?.split('&') {
        match pair.split_once('=')? {
            ("id", value) => id = Some(value.parse().ok()?),
            ("at", value) => at = value.split(',').filter_map(|a| a.parse().ok()).collect(),
            ("code", value) => code = Some(value.to_owned()),
            ("os", value) => platform = Some(Platform::from_word(value)),
            _ => {}
        }
    }
    (!at.is_empty()).then_some(Link { id: id?, at, code: code?, platform })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invitation_link_can_be_read_back() {
        let id = DeviceId([9; 32]);
        let at = "192.168.1.5:47651,[fe80::1]:47651";
        for (os, platform) in [("", None), ("&os=windows", Some(Platform::Windows))] {
            let link = format!("{LINK}?code=012345&id={id}&at={at}{os}&new=1");
            let read = read_link(&link).unwrap();
            assert_eq!(
                (read.id, read.at.len(), read.code.as_str(), read.platform),
                (id, 2, "012345", platform)
            );
        }
        for broken in [
            "",
            "https://example.com?code=1",
            "selfecho://join?code=1",
            "selfecho://join?id=x&at=1&code=1",
        ] {
            assert!(read_link(broken).is_none(), "{broken}");
        }
    }
}
