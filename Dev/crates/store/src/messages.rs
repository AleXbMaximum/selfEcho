//! Messages as the interface lists them: newest last, paged backwards.
//!
//! Every read is for one device, `me`, and finds only what it shows (`entry::shown_to`): a direct
//! message between two other devices is stored and passed on, and is not there for anything else.

use crate::{device_at, fold::kind_text, hash_at, Result, Store};
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension, Row};
use selfecho_model::{
    clock::Stamp,
    entry::{FileKind, SharedFile, SharedImage, SharedVideo},
    id::{DeviceId, EntryId, FileHash},
};

/// `entry::shown_to` for the message `m`, with `me` bound to `?1`.
pub(crate) const SHOWN: &str = "(m.to_device IS NULL OR m.to_device = ?1 OR m.author = ?1)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversation {
    /// Everything this device shows.
    All,
    /// The direct messages between this device and that one, both ways.
    With(DeviceId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Files(FileKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: EntryId,
    pub at: Stamp,
    /// The one device it was written for, or `None` for everyone.
    pub to: Option<DeviceId>,
    pub content: Content,
    pub kept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    File {
        file: SharedFile,
        /// Text read from the image, once a device has read it.
        text: Option<String>,
        /// Structured Markdown read from the image, once a device has read it.
        markdown: Option<String>,
    },
}

/// Files by kind, which add up to all files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub images: u64,
    pub videos: u64,
    pub pdfs: u64,
    pub other_files: u64,
}

const SELECT_MESSAGE: &str = "
    SELECT m.author, m.seq, m.at, m.text, m.file_hash, m.file_name, m.file_size,
           m.image_width, m.image_height, m.image_preview, i.text, COALESCE(k.keep, 0),
           m.to_device, m.video_width, m.video_height, m.video_ms, m.video_poster,
           im.markdown
    FROM messages m
    LEFT JOIN image_text i ON i.target_author = m.author AND i.target_seq = m.seq
    LEFT JOIN image_markdown im ON im.target_author = m.author AND im.target_seq = m.seq
    LEFT JOIN keeps k ON k.target_author = m.author AND k.target_seq = m.seq";

const NEWEST_FIRST: &str = "ORDER BY m.at DESC, m.author DESC, m.seq DESC";

fn message_row(row: &Row<'_>) -> rusqlite::Result<Message> {
    let id = EntryId { author: device_at(row, 0)?, seq: row.get(1)? };
    let content = match row.get::<_, Option<String>>(3)? {
        Some(text) => Content::Text(text),
        None => {
            let image = match row.get::<_, Option<u32>>(7)? {
                Some(width) => {
                    Some(SharedImage { width, height: row.get(8)?, preview: row.get(9)? })
                }
                None => None,
            };
            let video = match row.get::<_, Option<u32>>(13)? {
                Some(width) => Some(SharedVideo {
                    width,
                    height: row.get(14)?,
                    duration_ms: row.get(15)?,
                    poster: row.get(16)?,
                }),
                None => None,
            };
            Content::File {
                file: SharedFile {
                    hash: hash_at(row, 4)?,
                    name: row.get(5)?,
                    size: row.get(6)?,
                    image,
                    video,
                },
                text: row.get(10)?,
                markdown: row.get(17)?,
            }
        }
    };
    let to = match row.get::<_, Option<Vec<u8>>>(12)? {
        Some(_) => Some(device_at(row, 12)?),
        None => None,
    };
    Ok(Message { id, at: Stamp(row.get(2)?), to, content, kept: row.get(11)? })
}

