//! Files on their way to this device.
//!
//! What is wanted follows from the log and the settings, so only the user's own choices are
//! stored: files asked for and files stopped.

use super::{failed, key, preferences::FileSettings, Engine, Result};
use crate::api::{Event, SelfEchoError};
use selfecho_folder::{incoming::Incoming, Folder, FolderError, Saved};
use selfecho_model::{
    clock::now_ms,
    entry::Platform,
    id::{DeviceId, FileHash},
};
use selfecho_net::{
    file::{FileConn, Reply, Source},
    NetError,
};
use selfecho_store::files::{FileState, LocalFile, Origin, Place};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

/// Small files must not wait behind a large one.
const AT_ONCE: usize = 4;
const LARGE_AT_ONCE: usize = 2;
const LARGE: u64 = 100 * 1024 * 1024;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
const MAX_FAILURES: u32 = 5;
/// Blocks between the network and the disk.
const BUFFERED: usize = 8;

#[derive(Debug, Clone)]
pub struct Want {
    pub hash: FileHash,
    pub name: String,
    pub size: u64,
    /// By the user, so it goes first and ignores the settings.
    pub asked: bool,
    failures: u32,
    /// Not before this, after a failure.
    retry_at: Option<Instant>,
}

impl Want {
    pub fn new(hash: FileHash, name: String, size: u64) -> Self {
        Self { hash, name, size, asked: false, failures: 0, retry_at: None }
    }

    pub fn asked(self) -> Self {
        Self { asked: true, ..self }
    }

    fn forgive(&mut self) {
        self.failures = 0;
        self.retry_at = None;
    }
}

struct Active {
    want: Want,
    done: Arc<AtomicU64>,
    /// Dropping it stops the transfer, but never between saving the file and recording it.
    _stop: watch::Sender<()>,
}

#[derive(Default)]
struct Queue {
    waiting: Vec<Want>,
    active: HashMap<FileHash, Active>,
}

#[derive(Default)]
pub struct Transfers(Mutex<Queue>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Waiting,
    Arriving(u64),
}

impl Transfers {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().expect("a thread panicked while holding the transfer queue")
    }

    pub fn progress(&self, hash: FileHash) -> Option<Progress> {
        let queue = self.queue();
        match queue.active.get(&hash) {
            Some(active) => Some(Progress::Arriving(active.done.load(Ordering::Relaxed))),
            None => queue.waiting.iter().any(|w| w.hash == hash).then_some(Progress::Waiting),
        }
    }

    fn want(&self, want: Want) {
        let mut queue = self.queue();
        if queue.active.contains_key(&want.hash) {
            return;
        }
        match queue.waiting.iter_mut().find(|w| w.hash == want.hash) {
            Some(waiting) => {
                waiting.asked |= want.asked;
                waiting.forgive();
            }
            None => queue.waiting.push(want),
        }
    }

    fn unwant(&self, hash: FileHash) {
        let mut queue = self.queue();
        queue.waiting.retain(|w| w.hash != hash);
        queue.active.remove(&hash);
    }

    fn keep_only_asked(&self) {
        self.queue().waiting.retain(|w| w.asked);
    }

    /// A device connected: files that kept failing get another chance.
    pub fn forgive(&self) {
        self.queue().waiting.iter_mut().for_each(Want::forgive);
    }

    /// Stops what is on its way. It waits for the next connection and continues from there.
    pub fn interrupt(&self) {
        let mut queue = self.queue();
        let active = std::mem::take(&mut queue.active);
        queue.waiting.extend(active.into_values().map(|active| active.want));
    }

    pub fn flow(&self) -> crate::api::Flow {
        let queue = self.queue();
        crate::api::Flow {
            files: queue.active.len() as u32,
            done_bytes: queue.active.values().map(|a| a.done.load(Ordering::Relaxed)).sum(),
            total_bytes: queue.active.values().map(|a| a.want.size).sum(),
        }
    }

    fn all(&self) -> Vec<FileHash> {
        let queue = self.queue();
        queue.waiting.iter().map(|w| w.hash).chain(queue.active.keys().copied()).collect()
    }
}

enum Failure {
    /// Worth another attempt, perhaps from another device.
    Again(String),
    /// Nothing the network can change, such as a full disk.
    Here(String),
}

