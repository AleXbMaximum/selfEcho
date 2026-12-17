use selfecho_model::{
    clock::Stamp,
    entry::{
        shown_to, Batch, Body, DeviceInfo, FileKind, Platform, RawEntry, SharedFile, SharedImage,
        SharedVideo,
    },
    id::{DeviceId, EntryId, FileHash, GroupId},
};
use selfecho_store::{
    files::{FileState, LocalFile, Origin, Place},
    log::Applied,
    messages::{Content, Conversation, Counts, Filter, Message},
    Store, StoreError,
};
use std::path::PathBuf;
use tempfile::TempDir;

fn dev(n: u8) -> DeviceId {
    DeviceId([n; 32])
}

/// The device reading, in tests where every message is for everyone.
const ME: DeviceId = DeviceId([0; 32]);

fn eid(n: u8, seq: u64) -> EntryId {
    EntryId { author: dev(n), seq }
}

fn open() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("selfecho.db")).unwrap();
    (dir, store)
}

fn text(s: &str) -> Body {
    Body::Text(s.into())
}

fn image_file(hash: u8, name: &str) -> Body {
    Body::File(SharedFile {
        hash: FileHash([hash; 32]),
        name: name.into(),
        size: 1000 + u64::from(hash),
        image: Some(SharedImage { width: 4, height: 3, preview: vec![1, 2, 3] }),
        video: None,
    })
}

fn plain_file(hash: u8, name: &str) -> Body {
    Body::File(shared(hash, name))
}

fn shared(hash: u8, name: &str) -> SharedFile {
    SharedFile { hash: FileHash([hash; 32]), name: name.into(), size: 7, image: None, video: None }
}

fn info(id: u8, name: &str) -> DeviceInfo {
    DeviceInfo { id: dev(id), name: name.into(), platform: Platform::Mac }
}

/// One entry as the first and only one of its own author, so that entries can arrive in any order.
fn lone(author: u8, stamp: u64, body: &Body) -> Batch {
    let entry = RawEntry::new(eid(author, 1), Stamp(stamp), body);
    Batch { author: dev(author), after: 0, upto: 1, entries: vec![entry] }
}

fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut all = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);
        for mut tail in permutations(&rest) {
            tail.insert(0, first.clone());
            all.push(tail);
        }
    }
    all
}

/// Every message in order, with its content and marks, plus the folded group state.
fn snapshot(store: &Store) -> String {
    let mut out = String::new();
    for m in store.page(ME, Conversation::All, Filter::All, None, 1000).unwrap() {
        out += &format!("{m:?}\n");
    }
    let members: Vec<_> =
        store.members().unwrap().into_iter().map(|m| (m.info.id, m.info.name)).collect();
    out +=
        &format!("{members:?}\n{:?}\n{:?}", store.message_days().unwrap(), store.have().unwrap());
    out
}

fn deliver(store: &Store, batches: &[Batch]) {
    for batch in batches {
        assert!(matches!(store.apply(batch).unwrap(), Applied::New(_)));
    }
}

fn member_names(store: &Store) -> Vec<(u8, String)> {
    store.members().unwrap().into_iter().map(|m| (m.info.id.0[0], m.info.name)).collect()
}

fn ids(messages: &[Message]) -> Vec<u64> {
    messages.iter().map(|m| m.id.seq).collect()
}

