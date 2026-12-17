//! Tables and their migrations.

use crate::{device_at, fold, Result, StoreError};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use selfecho_model::{
    clock::Stamp,
    entry::{Body, RawEntry},
    id::EntryId,
};

const VERSION: i64 = 4;

/// Row order everywhere state is folded: the stamp, then the entry id, which is the author before
/// the sequence number. SQLite compares row values left to right, blobs byte by byte, which is
/// how `EntryId` orders.
const SCHEMA_V1: &str = "
CREATE TABLE entries (
    author BLOB NOT NULL,
    seq    INTEGER NOT NULL,
    at     INTEGER NOT NULL,
    kind   TEXT NOT NULL,
    body   BLOB NOT NULL,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
CREATE INDEX entries_at ON entries (at);
CREATE INDEX entries_kind ON entries (kind);

-- One number per author. It can pass the last stored entry: expired messages leave holes.
CREATE TABLE have (
    author BLOB PRIMARY KEY,
    upto   INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE messages (
    id            INTEGER PRIMARY KEY,
    author        BLOB NOT NULL,
    seq           INTEGER NOT NULL,
    at            INTEGER NOT NULL,
    text          TEXT,
    file_hash     BLOB,
    file_name     TEXT,
    file_size     INTEGER,
    image_width   INTEGER,
    image_height  INTEGER,
    image_preview BLOB,
    UNIQUE (author, seq),
    CHECK ((text IS NOT NULL) <> (file_hash IS NOT NULL))
);
CREATE INDEX messages_order ON messages (at, author, seq);
CREATE INDEX messages_file ON messages (file_hash);

-- rowid is messages.id; body is the text, or the file name and the text read from the image.
CREATE VIRTUAL TABLE search USING fts5(body, tokenize = 'trigram');

-- State below is the newest entry per key; from_author and from_seq name that entry.
CREATE TABLE keeps (
    target_author BLOB NOT NULL,
    target_seq    INTEGER NOT NULL,
    keep          INTEGER NOT NULL,
    stamp         INTEGER NOT NULL,
    from_author   BLOB NOT NULL,
    from_seq      INTEGER NOT NULL,
    PRIMARY KEY (target_author, target_seq)
) WITHOUT ROWID;

CREATE TABLE image_text (
    target_author BLOB NOT NULL,
    target_seq    INTEGER NOT NULL,
    text          TEXT NOT NULL,
    stamp         INTEGER NOT NULL,
    from_author   BLOB NOT NULL,
    from_seq      INTEGER NOT NULL,
    PRIMARY KEY (target_author, target_seq)
) WITHOUT ROWID;

-- Added, named and removed are kept apart so that any arrival order folds to the same members.
CREATE TABLE device_added (
    device      BLOB PRIMARY KEY,
    stamp       INTEGER NOT NULL,
    from_author BLOB NOT NULL,
    from_seq    INTEGER NOT NULL,
    name        TEXT NOT NULL,
    platform    TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE device_named (
    device      BLOB PRIMARY KEY,
    stamp       INTEGER NOT NULL,
    from_author BLOB NOT NULL,
    from_seq    INTEGER NOT NULL,
    name        TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE device_removed (
    device      BLOB PRIMARY KEY,
    stamp       INTEGER NOT NULL,
    from_author BLOB NOT NULL,
    from_seq    INTEGER NOT NULL
) WITHOUT ROWID;

-- Every device that was ever added, under its newest name: a rename counts when it is newer than
-- the add, so one that arrived first still takes effect.
CREATE VIEW known_devices AS
SELECT a.device AS id,
       CASE WHEN n.device IS NOT NULL
             AND (n.stamp, n.from_author, n.from_seq) > (a.stamp, a.from_author, a.from_seq)
            THEN n.name ELSE a.name END AS name,
       a.platform AS platform,
       a.stamp AS added_stamp, a.from_author AS added_author, a.from_seq AS added_seq
FROM device_added a
LEFT JOIN device_named n ON n.device = a.device;

-- A device is in the group when it was added and no newer removal exists, so a rename never
-- brings a removed device back.
CREATE VIEW members AS
SELECT k.id, k.name, k.platform
FROM known_devices k
LEFT JOIN device_removed r ON r.device = k.id
WHERE r.device IS NULL
   OR (k.added_stamp, k.added_author, k.added_seq) > (r.stamp, r.from_author, r.from_seq);

CREATE TABLE message_days (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    stamp       INTEGER NOT NULL,
    from_author BLOB NOT NULL,
    from_seq    INTEGER NOT NULL,
    days        INTEGER
);

-- From here on: this device alone.
CREATE TABLE group_id (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    value BLOB NOT NULL
);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value BLOB NOT NULL
) WITHOUT ROWID;

-- Outlives membership: a device that is removed and added again keeps its address.
CREATE TABLE device_local (
    device       BLOB PRIMARY KEY,
    last_seen_ms INTEGER,
    last_address TEXT
) WITHOUT ROWID;

CREATE TABLE peer_have (
    peer   BLOB NOT NULL,
    author BLOB NOT NULL,
    upto   INTEGER NOT NULL,
    PRIMARY KEY (peer, author)
) WITHOUT ROWID;

CREATE TABLE peer_files (
    peer BLOB NOT NULL,
    hash BLOB NOT NULL,
    PRIMARY KEY (peer, hash)
) WITHOUT ROWID;
CREATE INDEX peer_files_hash ON peer_files (hash);

CREATE TABLE local_files (
    hash          BLOB PRIMARY KEY,
    in_folder     INTEGER NOT NULL,
    path          TEXT NOT NULL,
    origin        TEXT NOT NULL,
    state         TEXT NOT NULL,
    state_at      INTEGER,
    removed_place TEXT,
    size          INTEGER NOT NULL,
    modified_ms   INTEGER NOT NULL,
    stored_ms     INTEGER NOT NULL
) WITHOUT ROWID;
";

/// Direct messages, file kinds and videos. `to_device` is `NULL` for a message to everyone.
const SCHEMA_V2: &str = "
ALTER TABLE messages ADD COLUMN to_device BLOB;
-- NULL for text; otherwise what `FileKind::of` says, so that a filter is an index range.
ALTER TABLE messages ADD COLUMN file_kind TEXT;
ALTER TABLE messages ADD COLUMN video_width INTEGER;
ALTER TABLE messages ADD COLUMN video_height INTEGER;
ALTER TABLE messages ADD COLUMN video_ms INTEGER;
ALTER TABLE messages ADD COLUMN video_poster BLOB;
CREATE INDEX messages_kind ON messages (file_kind, at, author, seq);
CREATE INDEX messages_direct ON messages (to_device, author, at, seq);
";

/// A version that learns a new kind of entry must also fold the stored entries of that kind here:
/// until now they were kept unread. One that learns a new field of a known kind reads it from the
/// stored entries, which kept it.
pub(crate) fn migrate(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if found > VERSION {
        return Err(StoreError::TooNew { found });
    }
    if found < 1 {
        tx.execute_batch(SCHEMA_V1)?;
    }
    if found < 3 {
        tx.execute_batch(
            "CREATE TABLE recalls (
                author BLOB NOT NULL, seq INTEGER NOT NULL, file_hash BLOB, to_device BLOB,
                pending INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (author, seq)
             ) WITHOUT ROWID;
             CREATE INDEX pending_recalls ON recalls (pending) WHERE pending = 1;
             CREATE INDEX recalled_content ON recalls (file_hash) WHERE file_hash IS NOT NULL;",
        )?;
    }
    if found < 2 {
        tx.execute_batch(SCHEMA_V2)?;
        refold_files(&tx)?;
        fold_unread(&tx, &["direct-text", "direct-file"])?;
    }
    if found < 3 {
        fold_unread(&tx, &["recall"])?;
    }
    if found < 4 {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS image_markdown (
                target_author BLOB NOT NULL,
                target_seq    INTEGER NOT NULL,
                markdown      TEXT NOT NULL,
                stamp         INTEGER NOT NULL,
                from_author   BLOB NOT NULL,
                from_seq      INTEGER NOT NULL,
                PRIMARY KEY (target_author, target_seq)
             ) WITHOUT ROWID;",
        )?;
        fold_unread(&tx, &["image-markdown"])?;
    }
    // PRAGMA takes no bound parameters; VERSION is a constant.
    tx.execute_batch(&format!("PRAGMA user_version = {VERSION}"))?;
    tx.commit()?;
    Ok(())
}

/// Gives the file messages folded before version 2 their kind and video info.
fn refold_files(tx: &Transaction<'_>) -> Result<()> {
    let files = stored_entries(
        tx,
        "SELECT e.author, e.seq, e.at, e.kind, e.body FROM messages m
         JOIN entries e ON e.author = m.author AND e.seq = m.seq
         WHERE m.file_hash IS NOT NULL",
        params![],
    )?;
    for entry in files {
        let Some(Body::File(file)) = entry.decode()? else {
            return Err(StoreError::Inconsistent(format!(
                "the file message {} is stored as an entry of kind {:?}",
                entry.id, entry.kind
            )));
        };
        fold::set_file_columns(tx, entry.id, &file)?;
    }
    Ok(())
}

fn fold_unread(tx: &Transaction<'_>, kinds: &[&str]) -> Result<()> {
    for kind in kinds {
        let unread = stored_entries(
            tx,
            "SELECT author, seq, at, kind, body FROM entries WHERE kind = ?1 ORDER BY author, seq",
            params![kind],
        )?;
        for entry in unread {
            if let Some(body) = entry.decode()? {
                fold::fold(tx, &entry, &body)?;
            }
        }
    }
    Ok(())
}

fn stored_entries(
    tx: &Transaction<'_>,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<RawEntry>> {
    let mut stmt = tx.prepare(sql)?;
    let entries = stmt
        .query_map(params, |row| {
            Ok(RawEntry {
                id: EntryId { author: device_at(row, 0)?, seq: row.get(1)? },
                at: Stamp(row.get(2)?),
                kind: row.get(3)?,
                body: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(entries)
}