impl From<NetError> for Failure {
    fn from(e: NetError) -> Self {
        Failure::Again(e.to_string())
    }
}

impl From<FolderError> for Failure {
    fn from(e: FolderError) -> Self {
        match e {
            FolderError::Mismatch | FolderError::Busy => Failure::Again(e.to_string()),
            _ => Failure::Here(e.to_string()),
        }
    }
}

impl Engine {
    /// Brings here what automatic saving wants, as the store decides it. `only` narrows it to one
    /// content, as a message carrying it arrives.
    pub(super) fn save_automatically(&self, only: Option<FileHash>) -> Result<()> {
        let settings = self.file_settings()?;
        if !settings.save_files {
            return Ok(());
        }
        let stopped = self.hashes(key::STOPPED)?;
        let unsaved =
            self.store.unsaved(self.me, oldest_to_fetch(&settings), only).map_err(failed)?;
        // Oldest first: the queue is served from its end.
        for file in unsaved.into_iter().rev() {
            if settings.save_limit.is_some_and(|limit| file.size > limit)
                || stopped.contains(&file.hash)
            {
                continue;
            }
            self.transfers.want(Want::new(file.hash, file.name, file.size));
        }
        Ok(())
    }

    /// After a start, or a change of settings.
    pub(super) fn queue_missing_files(self: &Arc<Self>) -> Result<()> {
        self.transfers.keep_only_asked();
        self.save_automatically(None)?;
        for hash in self.hashes(key::ASKED)? {
            if let Some(want) = self.want_for(hash)? {
                self.transfers.want(want.asked());
            }
        }
        Ok(())
    }

    /// Unfinished files that nothing waits for any more would never be cleaned up otherwise. One the
    /// user stopped is kept, because `stop_file` promises to continue from there.
    pub(super) fn drop_unwanted_parts(&self) -> Result<()> {
        let mut wanted = self.transfers.all();
        wanted.extend(self.hashes(key::STOPPED)?);
        self.folder().drop_unfinished(&wanted).map_err(failed)
    }

    fn want_for(&self, hash: FileHash) -> Result<Option<Want>> {
        Ok(self.shared_file(hash)?.map(|file| Want::new(file.hash, file.name, file.size)))
    }

    pub fn get_file(self: &Arc<Self>, hash: FileHash) -> Result<()> {
        let here = self.store.local_file(hash).map_err(failed)?;
        match here.map(|file| file.state) {
            Some(FileState::Here) => return Ok(()),
            Some(FileState::Removed { .. }) => return self.put_back(hash),
            Some(FileState::Cleaned { .. } | FileState::Gone) | None => {}
        }
        let want = self.want_for(hash)?.ok_or_else(|| {
            SelfEchoError::NotFound("That file is not part of any message.".into())
        })?;
        self.change_hashes(key::ASKED, hash, true)?;
        self.change_hashes(key::STOPPED, hash, false)?;
        self.transfers.want(want.asked());
        self.start_transfers();
        self.files_look_different(&[hash])
    }

    pub fn stop_file(self: &Arc<Self>, hash: FileHash) -> Result<()> {
        self.change_hashes(key::ASKED, hash, false)?;
        self.change_hashes(key::STOPPED, hash, true)?;
        self.transfers.unwant(hash);
        self.start_transfers();
        self.files_look_different(&[hash])
    }

    pub(super) fn cancel_recalled_transfer(&self, hash: FileHash) -> Result<()> {
        self.transfers.unwant(hash);
        self.change_hashes(key::ASKED, hash, false)?;
        self.change_hashes(key::STOPPED, hash, false)?;
        self.folder().discard_partial(hash).map_err(failed)
    }

    fn hashes(&self, key: &str) -> Result<HashSet<FileHash>> {
        Ok(self.store.setting(key).map_err(failed)?.unwrap_or_default())
    }

    fn change_hashes(&self, key: &str, hash: FileHash, present: bool) -> Result<()> {
        let mut hashes = self.hashes(key)?;
        let changed = if present { hashes.insert(hash) } else { hashes.remove(&hash) };
        if changed {
            self.store.set_setting(key, &hashes).map_err(failed)?;
        }
        Ok(())
    }

