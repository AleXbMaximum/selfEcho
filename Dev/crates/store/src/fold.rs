//! Folds an entry into the tables derived from the log.
//!
//! Entries reach a device in any order, so every rule here is a function of the set of entries
//! alone: state keeps the entry with the greatest (stamp, author, seq), and a message may arrive
//! after the state that refers to it.

use crate::{recalls, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use selfecho_model::{
    clock::Stamp,
    entry::{Body, DeviceInfo, FileKind, Platform, RawEntry, SharedFile},
    id::{DeviceId, EntryId},
};

pub(crate) fn platform_text(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "mac",
        Platform::Windows => "windows",
        Platform::Iphone => "iphone",
        Platform::Other => "other",
    }
}

pub(crate) fn kind_text(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Image => "image",
        FileKind::Video => "video",
        FileKind::Pdf => "pdf",
        FileKind::Other => "other",
    }
}

pub(crate) fn fold(tx: &Transaction<'_>, entry: &RawEntry, body: &Body) -> Result<()> {
    let (author, seq, at) = (entry.id.author.as_bytes(), entry.id.seq, entry.at.0);
    if let Some(subject) = subject(entry.id, body) {
        if arrives_too_late(tx, subject, body)? {
            tx.execute("DELETE FROM entries WHERE author=?1 AND seq=?2", params![author, seq])?;
            return Ok(());
        }
    }
    match body {
        Body::Recall(target) => recalls::withdraw(tx, *target)?,
        Body::Text(text) => insert_text(tx, entry, None, text)?,
        Body::DirectText { to, text } => insert_text(tx, entry, Some(*to), text)?,
        Body::File(file) => insert_file(tx, entry, None, file)?,
        Body::DirectFile { to, file } => insert_file(tx, entry, Some(*to), file)?,
        Body::ImageText { target, text } => {
            tx.execute(
                "INSERT INTO image_text (target_author, target_seq, text, stamp, from_author, from_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (target_author, target_seq) DO UPDATE SET
                     text = excluded.text, stamp = excluded.stamp,
                     from_author = excluded.from_author, from_seq = excluded.from_seq
                 WHERE (excluded.stamp, excluded.from_author, excluded.from_seq)
                     > (image_text.stamp, image_text.from_author, image_text.from_seq)",
                params![target.author.as_bytes(), target.seq, text, at, author, seq],
            )?;
            note_target(tx, entry, *target)?;
            reindex(tx, *target)?;
        }
        Body::ImageMarkdown { target, markdown } => {
            tx.execute(
                "INSERT INTO image_markdown (target_author, target_seq, markdown, stamp, from_author, from_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (target_author, target_seq) DO UPDATE SET
                     markdown = excluded.markdown, stamp = excluded.stamp,
                     from_author = excluded.from_author, from_seq = excluded.from_seq
                 WHERE (excluded.stamp, excluded.from_author, excluded.from_seq)
                     > (image_markdown.stamp, image_markdown.from_author, image_markdown.from_seq)",
                params![target.author.as_bytes(), target.seq, markdown, at, author, seq],
            )?;
            note_target(tx, entry, *target)?;
        }
        Body::Keep { target, keep } => {
            tx.execute(
                "INSERT INTO keeps (target_author, target_seq, keep, stamp, from_author, from_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (target_author, target_seq) DO UPDATE SET
                     keep = excluded.keep, stamp = excluded.stamp,
                     from_author = excluded.from_author, from_seq = excluded.from_seq
                 WHERE (excluded.stamp, excluded.from_author, excluded.from_seq)
                     > (keeps.stamp, keeps.from_author, keeps.from_seq)",
                params![target.author.as_bytes(), target.seq, keep, at, author, seq],
            )?;
            note_target(tx, entry, *target)?;
        }
        Body::DeviceAdded(DeviceInfo { id, name, platform }) => {
            tx.execute(
                "INSERT INTO device_added (device, stamp, from_author, from_seq, name, platform)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (device) DO UPDATE SET
                     stamp = excluded.stamp, from_author = excluded.from_author,
                     from_seq = excluded.from_seq, name = excluded.name,
                     platform = excluded.platform
                 WHERE (excluded.stamp, excluded.from_author, excluded.from_seq)
                     > (device_added.stamp, device_added.from_author, device_added.from_seq)",
                params![id.as_bytes(), at, author, seq, name, platform_text(*platform)],
            )?;
        }
        Body::DeviceNamed { id, name } => {
            tx.execute(
                "INSERT INTO device_named (device, stamp, from_author, from_seq, name)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (device) DO UPDATE SET
                     stamp = excluded.stamp, from_author = excluded.from_author,
                     from_seq = excluded.from_seq, name = excluded.name
                 WHERE (excluded.stamp, excluded.from_author, excluded.from_seq)
                     > (device_named.stamp, device_named.from_author, device_named.from_seq)",
                params![id.as_bytes(), at, author, seq, name],
            )?;
        }
        Body::DeviceRemoved(id) => {
            tx.execute(
                "INSERT INTO device_removed (device, stamp, from_author, from_seq)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (device) DO UPDATE SET
                     stamp = excluded.stamp, from_author = excluded.from_author,
                     from_seq = excluded.from_seq
                 WHERE (excluded.stamp, excluded.from_author, excluded.from_seq)
                     > (device_removed.stamp, device_removed.from_author, device_removed.from_seq)",
                params![id.as_bytes(), at, author, seq],
            )?;
        }
        Body::MessageDays(days) => {
            tx.execute(
                "INSERT INTO message_days (id, stamp, from_author, from_seq, days)
                 VALUES (1, ?1, ?2, ?3, ?4)
                 ON CONFLICT (id) DO UPDATE SET
                     stamp = excluded.stamp, from_author = excluded.from_author,
                     from_seq = excluded.from_seq, days = excluded.days
                 WHERE (excluded.stamp, excluded.from_author, excluded.from_seq)
                     > (message_days.stamp, message_days.from_author, message_days.from_seq)",
                params![at, author, seq, days],
            )?;
        }
    }
    Ok(())
}