fn collect(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Message>> {
    let mut stmt = conn.prepare(sql)?;
    let messages = stmt.query_map(params, message_row)?.collect::<rusqlite::Result<_>>()?;
    Ok(messages)
}

impl Store {
    /// Up to `limit` messages older than `before` (the newest ones when `None`), oldest first.
    /// Ordered by stamp, then by id so that every device shows the same order.
    ///
    /// When `before` has expired since the caller saw it, the page ends where the nearest earlier
    /// message of the same author stands: an author's stamps rise with its sequence, so that
    /// message is certainly older. Kept messages that sit between the two are skipped. When
    /// nothing of that author is left, the page is empty.
    pub fn page(
        &self,
        me: DeviceId,
        conversation: Conversation,
        filter: Filter,
        before: Option<EntryId>,
        limit: u32,
    ) -> Result<Vec<Message>> {
        let conn = self.lock();
        let mut args = vec![Value::Blob(me.as_bytes().to_vec())];
        let mut sql = match conversation {
            Conversation::All => format!("{SELECT_MESSAGE} WHERE {SHOWN}"),
            Conversation::With(peer) => {
                args.push(Value::Blob(peer.as_bytes().to_vec()));
                format!(
                    "{SELECT_MESSAGE} WHERE ((m.author = ?1 AND m.to_device = ?2)
                                          OR (m.author = ?2 AND m.to_device = ?1))"
                )
            }
        };
        if let Filter::Files(kind) = filter {
            args.push(Value::Text(kind_text(kind).to_owned()));
            sql.push_str(&format!(" AND m.file_kind = ?{}", args.len()));
        }
        if let Some(before) = before {
            let Some((at, author, seq)) = position(&conn, before)? else {
                return Ok(Vec::new());
            };
            let first = args.len() + 1;
            sql.push_str(&format!(
                " AND (m.at, m.author, m.seq) < (?{first}, ?{}, ?{})",
                first + 1,
                first + 2
            ));
            args.extend([
                Value::Integer(at as i64),
                Value::Blob(author.as_bytes().to_vec()),
                Value::Integer(seq as i64),
            ]);
        }
        args.push(Value::Integer(limit.into()));
        sql.push_str(&format!(" {NEWEST_FIRST} LIMIT ?{}", args.len()));
        let mut messages = collect(&conn, &sql, params_from_iter(args))?;
        messages.reverse();
        Ok(messages)
    }

    pub fn message(&self, me: DeviceId, id: EntryId) -> Result<Option<Message>> {
        let conn = self.lock();
        let sql = format!("{SELECT_MESSAGE} WHERE m.author = ?2 AND m.seq = ?3 AND {SHOWN}");
        let found = conn
            .query_row(&sql, params![me.as_bytes(), id.author.as_bytes(), id.seq], message_row)
            .optional()?;
        Ok(found)
    }

    /// `author`'s messages with `after < seq <= upto`, oldest first.
    pub fn messages_by(
        &self,
        me: DeviceId,
        author: DeviceId,
        after: u64,
        upto: u64,
    ) -> Result<Vec<Message>> {
        collect(
            &self.lock(),
            &format!(
                "{SELECT_MESSAGE} WHERE m.author = ?2 AND m.seq > ?3 AND m.seq <= ?4 AND {SHOWN}
                 ORDER BY m.seq"
            ),
            params![me.as_bytes(), author.as_bytes(), after, upto],
        )
    }

    /// Every message that carries this content, oldest first.
    pub fn messages_with(&self, me: DeviceId, hash: FileHash) -> Result<Vec<Message>> {
        collect(
            &self.lock(),
            &format!(
                "{SELECT_MESSAGE} WHERE m.file_hash = ?2 AND {SHOWN} ORDER BY m.at, m.author, m.seq"
            ),
            params![me.as_bytes(), hash.as_bytes()],
        )
    }

    /// Whether a message this device shows carries this content.
    pub fn has_shown_message_with(&self, me: DeviceId, hash: FileHash) -> Result<bool> {
        Ok(self.lock().query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM messages m WHERE m.file_hash = ?2 AND {SHOWN})"),
            params![me.as_bytes(), hash.as_bytes()],
            |row| row.get(0),
        )?)
    }

    /// Whether any stored message carries this content, also one between two other devices: while
    /// one does, they may fetch it from here.
    pub fn has_message_with(&self, hash: FileHash) -> Result<bool> {
        Ok(self.lock().query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE file_hash = ?1)",
            [hash.as_bytes()],
            |row| row.get(0),
        )?)
    }

    /// Messages whose text, file name or image text contains every word of `query`, newest first.
    /// Finds Chinese and any other substring, down to a single character. Words are separated by
    /// whitespace; ASCII letters match in either case; a query without words finds nothing.
    ///
    /// The trigram index answers words of three characters or more. Shorter words, which a
    /// trigram cannot represent, are checked with `instr` on the rows the index leaves. Input is
    /// only ever bound as a quoted phrase or a parameter, never read as FTS syntax.
    pub fn search(&self, me: DeviceId, query: &str, limit: u32) -> Result<Vec<Message>> {
        let (long, short): (Vec<&str>, Vec<&str>) =
            query.split_whitespace().partition(|word| word.chars().count() >= 3);
        if long.is_empty() && short.is_empty() {
            return Ok(Vec::new());
        }
        let mut sql = format!("{SELECT_MESSAGE} JOIN search ON search.rowid = m.id WHERE {SHOWN}");
        let mut args = vec![Value::Blob(me.as_bytes().to_vec())];
        if !long.is_empty() {
            let phrases: Vec<String> =
                long.iter().map(|word| format!("\"{}\"", word.replace('"', "\"\""))).collect();
            sql.push_str(" AND search MATCH ?");
            args.push(Value::Text(phrases.join(" AND ")));
        }
        for word in short {
            sql.push_str(" AND instr(lower(search.body), lower(?)) > 0");
            args.push(Value::Text(word.to_owned()));
        }
        sql.push_str(&format!(" {NEWEST_FIRST} LIMIT ?"));
        args.push(Value::Integer(limit.into()));
        collect(&self.lock(), &sql, params_from_iter(args))
    }

    pub fn counts(&self, me: DeviceId) -> Result<Counts> {
        Ok(self.lock().query_row(
            &format!(
                "SELECT COALESCE(SUM(m.file_kind = 'image'), 0), COALESCE(SUM(m.file_kind = 'video'), 0),
                        COALESCE(SUM(m.file_kind = 'pdf'), 0), COALESCE(SUM(m.file_kind = 'other'), 0)
                 FROM messages m WHERE m.file_kind IS NOT NULL AND {SHOWN}"
            ),
            [me.as_bytes()],
            |row| {
                Ok(Counts {
                    images: row.get(0)?,
                    videos: row.get(1)?,
                    pdfs: row.get(2)?,
                    other_files: row.get(3)?,
                })
            },
        )?)
    }

    /// How long the group keeps messages, if any device ever set it.
    pub fn message_days(&self) -> Result<Option<Option<u32>>> {
        Ok(self
            .lock()
            .query_row("SELECT days FROM message_days WHERE id = 1", [], |row| row.get(0))
            .optional()?)
    }
}

/// Where `id` sorts, as (stamp, author, seq) to compare with `<`: its own place, or for an
/// expired one the place just after its nearest earlier neighbour from the same author.
fn position(conn: &Connection, id: EntryId) -> Result<Option<(u64, DeviceId, u64)>> {
    let own: Option<u64> = conn
        .query_row(
            "SELECT at FROM messages WHERE author = ?1 AND seq = ?2",
            params![id.author.as_bytes(), id.seq],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(at) = own {
        return Ok(Some((at, id.author, id.seq)));
    }
    let earlier: Option<(u64, u64)> = conn
        .query_row(
            "SELECT at, seq FROM messages WHERE author = ?1 AND seq < ?2 ORDER BY seq DESC LIMIT 1",
            params![id.author.as_bytes(), id.seq],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(earlier.map(|(at, seq)| (at, id.author, seq + 1)))
}
