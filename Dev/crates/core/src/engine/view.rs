//! Turns what is stored into what a shell shows.

use super::{cleaning::RECOVERABLE_MS, failed, transfers::Progress, Engine, Result};
use crate::api::{
    self, Content, Conversation, Device, Event, FileCard, FileKind, Filter, Here, ImageInfo,
    Message, Nearby, Page, Recipient, SelfEchoError, Totals, VideoInfo,
};
use selfecho_folder::Stat;
use selfecho_model::{
    entry::{self, Platform, SharedFile},
    id::{DeviceId, EntryId, FileHash},
};
use selfecho_store::{
    files::{FileState, LocalFile},
    messages,
};
use std::{collections::HashMap, net::SocketAddr, path::PathBuf};

/// Largest number of messages in one event.
const EVENT_MESSAGES: usize = 100;

pub fn platform_in(platform: api::Platform) -> Platform {
    match platform {
        api::Platform::Mac => Platform::Mac,
        api::Platform::Windows => Platform::Windows,
        api::Platform::Iphone => Platform::Iphone,
        api::Platform::Other => Platform::Other,
    }
}

fn platform_out(platform: Platform) -> api::Platform {
    match platform {
        Platform::Mac => api::Platform::Mac,
        Platform::Windows => api::Platform::Windows,
        Platform::Iphone => api::Platform::Iphone,
        Platform::Other => api::Platform::Other,
    }
}

pub fn chunks(messages: Vec<Message>) -> impl Iterator<Item = Vec<Message>> {
    let mut rest = messages;
    std::iter::from_fn(move || {
        let next = rest.drain(..rest.len().min(EVENT_MESSAGES)).collect::<Vec<_>>();
        (!next.is_empty()).then_some(next)
    })
}

fn kind_out(kind: entry::FileKind) -> FileKind {
    match kind {
        entry::FileKind::Image => FileKind::Image,
        entry::FileKind::Video => FileKind::Video,
        entry::FileKind::Pdf => FileKind::Pdf,
        entry::FileKind::Other => FileKind::Other,
    }
}

impl Engine {
    pub fn page(
        &self,
        conversation: &Conversation,
        filter: Filter,
        before: Option<EntryId>,
        limit: u32,
    ) -> Result<Page> {
        let conversation = match conversation {
            Conversation::All => messages::Conversation::All,
            Conversation::With { device } => {
                let device: DeviceId = device.parse().map_err(|_| {
                    SelfEchoError::NotFound("That device is not in the group.".into())
                })?;
                if device == self.me {
                    return Err(SelfEchoError::Invalid(
                        "That is this device. Direct messages are between two devices.".into(),
                    ));
                }
                messages::Conversation::With(device)
            }
        };
        let filter = match filter {
            Filter::Everything => messages::Filter::All,
            Filter::Images => messages::Filter::Files(entry::FileKind::Image),
            Filter::Videos => messages::Filter::Files(entry::FileKind::Video),
            Filter::Pdfs => messages::Filter::Files(entry::FileKind::Pdf),
            Filter::OtherFiles => messages::Filter::Files(entry::FileKind::Other),
        };
        let limit = limit.clamp(1, 500);
        let mut found =
            self.store.page(self.me, conversation, filter, before, limit + 1).map_err(failed)?;
        let has_older = found.len() > limit as usize;
        if has_older {
            found.remove(0);
        }
        Ok(Page { messages: self.show(found)?, has_older })
    }

    pub fn search(&self, words: &str, limit: u32) -> Result<Vec<Message>> {
        self.show(self.store.search(self.me, words, limit.clamp(1, 500)).map_err(failed)?)
    }

    pub fn message(&self, id: EntryId) -> Result<Message> {
        self.views([id])?
            .pop()
            .ok_or_else(|| SelfEchoError::NotFound("That message is no longer here.".into()))
    }

    pub fn preview(&self, id: EntryId) -> Result<Vec<u8>> {
        let Some(message) = self.store.message(self.me, id).map_err(failed)? else {
            return Err(SelfEchoError::NotFound("That message is no longer here.".into()));
        };
        match message.content {
            messages::Content::File { file: SharedFile { image: Some(image), .. }, .. } => {
                Ok(image.preview)
            }
            messages::Content::File { file: SharedFile { video: Some(video), .. }, .. } => {
                Ok(video.poster)
            }
            _ => Err(SelfEchoError::NotFound("That message has no preview.".into())),
        }
    }