/// The message an entry is, or the one it names.
fn subject(id: EntryId, body: &Body) -> Option<EntryId> {
    match body {
        Body::ImageText { target, .. }
        | Body::ImageMarkdown { target, .. }
        | Body::Keep { target, .. } => Some(*target),
        _ if body.is_message() => Some(id),
        _ => None,
    }
}

/// A recall written by another device can arrive before the message it withdraws, and image text
/// can arrive after its message expired. Either way the entry is not kept, so the log ends the
/// same in every arrival order.
fn arrives_too_late(tx: &Transaction<'_>, subject: EntryId, body: &Body) -> Result<bool> {
    if recalls::is_recalled(tx, subject)? {
        return Ok(true);
    }
    let image_text = matches!(body, Body::ImageText { .. } | Body::ImageMarkdown { .. });
    Ok(image_text && !message_exists(tx, subject)? && subject.seq <= have_of(tx, subject.author)?)
}

fn note_target(tx: &Transaction<'_>, entry: &RawEntry, target: EntryId) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO entry_targets (target_author, target_seq, author, seq, kind)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            target.author.as_bytes(),
            target.seq,
            entry.id.author.as_bytes(),
            entry.id.seq,
            entry.kind
        ],
    )?;
    Ok(())
}

/// Deletes the image text and Markdown of a message that is gone: the entries and their state.
pub(crate) fn drop_image_text(tx: &Transaction<'_>, target: EntryId) -> Result<()> {
    delete_naming(tx, target, "kind IN ('image-text', 'image-markdown')")?;
    let key = params![target.author.as_bytes(), target.seq];
    tx.execute("DELETE FROM image_text WHERE target_author = ?1 AND target_seq = ?2", key)?;
    tx.execute("DELETE FROM image_markdown WHERE target_author = ?1 AND target_seq = ?2", key)?;
    Ok(())
}

