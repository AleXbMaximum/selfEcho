//! When cleanup runs and what it does. Which files are due is decided by
//! `selfecho_folder::cleanup`, what it may never touch is in `Dev/ARCHITECTURE.md`.

use super::{failed, key, transfers::days_ms, Engine, Result};
use crate::api::{Event, SelfEchoError};
use selfecho_folder::{
    cleanup::{self, Candidate, Policy},
    removed::Removal,
    Folder, Stat,
};
use selfecho_model::{
    clock::{now_ms, Stamp},
    entry::Platform,
    id::FileHash,
};
use selfecho_store::files::{FileState, LocalFile, Origin, Place};
use std::{
    path::Path,
    sync::{Arc, MutexGuard},
};

pub const RECOVERABLE_MS: u64 = 7 * 24 * 60 * 60 * 1000;

fn cutoff(now: u64, days: u32) -> Stamp {
    Stamp::from_ms(now.saturating_sub(days_ms(days)))
}

impl Engine {
    pub fn expiring_count(&self, days: u32) -> Result<u64> {
        if days == 0 {
            return Err(SelfEchoError::Invalid("Messages must be kept for at least a day.".into()));
        }
        self.store.expiring_count(self.me, cutoff(now_ms(), days)).map_err(failed)
    }

    /// For the first thing that happens on a day.
    pub(super) fn clean_daily(self: &Arc<Self>) {
        let today = now_ms() / days_ms(1);
        let last = self.store.setting::<u64>(key::CLEANED_DAY).map_err(failed);
        if self.report(last).is_some_and(|last| last != Some(today)) {
            self.clean_soon();
        }
    }

    pub(super) fn clean_soon(self: &Arc<Self>) {
        let engine = Arc::clone(self);
        self.runtime.spawn_blocking(move || {
            if let Err(e) = engine.clean() {
                engine.problem(format!("Automatic cleanup stopped: {e}"));
            }
        });
    }