    /// The messages that still exist, in the order given.
    pub(super) fn views(&self, ids: impl IntoIterator<Item = EntryId>) -> Result<Vec<Message>> {
        let mut found = Vec::new();
        for id in ids {
            found.extend(self.store.message(self.me, id).map_err(failed)?);
        }
        self.show(found)
    }

    pub(super) fn offer_image_text(&self, messages: &[Message]) {
        for message in messages {
            if let Content::File { file } = &message.content {
                if !message.is_mine
                    && matches!(file.here, Here::Yes { .. })
                    && file
                        .image
                        .as_ref()
                        .is_some_and(|image| image.text.is_none() && image.markdown.is_none())
                {
                    self.events.send(Event::ImageReady { id: message.id.clone() });
                }
            }
        }
    }

    pub(super) fn changed(&self, ids: impl IntoIterator<Item = EntryId>) -> Result<()> {
        for messages in chunks(self.views(ids)?) {
            self.events.send(Event::Changed { messages });
        }
        Ok(())
    }

    pub(super) fn show(&self, messages: Vec<messages::Message>) -> Result<Vec<Message>> {
        let peers = self.peers()?;
        let mut behind = Vec::with_capacity(peers.len());
        for peer in &peers {
            let have = self.store.peer_have(*peer).map_err(failed)?;
            let mine = have.iter().find(|(author, _)| *author == self.me).map_or(0, |(_, n)| *n);
            behind.push((*peer, mine));
        }
        let mut names: HashMap<DeviceId, String> = HashMap::from([(self.me, self.name()?)]);
        let mut name_of = |id: DeviceId| -> Result<String> {
            if let std::collections::hash_map::Entry::Vacant(slot) = names.entry(id) {
                let name = self.store.device_name(id).map_err(failed)?;
                slot.insert(name.unwrap_or_else(|| "Unknown device".into()));
            }
            Ok(names[&id].clone())
        };
        let mut shown = Vec::with_capacity(messages.len());
        for message in messages {
            let from = message.id.author;
            let is_mine = from == self.me;
            let waiting_for = behind
                .iter()
                .filter(|(peer, has)| {
                    is_mine && *has < message.id.seq && message.to.is_none_or(|to| to == *peer)
                })
                .map(|(peer, _)| peer.to_string())
                .collect();
            shown.push(Message {
                id: message.id.to_string(),
                from: from.to_string(),
                from_name: name_of(from)?,
                to: match message.to {
                    Some(to) => Some(Recipient { id: to.to_string(), name: name_of(to)? }),
                    None => None,
                },
                is_mine,
                at_ms: message.at.ms() as i64,
                content: match message.content {
                    messages::Content::Text(text) => Content::Text { text },
                    messages::Content::File { file, text, markdown } => {
                        Content::File { file: self.card(file, text, markdown)? }
                    }
                },
                kept: message.kept,
                waiting_for,
            });
        }
        Ok(shown)
    }

    fn card(
        &self,
        file: SharedFile,
        text: Option<String>,
        markdown: Option<String>,
    ) -> Result<FileCard> {
        let holders = self.store.holders(file.hash).map_err(failed)?;
        let can_get = holders.iter().any(|peer| self.is_linked(*peer));
        Ok(FileCard {
            hash: file.hash.to_string(),
            size: file.size,
            kind: kind_out(file.kind()),
            here: self.here(&file)?,
            holders: holders.iter().map(ToString::to_string).collect(),
            can_get,
            // The sender's name can hold characters that disguise it.
            name: selfecho_folder::name::safe_name(&file.name),
            image: file.image.map(|image| ImageInfo {
                width: image.width,
                height: image.height,
                preview: image.preview,
                text,
                markdown,
            }),
            video: file.video.map(|video| VideoInfo {
                width: video.width,
                height: video.height,
                duration_ms: video.duration_ms,
                poster: video.poster,
            }),
        })
    }

    fn here(&self, file: &SharedFile) -> Result<Here> {
        let (local, path) = self.find(file.hash)?;
        if let Some(path) = path {
            return Ok(Here::Yes { path: path.to_string_lossy().into_owned() });
        }
        Ok(match (self.transfers.progress(file.hash), local.map(|l| l.state)) {
            (Some(Progress::Arriving(done)), _) => Here::Arriving { done },
            (Some(Progress::Waiting), _) => Here::Waiting,
            (None, Some(FileState::Removed { at_ms, .. })) => {
                Here::Removed { deletes_at_ms: (at_ms + RECOVERABLE_MS) as i64 }
            }
            (None, Some(FileState::Cleaned { at_ms })) => Here::Cleaned { at_ms: at_ms as i64 },
            (None, Some(FileState::Gone | FileState::Here)) => Here::Gone,
            (None, None) => Here::NotSaved,
        })
    }

