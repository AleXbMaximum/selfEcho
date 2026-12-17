//! Joins storage, folder, network and discovery into one running device.
//!
//! Nothing here polls. Each connection is one task that sleeps until a frame arrives or
//! [`links::Out`] tells it there is something to send. What to send is never queued: the task
//! compares what the peer has with the log, so a new message, catching up and passing on another
//! device's entries are the same step, and nothing is lost when a connection drops midway.

mod activity;
mod addresses;
mod arrivals;
mod cleaning;
mod events;
pub mod links;
mod preferences;
mod session;
pub mod sharing;
pub mod transfers;
mod trust;
pub mod view;

use crate::api::{self, Event, SelfEchoError, Setup};
use events::Events;
use links::{Link, Out};
use selfecho_discovery::{Announcement, Discovery, DiscoveryError, Found};
use selfecho_folder::Folder;
use selfecho_model::{
    clock::{now_ms, Clock},
    entry::{Body, Platform, RawEntry},
    id::{DeviceId, EntryId, FileHash, GroupId},
};
use selfecho_net::{identity::Identity, tls::Tls};
use selfecho_store::Store;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, RwLock, Weak},
    time::Duration,
};
use tokio::{runtime::Handle, sync::watch};

pub type Result<T> = std::result::Result<T, SelfEchoError>;

/// Names of this device's own settings. Group settings travel in the log instead.
mod key {
    pub const CERTIFICATE: &str = "certificate";
    pub const PRIVATE_KEY: &str = "private_key";
    pub const NAME: &str = "name";
    pub const FOLDER: &str = "folder";
    pub const SAVE_FILES: &str = "save_files";
    pub const SAVE_LIMIT: &str = "save_limit";
    pub const FILE_DAYS: &str = "file_days";
    pub const FOLDER_LIMIT: &str = "folder_limit";
    /// Files the user asked for that have not arrived.
    pub const ASKED: &str = "asked";
    /// Files the user stopped, so that automatic saving does not fetch them again.
    pub const STOPPED: &str = "stopped";
    pub const CLEANED_DAY: &str = "cleaned_day";
    /// Set once another device removed this one from the group.
    pub const LEFT: &str = "left";
}

/// What a test needs to change about how a device starts.
pub struct Options {
    pub discovery: bool,
    pub port: u16,
}

impl Default for Options {
    fn default() -> Self {
        Self { discovery: true, port: selfecho_net::tls::DEFAULT_PORT }
    }
}

pub struct Engine {
    /// For work that outlives a call, such as the next report of activity.
    this: Weak<Engine>,
    store: Store,
    tls: Tls,
    me: DeviceId,
    platform: Platform,
    clock: Clock,
    events: Events,
    runtime: Handle,
    options: Options,
    folder: RwLock<Folder>,
    state: Mutex<State>,
    transfers: transfers::Transfers,
    serving: activity::Serving,
    pace: Mutex<activity::Pace>,
    /// Cuts short the wait before the next attempt to reach a peer.
    hurry: tokio::sync::Notify,
    /// File sockets outlive the control connection, so they need their own wakeup.
    removals: tokio::sync::Notify,
    /// Held for a whole cleanup round, so that two never work on the same files.
    cleaning: Mutex<()>,
    /// Held while starting and pausing, so that neither sees the other half done.
    switching: Mutex<()>,
}

#[derive(Default)]
struct State {
    online: Option<Online>,
    /// Device lists refresh on every receipt. Read interfaces only on open and network changes.
    own_ip: Option<std::net::IpAddr>,
    links: HashMap<DeviceId, Link>,
    /// Each with a number, so that a dial cut short by a pause does not clear the mark of the next.
    dialing: HashMap<DeviceId, u64>,
    /// Attempts since something last suggested that the peer is there.
    tries: HashMap<DeviceId, usize>,
    seen: HashMap<DeviceId, Found>,
    invitation: Option<trust::Open>,
    /// Devices whose clock the user was told about.
    odd_clocks: HashSet<DeviceId>,
    /// Files cleanup could not move, which the user was told about.
    stuck: HashSet<FileHash>,
    /// The network interfaces could not be read, which the user was told about.
    no_interfaces: bool,
    /// Windows PCs whose files could not be fetched, which the user was told about.
    unreachable_pcs: HashSet<DeviceId>,
}