/// Deletes the keep marks of a recalled message: the entries and their state.
pub(crate) fn drop_keep_marks(tx: &Transaction<'_>, target: EntryId) -> Result<()> {
    delete_naming(tx, target, "kind = 'keep'")?;
    tx.execute(
        "DELETE FROM keeps WHERE target_author = ?1 AND target_seq = ?2",
        params![target.author.as_bytes(), target.seq],
    )?;
    Ok(())
}

/// `kinds` is a fixed condition on `entry_targets.kind`, never input.
fn delete_naming(tx: &Transaction<'_>, target: EntryId, kinds: &str) -> Result<()> {
    let key = params![target.author.as_bytes(), target.seq];
    tx.execute(
        &format!(
            "DELETE FROM entries WHERE (author, seq) IN (
                 SELECT author, seq FROM entry_targets
                 WHERE target_author = ?1 AND target_seq = ?2 AND {kinds})"
        ),
        key,
    )?;
    tx.execute(
        &format!(
            "DELETE FROM entry_targets WHERE target_author = ?1 AND target_seq = ?2 AND {kinds}"
        ),
        key,
    )?;
    Ok(())
}

/// Image text that arrived before its message, when the stretch `(after, upto]` of the message's
/// author turns out not to hold it: the message expired before it reached this device.
pub(crate) fn drop_image_text_of_holes(
    tx: &Transaction<'_>,
    author: DeviceId,
    after: u64,
    upto: u64,
) -> Result<()> {
    let holes = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT t.target_seq FROM entry_targets t
             WHERE t.target_author = ?1 AND t.target_seq > ?2 AND t.target_seq <= ?3
               AND t.kind IN ('image-text', 'image-markdown')
               AND NOT EXISTS (SELECT 1 FROM messages m
                               WHERE m.author = t.target_author AND m.seq = t.target_seq)",
        )?;
        let rows = stmt.query_map(params![author.as_bytes(), after, upto], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<u64>>>()?
    };
    for seq in holes {
        drop_image_text(tx, EntryId { author, seq })?;
    }
    Ok(())
}

fn message_exists(conn: &Connection, id: EntryId) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages WHERE author = ?1 AND seq = ?2)",
        params![id.author.as_bytes(), id.seq],
        |row| row.get(0),
    )?)
}

fn insert_text(
    tx: &Transaction<'_>,
    entry: &RawEntry,
    to: Option<DeviceId>,
    text: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO messages (author, seq, at, to_device, text) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            entry.id.author.as_bytes(),
            entry.id.seq,
            entry.at.0,
            to.as_ref().map(DeviceId::as_bytes),
            text
        ],
    )?;
    reindex(tx, entry.id)
}

fn insert_file(
    tx: &Transaction<'_>,
    entry: &RawEntry,
    to: Option<DeviceId>,
    file: &SharedFile,
) -> Result<()> {
    tx.execute(
        "INSERT INTO messages (author, seq, at, to_device, file_hash, file_name, file_size)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            entry.id.author.as_bytes(),
            entry.id.seq,
            entry.at.0,
            to.as_ref().map(DeviceId::as_bytes),
            file.hash.as_bytes(),
            file.name,
            file.size,
        ],
    )?;
    set_file_columns(tx, entry.id, file)?;
    reindex(tx, entry.id)
}