#[test]
fn state_folds_to_the_same_result_in_every_arrival_order() {
    let d = 9;
    let named = |name: &str| Body::DeviceNamed { id: dev(d), name: name.into() };
    let added = |name: &str| Body::DeviceAdded(info(d, name));
    let removed = Body::DeviceRemoved(dev(d));
    type Case = (&'static str, Vec<Batch>, Vec<(u8, String)>);
    let cases: Vec<Case> = vec![
        (
            "a rename that arrives before the device was added still applies",
            vec![lone(1, 10, &added("PC")), lone(2, 20, &named("Lab"))],
            vec![(d, "Lab".into())],
        ),
        (
            "a removal beats an older add",
            vec![lone(1, 10, &added("PC")), lone(2, 20, &removed)],
            vec![],
        ),
        (
            "a newer add beats a removal",
            vec![lone(1, 20, &added("PC")), lone(2, 10, &removed)],
            vec![(d, "PC".into())],
        ),
        (
            "a rename never brings a removed device back",
            vec![lone(1, 10, &added("PC")), lone(2, 20, &removed), lone(3, 30, &named("Lab"))],
            vec![],
        ),
        (
            "equal stamps are settled by the larger entry id",
            vec![
                lone(1, 10, &added("PC")),
                lone(2, 20, &named("low")),
                lone(3, 20, &named("high")),
            ],
            vec![(d, "high".into())],
        ),
        (
            "an add newer than the removal and the rename wins",
            vec![
                lone(1, 10, &added("PC")),
                lone(2, 15, &removed),
                lone(3, 20, &named("Lab")),
                lone(4, 30, &added("Fresh")),
            ],
            vec![(d, "Fresh".into())],
        ),
        (
            "a founder that adds itself is a member like any other",
            vec![lone(d, 1, &added("Founder"))],
            vec![(d, "Founder".into())],
        ),
    ];
    for (label, batches, expected) in cases {
        let mut reference = None;
        for order in permutations(&batches) {
            let (_dir, store) = open();
            deliver(&store, &order);
            assert_eq!(member_names(&store), expected, "{label}");
            let snap = snapshot(&store);
            assert_eq!(*reference.get_or_insert(snap.clone()), snap, "{label}");
        }
    }
}

#[test]
fn marks_text_and_group_settings_fold_the_same_in_shuffled_orders() {
    let target = eid(1, 1);
    let message = Batch {
        author: dev(1),
        after: 0,
        upto: 1,
        entries: vec![RawEntry::new(target, Stamp(1), &image_file(5, "scan.png"))],
    };
    let batches = vec![
        message,
        lone(2, 3, &Body::Keep { target, keep: true }),
        lone(3, 4, &Body::Keep { target, keep: false }),
        lone(4, 5, &Body::Keep { target, keep: true }),
        lone(5, 6, &Body::ImageText { target, text: "old words".into() }),
        lone(6, 8, &Body::ImageText { target, text: "newest words".into() }),
        lone(7, 8, &Body::ImageText { target, text: "tie loser".into() }),
        lone(8, 9, &Body::MessageDays(Some(30))),
        lone(9, 10, &Body::MessageDays(None)),
        lone(10, 7, &Body::MessageDays(Some(7))),
        lone(11, 2, &text("another")),
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut reference = None;
    for _ in 0..200 {
        let mut order = batches.clone();
        for i in (1..order.len()).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            order.swap(i, (seed >> 33) as usize % (i + 1));
        }
        let (_dir, store) = open();
        deliver(&store, &order);
        let found = store.message(ME, target).unwrap().unwrap();
        assert!(found.kept);
        assert!(matches!(&found.content, Content::File { text: Some(t), .. } if t == "tie loser"));
        assert_eq!(store.message_days().unwrap(), Some(None));
        assert_eq!(store.search(ME, "tie loser", 10).unwrap().len(), 1);
        assert!(store.search(ME, "newest", 10).unwrap().is_empty());
        let snap = snapshot(&store);
        assert_eq!(*reference.get_or_insert(snap.clone()), snap);
    }
}

fn source_with(author: u8, count: u64) -> (TempDir, Store) {
    let (dir, store) = open();
    for i in 1..=count {
        store.append(dev(author), Stamp(i), &text(&format!("message {i}"))).unwrap();
    }
    (dir, store)
}

#[test]
fn gaps_overlaps_holes_and_malformed_batches() {
    let (_source_dir, source) = source_with(1, 5);
    let (_dir, store) = open();
    let all = source.batch_after(dev(1), 0, usize::MAX).unwrap().unwrap();
    let slice = |after: u64, upto: u64| Batch {
        author: dev(1),
        after,
        upto,
        entries: all
            .entries
            .iter()
            .filter(|e| e.id.seq > after && e.id.seq <= upto)
            .cloned()
            .collect(),
    };

    assert_eq!(store.apply(&slice(2, 3)).unwrap(), Applied::Gap { have: 0 });
    assert!(store.have().unwrap().is_empty());
    assert!(store.page(ME, Conversation::All, Filter::All, None, 10).unwrap().is_empty());

    let Applied::New(first) = store.apply(&slice(0, 3)).unwrap() else { panic!("a gap") };
    assert_eq!(first.len(), 3);
    let Applied::New(overlap) = store.apply(&slice(1, 4)).unwrap() else { panic!("a gap") };
    assert_eq!(overlap.iter().map(|e| e.id.seq).collect::<Vec<_>>(), [4]);
    let Applied::New(again) = store.apply(&slice(0, 4)).unwrap() else { panic!("a gap") };
    assert!(again.is_empty());

    let hole = Batch { author: dev(1), after: 4, upto: 9, entries: vec![] };
    assert_eq!(store.apply(&hole).unwrap(), Applied::New(vec![]));
    assert_eq!(store.have().unwrap(), [(dev(1), 9)]);
    assert_eq!(store.apply(&slice(0, 2)).unwrap(), Applied::New(vec![]));
    assert_eq!(store.have().unwrap(), [(dev(1), 9)], "have never goes down");

    let entry = |author: u8, seq: u64| RawEntry::new(eid(author, seq), Stamp(1), &text("x"));
    let batch = |after: u64, upto: u64, entries: Vec<RawEntry>| Batch {
        author: dev(2),
        after,
        upto,
        entries,
    };
    let malformed = [
        ("another author's entry", batch(9, 12, vec![entry(2, 10), entry(3, 11)])),
        ("not rising", batch(0, 5, vec![entry(2, 3), entry(2, 2)])),
        ("repeated", batch(0, 5, vec![entry(2, 2), entry(2, 2)])),
        ("not after `after`", batch(3, 5, vec![entry(2, 3)])),
        ("beyond `upto`", batch(0, 2, vec![entry(2, 1), entry(2, 3)])),
        ("upto before after", batch(4, 2, vec![])),
    ];
    for (label, bad) in malformed {
        assert!(matches!(store.apply(&bad), Err(StoreError::BadBatch { .. })), "{label}");
        assert_eq!(store.have().unwrap(), [(dev(1), 9)], "{label}");
    }

    let broken = RawEntry { id: eid(2, 2), at: Stamp(1), kind: "file".into(), body: vec![0xc1] };
    let bad = batch(0, 2, vec![entry(2, 1), broken]);
    assert!(matches!(store.apply(&bad), Err(StoreError::BadBody(_))));
    assert_eq!(store.have().unwrap(), [(dev(1), 9)]);
    assert_eq!(
        store.page(ME, Conversation::All, Filter::All, None, 10).unwrap().len(),
        4,
        "the good entry was not kept"
    );

    let unknown = RawEntry { id: eid(2, 1), at: Stamp(1), kind: "poll".into(), body: vec![0xc1] };
    let unknown_batch = batch(0, 1, vec![unknown.clone()]);
    assert_eq!(store.apply(&unknown_batch).unwrap(), Applied::New(vec![unknown.clone()]));
    assert_eq!(store.batch_after(dev(2), 0, usize::MAX).unwrap().unwrap().entries, [unknown]);
    assert_eq!(store.page(ME, Conversation::All, Filter::All, None, 10).unwrap().len(), 4);
}

fn sync_into(from: &Store, to: &Store, max_bytes: usize) {
    for (author, _) in from.have().unwrap() {
        loop {
            let after =
                to.have().unwrap().iter().find(|(a, _)| *a == author).map_or(0, |(_, n)| *n);
            let Some(batch) = from.batch_after(author, after, max_bytes).unwrap() else {
                break;
            };
            assert!(batch.upto > after, "every batch makes progress");
            assert!(matches!(to.apply(&batch).unwrap(), Applied::New(_)));
        }
    }
}

#[test]
fn batches_cut_by_size_and_thinned_by_expiry_rebuild_an_equal_store() {
    for max_bytes in [1, 150, 400, 1000, usize::MAX] {
        let (_dir, source) = source_with(1, 30);
        for i in 1..=6 {
            source.append(dev(2), Stamp(1000 + i), &text(&format!("late {i}"))).unwrap();
        }
        source.append(dev(2), Stamp(1100), &Body::DeviceAdded(info(3, "Phone"))).unwrap();
        source.append(dev(1), Stamp(5), &Body::Keep { target: eid(1, 7), keep: true }).unwrap();
        // Author 1's whole message tail expires, apart from the kept message.
        let gone = source.expire_messages(ME, Stamp(500)).unwrap();
        assert_eq!(gone.len(), 29);
        let tail = source.batch_after(dev(1), 30, usize::MAX).unwrap().unwrap();
        assert_eq!(tail.entries.len(), 1, "only the keep entry follows");

        let (_mirror_dir, mirror) = open();
        sync_into(&source, &mirror, max_bytes);
        assert_eq!(snapshot(&source), snapshot(&mirror), "max_bytes {max_bytes}");
        for author in [dev(1), dev(2)] {
            assert_eq!(
                source.batch_after(author, 0, usize::MAX).unwrap(),
                mirror.batch_after(author, 0, usize::MAX).unwrap(),
                "max_bytes {max_bytes}"
            );
        }
    }
}

#[test]
fn a_batch_names_the_stretch_it_covers() {
    let (_dir, source) = source_with(1, 10);
    let one = source.batch_after(dev(1), 0, 1).unwrap().unwrap();
    assert_eq!((one.after, one.upto, one.entries.len()), (0, 1, 1), "at least one entry");
    let part = source.batch_after(dev(1), 2, 250).unwrap().unwrap();
    assert_eq!(part.upto, part.entries.last().unwrap().id.seq);
    assert!(part.upto < 10);
    let rest = source.batch_after(dev(1), 2, usize::MAX).unwrap().unwrap();
    assert_eq!((rest.after, rest.upto, rest.entries.len()), (2, 10, 8));
    assert!(source.batch_after(dev(1), 10, 100).unwrap().is_none());
    assert!(source.batch_after(dev(1), 11, 100).unwrap().is_none());
    assert!(source.batch_after(dev(7), 0, 100).unwrap().is_none());

    source.expire_messages(ME, Stamp(100)).unwrap();
    let empty = source.batch_after(dev(1), 4, 100).unwrap().unwrap();
    assert_eq!((empty.after, empty.upto, empty.entries.len()), (4, 10, 0));
    assert_eq!(source.have().unwrap(), [(dev(1), 10)]);
}

#[test]
fn expiry_spares_kept_messages_and_all_state() {
    let (_dir, store) = open();
    let me = dev(1);
    // The keep reaches this device before the message it protects.
    store.append(me, Stamp(1), &Body::Keep { target: eid(1, 2), keep: true }).unwrap();
    store.append(me, Stamp(2), &text("kept for good")).unwrap();
    let doomed = store.append(me, Stamp(3), &image_file(8, "doomed.png")).unwrap();
    let words = Body::ImageText { target: doomed.id, text: "words in doomed".into() };
    store.append(me, Stamp(4), &words).unwrap();
    store.append(me, Stamp(5), &image_file(9, "kept.png")).unwrap();
    let kept_words = Body::ImageText { target: eid(1, 5), text: "words in kept".into() };
    store.append(me, Stamp(6), &kept_words).unwrap();
    store.append(me, Stamp(7), &Body::Keep { target: eid(1, 5), keep: true }).unwrap();
    store.append(me, Stamp(8), &Body::DeviceAdded(info(4, "Phone"))).unwrap();
    store.append(me, Stamp(9), &Body::MessageDays(Some(30))).unwrap();
    store.append(me, Stamp(10), &text("recent")).unwrap();
    // Text for a message this device has not got yet must survive the sweep; a second text for
    // the doomed one goes with it.
    store.apply(&lone(5, 3, &Body::ImageText { target: eid(6, 1), text: "early".into() })).unwrap();
    store.apply(&lone(7, 3, &Body::ImageText { target: doomed.id, text: "rival".into() })).unwrap();

    let before = store.have().unwrap();
    let gone = store.expire_messages(ME, Stamp(10)).unwrap();
    assert_eq!(gone, [doomed.id]);
    assert_eq!(store.have().unwrap(), before);

    let left = store.page(ME, Conversation::All, Filter::All, None, 10).unwrap();
    assert_eq!(ids(&left), [2, 5, 10]);
    assert!(store.message(ME, doomed.id).unwrap().is_none());
    assert_eq!(member_names(&store), [(4, "Phone".to_string())]);
    assert_eq!(store.message_days().unwrap(), Some(Some(30)));
    assert!(store.search(ME, "doomed", 10).unwrap().is_empty());
    assert!(store.search(ME, "words in doomed", 10).unwrap().is_empty());
    assert_eq!(store.search(ME, "words in kept", 10).unwrap().len(), 1);

    let kinds = |author: u8| -> Vec<String> {
        store.batch_after(dev(author), 0, usize::MAX).unwrap().map_or(vec![], |b| {
            b.entries.iter().map(|e| format!("{}:{}", e.id.seq, e.kind)).collect()
        })
    };
    assert_eq!(
        kinds(1),
        [
            "1:keep",
            "2:text",
            "5:file",
            "6:image-text",
            "7:keep",
            "8:device-added",
            "9:message-days",
            "10:text"
        ]
    );
    assert_eq!(kinds(5), ["1:image-text"]);
    assert!(kinds(7).is_empty());
    assert_eq!(store.have().unwrap().len(), 3);
    assert!(
        store.expire_messages(ME, Stamp(10)).unwrap().is_empty(),
        "a second pass finds nothing"
    );
}

#[test]
fn search_finds_chinese_at_any_length_and_ignores_syntax() {
    let (_dir, store) = open();
    let me = dev(1);
    let bodies = [
        text("混凝土强度测试"),
        text("深度 5 mm"),
        text("Depth (mm) Report"),
        plain_file(1, "图纸.pdf"),
        image_file(2, "IMG_0042.PNG"),
        text("a \"quoted\" OR NEAR(x) * - ^ : AND"),
    ];
    for (i, body) in bodies.iter().enumerate() {
        store.append(me, Stamp(i as u64 + 1), body).unwrap();
    }
    let image = eid(1, 5);
    let read = Body::ImageText { target: image, text: "超声波 Ultrasound Probe".into() };
    store.append(me, Stamp(10), &read).unwrap();

    let cases: [(&str, &[u64]); 24] = [
        ("强", &[1]),
        ("度", &[2, 1]),
        ("深度", &[2]),
        ("图纸", &[4]),
        ("混凝土", &[1]),
        ("混凝土强度测试", &[1]),
        ("混凝土 强度", &[1]),
        ("混凝土 度 测", &[1]),
        ("深度 mm", &[2]),
        ("depth", &[3]),
        ("DEPTH", &[3]),
        ("dEpTh (MM)", &[3]),
        ("mm", &[3, 2]),
        ("img_0042", &[5]),
        ("png", &[5]),
        ("超声", &[5]),
        ("probe ultra", &[5]),
        ("探", &[]),
        ("混凝土 深度", &[]),
        ("\"", &[6]),
        ("\"quoted\"", &[6]),
        ("OR NEAR(x)", &[6]),
        ("* - ^ :", &[6]),
        ("   ", &[]),
    ];
    for (query, expected) in cases {
        assert_eq!(ids(&store.search(ME, query, 50).unwrap()), expected, "{query:?}");
    }
    let hostile = [
        "a\" OR \"b",
        "x*",
        "NOT",
        "\"\"\"",
        "col:val",
        "(((",
        "a AND OR b",
        "'; DROP TABLE messages; --",
        "NEAR(a b, 2)",
    ];
    for query in hostile {
        store.search(ME, query, 50).unwrap_or_else(|e| panic!("{query:?}: {e}"));
    }
    assert_eq!(store.search(ME, "度", 1).unwrap().len(), 1);
    assert_eq!(
        store.page(ME, Conversation::All, Filter::All, None, 50).unwrap().len(),
        6,
        "searching changes nothing"
    );

    let revised = Body::ImageText { target: image, text: "revised".into() };
    store.append(me, Stamp(11), &revised).unwrap();
    assert!(store.search(ME, "超声", 10).unwrap().is_empty());
    assert_eq!(ids(&store.search(ME, "revised", 10).unwrap()), [5]);
}

#[test]
fn paging_filters_and_counts() {
    let (_dir, store) = open();
    let bodies = [
        text("t1"),
        image_file(1, "a.png"),
        plain_file(2, "b.zip"),
        text("t4"),
        image_file(3, "c.png"),
    ];
    // Two authors with interleaved stamps, one pair tied.
    for (i, body) in bodies.iter().enumerate() {
        let author = if i % 2 == 0 { 1 } else { 2 };
        store.append(dev(author), Stamp([5, 1, 3, 3, 9][i]), body).unwrap();
    }
    let order = |page: Vec<Message>| -> Vec<(u8, u64)> {
        page.iter().map(|m| (m.id.author.0[0], m.id.seq)).collect()
    };
    let all = order(store.page(ME, Conversation::All, Filter::All, None, 10).unwrap());
    assert_eq!(all, [(2, 1), (1, 2), (2, 2), (1, 1), (1, 3)]);
    let newest = store.page(ME, Conversation::All, Filter::All, None, 2).unwrap();
    assert_eq!(order(newest.clone()), [(1, 1), (1, 3)]);
    assert_eq!(
        order(store.page(ME, Conversation::All, Filter::All, Some(newest[0].id), 2).unwrap()),
        [(1, 2), (2, 2)]
    );
    assert!(store.page(ME, Conversation::All, Filter::All, Some(eid(2, 1)), 5).unwrap().is_empty());
    assert_eq!(
        order(store.page(ME, Conversation::All, Filter::Files(FileKind::Image), None, 10).unwrap()),
        [(2, 1), (1, 3)]
    );
    assert_eq!(
        order(store.page(ME, Conversation::All, Filter::Files(FileKind::Other), None, 10).unwrap()),
        [(1, 2)]
    );
    assert!(store.page(ME, Conversation::All, Filter::All, None, 0).unwrap().is_empty());
    assert_eq!(store.counts(ME).unwrap(), Counts { images: 2, videos: 0, pdfs: 0, other_files: 1 });
    assert_eq!(store.messages_with(ME, FileHash([3; 32])).unwrap().len(), 1);
    assert!(store
        .page(ME, Conversation::All, Filter::All, Some(eid(9, 9)), 10)
        .unwrap()
        .is_empty());
}

#[test]
fn each_file_kind_has_its_filter_and_count() {
    let (_dir, store) = open();
    let video = SharedVideo { width: 1920, height: 1080, duration_ms: 4_000, poster: vec![7] };
    let bodies = [
        text("not a file"),
        image_file(1, "photo.mov"),
        plain_file(2, "IMG_0001.MOV"),
        Body::File(SharedFile { video: Some(video.clone()), ..shared(3, "screen recording") }),
        plain_file(4, "Fig 2.PDF"),
        plain_file(5, "sweep.mat"),
        plain_file(6, "notes.pdf.zip"),
    ];
    for (i, body) in bodies.iter().enumerate() {
        store.append(dev(1), Stamp(i as u64 + 1), body).unwrap();
    }
    let cases = [
        (FileKind::Image, vec![2]),
        (FileKind::Video, vec![3, 4]),
        (FileKind::Pdf, vec![5]),
        (FileKind::Other, vec![6, 7]),
    ];
    for (kind, expected) in cases {
        let page = store.page(ME, Conversation::All, Filter::Files(kind), None, 10).unwrap();
        assert_eq!(ids(&page), expected, "{kind:?}");
        for message in &page {
            let Content::File { file, .. } = &message.content else { panic!("{kind:?}") };
            assert_eq!(file.kind(), kind, "the store sorts by the model's rule");
        }
    }
    let before =
        store.page(ME, Conversation::All, Filter::Files(FileKind::Video), Some(eid(1, 4)), 9);
    assert_eq!(ids(&before.unwrap()), [3], "paging stays within the kind");
    assert_eq!(store.counts(ME).unwrap(), Counts { images: 1, videos: 2, pdfs: 1, other_files: 2 });
    let Content::File { file, .. } = store.message(ME, eid(1, 4)).unwrap().unwrap().content else {
        panic!("a file")
    };
    assert_eq!(file.video, Some(video), "video info is read back whole");
}

#[test]
fn a_direct_message_is_kept_by_everyone_and_shown_to_two() {
    let (_dir, store) = open();
    let (a, b, c, d) = (dev(1), dev(2), dev(3), dev(4));
    let direct_text = |to, text: &str| Body::DirectText { to, text: text.into() };
    store.append(a, Stamp(1), &text("hello everyone")).unwrap();
    store.append(a, Stamp(2), &direct_text(b, "hello b only")).unwrap();
    store.append(a, Stamp(3), &Body::DirectFile { to: c, file: shared(3, "hello c.pdf") }).unwrap();
    store.apply(&lone(2, 4, &Body::DirectFile { to: a, file: shared(4, "hello a.mov") })).unwrap();
    let written = [(a, 1, None), (a, 2, Some(b)), (a, 3, Some(c)), (b, 1, Some(a))];

    struct Case {
        label: &'static str,
        viewer: DeviceId,
        all: Vec<(u8, u64)>,
        with: Vec<(DeviceId, Vec<(u8, u64)>)>,
        /// Content of the files it shows, newest first.
        files: Vec<u8>,
    }
    let cases = [
        Case {
            label: "their author",
            viewer: a,
            all: vec![(1, 1), (1, 2), (1, 3), (2, 1)],
            with: vec![(b, vec![(1, 2), (2, 1)]), (c, vec![(1, 3)]), (d, vec![])],
            files: vec![4, 3],
        },
        Case {
            label: "a recipient",
            viewer: b,
            all: vec![(1, 1), (1, 2), (2, 1)],
            with: vec![(a, vec![(1, 2), (2, 1)]), (c, vec![])],
            files: vec![4],
        },
        Case {
            label: "a device between the others",
            viewer: c,
            all: vec![(1, 1), (1, 3)],
            with: vec![(a, vec![(1, 3)]), (b, vec![])],
            files: vec![3],
        },
        Case {
            label: "a device none was for",
            viewer: d,
            all: vec![(1, 1)],
            with: vec![(a, vec![]), (b, vec![])],
            files: vec![],
        },
    ];
    let order = |page: Vec<Message>| -> Vec<(u8, u64)> {
        page.iter().map(|m| (m.id.author.0[0], m.id.seq)).collect()
    };
    for Case { label, viewer, all, with, files } in cases {
        let page = store.page(viewer, Conversation::All, Filter::All, None, 10).unwrap();
        assert_eq!(order(page), all, "{label}");
        for (peer, expected) in with {
            let page = store.page(viewer, Conversation::With(peer), Filter::All, None, 10).unwrap();
            assert_eq!(order(page), expected, "{label} with {}", peer.0[0]);
        }
        for (author, seq, to) in written {
            let shown = shown_to(author, to, viewer);
            let found = store.message(viewer, EntryId { author, seq }).unwrap();
            assert_eq!(found.map(|m| m.to), shown.then_some(to), "{label}: {seq} of {author:?}");
        }
        assert_eq!(order(store.search(viewer, "hello", 10).unwrap()).len(), all.len(), "{label}");
        let counts = store.counts(viewer).unwrap();
        assert_eq!(counts.pdfs + counts.videos, files.len() as u64, "{label}: counts");
        let never: Vec<u8> =
            store.never_received(viewer, 0).unwrap().iter().map(|(hash, _)| hash.0[0]).collect();
        assert_eq!(never, files, "{label}: what it fetches");
        let with_content = store.messages_with(viewer, FileHash([3; 32])).unwrap();
        assert_eq!(with_content.len(), usize::from(files.contains(&3)), "{label}: by content");
    }

    let relayed = store.batch_after(a, 0, 1 << 20).unwrap().unwrap();
    let kinds: Vec<_> = relayed.entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["text", "direct-text", "direct-file"], "everything is passed on");
    let expired = store.expire_messages(c, Stamp(10)).unwrap();
    assert_eq!(expired, [eid(1, 1), eid(1, 3)], "only what it showed is reported");
    assert!(store.page(a, Conversation::All, Filter::All, None, 10).unwrap().is_empty());
}