/// Exists between `start` and `pause`.
struct Online {
    port: u16,
    /// Dropping it ends the accept loop and every dial.
    stop: watch::Sender<()>,
    /// Shared so that it can be called without the state lock, which its own thread may wait for.
    discovery: Option<Arc<Discovery>>,
}

impl Engine {
    pub fn open(
        setup: &Setup,
        listener: Arc<dyn api::Listener>,
        runtime: Handle,
        options: Options,
    ) -> Result<Arc<Self>> {
        let data = Path::new(&setup.data_dir);
        std::fs::create_dir_all(data).map_err(|e| failed(format!("{}: {e}", data.display())))?;
        let store = Store::open(&data.join("selfecho.sqlite3")).map_err(failed)?;
        let started_over = store.replaced_older().is_some();

        let identity = match (
            store.setting::<Vec<u8>>(key::CERTIFICATE).map_err(failed)?,
            store.setting::<Vec<u8>>(key::PRIVATE_KEY).map_err(failed)?,
        ) {
            (Some(certificate), Some(private)) => Identity::from_der(certificate, private),
            (None, None) => Identity::generate().and_then(|identity| {
                // Both or neither: a half-written pair fails here again instead of making a
                // second identity over a log that belongs to the first.
                store
                    .set_setting(key::PRIVATE_KEY, &identity.key().to_vec())
                    .and_then(|()| {
                        store.set_setting(key::CERTIFICATE, &identity.certificate().to_vec())
                    })
                    .map_err(|e| selfecho_net::NetError::Identity(e.to_string()))?;
                Ok(identity)
            }),
            _ => return Err(failed("this device's key is incomplete")),
        }
        .map_err(failed)?;

        if store.group().map_err(failed)?.is_none() {
            store.set_group(GroupId::random().map_err(failed)?).map_err(failed)?;
        }
        if store.setting::<String>(key::NAME).map_err(failed)?.is_none() {
            store.set_setting(key::NAME, &preferences::valid_name(&setup.name)?).map_err(failed)?;
        }
        let folder = match store.setting::<String>(key::FOLDER).map_err(failed)? {
            Some(saved) => saved,
            None => {
                store.set_setting(key::FOLDER, &setup.folder).map_err(failed)?;
                setup.folder.clone()
            }
        };

        store.number_from(now_ms());
        let tls = Tls::new(&identity).map_err(failed)?;
        let clock = Clock::after(store.newest().map_err(failed)?);
        let folder = RwLock::new(Folder::open(Path::new(&folder)).map_err(failed)?);
        let engine = Arc::new_cyclic(|this| Self {
            this: this.clone(),
            tls,
            me: identity.id(),
            platform: view::platform_in(setup.platform),
            clock,
            events: Events::start(listener),
            folder,
            state: Mutex::default(),
            transfers: transfers::Transfers::default(),
            serving: activity::Serving::default(),
            pace: Mutex::default(),
            hurry: tokio::sync::Notify::new(),
            removals: tokio::sync::Notify::new(),
            cleaning: Mutex::new(()),
            switching: Mutex::new(()),
            store,
            runtime,
            options,
        });
        if started_over {
            engine.problem(
                "This device started over with a new database: the old one came from an earlier \
                 test build of selfEcho, so pair it with your other devices again.",
            );
        }
        engine.read_own_ip();
        engine.adopt_removed_files()?;
        engine.queue_missing_files()?;
        engine.clean_recalls()?;
        engine.drop_unwanted_parts()?;
        Ok(engine)
    }

    pub fn start(self: &Arc<Self>) -> Result<()> {
        let _switching = self.switching();
        if self.state().online.is_some() {
            return Ok(());
        }
        let listener =
            self.runtime.block_on(selfecho_net::tls::listen(self.options.port)).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let (stop, stopped) = watch::channel(());
        self.state().online = Some(Online { port, stop, discovery: None });
        self.runtime.spawn(links::accept(Arc::downgrade(self), listener, stopped));

        if self.options.discovery {
            let engine = Arc::downgrade(self);
            let found = Discovery::start(self.announcement(port)?, move |sighting| {
                if let Some(engine) = engine.upgrade() {
                    engine.sighted(sighting);
                }
            });
            match found {
                Ok(discovery) => {
                    if let Some(online) = self.state().online.as_mut() {
                        online.discovery = Some(Arc::new(discovery));
                    }
                }
                // Devices that were reached before are still dialed at their last address.
                Err(e) => self.finding_failed(&e),
            }
        }
        self.reach_everyone();
        self.clean_daily();
        Ok(())
    }

