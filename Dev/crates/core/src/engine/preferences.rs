//! Settings: most belong to this device, how long messages are kept belongs to the group.

use super::{failed, key, Engine, Result};
use crate::api::{DeviceSettings, Event, SelfEchoError};
use selfecho_folder::Folder;
use selfecho_model::entry::{Body, Platform};
use std::{path::Path, sync::Arc};

/// Used until any device in the group chooses.
const MESSAGE_DAYS: Option<u32> = Some(365);
const MAX_NAME_CHARS: usize = 60;
const MB: u64 = 1_000_000;
const GB: u64 = 1_000 * MB;

pub struct FileSettings {
    pub save_files: bool,
    pub save_limit: Option<u64>,
    pub file_days: Option<u32>,
    pub folder_limit: Option<u64>,
}

impl FileSettings {
    fn first(platform: Platform) -> Self {
        match platform {
            Platform::Mac | Platform::Windows | Platform::Other => Self {
                save_files: true,
                save_limit: None,
                file_days: Some(30),
                folder_limit: Some(20 * GB),
            },
            // A phone is small, and receives only while the app is open.
            Platform::Iphone => Self {
                save_files: true,
                save_limit: Some(500 * MB),
                file_days: Some(7),
                folder_limit: Some(2 * GB),
            },
        }
    }
}

impl Engine {
    pub(super) fn name(&self) -> Result<String> {
        let name = self.store.setting(key::NAME).map_err(failed)?;
        name.ok_or_else(|| failed("this device has no name"))
    }

    pub(super) fn file_settings(&self) -> Result<FileSettings> {
        let first = FileSettings::first(self.platform);
        let store = &self.store;
        Ok(FileSettings {
            save_files: store.setting(key::SAVE_FILES).map_err(failed)?.unwrap_or(first.save_files),
            save_limit: store.setting(key::SAVE_LIMIT).map_err(failed)?.unwrap_or(first.save_limit),
            file_days: store.setting(key::FILE_DAYS).map_err(failed)?.unwrap_or(first.file_days),
            folder_limit: store
                .setting(key::FOLDER_LIMIT)
                .map_err(failed)?
                .unwrap_or(first.folder_limit),
        })
    }

    pub(super) fn message_days(&self) -> Result<Option<u32>> {
        Ok(self.store.message_days().map_err(failed)?.unwrap_or(MESSAGE_DAYS))
    }

    pub fn settings(&self) -> Result<DeviceSettings> {
        let files = self.file_settings()?;
        Ok(DeviceSettings {
            name: self.name()?,
            folder: self.folder_root().to_string_lossy().into_owned(),
            save_files: files.save_files,
            save_limit: files.save_limit,
            file_days: files.file_days,
            folder_limit: files.folder_limit,
            message_days: self.message_days()?,
        })
    }

    pub fn change_settings(self: &Arc<Self>, new: &DeviceSettings) -> Result<()> {
        let old = self.settings()?;
        let name = valid_name(&new.name)?;
        for (days, what) in [(new.file_days, "Files"), (new.message_days, "Messages")] {
            if days == Some(0) {
                return Err(SelfEchoError::Invalid(format!(
                    "{what} must be kept for at least a day."
                )));
            }
        }
        // First, because it is the one that can fail.
        if new.folder != old.folder {
            self.change_folder(Path::new(&new.folder))?;
        }
        let set = |key, value: &dyn Fn() -> selfecho_store::Result<()>| {
            value().map_err(|e| failed(format!("{key} could not be saved: {e}")))
        };
        let store = &self.store;
        set(key::SAVE_FILES, &|| store.set_setting(key::SAVE_FILES, &new.save_files))?;
        set(key::SAVE_LIMIT, &|| store.set_setting(key::SAVE_LIMIT, &new.save_limit))?;
        set(key::FILE_DAYS, &|| store.set_setting(key::FILE_DAYS, &new.file_days))?;
        set(key::FOLDER_LIMIT, &|| store.set_setting(key::FOLDER_LIMIT, &new.folder_limit))?;
        if name != old.name {
            set(key::NAME, &|| store.set_setting(key::NAME, &name))?;
            if self.store.is_member(self.me).map_err(failed)? {
                self.write(&Body::DeviceNamed { id: self.me, name })?;
            }
            self.announce_again();
            self.events.send(Event::Devices);
        }
        if new.message_days != old.message_days {
            self.write(&Body::MessageDays(new.message_days))?;
        }
        self.queue_missing_files()?;
        self.start_transfers();
        self.clean_soon();
        Ok(())
    }

    fn change_folder(&self, root: &Path) -> Result<()> {
        if !root.is_absolute() {
            return Err(SelfEchoError::Invalid(format!("{} is not a full path.", root.display())));
        }
        let next = Folder::open(root).map_err(failed)?;
        // No cleanup round may work on paths that are changing under it.
        let _round = self.cleaning_lock();
        let mut folder = self.folder.write().expect("a thread panicked while changing the folder");
        let real = |path: &Path| path.canonicalize().map_err(failed);
        if real(next.root())? == real(folder.root())? {
            return Ok(());
        }
        // Removed files stay in the old folder, where they can be put back for as long as before.
        if let Err(e) = folder.drop_unfinished(&[]) {
            log::warn!("unfinished files stay in the old folder: {e}");
        }
        self.store.detach_folder(folder.root()).map_err(failed)?;
        self.store.set_setting(key::FOLDER, &root.to_string_lossy()).map_err(failed)?;
        *folder = next;
        self.events.send(Event::Totals);
        Ok(())
    }
}

pub fn valid_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(SelfEchoError::Invalid("Give this device a name.".into()));
    }
    Ok(name.chars().take(MAX_NAME_CHARS).collect())
}
