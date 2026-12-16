//! Which devices are connected, and when to try one that is not.

use super::{session, Engine};
use crate::api::Event;
use selfecho_discovery::{Found, Sighting};
use selfecho_model::{
    entry::Have,
    id::{DeviceId, FileHash},
};
use selfecho_net::tls::Purpose;
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Weak,
    },
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, watch, Semaphore},
};

/// Tells a connection's writer that there may be something to send.
pub enum Out {
    /// The log grew.
    Log,
    /// The peer sent this, so it has it.
    PeerHas {
        author: DeviceId,
        upto: u64,
    },
    /// The peer confirmed what it has.
    Confirmed(Have),
    /// The peer is missing what comes before the batch it got.
    Rewind {
        author: DeviceId,
        after: u64,
    },
    Ask {
        author: DeviceId,
        after: u64,
    },
    Receipt {
        author: DeviceId,
        upto: u64,
    },
    Files {
        added: Vec<FileHash>,
        removed: Vec<FileHash>,
    },
    /// The network changed: find out now whether this connection survived.
    Probe,
    Alive,
    Answer,
    /// The peer is no longer in the group: tell it and close.
    Dismiss,
    Close,
}

pub struct Link {
    pub out: mpsc::UnboundedSender<Out>,
    /// Where the peer listens.
    pub address: SocketAddr,
    id: u64,
    dialed_here: bool,
    since: Instant,
}

/// Numbers connections and dials.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Two devices that dial each other at once make two connections within this time of each other.
const TOGETHER: Duration = Duration::from_secs(3);
const RETRIES: [Duration; 5] = [
    Duration::ZERO,
    Duration::from_millis(500),
    Duration::from_secs(2),
    Duration::from_secs(8),
    Duration::from_secs(30),
];
/// The device with the higher id lets the other dial first, so that one connection is usual.
const YIELD: Duration = Duration::from_millis(300);

/// Connections at once from devices that have not proved who they are. Any program on the network
/// can open them, and each costs a file descriptor, of which a Mac app has 256.
const STRANGERS: usize = 48;