    fn finding_failed(&self, e: &DiscoveryError) {
        self.problem(match e {
            DiscoveryError::NotAllowed => {
                "selfEcho may not look for your other devices. Allow it in \
                                           the system's privacy settings, under Local Network."
                    .to_owned()
            }
            other => format!("Looking for other devices does not work: {other}."),
        });
    }

    pub fn pause(&self) {
        let _switching = self.switching();
        let (online, links) = {
            let mut state = self.state();
            state.seen.clear();
            // Forgotten now, not when each connection has ended, or a start right after would take
            // these for connections that still work.
            state.dialing.clear();
            (state.online.take(), std::mem::take(&mut state.links))
        };
        for link in links.into_values() {
            let _ = link.out.send(Out::Close);
        }
        self.transfers.interrupt();
        // Outside the lock: dropping discovery joins its thread, which may be waiting for it.
        drop(online);
        self.events.send(Event::Nearby);
    }

    fn switching(&self) -> MutexGuard<'_, ()> {
        self.switching.lock().expect("a thread panicked while starting or pausing")
    }

    pub fn is_paused(&self) -> bool {
        self.state().online.is_none()
    }

    pub fn network_changed(self: &Arc<Self>) {
        self.read_own_ip();
        self.events.send(Event::Devices);
        for link in self.state().links.values() {
            let _ = link.out.send(Out::Probe);
        }
        self.reach_everyone();
        self.clean_daily();
    }

    /// Writes an entry of this device and sends it on its way.
    fn write(&self, body: &Body) -> Result<RawEntry> {
        let entry = self.store.append(self.me, self.clock.next(), body).map_err(failed)?;
        self.log_grew();
        Ok(entry)
    }

    /// Writes entries that belong together, such as a file and its image text, so that no device
    /// gets one without the others. `bodies` is given the id of the first.
    fn write_all(&self, bodies: impl FnOnce(EntryId) -> Vec<Body>) -> Result<Vec<RawEntry>> {
        let written =
            self.store.append_all(self.me, || self.clock.next(), bodies).map_err(failed)?;
        self.log_grew();
        Ok(written)
    }

    fn log_grew(&self) {
        for link in self.state().links.values() {
            let _ = link.out.send(Out::Log);
        }
        // The others are behind until they confirm.
        self.events.send(Event::Devices);
        self.activity_changed();
    }

    fn announcement(&self, port: u16) -> Result<Announcement> {
        Ok(Announcement {
            id: self.me,
            name: self.name()?,
            platform: self.platform,
            port,
            accepting: self.state().invitation.is_some(),
        })
    }

    fn announce_again(&self) {
        let online = self.state().online.as_ref().map(|o| (o.port, o.discovery.clone()));
        let Some((port, Some(discovery))) = online else { return };
        let announced =
            self.announcement(port).and_then(|me| discovery.announce(me).map_err(failed));
        if let Err(e) = announced {
            self.problem(format!("Other devices may not find this one: {e}"));
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("a thread panicked while holding the engine state")
    }

    fn folder(&self) -> Folder {
        self.folder.read().expect("a thread panicked while changing the folder").clone()
    }

    fn folder_root(&self) -> PathBuf {
        self.folder().root().to_owned()
    }

    fn problem(&self, text: impl Into<String>) {
        let text = text.into();
        log::warn!("{text}");
        self.events.send(Event::Problem { text });
    }

    /// For background work, where an error has no caller to go to.
    fn report<T>(&self, result: Result<T>) -> Option<T> {
        result.map_err(|e| self.problem(e.to_string())).ok()
    }

    fn later(self: &Arc<Self>, wait: Duration, then: impl FnOnce(&Arc<Self>) + Send + 'static) {
        let engine = Arc::downgrade(self);
        self.runtime.spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(engine) = engine.upgrade() {
                then(&engine);
            }
        });
    }
}

pub fn failed(e: impl std::fmt::Display) -> SelfEchoError {
    SelfEchoError::Failed(e.to_string())
}