    /// Held by a round, and by whatever reads a file's record and then acts on it: a send that
    /// names content in a new message, a file that arrives, a file put back. A round in between
    /// would remove what the new message names, or move the file under it.
    pub(super) fn cleaning_lock(&self) -> MutexGuard<'_, ()> {
        self.cleaning.lock().expect("a cleanup round panicked")
    }

    fn clean(self: &Arc<Self>) -> Result<()> {
        let _round = self.cleaning_lock();
        let now = now_ms();
        self.remove_recalled_files()?;
        self.delete_old_removed(now)?;
        self.remove_due_files(now)?;
        self.expire_messages(now)?;
        self.store.set_setting(key::CLEANED_DAY, &(now / days_ms(1))).map_err(failed)
    }

    pub(super) fn clean_recalls(self: &Arc<Self>) -> Result<()> {
        let _round = self.cleaning_lock();
        self.remove_recalled_files()
    }

    /// A recall whose file could not be deleted, or that failed, stays pending and the next round
    /// tries again. One recall never stops the others or the rest of the round.
    fn remove_recalled_files(self: &Arc<Self>) -> Result<()> {
        for (id, hash) in self.store.pending_recalls(self.me).map_err(failed)? {
            match self.remove_recalled_copy(hash) {
                Ok(true) => self.store.finish_recall(id).map_err(failed)?,
                Ok(false) => {}
                Err(e) => self.stuck(hash, || {
                    format!("Automatic cleanup could not settle a recalled file: {e}")
                }),
            }
        }
        Ok(())
    }

    /// Settles recalled content: false while a copy could not be deleted. A forwarded or repeated
    /// attachment shares the same local copy, and so does a direct message between two other
    /// devices that fetch it from here.
    pub(super) fn remove_recalled_copy(self: &Arc<Self>, hash: FileHash) -> Result<bool> {
        if self.store.has_shown_message_with(self.me, hash).map_err(failed)? {
            return Ok(true);
        }
        self.cancel_recalled_transfer(hash)?;
        if let Some(file) = self.store.local_file(hash).map_err(failed)? {
            if !self.store.has_message_with(hash).map_err(failed)? {
                if let Err(e) = self.delete_recalled(&file) {
                    self.skip(&file, &e);
                    return Ok(false);
                }
            }
        }
        // A message that carries it may have arrived meanwhile, also after its download was
        // cancelled: it is fetched as any new file is.
        self.save_automatically(Some(hash))?;
        self.start_transfers();
        Ok(true)
    }

    /// selfEcho's own unchanged copy, in the folder or in the recovery area, is deleted for good
    /// and its record dropped, so content sent again is fetched as new. The sender's original and
    /// a copy the user changed are theirs: they only stop being offered.
    fn delete_recalled(&self, file: &LocalFile) -> Result<()> {
        let hash = file.hash;
        let ours = file.origin == Origin::Ours && matches!(file.place, Place::InFolder(_));
        match &file.state {
            FileState::Gone => return Ok(()),
            FileState::Here if !ours => {
                if self.store.stop_offering_uncarried(hash).map_err(failed)? {
                    self.no_longer_here(hash)?;
                }
                return Ok(());
            }
            FileState::Here => {
                if !self.still_ours(file)? {
                    return self.file_is_gone(hash);
                }
                // Moved out and recorded first: the move checks that the user did not change it
                // meanwhile, and a deletion that fails is tried again from the recovery area.
                self.remove_file(file, now_ms())?;
                let moved = self.store.local_file(hash).map_err(failed)?;
                let Some(FileState::Removed { place, .. }) = moved.map(|file| file.state) else {
                    return Ok(());
                };
                self.delete_removed(&place)?;
            }
            FileState::Removed { place, .. } => self.delete_removed(place)?,
            FileState::Cleaned { .. } => {}
        }
        self.store.forget_local_file(hash).map_err(failed)?;
        self.files_look_different(&[hash])?;
        self.events.send(Event::Totals);
        Ok(())
    }

    /// Whether the file still has the bytes its record names.
    fn still_ours(&self, file: &LocalFile) -> Result<bool> {
        let path = self.path_of(file);
        let expected = Stat { size: file.size, modified_ms: file.modified_ms };
        if selfecho_folder::stat(&path).map_err(failed)? != Some(expected) {
            return Ok(false);
        }
        let (actual, _) = selfecho_folder::hash::hash_file(&path).map_err(failed)?;
        Ok(actual == file.hash)
    }

    fn delete_old_removed(&self, now: u64) -> Result<()> {
        for (file, _) in self.store.removed_files(self.me).map_err(failed)? {
            let FileState::Removed { at_ms, place } = &file.state else { continue };
            if now.saturating_sub(*at_ms) < RECOVERABLE_MS {
                continue;
            }
            if let Err(e) = self.delete_removed(place) {
                self.skip(&file, &e);
                continue;
            }
            self.store
                .set_file_state(file.hash, &FileState::Cleaned { at_ms: *at_ms })
                .map_err(failed)?;
            self.files_look_different(&[file.hash])?;
            self.events.send(Event::Totals);
        }
        Ok(())
    }

    pub(super) fn delete_removed(&self, place: &Path) -> Result<()> {
        let (folder, removed) = Folder::of_removed(place).ok_or_else(|| failed("a wrong place"))?;
        folder.delete_removed(&removed).map_err(failed)
    }

    /// One file that is locked or open elsewhere must not stop the round. The next one tries again.
    fn skip(&self, file: &LocalFile, e: &SelfEchoError) {
        self.stuck(file.hash, || {
            let path = self.path_of(file);
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            format!("Automatic cleanup could not remove “{name}”: {e}")
        });
    }

    /// Tells the user once for each file, however many rounds it stays stuck.
    fn stuck(&self, hash: FileHash, problem: impl FnOnce() -> String) {
        if self.state().stuck.insert(hash) {
            self.problem(problem());
        }
    }

    /// A removed file whose record does not say so was moved right before a crash.
    pub(super) fn adopt_removed_files(&self) -> Result<()> {
        let folder = self.folder();
        for (hash, removed, stat) in folder.removed().map_err(failed)? {
            let place = folder.root().join(removed);
            let known = self.store.local_file(hash).map_err(failed)?;
            match &known {
                Some(LocalFile { state: FileState::Removed { place: at, .. }, .. })
                    if *at == place =>
                {
                    continue
                }
                Some(file) if file.state == FileState::Here && self.still_there(file) => {
                    self.delete_removed(&place)?;
                    continue;
                }
                _ => {}
            }
            let now = now_ms();
            let before = known.map(|file| file.place);
            self.store
                .put_local_file(&LocalFile {
                    hash,
                    place: before.unwrap_or_else(|| Place::InFolder(hash.to_string().into())),
                    origin: Origin::Ours,
                    state: FileState::Removed { at_ms: now, place },
                    size: stat.size,
                    modified_ms: stat.modified_ms,
                    stored_ms: now,
                })
                .map_err(failed)?;
        }
        Ok(())
    }

    fn remove_due_files(&self, now: u64) -> Result<()> {
        let stored = self.store.stored_files(self.me).map_err(failed)?;
        let mut candidates = Vec::with_capacity(stored.len());
        for item in &stored {
            let last_copy = self.platform == Platform::Iphone
                && self.store.holders(item.file.hash).map_err(failed)?.is_empty();
            candidates.push(Candidate {
                hash: item.file.hash,
                size: item.file.size,
                stored_ms: item.file.stored_ms,
                protected: item.kept || last_copy,
            });
        }
        let settings = self.file_settings()?;
        let policy = Policy {
            max_age_ms: settings.file_days.map(days_ms),
            max_bytes: settings.folder_limit,
        };
        for hash in cleanup::due(&candidates, policy, now) {
            let file = stored.iter().find(|s| s.file.hash == hash).map(|s| &s.file);
            let file = file.ok_or_else(|| failed("cleanup chose an unknown file"))?;
            if let Err(e) = self.remove_file(file, now) {
                self.skip(file, &e);
            }
        }
        Ok(())
    }

    fn remove_file(&self, file: &LocalFile, now: u64) -> Result<()> {
        let Place::InFolder(path) = &file.place else { return Ok(()) };
        let expected = Stat { size: file.size, modified_ms: file.modified_ms };
        let folder = self.folder();
        match folder.remove(path, file.hash, expected).map_err(failed)? {
            Removal::Removed(place) => {
                let place = folder.root().join(place);
                self.store
                    .set_file_state(file.hash, &FileState::Removed { at_ms: now, place })
                    .map_err(failed)?;
                self.files_changed(&[], &[file.hash]);
                self.files_look_different(&[file.hash])?;
                self.events.send(Event::Totals);
                Ok(())
            }
            Removal::Changed | Removal::Gone => self.file_is_gone(file.hash),
        }
    }

    fn expire_messages(&self, now: u64) -> Result<()> {
        let Some(days) = self.message_days()? else { return Ok(()) };
        let before = cutoff(now, days);
        let expired = self.store.expire_messages(self.me, before).map_err(failed)?;
        if !expired.is_empty() {
            let ids = expired.iter().map(ToString::to_string).collect();
            self.expired(ids);
        }
        Ok(())
    }

    pub(super) fn expired(&self, ids: Vec<String>) {
        self.events.send(Event::Expired { ids });
        self.events.send(Event::Totals);
        self.activity_changed();
    }

    /// Cards of these files show something new.
    pub(super) fn files_look_different(&self, hashes: &[FileHash]) -> Result<()> {
        let mut ids = Vec::new();
        for hash in hashes {
            let messages = self.store.messages_with(self.me, *hash).map_err(failed)?;
            ids.extend(messages.into_iter().map(|m| m.id));
        }
        self.changed(ids)
    }
}