#[test]
fn paging_from_an_expired_message_continues_below_its_older_neighbour() {
    let (_dir, store) = open();
    for (i, stamp) in [1u64, 2, 3, 20, 21].into_iter().enumerate() {
        store.append(dev(1), Stamp(stamp), &text(&format!("m{i}"))).unwrap();
    }
    store.apply(&lone(2, 10, &text("between"))).unwrap();
    store.append(dev(1), Stamp(30), &Body::Keep { target: eid(1, 1), keep: true }).unwrap();
    let gone = store.expire_messages(ME, Stamp(15)).unwrap();
    assert_eq!(gone, [eid(1, 2), eid(1, 3), eid(2, 1)]);
    for expired in [eid(1, 2), eid(1, 3)] {
        assert_eq!(
            ids(&store.page(ME, Conversation::All, Filter::All, Some(expired), 10).unwrap()),
            [1]
        );
    }
    assert_eq!(
        ids(&store.page(ME, Conversation::All, Filter::All, Some(eid(1, 4)), 10).unwrap()),
        [1]
    );
}

#[test]
fn messages_by_an_author_in_a_range() {
    let (_dir, store) = source_with(1, 6);
    assert_eq!(ids(&store.messages_by(ME, dev(1), 2, 4).unwrap()), [3, 4]);
    assert_eq!(ids(&store.messages_by(ME, dev(1), 0, 100).unwrap()), [1, 2, 3, 4, 5, 6]);
    assert!(store.messages_by(ME, dev(1), 6, 100).unwrap().is_empty());
    assert!(store.messages_by(ME, dev(2), 0, 100).unwrap().is_empty());
}

