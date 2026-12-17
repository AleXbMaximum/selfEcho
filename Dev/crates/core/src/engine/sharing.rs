//! What the user sends, keeps and puts back.

use super::{failed, Engine, Result};
use crate::api::{Event, FilePreview, Message, RemovedFile, SelfEchoError};
use selfecho_folder::{Folder, Stat};
use selfecho_model::{
    clock::now_ms,
    entry::{Body, SharedFile, SharedImage, SharedVideo, MAX_PREVIEW_BYTES, MAX_TEXT_BYTES},
    id::{DeviceId, EntryId, FileHash},
};
use selfecho_store::{
    files::{FileState, LocalFile, Origin, Place},
    messages::Content,
};
use std::{path::Path, sync::Arc};

impl Engine {
    pub fn send_text(&self, text: &str, to: Option<&str>) -> Result<Message> {
        let to = self.recipient(to)?;
        if text.trim().is_empty() {
            return Err(SelfEchoError::Invalid("There is nothing to send.".into()));
        }
        if text.len() > MAX_TEXT_BYTES {
            return Err(SelfEchoError::Invalid(
                "That text is too long for a message. Send it as a file instead.".into(),
            ));
        }
        self.share(&text_body(to, text.to_owned()))
    }

    pub fn send_file(
        &self,
        path: &str,
        preview: Option<FilePreview>,
        to: Option<&str>,
    ) -> Result<Message> {
        let to = self.recipient(to)?;
        let (image, video) = checked_preview(preview)?;
        let path = std::path::absolute(path).map_err(|e| SelfEchoError::Invalid(e.to_string()))?;
        let name = file_name(&path)?;
        if path.is_dir() {
            return Err(SelfEchoError::Invalid(format!(
                "“{name}” is a folder. Compress it first, then send the archive."
            )));
        }
        if selfecho_folder::stat(&path).map_err(failed)?.is_none() {
            return Err(SelfEchoError::NotFound(format!(
                "There is no file at {}.",
                path.display()
            )));
        }
        let (hash, stat) = selfecho_folder::hash::hash_file(&path).map_err(failed)?;
        let _round = self.cleaning_lock();
        let known = self.store.local_file(hash).map_err(failed)?;
        // A copy selfEcho already has stays the one it serves, so sending a received file on does
        // not turn it into one that cleanup must leave alone.
        if !known.is_some_and(|file| file.state == FileState::Here && self.still_there(&file)) {
            self.hold(hash, &path, Origin::Theirs, stat)?;
        }
        self.share(&file_body(to, SharedFile { hash, name, size: stat.size, image, video }))
    }

    pub fn send_data(
        &self,
        name: &str,
        bytes: &[u8],
        preview: Option<FilePreview>,
        to: Option<&str>,
    ) -> Result<Message> {
        let to = self.recipient(to)?;
        let (image, video) = checked_preview(preview)?;
        let hash = selfecho_folder::hash::hash_bytes(bytes);
        let _round = self.cleaning_lock();
        let known = self.store.local_file(hash).map_err(failed)?;
        if !known.is_some_and(|file| file.state == FileState::Here && self.still_there(&file)) {
            let folder = self.folder();
            let saved = folder.save(name, bytes).map_err(failed)?;
            self.hold(hash, &folder.root().join(saved.path), Origin::Ours, saved.stat)?;
        }
        self.share(&file_body(
            to,
            SharedFile {
                hash,
                name: selfecho_folder::name::safe_name(name),
                size: bytes.len() as u64,
                image,
                video,
            },
        ))
    }

    pub fn forward(&self, id: EntryId, to: Option<&str>) -> Result<Message> {
        let to = self.recipient(to)?;
        let _round = self.cleaning_lock();
        let message = self.store.message(self.me, id).map_err(failed)?;
        let message = message
            .ok_or_else(|| SelfEchoError::NotFound("That message is no longer here.".into()))?;
        let (file, text, markdown) = match message.content {
            Content::Text(text) => return self.share(&text_body(to, text)),
            Content::File { file, text, markdown } if file.image.is_some() => {
                (file, normalize_ocr(text.as_deref())?, normalize_ocr(markdown.as_deref())?)
            }
            Content::File { file, .. } => (file, None, None),
        };
        let written = self.write_all(|target| {
            let mut bodies = vec![file_body(to, file)];
            bodies.extend(text.map(|text| Body::ImageText { target, text }));
            bodies.extend(markdown.map(|markdown| Body::ImageMarkdown { target, markdown }));
            bodies
        })?;
        let sent = self
            .views(written.first().map(|entry| entry.id))?
            .pop()
            .ok_or_else(|| failed("the message just sent could not be read back"))?;
        self.events.send(Event::Added { messages: vec![sent.clone()] });
        Ok(sent)
    }

