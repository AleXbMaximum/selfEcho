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

impl Engine {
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

    pub(super) fn cleaning_lock(&self) -> MutexGuard<'_, ()> {
        self.cleaning.lock().expect("a cleanup round panicked")
    }

    fn clean(&self) -> Result<()> {
        let _round = self.cleaning_lock();
        let now = now_ms();
        self.remove_recalled_files()?;
        self.delete_old_removed(now)?;
        self.remove_due_files(now)?;
        self.expire_messages(now)?;
        self.store.set_setting(key::CLEANED_DAY, &(now / days_ms(1))).map_err(failed)
    }

    pub(super) fn clean_recalls(&self) -> Result<()> {
        let _round = self.cleaning_lock();
        self.remove_recalled_files()
    }

    fn remove_recalled_files(&self) -> Result<()> {
        for (id, hash) in self.store.pending_recalls(self.me).map_err(failed)? {
            if let Err(error) = self.remove_recalled_copy(hash) {
                self.problem(format!(
                    "A message was recalled but its file could not be removed. {error}"
                ));
                continue;
            }
            self.store.finish_recall(id).map_err(failed)?;
        }
        Ok(())
    }

    /// A forwarded or repeated attachment shares the same local copy. A sender's original
    /// can stop being offered to peers, but only selfEcho's own unchanged copy may be moved.
    pub(super) fn remove_recalled_copy(&self, hash: FileHash) -> Result<()> {
        if self.store.has_message_with(self.me, hash).map_err(failed)? {
            return Ok(());
        }
        self.cancel_recalled_transfer(hash)?;
        let Some(file) = self.store.local_file(hash).map_err(failed)? else { return Ok(()) };
        if file.state != FileState::Here {
            return Ok(());
        }
        if file.origin != Origin::Ours || !matches!(file.place, Place::InFolder(_)) {
            return self.file_is_gone(hash);
        }
        let path = self.path_of(&file);
        let expected = Stat { size: file.size, modified_ms: file.modified_ms };
        if selfecho_folder::stat(&path).map_err(failed)? != Some(expected) {
            return self.file_is_gone(hash);
        }
        let (actual, _) = selfecho_folder::hash::hash_file(&path).map_err(failed)?;
        if actual != hash {
            return self.file_is_gone(hash);
        }
        if !self.store.has_message_with(self.me, hash).map_err(failed)? {
            self.remove_file(&file, now_ms())?;
        }
        Ok(())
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
        if self.state().stuck.insert(file.hash) {
            let path = self.path_of(file);
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            self.problem(format!("Automatic cleanup could not remove “{name}”: {e}"));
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
        let before = Stamp::from_ms(now.saturating_sub(days_ms(days)));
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