#[test]
fn reopening_keeps_everything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selfecho.db");
    let group = GroupId([3; 16]);
    let (before, have) = {
        let store = Store::open(&path).unwrap();
        store.append(dev(1), Stamp(5), &text("hello 世界")).unwrap();
        store.append(dev(1), Stamp(6), &image_file(4, "x.png")).unwrap();
        store.append(dev(1), Stamp(7), &Body::DeviceAdded(info(2, "Mac"))).unwrap();
        store.append(dev(1), Stamp(8), &Body::MessageDays(Some(90))).unwrap();
        store.set_group(group).unwrap();
        store.set_setting("folder", &"/Users/x/selfEcho".to_string()).unwrap();
        store.saw(dev(2), 42, Some("10.0.0.2:5000")).unwrap();
        store.peer_has(dev(2), &vec![(dev(1), 2)]).unwrap();
        store.change_peer_files(dev(2), &[FileHash([4; 32])], &[]).unwrap();
        store.put_local_file(&local(4, Origin::Ours)).unwrap();
        (snapshot(&store), store.have().unwrap())
    };
    let store = Store::open(&path).unwrap();
    assert_eq!(snapshot(&store), before);
    assert_eq!(store.have().unwrap(), have);
    assert_eq!(store.search(ME, "世界", 5).unwrap().len(), 1);
    assert_eq!(store.group().unwrap(), Some(group));
    assert_eq!(store.setting::<String>("folder").unwrap().as_deref(), Some("/Users/x/selfEcho"));
    let member = &store.members().unwrap()[0];
    assert_eq!(
        (member.last_seen_ms, member.last_address.as_deref()),
        (Some(42), Some("10.0.0.2:5000"))
    );
    assert_eq!(store.peer_have(dev(2)).unwrap(), [(dev(1), 2)]);
    assert_eq!(store.holders(FileHash([4; 32])).unwrap(), [dev(2)]);
    assert_eq!(store.local_file(FileHash([4; 32])).unwrap(), Some(local(4, Origin::Ours)));
    assert_eq!(store.newest().unwrap(), Stamp(8));
    let next = store.append(dev(1), Stamp(9), &text("more")).unwrap();
    assert_eq!(next.id.seq, 5);
}