pub async fn accept(engine: Weak<Engine>, listener: TcpListener, mut stopped: watch::Receiver<()>) {
    let strangers = Arc::new(Semaphore::new(STRANGERS));
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = stopped.changed() => return,
        };
        let Some(engine) = engine.upgrade() else { return };
        match accepted {
            Ok((tcp, _)) => {
                let Ok(permit) = strangers.clone().try_acquire_owned() else { continue };
                tokio::spawn(async move {
                    match engine.tls.accept(tcp).await {
                        Ok(accepted) => {
                            // A stranger may only pair, and keeps its place while it does.
                            let stranger = (!engine.is_peer(accepted.peer)).then_some(permit);
                            engine.welcome_in(accepted.peer, accepted.purpose).await;
                            drop(stranger);
                        }
                        Err(e) => log::debug!("an incoming connection failed: {e}"),
                    }
                });
            }
            Err(e) => {
                // Out of file descriptors, usually. Trying again at once would spin.
                log::warn!("an incoming connection could not be accepted: {e}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

impl Engine {
    async fn welcome_in(self: Arc<Self>, peer: DeviceId, purpose: Purpose) {
        match purpose {
            Purpose::Pair(conn) => self.invited(conn).await,
            Purpose::Control(conn) if self.is_peer(peer) => session::run(self, conn, false).await,
            Purpose::File(conn) if self.is_peer(peer) => self.serve(conn).await,
            Purpose::Control(conn) => {
                if let Some(at) = self.removed_at(peer) {
                    session::turn_away(conn, at).await;
                }
            }
            Purpose::File(_) => log::debug!("a device outside the group asked for a file"),
        }
    }

    pub(super) fn sighted(self: &Arc<Self>, sighting: Sighting) {
        match sighting {
            Sighting::Up(found) => {
                let peer = found.id;
                self.state().seen.insert(peer, found);
                if self.is_peer(peer) {
                    self.connect(peer);
                } else {
                    self.events.send(Event::Nearby);
                }
            }
            Sighting::Down(peer) => {
                self.state().seen.remove(&peer);
                self.tell(peer, Out::Probe);
                self.events.send(Event::Nearby);
            }
            Sighting::Failed(e) => self.finding_failed(&e),
        }
    }

    pub fn found_at(self: &Arc<Self>, id: DeviceId, address: SocketAddr) {
        self.sighted(Sighting::Up(Found {
            id,
            name: String::new(),
            platform: None,
            addresses: vec![address],
            accepting: false,
        }));
    }

    pub(super) fn reach_everyone(self: &Arc<Self>) {
        match self.peers() {
            Ok(peers) => peers.into_iter().for_each(|peer| self.connect(peer)),
            Err(e) => self.problem(e.to_string()),
        }
    }

    /// Something suggests that the peer is there: try now, whatever failed before.
    pub(super) fn connect(self: &Arc<Self>, peer: DeviceId) {
        self.state().tries.remove(&peer);
        self.hurry.notify_waiters();
        self.keep_trying(peer);
    }

    /// Dials unless the peer is connected, already being dialed, or this device is paused. Gives up
    /// after a few attempts; the next sighting, or the peer itself, starts over.
    pub(super) fn keep_trying(self: &Arc<Self>, peer: DeviceId) {
        let (mut stopped, number) = {
            let mut state = self.state();
            let Some(stopped) = state.online.as_ref().map(|o| o.stop.subscribe()) else { return };
            if state.links.contains_key(&peer) || state.dialing.contains_key(&peer) {
                return;
            }
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            state.dialing.insert(peer, number);
            (stopped, number)
        };
        let engine = Arc::clone(self);
        self.runtime.spawn(async move {
            let conn = tokio::select! {
                conn = engine.dial(peer) => conn,
                _ = stopped.changed() => None,
            };
            {
                let mut state = engine.state();
                if state.dialing.get(&peer) == Some(&number) {
                    state.dialing.remove(&peer);
                }
            }
            if let Some(conn) = conn {
                session::run(engine, conn, true).await;
            }
        });
    }

    async fn dial(self: &Arc<Self>, peer: DeviceId) -> Option<selfecho_net::control::ControlConn> {
        if self.me > peer {
            tokio::time::sleep(YIELD).await;
        }
        loop {
            let wait = {
                let mut state = self.state();
                let tries = state.tries.entry(peer).or_default();
                let wait = *RETRIES.get(*tries)?;
                *tries += 1;
                wait
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.hurry.notified() => {}
            }
            if self.state().links.contains_key(&peer) || !self.is_peer(peer) {
                return None;
            }
            let addresses = self.addresses_of(peer);
            if addresses.is_empty() {
                return None;
            }
            match self.tls.control(peer, &addresses).await {
                Ok(conn) => return Some(conn),
                Err(e) => log::debug!("{peer:?} could not be reached: {e}"),
            }
        }
    }

    /// Where Bonjour sees the peer, then where it last was.
    pub(super) fn addresses_of(&self, peer: DeviceId) -> Vec<SocketAddr> {
        let mut addresses =
            self.state().seen.get(&peer).map(|f| f.addresses.clone()).unwrap_or_default();
        let last = self.store.members().ok().into_iter().flatten().find(|m| m.info.id == peer);
        if let Some(address) = last.and_then(|m| m.last_address).and_then(|a| a.parse().ok()) {
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        addresses
    }

    /// Takes the connection as the one to this peer, or returns `None` when an existing one stays.
    pub(super) fn register(
        &self,
        peer: DeviceId,
        address: SocketAddr,
        dialed_here: bool,
    ) -> Option<(u64, mpsc::UnboundedReceiver<Out>)> {
        let mut state = self.state();
        state.online.as_ref()?;
        if let Some(old) = state.links.get(&peer) {
            let together = old.since.elapsed() < TOGETHER && old.dialed_here != dialed_here;
            let lower_dialed_old = old.dialed_here == (self.me < peer);
            if together && lower_dialed_old {
                return None;
            }
            let _ = old.out.send(Out::Close);
        }
        let (out, receive) = mpsc::unbounded_channel();
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        state.links.insert(peer, Link { out, address, id, dialed_here, since: Instant::now() });
        Some((id, receive))
    }

    /// Returns whether the peer is now disconnected, which it is not when another connection
    /// replaced this one.
    pub(super) fn unregister(&self, peer: DeviceId, id: u64) -> bool {
        let mut state = self.state();
        match state.links.get(&peer) {
            Some(link) if link.id == id => {
                state.links.remove(&peer);
                true
            }
            Some(_) => false,
            None => true,
        }
    }

    pub(super) fn is_linked(&self, peer: DeviceId) -> bool {
        self.state().links.contains_key(&peer)
    }

    pub(super) fn tell(&self, peer: DeviceId, out: Out) {
        if let Some(link) = self.state().links.get(&peer) {
            let _ = link.out.send(out);
        }
    }

    /// Tells every connected device which files this one can now serve, or no longer can.
    pub(super) fn files_changed(&self, added: &[FileHash], removed: &[FileHash]) {
        for link in self.state().links.values() {
            let _ = link.out.send(Out::Files { added: added.to_vec(), removed: removed.to_vec() });
        }
    }
}