    /// Starts whatever can start now: asked-for files first, then the newest.
    pub(super) fn start_transfers(self: &Arc<Self>) {
        loop {
            let online: HashSet<DeviceId> = self.state().links.keys().copied().collect();
            if online.is_empty() || self.has_left() {
                return;
            }
            let reachable = |want: &Want| {
                want.failures < MAX_FAILURES
                    && want.retry_at.is_none_or(|at| at <= Instant::now())
                    && self
                        .report(self.store.holders(want.hash).map_err(failed))
                        .is_some_and(|holders| holders.iter().any(|h| online.contains(h)))
            };
            let mut queue = self.transfers.queue();
            let large = queue.active.values().filter(|a| a.want.size > LARGE).count();
            if queue.active.len() >= AT_ONCE {
                return;
            }
            let next = (0..queue.waiting.len())
                .rev()
                .filter(|&i| large < LARGE_AT_ONCE || queue.waiting[i].size <= LARGE)
                .filter(|&i| reachable(&queue.waiting[i]))
                .max_by_key(|&i| (queue.waiting[i].asked, i));
            let Some(i) = next else { return };
            let want = queue.waiting.remove(i);
            let hash = want.hash;
            let done = Arc::new(AtomicU64::new(0));
            let (stop, stopped) = watch::channel(());
            queue
                .active
                .insert(hash, Active { want: want.clone(), done: done.clone(), _stop: stop });
            self.runtime.spawn(Arc::clone(self).transfer(want, done, stopped));
        }
    }

    async fn transfer(
        self: Arc<Self>,
        mut want: Want,
        done: Arc<AtomicU64>,
        mut stopped: watch::Receiver<()>,
    ) {
        self.report(self.files_look_different(&[want.hash]));
        self.activity_changed();
        let folder = self.folder();
        let result = self.fetch(&want, &folder, &done, &mut stopped).await;
        let hash = want.hash;
        let was_stopped = {
            // Under the lock, because after a stop the entry may belong to a newer transfer.
            let mut queue = self.transfers.queue();
            let was_stopped = stopped.has_changed().is_err();
            if !was_stopped {
                queue.active.remove(&hash);
            }
            was_stopped
        };
        match result {
            Err(_) if was_stopped => {
                if self.report(self.store.has_shown_message_with(self.me, hash).map_err(failed))
                    == Some(false)
                {
                    self.report(folder.discard_partial(hash).map_err(failed));
                }
            }
            Ok(saved) => {
                self.report(self.received(&want, &folder, saved));
            }
            Err(Failure::Here(reason)) => {
                self.problem(format!("{} could not be saved: {reason}.", want.name));
                self.report(self.change_hashes(key::ASKED, hash, false));
            }
            Err(Failure::Again(reason)) => {
                log::debug!("{hash:?} did not arrive: {reason}");
                want.failures += 1;
                let wait = Duration::from_secs(1 << want.failures.min(5));
                want.retry_at = Some(Instant::now() + wait);
                let mut queue = self.transfers.queue();
                if self.report(self.store.has_shown_message_with(self.me, hash).map_err(failed))
                    == Some(true)
                {
                    queue.waiting.push(want);
                }
                drop(queue);
                self.later(wait, |engine| engine.start_transfers());
            }
        }
        self.report(self.files_look_different(&[hash]));
        self.activity_changed();
        self.start_transfers();
    }

    fn received(self: &Arc<Self>, want: &Want, folder: &Folder, saved: Saved) -> Result<()> {
        let _round = self.cleaning_lock();
        let path = folder.root().join(saved.path);
        self.hold(want.hash, &path, Origin::Ours, saved.stat)?;
        self.change_hashes(key::ASKED, want.hash, false)?;
        if self.store.was_recalled(self.me, want.hash).map_err(failed)? {
            self.remove_recalled_copy(want.hash)?;
        }
        self.clean_soon();
        let messages = self.store.messages_with(self.me, want.hash).map_err(failed)?;
        self.offer_image_text(&self.show(messages)?);
        Ok(())
    }

    async fn until_removed(&self, peer: DeviceId) {
        loop {
            // Subscribe before checking so a removal between the check and the wait is observed.
            let removed = self.removals.notified();
            if !self.is_peer(peer) {
                return;
            }
            removed.await;
        }
    }