/// A database of the first version kept direct messages unread and never had video columns.
#[test]
fn a_database_of_the_first_version_learns_direct_messages_and_videos() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selfecho.db");
    let video = SharedVideo { width: 640, height: 360, duration_ms: 1_500, poster: vec![9] };
    {
        let store = Store::open(&path).unwrap();
        store.append(dev(1), Stamp(1), &plain_file(1, "Fig 2.pdf")).unwrap();
        let clip = SharedFile { video: Some(video.clone()), ..shared(2, "clip") };
        store.append(dev(1), Stamp(2), &Body::File(clip)).unwrap();
        store
            .append(dev(1), Stamp(3), &Body::DirectText { to: ME, text: "just us".into() })
            .unwrap();
    }
    let first = rusqlite::Connection::open(&path).unwrap();
    first
        .execute_batch(
            "DELETE FROM search WHERE rowid IN (SELECT id FROM messages WHERE to_device IS NOT NULL);
             DELETE FROM messages WHERE to_device IS NOT NULL;
             DROP INDEX messages_kind; DROP INDEX messages_direct;
             ALTER TABLE messages DROP COLUMN to_device; ALTER TABLE messages DROP COLUMN file_kind;
             ALTER TABLE messages DROP COLUMN video_width; ALTER TABLE messages DROP COLUMN video_height;
             ALTER TABLE messages DROP COLUMN video_ms; ALTER TABLE messages DROP COLUMN video_poster;
             DROP TABLE recalls;
             PRAGMA user_version = 1;",
        )
        .unwrap();
    drop(first);

    let store = Store::open(&path).unwrap();
    let all = store.page(ME, Conversation::All, Filter::All, None, 10).unwrap();
    assert_eq!(ids(&all), [1, 2, 3]);
    assert_eq!(all[2].to, Some(ME));
    assert_eq!(store.search(ME, "just us", 5).unwrap().len(), 1);
    let videos = store.page(ME, Conversation::All, Filter::Files(FileKind::Video), None, 10);
    let videos = videos.unwrap();
    let Content::File { file, .. } = &videos[0].content else { panic!("a file") };
    assert_eq!(file.video, Some(video));
    assert_eq!(store.counts(ME).unwrap(), Counts { images: 0, videos: 1, pdfs: 1, other_files: 0 });
}