    /// The device a direct message may go to: a member other than this one.
    fn recipient(&self, to: Option<&str>) -> Result<Option<DeviceId>> {
        let Some(to) = to else { return Ok(None) };
        let not_known = || SelfEchoError::NotFound("That device is not in the group.".into());
        let id: DeviceId = to.parse().map_err(|_| not_known())?;
        if id == self.me {
            return Err(SelfEchoError::Invalid(
                "That is this device. Choose another one to send to.".into(),
            ));
        }
        if self.has_left() {
            return Err(SelfEchoError::Invalid(
                "This device was removed from the group. Add it again from one of the others."
                    .into(),
            ));
        }
        if self.is_peer(id) {
            return Ok(Some(id));
        }
        if self.store.removed_at(id).map_err(failed)?.is_some() {
            return Err(SelfEchoError::NotFound(
                "That device was removed from the group, so it gets no more messages.".into(),
            ));
        }
        Err(not_known())
    }

    /// Records a file that is here now, at this full path, and offers it to the other devices.
    pub(super) fn hold(
        &self,
        hash: FileHash,
        path: &Path,
        origin: Origin,
        stat: Stat,
    ) -> Result<()> {
        let before = self.store.local_file(hash).map_err(failed)?;
        {
            // Held until the record is written, because a change of folder rewrites every record.
            let folder = self.folder.read().expect("a thread panicked while changing the folder");
            let place = match path.strip_prefix(folder.root()) {
                Ok(relative) => Place::InFolder(relative.to_owned()),
                Err(_) => Place::Outside(path.to_owned()),
            };
            self.store
                .put_local_file(&LocalFile {
                    hash,
                    place,
                    origin,
                    state: FileState::Here,
                    size: stat.size,
                    modified_ms: stat.modified_ms,
                    stored_ms: now_ms(),
                })
                .map_err(failed)?;
        }
        // The same bytes are here again, and without its record nothing would delete that copy.
        if let Some(LocalFile { state: FileState::Removed { place, .. }, .. }) = before {
            self.delete_removed(&place)?;
        }
        self.files_changed(&[hash], &[]);
        self.events.send(Event::Totals);
        Ok(())
    }

    fn share(&self, body: &Body) -> Result<Message> {
        let entry = self.write(body)?;
        let message = self
            .views([entry.id])?
            .pop()
            .ok_or_else(|| failed("the message just sent could not be read back"))?;
        self.events.send(Event::Added { messages: vec![message.clone()] });
        Ok(message)
    }

    pub fn recall(self: &Arc<Self>, target: EntryId) -> Result<()> {
        if self.store.message(self.me, target).map_err(failed)?.is_none() {
            return Err(SelfEchoError::NotFound("That message is no longer here.".into()));
        }
        self.write(&Body::Recall(target))?;
        self.expired(vec![target.to_string()]);
        self.clean_recalls()
    }

    pub fn set_kept(&self, message: EntryId, keep: bool) -> Result<()> {
        if self.store.message(self.me, message).map_err(failed)?.is_none() {
            return Err(SelfEchoError::NotFound("That message has expired.".into()));
        }
        self.write(&Body::Keep { target: message, keep })?;
        self.changed([message])
    }

    pub fn set_image_ocr(
        &self,
        message: EntryId,
        text: Option<&str>,
        markdown: Option<&str>,
    ) -> Result<()> {
        let Some(existing) = self.store.message(self.me, message).map_err(failed)? else {
            return Err(SelfEchoError::NotFound("That message is no longer here.".into()));
        };
        let Content::File {
            file: SharedFile { image: Some(_), .. },
            text: stored,
            markdown: stored_markdown,
        } = existing.content
        else {
            return Err(SelfEchoError::Invalid(
                "Only image messages can store recognized text.".into(),
            ));
        };
        let text = normalize_ocr(text)?;
        let markdown = normalize_ocr(markdown)?;
        if text.is_none() && markdown.is_none() {
            return Err(SelfEchoError::Invalid("There is no recognized text to save.".into()));
        }
        let text = text.filter(|text| stored.as_ref() != Some(text));
        let markdown = markdown.filter(|markdown| stored_markdown.as_ref() != Some(markdown));
        let mut bodies = Vec::new();
        bodies.extend(text.map(|text| Body::ImageText { target: message, text }));
        bodies.extend(markdown.map(|markdown| Body::ImageMarkdown { target: message, markdown }));
        if bodies.is_empty() {
            return Ok(());
        }
        self.write_all(|_| bodies)?;
        self.changed([message])
    }