    /// Tries each connected holder in turn.
    async fn fetch(
        &self,
        want: &Want,
        folder: &Folder,
        done: &Arc<AtomicU64>,
        stopped: &mut watch::Receiver<()>,
    ) -> std::result::Result<Saved, Failure> {
        let holders = self.store.holders(want.hash).map_err(|e| Failure::Here(e.to_string()))?;
        let mut last = Failure::Again("no connected device has it".into());
        for peer in holders {
            let Some(address) = self.state().links.get(&peer).map(|l| l.address) else { continue };
            match self.fetch_from(peer, address, want, folder, done, stopped).await {
                Err(Failure::Again(reason)) => last = Failure::Again(reason),
                settled => return settled,
            }
        }
        Err(last)
    }

    async fn fetch_from(
        &self,
        peer: DeviceId,
        address: std::net::SocketAddr,
        want: &Want,
        folder: &Folder,
        done: &Arc<AtomicU64>,
        stopped: &mut watch::Receiver<()>,
    ) -> std::result::Result<Saved, Failure> {
        let mut conn = match self.tls.file(peer, &[address]).await {
            Ok(conn) => {
                self.state().unreachable_pcs.remove(&peer);
                conn
            }
            Err(e @ (NetError::Io(_) | NetError::TimedOut)) => {
                self.could_not_reach(peer);
                return Err(e.into());
            }
            Err(e) => return Err(e.into()),
        };
        let (folder, hash, size) = (folder.clone(), want.hash, want.size);
        let incoming = blocking(move || folder.receive(hash, size)).await?;
        let offset = incoming.offset();
        done.store(offset, Ordering::Relaxed);
        let removed = self.until_removed(peer);
        tokio::pin!(removed);
        let left = || Failure::Again("a device left the group".into());
        let reply = tokio::select! {
            biased;
            () = &mut removed => return Err(left()),
            reply = conn.ask(hash, offset) => reply?,
        };
        match reply {
            Reply::Sending { size } if size == want.size => {}
            Reply::Sending { .. } => {
                return Err(Failure::Again("it has another size there".into()))
            }
            Reply::NotHere | Reply::Changed => {
                self.store
                    .change_peer_files(peer, &[], &[hash])
                    .map_err(|e| Failure::Here(e.to_string()))?;
                return Err(Failure::Again("that device no longer has it".into()));
            }
        }
        let (blocks, writer) = write_blocks(incoming, want.name.clone());
        let mut arrived = offset;
        let mut shown = Instant::now();
        let ended = loop {
            let block = tokio::select! {
                biased;
                () = &mut removed => break Err(left()),
                _ = stopped.changed() => break Err(Failure::Again("it was stopped".into())),
                block = conn.read() => block,
            };
            let block = match block {
                Ok([]) => break Ok(()),
                Ok(block) => block,
                Err(e) => break Err(e.into()),
            };
            arrived += block.len() as u64;
            if blocks.send(block.to_vec()).await.is_err() {
                // The writer stopped; its own error says why.
                break Ok(());
            }
            done.store(arrived, Ordering::Relaxed);
            if shown.elapsed() >= PROGRESS_EVERY {
                shown = Instant::now();
                self.events.send(Event::Progress { hash: hash.to_string(), done: arrived, size });
                self.activity_changed();
            }
        };
        // Waited for even after a failure: the next attempt needs the unfinished file released.
        drop(blocks);
        let saved = writer.await.expect("writing a file panicked")?;
        // A recall can cancel the socket after the writer has already placed a complete file.
        // Return that file to the engine so it can account for and remove it.
        if saved.is_none() {
            ended?;
        }
        saved.ok_or_else(|| Failure::Again("it ended early".into()))
    }

    /// A connected peer did not answer a file connection. When it is a Windows PC, its firewall
    /// lets out what it starts and stops what this device starts, so messages still flow.
    fn could_not_reach(&self, peer: DeviceId) {
        let Some(members) = self.report(self.store.members().map_err(failed)) else { return };
        let Some(member) = members.into_iter().find(|m| m.info.id == peer) else { return };
        if member.info.platform == Platform::Windows && self.state().unreachable_pcs.insert(peer) {
            self.problem(format!(
                "Files cannot come from “{}”. {}",
                member.info.name,
                super::trust::WINDOWS_FIREWALL
            ));
        }
    }