/// What a file message says beyond its content: its kind, and its image or video.
fn set_file_columns(tx: &Transaction<'_>, id: EntryId, file: &SharedFile) -> Result<()> {
    let (image, video) = (file.image.as_ref(), file.video.as_ref());
    tx.execute(
        "UPDATE messages SET file_kind = ?3,
             image_width = ?4, image_height = ?5, image_preview = ?6,
             video_width = ?7, video_height = ?8, video_ms = ?9, video_poster = ?10
         WHERE author = ?1 AND seq = ?2",
        params![
            id.author.as_bytes(),
            id.seq,
            kind_text(file.kind()),
            image.map(|i| i.width),
            image.map(|i| i.height),
            image.map(|i| i.preview.as_slice()),
            video.map(|v| v.width),
            video.map(|v| v.height),
            video.map(|v| v.duration_ms),
            video.map(|v| v.poster.as_slice()),
        ],
    )?;
    Ok(())
}

/// Rewrites the search row of a message from its text or file name and its image text. Does
/// nothing while the message has not arrived: it is indexed when it does.
fn reindex(tx: &Transaction<'_>, target: EntryId) -> Result<()> {
    let row: Option<(i64, String, Option<String>)> = tx
        .query_row(
            "SELECT m.id, COALESCE(m.text, m.file_name), i.text
             FROM messages m
             LEFT JOIN image_text i ON i.target_author = m.author AND i.target_seq = m.seq
             WHERE m.author = ?1 AND m.seq = ?2",
            params![target.author.as_bytes(), target.seq],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((id, first, image_text)) = row else {
        return Ok(());
    };
    let body = match image_text {
        Some(text) => format!("{first}\n{text}"),
        None => first,
    };
    tx.execute("DELETE FROM search WHERE rowid = ?1", [id])?;
    tx.execute("INSERT INTO search (rowid, body) VALUES (?1, ?2)", params![id, body])?;
    Ok(())
}

/// The newest stamp among entries that `body` overrides.
pub(crate) fn overridden_by(tx: &Transaction<'_>, body: &Body) -> Result<Option<Stamp>> {
    let newest: Option<u64> = match body {
        Body::Recall(_)
        | Body::Text(_)
        | Body::File(_)
        | Body::DirectText { .. }
        | Body::DirectFile { .. } => None,
        Body::ImageText { target, .. } => tx.query_row(
            "SELECT MAX(stamp) FROM image_text WHERE target_author = ?1 AND target_seq = ?2",
            params![target.author.as_bytes(), target.seq],
            |row| row.get(0),
        )?,
        Body::ImageMarkdown { target, .. } => tx.query_row(
            "SELECT MAX(stamp) FROM image_markdown WHERE target_author = ?1 AND target_seq = ?2",
            params![target.author.as_bytes(), target.seq],
            |row| row.get(0),
        )?,
        Body::Keep { target, .. } => tx.query_row(
            "SELECT MAX(stamp) FROM keeps WHERE target_author = ?1 AND target_seq = ?2",
            params![target.author.as_bytes(), target.seq],
            |row| row.get(0),
        )?,
        Body::DeviceAdded(DeviceInfo { id, .. })
        | Body::DeviceNamed { id, .. }
        | Body::DeviceRemoved(id) => tx.query_row(
            "SELECT MAX(stamp) FROM (
                 SELECT stamp FROM device_added WHERE device = ?1
                 UNION ALL SELECT stamp FROM device_named WHERE device = ?1
                 UNION ALL SELECT stamp FROM device_removed WHERE device = ?1)",
            [id.as_bytes()],
            |row| row.get(0),
        )?,
        Body::MessageDays(_) => {
            tx.query_row("SELECT MAX(stamp) FROM message_days", [], |row| row.get(0))?
        }
    };
    Ok(newest.map(Stamp))
}

pub(crate) fn have_of(tx: &Connection, author: DeviceId) -> Result<u64> {
    let have: Option<u64> = tx
        .query_row("SELECT upto FROM have WHERE author = ?1", [author.as_bytes()], |row| row.get(0))
        .optional()?;
    // An author this device has never heard from has given it nothing: zero is the fact, not a
    // stand-in for a failed read.
    Ok(have.unwrap_or(0))
}