    pub fn removed_files(&self) -> Result<Vec<RemovedFile>> {
        self.store
            .removed_files(self.me)
            .map_err(failed)?
            .into_iter()
            .filter_map(|(file, name)| match file.state {
                FileState::Removed { at_ms, .. } => Some(Ok(RemovedFile {
                    hash: file.hash.to_string(),
                    name,
                    size: file.size,
                    deletes_at_ms: (at_ms + super::cleaning::RECOVERABLE_MS) as i64,
                })),
                _ => None,
            })
            .collect()
    }

    pub fn put_back(&self, hash: FileHash) -> Result<()> {
        // Cleanup could otherwise delete it for good while it is being put back.
        let _round = self.cleaning_lock();
        let gone = || SelfEchoError::NotFound("That file was already deleted for good.".into());
        let (file, name) = self
            .store
            .removed_files(self.me)
            .map_err(failed)?
            .into_iter()
            .find(|(file, _)| file.hash == hash)
            .ok_or_else(gone)?;
        let FileState::Removed { place, .. } = file.state else { return Err(gone()) };
        if selfecho_folder::stat(&place).map_err(failed)?.is_none() {
            self.store.set_file_state(hash, &FileState::Gone).map_err(failed)?;
            self.files_look_different(&[hash])?;
            return Err(gone());
        }
        let (folder, removed) =
            Folder::of_removed(&place).ok_or_else(|| failed("a wrong place"))?;
        let saved = folder.put_back(&removed, &name).map_err(failed)?;
        // Counts as stored today, or the next round would take it out again.
        self.hold(hash, &folder.root().join(saved.path), Origin::Ours, saved.stat)?;
        self.files_look_different(&[hash])
    }

    pub(super) fn still_there(&self, file: &LocalFile) -> bool {
        matches!(
            selfecho_folder::stat(&self.path_of(file)),
            Ok(Some(stat)) if stat.size == file.size && stat.modified_ms == file.modified_ms
        )
    }

    pub(super) fn shared_file(&self, hash: FileHash) -> Result<Option<SharedFile>> {
        let messages = self.store.messages_with(self.me, hash).map_err(failed)?;
        Ok(messages.into_iter().find_map(|message| match message.content {
            Content::File { file, .. } => Some(file),
            Content::Text(_) => None,
        }))
    }
}

fn file_name(path: &Path) -> Result<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| SelfEchoError::Invalid(format!("{} is not a file.", path.display())))
}

fn text_body(to: Option<DeviceId>, text: String) -> Body {
    match to {
        None => Body::Text(text),
        Some(to) => Body::DirectText { to, text },
    }
}

fn file_body(to: Option<DeviceId>, file: SharedFile) -> Body {
    match to {
        None => Body::File(file),
        Some(to) => Body::DirectFile { to, file },
    }
}

fn normalize_ocr(input: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = input else { return Ok(None) };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_TEXT_BYTES {
        return Err(SelfEchoError::Invalid(
            "The recognized text is too long to store with this image.".into(),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

fn checked_preview(
    preview: Option<FilePreview>,
) -> Result<(Option<SharedImage>, Option<SharedVideo>)> {
    let too_large = |what: &str| {
        Err(SelfEchoError::Invalid(format!("The preview of that {what} is too large.")))
    };
    Ok(match preview {
        None => (None, None),
        Some(FilePreview::Image(image)) if image.bytes.len() > MAX_PREVIEW_BYTES => {
            return too_large("image")
        }
        Some(FilePreview::Video(video)) if video.poster.len() > MAX_PREVIEW_BYTES => {
            return too_large("video")
        }
        Some(FilePreview::Image(image)) => (
            Some(SharedImage { width: image.width, height: image.height, preview: image.bytes }),
            None,
        ),
        Some(FilePreview::Video(video)) => (
            None,
            Some(SharedVideo {
                width: video.width,
                height: video.height,
                duration_ms: video.duration_ms,
                poster: video.poster,
            }),
        ),
    })
}