#[test]
fn a_database_from_a_newer_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selfecho.db");
    drop(Store::open(&path).unwrap());
    rusqlite::Connection::open(&path).unwrap().pragma_update(None, "user_version", 99).unwrap();
    assert!(matches!(Store::open(&path), Err(StoreError::TooNew { found: 99 })));
}

#[cfg(unix)]
#[test]
fn the_database_and_its_journal_are_private_to_the_owner() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selfecho.db");
    let store = Store::open(&path).unwrap();
    store.append(dev(1), Stamp(1), &text("secret")).unwrap();
    assert_eq!(mode(&path), 0o600);
    for suffix in ["-wal", "-shm"] {
        let side = dir.path().join(format!("selfecho.db{suffix}"));
        assert_eq!(mode(&side), 0o600, "{suffix}");
    }
    drop(store);

    let loose = dir.path().join("loose.db");
    std::fs::write(&loose, b"").unwrap();
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o644)).unwrap();
    Store::open(&loose).unwrap();
    assert_eq!(mode(&loose), 0o600);
}

fn local(n: u8, origin: Origin) -> LocalFile {
    LocalFile {
        hash: FileHash([n; 32]),
        place: Place::InFolder(PathBuf::from(format!("sub/file{n}.bin"))),
        origin,
        state: FileState::Here,
        size: 10,
        modified_ms: 20,
        stored_ms: 30 + u64::from(n),
    }
}

#[test]
fn local_files_round_trip_and_feed_cleanup() {
    let (_dir, store) = open();
    let me = dev(1);
    store.append(me, Stamp::from_ms(1_000), &plain_file(1, "one.bin")).unwrap();
    store.append(me, Stamp::from_ms(2_000), &plain_file(2, "two.bin")).unwrap();
    store.append(me, Stamp::from_ms(3_000), &plain_file(3, "three.bin")).unwrap();
    store.append(me, Stamp::from_ms(3_500), &plain_file(3, "three-again.bin")).unwrap();
    store.append(me, Stamp::from_ms(4_000), &Body::Keep { target: eid(1, 2), keep: true }).unwrap();

    assert_eq!(store.never_received(ME, 0).unwrap().len(), 3);
    assert_eq!(
        store.never_received(ME, 2_000).unwrap(),
        [(FileHash([3; 32]), 7), (FileHash([2; 32]), 7)]
    );
    assert!(store.never_received(ME, 5_000).unwrap().is_empty());
    assert_eq!(store.folder_bytes().unwrap(), 0);

    for (n, origin) in [(1, Origin::Ours), (2, Origin::Ours), (3, Origin::Theirs)] {
        store.put_local_file(&local(n, origin)).unwrap();
    }
    assert!(store.never_received(ME, 0).unwrap().is_empty());
    assert_eq!(store.held().unwrap().len(), 3);
    assert_eq!(store.folder_bytes().unwrap(), 20, "only Ours, Here and in the folder");
    let stored = store.stored_files(ME).unwrap();
    let marks: Vec<_> = stored.iter().map(|s| (s.file.hash.0[0], s.kept)).collect();
    assert_eq!(marks, [(1, false), (2, true)]);

    let removed = FileState::Removed { at_ms: 99, place: PathBuf::from("/trash/one.bin") };
    store.set_file_state(FileHash([1; 32]), &removed).unwrap();
    store.set_file_state(FileHash([2; 32]), &FileState::Cleaned { at_ms: 50 }).unwrap();
    store.set_file_state(FileHash([3; 32]), &FileState::Gone).unwrap();
    assert!(store.held().unwrap().is_empty());
    assert!(store.stored_files(ME).unwrap().is_empty());
    assert_eq!(store.folder_bytes().unwrap(), 0);
    let back = store.removed_files(ME).unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!((back[0].0.state.clone(), back[0].1.as_str()), (removed, "one.bin"));
    let cleaned = store.local_file(FileHash([2; 32])).unwrap().unwrap();
    assert_eq!(cleaned.state, FileState::Cleaned { at_ms: 50 });
    assert!(matches!(
        store.set_file_state(FileHash([9; 32]), &FileState::Gone),
        Err(StoreError::NoSuchFile(_))
    ));

    store.set_file_state(FileHash([1; 32]), &FileState::Here).unwrap();
    let outside =
        LocalFile { place: Place::Outside("/elsewhere/x".into()), ..local(7, Origin::Theirs) };
    store.put_local_file(&outside).unwrap();
    store.detach_folder(std::path::Path::new("/root/selfEcho")).unwrap();
    let moved = store.local_file(FileHash([1; 32])).unwrap().unwrap();
    assert_eq!(moved.place, Place::Outside("/root/selfEcho/sub/file1.bin".into()));
    assert_eq!(store.local_file(FileHash([7; 32])).unwrap().unwrap(), outside);
    assert!(store.stored_files(ME).unwrap().is_empty());
    assert_eq!(store.folder_bytes().unwrap(), 0);
}

