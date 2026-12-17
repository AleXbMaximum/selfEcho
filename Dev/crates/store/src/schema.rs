//! The tables, as one schema with no upgrade path while selfEcho is experimental.

use crate::Result;
use rusqlite::{Connection, TransactionBehavior};

/// Bumped on any change to the tables or to how entries fold, so that a database of an earlier
/// build is replaced instead of read wrongly. Never lowered: it stays above every database that
/// exists.
pub(crate) const VERSION: i64 = 6;

/// Row order everywhere state is folded: the stamp, then the entry id, which is the author before
/// the sequence number. SQLite compares row values left to right, blobs byte by byte, which is
/// how `EntryId` orders.
const SCHEMA: &str = "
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

-- to_device is NULL for a message to everyone. file_kind is NULL for text, otherwise what
-- `FileKind::of` says, so that a filter is an index range.
CREATE TABLE messages (
    id            INTEGER PRIMARY KEY,
    author        BLOB NOT NULL,
    seq           INTEGER NOT NULL,
    at            INTEGER NOT NULL,
    to_device     BLOB,
    text          TEXT,
    file_hash     BLOB,
    file_name     TEXT,
    file_size     INTEGER,
    file_kind     TEXT,
    image_width   INTEGER,
    image_height  INTEGER,
    image_preview BLOB,
    video_width   INTEGER,
    video_height  INTEGER,
    video_ms      INTEGER,
    video_poster  BLOB,
    UNIQUE (author, seq),
    CHECK ((text IS NOT NULL) <> (file_hash IS NOT NULL))
);
CREATE INDEX messages_order ON messages (at, author, seq);
CREATE INDEX messages_file ON messages (file_hash);
CREATE INDEX messages_kind ON messages (file_kind, at, author, seq);
CREATE INDEX messages_direct ON messages (to_device, author, at, seq);

-- rowid is messages.id; body is the text, or the file name and the text read from the image.
CREATE VIRTUAL TABLE search USING fts5(body, tokenize = 'trigram');

-- A recall that arrives before its message has no file_hash or to_device. pending marks content
-- this device still has to clean up.
CREATE TABLE recalls (
    author    BLOB NOT NULL,
    seq       INTEGER NOT NULL,
    file_hash BLOB,
    to_device BLOB,
    pending   INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
CREATE INDEX pending_recalls ON recalls (pending) WHERE pending = 1;
CREATE INDEX recalled_content ON recalls (file_hash) WHERE file_hash IS NOT NULL;

-- Every stored entry that names a message, so that a recall or an expiry finds what goes with the
-- message without reading the log.
CREATE TABLE entry_targets (
    target_author BLOB NOT NULL,
    target_seq    INTEGER NOT NULL,
    author        BLOB NOT NULL,
    seq           INTEGER NOT NULL,
    kind          TEXT NOT NULL,
    PRIMARY KEY (target_author, target_seq, author, seq)
) WITHOUT ROWID;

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

CREATE TABLE image_markdown (
    target_author BLOB NOT NULL,
    target_seq    INTEGER NOT NULL,
    markdown      TEXT NOT NULL,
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

/// The version of the tables, 0 for a database that has none yet.
pub(crate) fn version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

/// Creates the tables in a database that has none.
pub(crate) fn create_if_new(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if version(&tx)? == 0 {
        tx.execute_batch(SCHEMA)?;
        // PRAGMA takes no bound parameters; VERSION is a constant.
        tx.execute_batch(&format!("PRAGMA user_version = {VERSION}"))?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        messages::{Conversation, Filter},
        Store, StoreError,
    };
    use selfecho_model::{
        clock::Stamp,
        entry::Body,
        id::{DeviceId, EntryId},
    };

    #[test]
    fn a_database_of_another_build_is_replaced_or_refused() {
        let me = DeviceId([1; 32]);
        // Whether what it held is still there, or `None` when it is refused.
        for (label, written_by, kept) in [
            ("an earlier build", VERSION - 1, Some(false)),
            ("this build", VERSION, Some(true)),
            ("a later build", VERSION + 1, None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("selfecho.db");
            {
                let store = Store::open(&path).unwrap();
                store.set_setting("private-key", &vec![7u8; 32]).unwrap();
                store.append(me, Stamp(1), &Body::Text("hello".into())).unwrap();
            }
            Connection::open(&path)
                .unwrap()
                .pragma_update(None, "user_version", written_by)
                .unwrap();

            let opened = Store::open(&path);
            let Some(kept) = kept else {
                assert!(
                    matches!(opened, Err(StoreError::TooNew { found }) if found == written_by),
                    "{label}"
                );
                assert_eq!(version(&Connection::open(&path).unwrap()).unwrap(), written_by);
                continue;
            };
            let store = opened.unwrap();
            let key = store.setting::<Vec<u8>>("private-key").unwrap();
            assert_eq!(key.is_some(), kept, "{label}: the key");
            let shown = store.page(me, Conversation::All, Filter::All, None, 10).unwrap();
            assert_eq!(shown.len(), usize::from(kept), "{label}: the log");
            assert_eq!(store.replaced_older(), (!kept).then_some(written_by), "{label}: told");
            drop(store);
            let reopened = Store::open(&path).unwrap();
            assert_eq!(reopened.replaced_older(), None, "{label}: told once");
            let message = reopened.message(me, EntryId { author: me, seq: 1 }).unwrap();
            assert_eq!(message.is_some(), kept, "{label}: after reopening");
        }
    }
}