    /// The record of this content, and where the file is if it is here. Nothing watches the
    /// folder, so this is also where selfEcho notices that a file went away or, on a disk that was
    /// unplugged, came back.
    fn find(&self, hash: FileHash) -> Result<(Option<LocalFile>, Option<PathBuf>)> {
        let read = || self.store.local_file(hash).map_err(failed);
        let Some(file) = read()? else { return Ok((None, None)) };
        let was_here = match file.state {
            FileState::Here => true,
            FileState::Gone => false,
            FileState::Removed { .. } | FileState::Cleaned { .. } => return Ok((Some(file), None)),
        };
        let path = self.path_of(&file);
        let found = match selfecho_folder::stat(&path) {
            Ok(found) => found,
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                return Ok((Some(file), None));
            }
        };
        let same = |stat: Stat| stat.size == file.size && stat.modified_ms == file.modified_ms;
        let now = match (was_here, found) {
            (true, Some(_)) => return Ok((Some(file), Some(path))),
            (false, Some(stat)) if same(stat) => FileState::Here,
            (true, None) => FileState::Gone,
            (false, _) => return Ok((Some(file), None)),
        };
        // Cleanup moves a file first and records it after, so a file that just went away may be
        // one that it is about to call removed. Its word counts, not this guess.
        if self.store.change_file_state(hash, &file.state, &now).map_err(failed)? {
            match now {
                FileState::Here => self.files_changed(&[hash], &[]),
                _ => self.files_changed(&[], &[hash]),
            }
            self.events.send(Event::Totals);
        }
        let file = read()?;
        let here = file.as_ref().is_some_and(|f| f.state == FileState::Here);
        let path = file.as_ref().filter(|_| here).map(|f| self.path_of(f));
        Ok((file, path))
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let mut devices = vec![Device {
            id: self.me.to_string(),
            name: self.name()?,
            platform: platform_out(self.platform),
            is_this: true,
            online: true,
            ip: self.state().own_ip.map(|ip| ip.to_string()),
            behind: 0,
            last_seen_ms: None,
        }];
        if self.has_left() {
            return Ok(devices);
        }
        let mut others = self.store.members().map_err(failed)?;
        others.retain(|member| member.info.id != self.me);
        others.sort_by_cached_key(|member| (member.info.name.to_lowercase(), member.info.id));
        for member in others {
            let live = self.state().links.get(&member.info.id).map(|link| link.address);
            let address = match (live, member.last_address) {
                (None, Some(last)) => Some(last.parse::<SocketAddr>().map_err(|e| {
                    failed(format!("Could not read the last IP of {}: {e}", member.info.name))
                })?),
                _ => live,
            };
            devices.push(Device {
                id: member.info.id.to_string(),
                name: member.info.name,
                platform: platform_out(member.info.platform),
                is_this: false,
                online: live.is_some(),
                ip: address.map(|a| a.ip().to_canonical().to_string()),
                behind: self.store.behind(self.me, member.info.id).map_err(failed)?,
                last_seen_ms: member.last_seen_ms.map(|ms| ms as i64),
            });
        }
        Ok(devices)
    }

    pub fn nearby(&self) -> Result<Vec<Nearby>> {
        let peers = self.peers()?;
        let mut nearby: Vec<Nearby> = self
            .state()
            .seen
            .values()
            .filter(|found| !peers.contains(&found.id))
            .map(|found| Nearby {
                id: found.id.to_string(),
                name: found.name.clone(),
                is_inviting: found.accepting,
            })
            .collect();
        nearby.sort_by_key(|n| (!n.is_inviting, n.name.to_lowercase(), n.id.clone()));
        Ok(nearby)
    }

    pub fn totals(&self) -> Result<Totals> {
        let counts = self.store.counts(self.me).map_err(failed)?;
        let removed = self.store.removed_files(self.me).map_err(failed)?;
        Ok(Totals {
            images: counts.images,
            videos: counts.videos,
            pdfs: counts.pdfs,
            other_files: counts.other_files,
            folder_bytes: self.store.folder_bytes().map_err(failed)?,
            removed_files: removed.len() as u32,
            removed_bytes: removed.iter().map(|(file, _)| file.size).sum(),
        })
    }
}