#[test]
fn a_removed_file_keeps_a_name_after_every_message_about_it_expired() {
    let (_dir, store) = open();
    store.append(dev(1), Stamp(1), &plain_file(1, "report.pdf")).unwrap();
    store.put_local_file(&local(1, Origin::Ours)).unwrap();
    let place = PathBuf::from("/trash/2026/abc-1234");
    let removed = FileState::Removed { at_ms: 5, place: place.clone() };
    store.set_file_state(FileHash([1; 32]), &removed).unwrap();
    assert_eq!(store.removed_files(ME).unwrap()[0].1, "report.pdf");
    store.expire_messages(ME, Stamp(10)).unwrap();
    assert!(store.message(ME, eid(1, 1)).unwrap().is_none());
    assert_eq!(store.removed_files(ME).unwrap()[0].1, "file1.bin");
}

#[test]
fn peers_are_known_by_what_they_have() {
    let (_dir, store) = open();
    let (me, peer) = (dev(1), dev(2));
    store.append(me, Stamp(1), &text("a")).unwrap();
    store.append(me, Stamp(2), &Body::DeviceAdded(info(2, "Mac"))).unwrap();
    store.append(me, Stamp(3), &image_file(1, "b.png")).unwrap();
    store.apply(&lone(3, 4, &text("from three"))).unwrap();
    assert_eq!(store.behind(me, peer).unwrap(), 3, "state entries are not counted");

    store.peer_has(peer, &vec![(me, 1)]).unwrap();
    assert_eq!(store.behind(me, peer).unwrap(), 2);
    store.peer_has(peer, &vec![(me, 0), (dev(3), 1)]).unwrap();
    assert_eq!(store.peer_have(peer).unwrap(), [(me, 1), (dev(3), 1)], "never lowered");
    assert_eq!(store.behind(me, peer).unwrap(), 1);

    let (a, b, c) = (FileHash([1; 32]), FileHash([2; 32]), FileHash([3; 32]));
    store.set_peer_files(peer, &[a, b]).unwrap();
    store.set_peer_files(dev(8), &[a]).unwrap();
    assert_eq!(store.holders(a).unwrap(), [peer], "only members hold files");
    store.change_peer_files(peer, &[c, c], &[a]).unwrap();
    assert!(store.holders(a).unwrap().is_empty());
    assert_eq!(store.holders(c).unwrap(), [peer]);
    let mut changed = store.set_peer_files(peer, &[a, c]).unwrap();
    changed.sort();
    assert_eq!(changed, [a, b], "c was there before and after");
    assert_eq!(store.missing_from(me, peer, 9).unwrap(), [a], "no message needs c");
    store.set_peer_files(peer, &[]).unwrap();
    assert!(store.holders(b).unwrap().is_empty());

    let to_three = Body::DirectText { to: dev(3), text: "not for the peer".into() };
    store.append(me, Stamp(5), &to_three).unwrap();
    assert_eq!(store.behind(me, peer).unwrap(), 1, "a peer is not behind on what it never shows");
    assert_eq!(store.undelivered(me).unwrap(), 1, "only members count, and dev(3) is none");
    store
        .append(me, Stamp(6), &Body::DirectText { to: peer, text: "for the peer".into() })
        .unwrap();
    assert_eq!(store.behind(me, peer).unwrap(), 2);
    assert_eq!(store.undelivered(me).unwrap(), 2);
    store.peer_has(peer, &vec![(me, 6)]).unwrap();
    assert_eq!(store.undelivered(me).unwrap(), 0);

    assert!(store.is_member(peer).unwrap());
    store.append(me, Stamp(9), &Body::DeviceRemoved(peer)).unwrap();
    assert!(!store.is_member(peer).unwrap());
    assert_eq!(store.added_at(peer).unwrap(), Some(Stamp(2)));
    assert_eq!(store.removed_at(peer).unwrap(), Some(Stamp(9)));
    assert_eq!(store.removed_at(me).unwrap(), None);
    store.saw(peer, 5, Some("1.2.3.4:5")).unwrap();
    store.saw(peer, 6, None).unwrap();
    store.append(me, Stamp(10), &Body::DeviceAdded(info(2, "Mac"))).unwrap();
    let member = &store.members().unwrap()[0];
    assert_eq!((member.last_seen_ms, member.last_address.as_deref()), (Some(6), Some("1.2.3.4:5")));
}

#[test]
fn a_device_keeps_its_name_after_it_leaves_the_group() {
    let (_dir, store) = open();
    let me = dev(1);
    assert_eq!(store.device_name(dev(2)).unwrap(), None);
    store.append(me, Stamp(1), &Body::DeviceAdded(info(1, "Founder"))).unwrap();
    assert!(store.is_member(me).unwrap(), "the founder adds itself like any device");
    store.append(me, Stamp(2), &Body::DeviceAdded(info(2, "Mac"))).unwrap();
    store.append(me, Stamp(3), &Body::DeviceNamed { id: dev(2), name: "Lab".into() }).unwrap();
    store.append(me, Stamp(4), &Body::DeviceRemoved(dev(2))).unwrap();
    assert!(!store.is_member(dev(2)).unwrap());
    assert_eq!(store.device_name(dev(2)).unwrap().as_deref(), Some("Lab"));
    assert_eq!(store.device_name(me).unwrap().as_deref(), Some("Founder"));
    store.apply(&lone(5, 6, &Body::DeviceNamed { id: dev(6), name: "Solo".into() })).unwrap();
    assert_eq!(store.device_name(dev(6)).unwrap().as_deref(), Some("Solo"));
    assert!(!store.is_member(dev(6)).unwrap(), "a name alone does not add a device");
}

#[test]
fn settings_round_trip_and_a_wrong_type_is_an_error() {
    let (_dir, store) = open();
    assert_eq!(store.setting::<Vec<u32>>("sizes").unwrap(), None);
    store.set_setting("sizes", &vec![1u32, 2]).unwrap();
    store.set_setting("sizes", &vec![3u32]).unwrap();
    assert_eq!(store.setting::<Vec<u32>>("sizes").unwrap(), Some(vec![3]));
    assert!(matches!(store.setting::<String>("sizes"), Err(StoreError::BadSetting { .. })));
}