    /// Serving side: a member asks for a file.
    pub(super) async fn serve(self: Arc<Self>, mut conn: FileConn) {
        let peer = conn.peer;
        let served = async {
            let (hash, offset) = conn.request().await?;
            let source = match self.source(hash) {
                Ok(source) => source,
                Err(e) => {
                    self.problem(e.to_string());
                    Source::NotHere
                }
            };
            let Source::File { size, .. } = source else {
                return conn.serve(source, offset, |_| {}).await;
            };
            let sent = Arc::new(AtomicU64::new(offset.min(size)));
            let number = self.serving.start(sent.clone(), size);
            self.activity_changed();
            let served = tokio::select! {
                biased;
                () = self.until_removed(peer) => Ok(()),
                result = conn.serve(source, offset, |more| {
                    sent.store(offset + more, Ordering::Relaxed);
                    self.activity_changed();
                }) => result,
            };
            self.serving.stop(number);
            self.activity_changed();
            served
        };
        if let Err(e) = served.await {
            log::debug!("sending a file to {peer:?} ended: {e}");
        }
    }

    fn source(&self, hash: FileHash) -> Result<Source> {
        let Some(file) = self.store.local_file(hash).map_err(failed)? else {
            return Ok(Source::NotHere);
        };
        if file.state != FileState::Here {
            return Ok(Source::NotHere);
        }
        let path = self.path_of(&file);
        match selfecho_folder::stat(&path).map_err(failed)? {
            Some(stat) if stat.size == file.size && stat.modified_ms == file.modified_ms => {
                Ok(Source::File { path, size: file.size })
            }
            now => {
                self.file_is_gone(hash)?;
                Ok(if now.is_some() { Source::Changed } else { Source::NotHere })
            }
        }
    }

    pub(super) fn path_of(&self, file: &LocalFile) -> PathBuf {
        match &file.place {
            Place::InFolder(relative) => self.folder_root().join(relative),
            Place::Outside(path) => path.clone(),
        }
    }

    /// The user moved, changed or deleted a file that was here.
    pub(super) fn file_is_gone(&self, hash: FileHash) -> Result<()> {
        if self.store.change_file_state(hash, &FileState::Here, &FileState::Gone).map_err(failed)? {
            self.no_longer_here(hash)?;
        }
        Ok(())
    }

    /// Tells the other devices, the cards and the totals that the file is not here any more.
    pub(super) fn no_longer_here(&self, hash: FileHash) -> Result<()> {
        self.files_changed(&[], &[hash]);
        self.files_look_different(&[hash])?;
        self.events.send(Event::Totals);
        Ok(())
    }
}

/// Hands blocks to a thread that may wait for the disk, until the sender is dropped. Ends with
/// `None` when bytes are missing by then: the unfinished file stays for the next attempt.
fn write_blocks(
    mut incoming: Incoming,
    name: String,
) -> (mpsc::Sender<Vec<u8>>, tokio::task::JoinHandle<selfecho_folder::Result<Option<Saved>>>) {
    let size = incoming.size();
    let (send, mut receive) = mpsc::channel::<Vec<u8>>(BUFFERED);
    let writer = tokio::task::spawn_blocking(move || {
        while let Some(block) = receive.blocking_recv() {
            incoming.write(&block)?;
        }
        (incoming.offset() == size).then(|| incoming.finish(&name)).transpose()
    });
    (send, writer)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> selfecho_folder::Result<T> + Send + 'static,
) -> std::result::Result<T, Failure> {
    Ok(tokio::task::spawn_blocking(work).await.expect("a file task panicked")?)
}

/// A device that joins a group must not fetch years of files that cleanup would have removed long
/// ago. They can still be asked for.
fn oldest_to_fetch(settings: &FileSettings) -> u64 {
    settings.file_days.map_or(0, |days| now_ms().saturating_sub(days_ms(days)))
}

pub fn days_ms(days: u32) -> u64 {
    u64::from(days) * 24 * 60 * 60 * 1000
}