#[test]
fn a_device_with_a_fast_clock_can_still_be_overruled() {
    let (_dir, store) = open();
    let (me, fast) = (dev(1), dev(2));
    let days_ahead = Stamp(1_000_000);
    let entries = [
        (1, Body::DeviceAdded(info(2, "PC"))),
        (2, Body::DeviceNamed { id: fast, name: "Lab PC".into() }),
        (3, Body::Keep { target: eid(1, 1), keep: true }),
        (4, Body::MessageDays(Some(1))),
    ];
    store.append(me, Stamp(5), &text("a")).unwrap();
    for (seq, body) in &entries {
        let entry = RawEntry::new(EntryId { author: fast, seq: *seq }, days_ahead, body);
        let batch = Batch { author: fast, after: seq - 1, upto: *seq, entries: vec![entry] };
        store.apply(&batch).unwrap();
    }

    store.append(me, Stamp(6), &Body::MessageDays(None)).unwrap();
    assert_eq!(store.message_days().unwrap(), Some(None));
    store.append(me, Stamp(7), &Body::Keep { target: eid(1, 1), keep: false }).unwrap();
    assert!(!store.message(ME, eid(1, 1)).unwrap().unwrap().kept);
    store.append(me, Stamp(8), &Body::DeviceNamed { id: fast, name: "PC".into() }).unwrap();
    assert_eq!(store.device_name(fast).unwrap().as_deref(), Some("PC"));
    store.append(me, Stamp(9), &Body::DeviceRemoved(fast)).unwrap();
    assert!(!store.is_member(fast).unwrap());
    store.append(me, Stamp(10), &Body::DeviceAdded(info(2, "PC"))).unwrap();
    assert!(store.is_member(fast).unwrap());
    let said = store.append(me, Stamp(11), &text("b")).unwrap();
    assert_eq!(said.at, Stamp(11), "messages keep their own time");
}

#[test]
fn a_restored_database_does_not_reuse_numbers_its_peers_have() {
    let (_dir, peer) = open();
    let (_dir, restored) = open();
    let me = dev(1);
    let before = |store: &Store, seq, words| {
        let entry = RawEntry::new(EntryId { author: me, seq }, Stamp(seq), &text(words));
        store
            .apply(&Batch { author: me, after: seq - 1, upto: seq, entries: vec![entry] })
            .unwrap();
    };
    before(&peer, 1, "in the backup");
    before(&restored, 1, "in the backup");
    before(&peer, 2, "after the backup");

    restored.number_from(1_000);
    let entry = restored.append(me, Stamp(3), &text("after restoring")).unwrap();
    assert_eq!(entry.id.seq, 1_000);
    let next = restored.append(me, Stamp(4), &text("and on")).unwrap();
    assert_eq!(next.id.seq, 1_001);
    let batch = restored.batch_after(me, 2, 10_000).unwrap().unwrap();
    assert_eq!(peer.apply(&batch).unwrap(), Applied::New(vec![entry, next]));
}

#[test]
fn a_state_changes_only_from_the_one_that_was_read() {
    let (_dir, store) = open();
    let hash = FileHash([1; 32]);
    store.put_local_file(&local(1, Origin::Ours)).unwrap();
    let removed = FileState::Removed { at_ms: 5, place: "/removed/1".into() };
    store.set_file_state(hash, &removed).unwrap();

    assert!(!store.change_file_state(hash, &FileState::Here, &FileState::Gone).unwrap());
    assert_eq!(store.local_file(hash).unwrap().unwrap().state, removed);
    assert!(store.change_file_state(hash, &removed, &FileState::Here).unwrap());
    assert_eq!(store.local_file(hash).unwrap().unwrap().state, FileState::Here);
}

#[test]
fn recall_erases_search_and_relay_content_in_every_delivery_order() {
    let target = eid(1, 1);
    for batches in permutations(&[
        lone(1, 1, &image_file(7, "notebook.jpg")),
        lone(2, 2, &Body::ImageText { target, text: "blueprint".into() }),
        lone(3, 3, &Body::Recall(target)),
    ]) {
        let (_dir, store) = open();
        deliver(&store, &batches);
        store.apply(&lone(4, 4, &Body::Recall(target))).unwrap();
        assert!(store.message(ME, target).unwrap().is_none());
        for word in ["notebook", "blueprint"] {
            assert!(store.search(ME, word, 10).unwrap().is_empty());
        }
        for author in [1, 2] {
            let batch = store.batch_after(dev(author), 0, usize::MAX).unwrap().unwrap();
            assert!(batch.entries.is_empty());
            assert_eq!(batch.upto, 1);
        }
    }
}

#[test]
fn upgrading_folds_previously_unknown_recalls_and_resumes_pending_cleanup() {
    let (dir, store) = open();
    let path = dir.path().join("selfecho.db");
    let target = eid(1, 1);
    let mut unknown = lone(2, 2, &Body::Recall(target));
    unknown.entries[0].kind = "future-recall".into();
    deliver(&store, &[lone(1, 1, &plain_file(5, "note.txt")), unknown]);
    assert!(store.message(ME, target).unwrap().is_some());
    drop(store);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "DROP TABLE recalls; UPDATE entries SET kind = 'recall' WHERE kind = 'future-recall';
         PRAGMA user_version = 2;",
        )
        .unwrap();
    let upgraded = Store::open(&path).unwrap();
    assert!(upgraded.message(ME, target).unwrap().is_none());
    let hash = FileHash([5; 32]);
    assert_eq!(upgraded.pending_recalls(ME).unwrap(), [(target, hash)]);
    upgraded.finish_recall(target).unwrap();
    drop(upgraded);
    assert!(Store::open(&path).unwrap().pending_recalls(ME).unwrap().is_empty());
}

#[test]
fn image_markdown_folds_migrates_expires_and_recalls_cleanly() {
    let (dir, store) = open();
    let path = dir.path().join("selfecho.db");
    let target = eid(1, 1);
    let mut unknown = lone(2, 2, &Body::ImageMarkdown { target, markdown: "# Title\n\n- A".into() });
    unknown.entries[0].kind = "future-md".into();
    deliver(&store, &[lone(1, 1, &image_file(7, "shot.png")), unknown]);
    assert!(matches!(
        store.message(ME, target).unwrap().unwrap().content,
        Content::File { markdown: None, .. }
    ));
    drop(store);

    // Simulate a v3 database that received "image-markdown" unread before upgrading to v4.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "DROP TABLE image_markdown;
             UPDATE entries SET kind = 'image-markdown' WHERE kind = 'future-md';
             PRAGMA user_version = 3;",
        )
        .unwrap();
    let upgraded = Store::open(&path).unwrap();
    assert!(matches!(
        upgraded.message(ME, target).unwrap().unwrap().content,
        Content::File { markdown: Some(ref md), .. } if md == "# Title\n\n- A"
    ));

    // Newer LWW markdown overwrites older; recall erases both table row and log entry.
    upgraded
        .append(dev(1), Stamp(10), &Body::ImageMarkdown { target, markdown: "## Newer".into() })
        .unwrap();
    assert!(matches!(
        upgraded.message(ME, target).unwrap().unwrap().content,
        Content::File { markdown: Some(ref md), .. } if md == "## Newer"
    ));
    upgraded.apply(&lone(3, 12, &Body::Recall(target))).unwrap();
    assert!(upgraded.message(ME, target).unwrap().is_none());
    let author2 = upgraded.batch_after(dev(2), 0, usize::MAX).unwrap().unwrap();
    assert!(author2.entries.is_empty());
}
