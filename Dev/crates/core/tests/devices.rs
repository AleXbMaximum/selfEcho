//! Whole devices talking to each other over loopback: real TLS, real files, real databases. Only
//! Bonjour is left out, so a test never announces itself to the network it runs on.

use selfecho_core::api::*;
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::TempDir;

#[derive(Default)]
struct Heard(Mutex<Vec<Event>>);

impl Listener for Heard {
    fn on_event(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

struct Device {
    core: Option<Arc<SelfEcho>>,
    heard: Arc<Heard>,
    name: &'static str,
    home: TempDir,
    /// Stays the same when the device restarts, as a real one's does.
    port: u16,
}

impl Device {
    fn new(name: &'static str) -> Self {
        let home = TempDir::new().unwrap();
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let mut device = Self { core: None, heard: Arc::default(), name, home, port };
        device.open();
        device
    }

    fn open(&mut self) {
        let path = |part: &str| self.home.path().join(part).to_string_lossy().into_owned();
        let setup = Setup {
            data_dir: path("data"),
            folder: path("folder"),
            name: self.name.into(),
            platform: Platform::Mac,
        };
        let options = Options { discovery: false, port: self.port };
        let core = SelfEcho::open_with(setup, self.heard.clone(), options).unwrap();
        core.start().unwrap();
        self.core = Some(core);
    }

    fn restart(&mut self) {
        self.core = None;
        self.open();
    }

    fn core(&self) -> &SelfEcho {
        self.core.as_ref().unwrap()
    }

    fn invite(&self) -> (String, String) {
        (self.address().to_string(), self.core().invite().unwrap().code)
    }

    fn join(&self, host: &Device) {
        let (address, code) = host.invite();
        let joined = self.core().join_address(address, code).unwrap();
        assert_eq!(joined.name, host.name);
        self.until("the host is online", || self.sees_online(host));
        host.until("the new device is online", || host.sees_online(self));
    }

    fn address(&self) -> std::net::SocketAddr {
        ([127, 0, 0, 1], self.port).into()
    }

    fn id(&self) -> String {
        self.core().devices().unwrap()[0].id.clone()
    }

    fn sees_online(&self, other: &Device) -> bool {
        let id = other.id();
        self.core().devices().unwrap().iter().any(|d| d.id == id && d.online)
    }

    fn until(&self, what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{}: never happened: {what}\nheard last: {:.2000}",
                self.name,
                format!(
                    "{:?}",
                    self.heard.0.lock().unwrap().iter().rev().take(9).collect::<Vec<_>>()
                )
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn messages(&self) -> Vec<Message> {
        self.core().messages(Conversation::All, Filter::Everything, None, 500).unwrap().messages
    }

    fn ids_with(&self, other: &Device) -> Vec<String> {
        let with = Conversation::With { device: other.id() };
        let page = self.core().messages(with, Filter::Everything, None, 500).unwrap();
        page.messages.into_iter().map(|m| m.id).collect()
    }

    fn heard_added(&self, id: &str) -> bool {
        self.heard.0.lock().unwrap().iter().any(|event| {
            matches!(event, Event::Added { messages } if messages.iter().any(|m| m.id == id))
        })
    }

    fn heard_activity(&self, wanted: impl Fn(&Activity) -> bool) -> bool {
        self.heard
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, Event::Activity { activity } if wanted(activity)))
    }

    fn texts(&self) -> Vec<String> {
        let text = |m: Message| match m.content {
            Content::Text { text } => Some(text),
            Content::File { .. } => None,
        };
        self.messages().into_iter().filter_map(text).collect()
    }

    fn until_texts(&self, expected: &[&str]) {
        self.until(&format!("exactly {expected:?}"), || self.texts() == expected);
    }

    fn file(&self, name: &str) -> FileCard {
        self.find_file(name).unwrap_or_else(|| panic!("{} has no card for {name}", self.name))
    }

    fn find_file(&self, name: &str) -> Option<FileCard> {
        self.messages().into_iter().rev().find_map(|m| match m.content {
            Content::File { file } if file.name == name => Some(file),
            _ => None,
        })
    }

    fn until_here(&self, name: &str) -> PathBuf {
        let mut path = None;
        self.until(&format!("{name} is here"), || {
            path = self.find_file(name).and_then(|f| match f.here {
                Here::Yes { path } => Some(PathBuf::from(path)),
                _ => None,
            });
            path.is_some()
        });
        path.unwrap()
    }

    /// Files in the recovery area, as the disk has them.
    fn recoverable(&self) -> usize {
        fs::read_dir(self.home.path().join("folder/.selfecho/removed")).unwrap().count()
    }

    /// A file of the user's, outside the selfEcho folder.
    fn own_file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.home.path().join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn send_file(&self, path: &std::path::Path) -> Message {
        self.core().send_file(path.to_string_lossy().into_owned(), None, None).unwrap()
    }

    fn change(&self, change: impl FnOnce(&mut DeviceSettings)) {
        let mut settings = self.core().settings().unwrap();
        change(&mut settings);
        self.core().change_settings(settings).unwrap();
    }
}

fn pair() -> (Device, Device) {
    let (mac, pc) = (Device::new("Mac"), Device::new("PC"));
    pc.join(&mac);
    (mac, pc)
}

#[test]
fn messages_reach_the_other_device_and_are_confirmed() {
    let (mac, pc) = pair();
    let sent = mac.core().send_text("改成 mm".into(), None).unwrap();
    assert!(sent.is_mine && sent.waiting_for == [pc.id()]);
    pc.until_texts(&["改成 mm"]);
    let received = &pc.messages()[0];
    assert_eq!((received.from_name.as_str(), received.is_mine), ("Mac", false));
    mac.until("the message is confirmed", || mac.messages()[0].waiting_for.is_empty());

    pc.core().send_text("done".into(), None).unwrap();
    mac.until_texts(&["改成 mm", "done"]);
    assert_eq!(mac.messages()[0].id, pc.messages()[0].id);

    // The Windows window reads previews on their own, not inside every page.
    let image = ImagePreview { width: 4000, height: 3000, bytes: b"\x89PNG small".to_vec() };
    let image = Some(FilePreview::Image(image));
    let image = mac.core().send_data("board.png".into(), vec![1; 64], image, None).unwrap();
    let video = VideoPreview { width: 1920, height: 1080, duration_ms: 9_000, poster: vec![5; 9] };
    let video = Some(FilePreview::Video(video));
    let video = mac.core().send_data("scan.bin".into(), vec![2; 64], video, None).unwrap();
    pc.until("both cards arrive", || pc.find_file("scan.bin").is_some());
    assert_eq!(pc.core().preview(image.id).unwrap(), b"\x89PNG small");
    assert_eq!(pc.core().preview(video.id.clone()).unwrap(), [5; 9]);
    assert!(matches!(pc.core().preview(sent.id), Err(SelfEchoError::NotFound(_))));
    let card = pc.file("scan.bin");
    assert_eq!(card.kind, FileKind::Video, "video info makes a video whatever its name");
    assert_eq!(card.video.map(|v| (v.width, v.height, v.duration_ms)), Some((1920, 1080, 9_000)));
    let videos = pc.core().messages(Conversation::All, Filter::Videos, None, 10).unwrap();
    assert_eq!(videos.messages.iter().map(|m| &m.id).collect::<Vec<_>>(), [&video.id]);
    let totals = pc.core().totals().unwrap();
    assert_eq!((totals.images, totals.videos, totals.pdfs, totals.other_files), (1, 1, 0, 0));
}

#[test]
fn a_direct_message_is_shown_by_its_two_devices_and_carried_by_a_third() {
    let (mac, pc) = pair();
    let phone = Device::new("Phone");
    phone.join(&mac);
    phone.until("it heard of the PC", || phone.core().devices().unwrap().len() == 3);
    phone.core().found_at(&pc.id(), pc.address()).unwrap();
    phone.until("it is connected to the PC", || phone.sees_online(&pc));

    pc.core().pause();
    mac.until("the PC is away", || !mac.sees_online(&pc));
    let note = mac.core().send_text("only for the PC".into(), Some(pc.id())).unwrap();
    assert_eq!(note.to, Some(Recipient { id: pc.id(), name: "PC".into() }));
    assert_eq!(note.waiting_for, [pc.id()], "nobody else is waited for");
    let path = mac.own_file("private.pdf", b"for the PC alone");
    let path = path.to_string_lossy().into_owned();
    let file = mac.core().send_file(path, None, Some(pc.id())).unwrap();
    mac.core().send_text("for everyone".into(), None).unwrap();
    phone.until_texts(&["for everyone"]);
    mac.until("the phone has all of it", || {
        mac.messages().iter().all(|m| !m.waiting_for.contains(&phone.id()))
    });

    mac.core().pause();
    pc.core().start().unwrap();
    pc.until_texts(&["only for the PC", "for everyone"]);
    mac.core().start().unwrap();
    assert_eq!(fs::read(pc.until_here("private.pdf")).unwrap(), b"for the PC alone");
    mac.until("the PC confirmed", || mac.messages().iter().all(|m| m.waiting_for.is_empty()));
    assert_eq!(pc.messages()[0].to.as_ref().map(|to| to.name.as_str()), Some("PC"));
    assert_eq!(mac.ids_with(&pc), [note.id.clone(), file.id.clone()]);
    assert_eq!(pc.ids_with(&mac), mac.ids_with(&pc));
    assert!(mac.ids_with(&phone).is_empty());

    assert_eq!(phone.texts(), ["for everyone"]);
    assert!(phone.find_file("private.pdf").is_none());
    assert!(phone.ids_with(&mac).is_empty() && phone.ids_with(&pc).is_empty());
    assert!(!phone.heard_added(&note.id) && !phone.heard_added(&file.id), "no notification");
    assert!(phone.core().search("only".into(), 10).unwrap().is_empty());
    assert_eq!(phone.core().totals().unwrap().pdfs, 0);
    let Content::File { file: card } = &file.content else { panic!("a file") };
    let hidden = phone.core().get_file(card.hash.clone());
    assert!(matches!(hidden, Err(SelfEchoError::NotFound(_))), "{hidden:?}");
    assert!(!phone.home.path().join("folder/private.pdf").exists());
    let forwarded = phone.core().forward(note.id.clone(), None);
    assert!(matches!(forwarded, Err(SelfEchoError::NotFound(_))), "{forwarded:?}");

    let shared = pc.core().forward(file.id.clone(), None).unwrap();
    let Content::File { file: copy } = &shared.content else { panic!("a file") };
    assert_eq!((copy.hash.as_str(), shared.to.as_ref()), (card.hash.as_str(), None));
    assert_eq!(fs::read(phone.until_here("private.pdf")).unwrap(), b"for the PC alone");

    let stranger = "ab".repeat(32);
    let cases = [
        ("this device", mac.id(), "Invalid"),
        ("not an id", "PC".to_owned(), "NotFound"),
        ("a device never in the group", stranger, "NotFound"),
    ];
    for (label, to, expected) in cases {
        let refused = mac.core().send_text("hello".into(), Some(to)).unwrap_err();
        assert!(format!("{refused:?}").starts_with(expected), "{label}: {refused:?}");
    }
    mac.core().remove_device(phone.id()).unwrap();
    let refused = mac.core().send_text("hello".into(), Some(phone.id())).unwrap_err();
    assert!(refused.to_string().contains("removed"), "{refused}");
}

#[test]
fn activity_follows_a_file_and_the_messages_on_their_way() {
    let (mac, pc) = pair();
    pc.change(|s| s.save_files = false);
    pc.core().pause();
    mac.until("the PC is away", || !mac.sees_online(&pc));
    mac.core().send_text("later".into(), None).unwrap();
    assert_eq!(mac.core().activity().unwrap().undelivered, 1);

    let size = 8 << 20;
    let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    mac.send_file(&mac.own_file("large.bin", &bytes));
    pc.core().start().unwrap();
    pc.until("the card", || pc.find_file("large.bin").is_some_and(|f| f.can_get));
    mac.until("nothing is on its way", || mac.core().activity().unwrap() == Activity::default());
    // Past the pace, so that the start of the transfer is told at once on both sides.
    std::thread::sleep(Duration::from_millis(600));

    pc.core().get_file(pc.file("large.bin").hash).unwrap();
    let whole = |flow: &Flow| flow.files == 1 && flow.total_bytes == size as u64;
    pc.until("receiving was told", || pc.heard_activity(|a| whole(&a.receiving)));
    mac.until("sending was told", || mac.heard_activity(|a| whole(&a.sending)));
    pc.until_here("large.bin");
    for device in [&mac, &pc] {
        device.until("the last state is told", || {
            let now = device.core().activity().unwrap();
            let heard = device.heard.0.lock().unwrap();
            let last = heard.iter().rev().find_map(|event| match event {
                Event::Activity { activity } => Some(*activity),
                _ => None,
            });
            now == Activity::default() && last == Some(now)
        });
    }
}

#[test]
fn only_the_right_code_lets_a_device_in() {
    let (mac, pc) = (Device::new("Mac"), Device::new("PC"));
    let (address, code) = mac.invite();
    let wrong = if code == "000000" { "000001" } else { "000000" };
    for _ in 0..4 {
        let refused = pc.core().join_address(address.clone(), wrong.into());
        assert_eq!(refused.unwrap_err(), SelfEchoError::WrongCode);
    }
    assert_eq!(pc.core().devices().unwrap().len(), 1);
    pc.core().join_address(address.clone(), code.clone()).unwrap();

    let phone = Device::new("Phone");
    let used = phone.core().join_address(address, code);
    assert_eq!(used.unwrap_err(), SelfEchoError::NotInviting, "a code works once");

    let (address, code) = mac.invite();
    for _ in 0..5 {
        let refused = phone.core().join_address(address.clone(), "999999".into());
        assert!(refused.is_err());
    }
    if code != "999999" {
        let late = phone.core().join_address(address, code);
        assert_eq!(late.unwrap_err(), SelfEchoError::NotInviting, "five wrong codes end it");
    }
}

#[test]
fn a_file_is_saved_once_under_a_free_name() {
    let (mac, pc) = pair();
    let bytes: Vec<u8> = (0..3_000_000u32).map(|i| ((i * 31) >> 3) as u8).collect();
    fs::write(pc.home.path().join("folder/sweep.mat"), b"the user's own").unwrap();
    let original = mac.own_file("sweep.mat", &bytes);
    mac.send_file(&original);

    let saved = pc.until_here("sweep.mat");
    assert!(fs::read(&saved).unwrap() == bytes);
    assert_eq!(saved.file_name().unwrap(), "sweep (2).mat");
    assert_eq!(fs::read(pc.home.path().join("folder/sweep.mat")).unwrap(), b"the user's own");
    mac.until("the other copy is known", || mac.file("sweep.mat").holders == [pc.id()]);

    mac.send_file(&original);
    pc.until("the second card", || pc.messages().len() == 2);
    assert_eq!(pc.until_here("sweep.mat"), saved, "the same content is not saved again");
}

#[test]
fn a_device_catches_up_from_whoever_is_there() {
    let (mac, pc) = pair();
    let phone = Device::new("Phone");
    phone.join(&mac);
    phone.until("it heard of the PC", || phone.core().devices().unwrap().len() == 3);
    phone.core().found_at(&pc.id(), pc.address()).unwrap();
    phone.until("it is connected to the PC", || phone.sees_online(&pc));

    phone.core().pause();
    let path = mac.own_file("notes.txt", b"read me");
    mac.core().send_text("one".into(), None).unwrap();
    mac.send_file(&path);
    mac.core().send_text("two".into(), None).unwrap();
    pc.until_texts(&["one", "two"]);
    pc.until_here("notes.txt");
    mac.until("only the phone is behind", || {
        mac.messages().iter().all(|m| m.waiting_for == [phone.id()])
    });

    mac.core().pause();
    phone.core().start().unwrap();
    phone.until_texts(&["one", "two"]);
    assert_eq!(fs::read(phone.until_here("notes.txt")).unwrap(), b"read me");
    assert!(!phone.sees_online(&mac));
}

#[test]
fn long_absences_on_both_sides_end_in_the_same_history() {
    let (mac, pc) = pair();
    mac.core().pause();
    pc.core().pause();
    for i in 0..400 {
        mac.core().send_text(format!("mac {i} {}", "x".repeat(4000)), None).unwrap();
        pc.core().send_text(format!("pc {i} {}", "y".repeat(4000)), None).unwrap();
    }
    mac.core().start().unwrap();
    pc.core().start().unwrap();
    let all = |device: &Device| {
        let (mut ids, mut before) = (Vec::new(), None);
        loop {
            let page =
                device.core().messages(Conversation::All, Filter::Everything, before, 500).unwrap();
            ids.splice(0..0, page.messages.iter().map(|m| m.id.clone()));
            if !page.has_older {
                return ids;
            }
            before = Some(ids[0].clone());
        }
    };
    mac.until("everything arrived", || all(&mac).len() == 800 && all(&pc).len() == 800);
    assert_eq!(all(&mac), all(&pc));
}

#[test]
fn a_restarted_device_is_still_itself() {
    let (mac, mut pc) = pair();
    mac.core().send_text("before".into(), None).unwrap();
    pc.until_texts(&["before"]);
    let id = pc.id();
    pc.restart();
    assert_eq!(pc.id(), id);
    pc.until("it is connected again", || pc.sees_online(&mac));
    pc.core().send_text("after".into(), None).unwrap();
    mac.until_texts(&["before", "after"]);
}

#[test]
fn cleanup_spares_what_it_must_and_can_be_undone() {
    let (mac, pc) = pair();
    for (name, fill) in [("kept.bin", 1u8), ("edited.bin", 2), ("old.bin", 3), ("new.bin", 4)] {
        let message = mac.send_file(&mac.own_file(name, &[fill; 1000]));
        pc.until_here(name);
        if name == "kept.bin" {
            mac.core().set_kept(message.id, true).unwrap();
            pc.until("the mark arrived", || pc.messages()[0].kept);
        }
    }
    let theirs = pc.home.path().join("folder/mine.txt");
    fs::write(&theirs, [0; 5000]).unwrap();
    fs::write(pc.until_here("edited.bin"), b"changed by the user").unwrap();

    pc.change(|s| s.folder_limit = Some(2500));
    pc.until("the old file is removed", || matches!(pc.file("old.bin").here, Here::Removed { .. }));
    pc.until_here("kept.bin");
    pc.until_here("new.bin");
    assert!(theirs.exists());
    let edited = pc.home.path().join("folder/edited.bin");
    assert_eq!(fs::read(edited).unwrap(), b"changed by the user");
    assert_eq!(pc.file("edited.bin").here, Here::Gone);
    assert!(mac.file("old.bin").here != Here::Gone, "cleanup stays on its own device");

    let removed = pc.core().removed_files().unwrap();
    assert_eq!(removed.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["old.bin"]);
    pc.change(|s| s.folder_limit = None);
    pc.core().put_back(removed[0].hash.clone()).unwrap();
    assert_eq!(fs::read(pc.until_here("old.bin")).unwrap(), [3; 1000]);
    assert!(pc.core().removed_files().unwrap().is_empty());

    let edited = pc.file("edited.bin");
    assert!(edited.can_get);
    pc.core().get_file(edited.hash).unwrap();
    assert_eq!(fs::read(pc.until_here("edited.bin")).unwrap(), [2; 1000]);
}

#[test]
fn a_file_over_the_limit_waits_to_be_asked_for() {
    let (mac, pc) = pair();
    pc.change(|s| s.save_limit = Some(100));
    mac.send_file(&mac.own_file("large.bin", &[7; 101]));
    pc.until("the card shows it can be fetched", || {
        pc.find_file("large.bin").is_some_and(|f| f.here == Here::NotSaved && f.can_get)
    });
    pc.core().get_file(pc.file("large.bin").hash).unwrap();
    pc.until_here("large.bin");
}

#[test]
fn a_file_changed_after_sending_is_never_passed_off_as_the_original() {
    let (mac, pc) = pair();
    pc.change(|s| s.save_files = false);
    let path = mac.own_file("draft.txt", b"first");
    mac.send_file(&path);
    pc.until("the card", || pc.find_file("draft.txt").is_some_and(|f| f.can_get));
    fs::write(&path, b"second, longer").unwrap();
    pc.core().get_file(pc.file("draft.txt").hash).unwrap();
    pc.until("nobody has it any more", || pc.file("draft.txt").holders.is_empty());
    assert_eq!(pc.file("draft.txt").here, Here::Waiting);
    assert_eq!(mac.file("draft.txt").here, Here::Gone);
}

#[test]
fn the_newest_member_can_remove_the_device_that_invited_everyone() {
    let (mac, pc) = pair();
    let phone = Device::new("Phone");
    phone.join(&mac);
    phone.until("it heard of the PC", || phone.core().devices().unwrap().len() == 3);
    phone.core().found_at(&pc.id(), pc.address()).unwrap();
    phone.until("it is connected to the PC", || phone.sees_online(&pc));

    let (address, code) = mac.invite();
    assert!(matches!(phone.core().remove_device(phone.id()), Err(SelfEchoError::Invalid(_))));
    phone.core().remove_device(mac.id()).unwrap();
    mac.until("it was removed", || mac.core().devices().unwrap().len() == 1);
    pc.until("only the phone remains", || {
        pc.core().devices().unwrap().len() == 2 && pc.sees_online(&phone)
    });
    pc.core().send_text("still together".into(), None).unwrap();
    phone.until_texts(&["still together"]);
    assert!(mac.texts().is_empty());
    mac.until("the code is no longer shown", || {
        mac.heard.0.lock().unwrap().iter().any(|e| matches!(e, Event::InvitationEnded { .. }))
    });
    assert!(matches!(mac.core().invite(), Err(SelfEchoError::Invalid(_))));

    let laptop = Device::new("Laptop");
    let refused = laptop.core().join_address(address, code);
    assert_eq!(refused.unwrap_err(), SelfEchoError::NotInviting);
}

#[test]
fn removing_an_old_installation_keeps_the_one_with_the_same_name_and_ip() {
    let (mac, old) = pair();
    old.core().pause();
    mac.until("the old installation is away", || !mac.sees_online(&old));
    let live = Device::new(old.name);
    live.join(&mac);
    live.until("it knows the old installation", || live.core().devices().unwrap().len() == 3);
    mac.core().send_text("before".into(), None).unwrap();
    live.until_texts(&["before"]);
    mac.until("only the old installation is behind", || {
        mac.messages()[0].waiting_for == [old.id()]
    });
    let devices = mac.core().devices().unwrap();
    assert_eq!(devices.len(), 3);
    assert_eq!(devices[1].name, devices[2].name);
    assert_eq!(devices[1].ip, devices[2].ip);
    let away = devices.iter().find(|d| !d.online).unwrap();
    assert_eq!(away.id, old.id());
    mac.core().remove_device(away.id.clone()).unwrap();

    assert!(mac.messages()[0].waiting_for.is_empty());
    assert_eq!(mac.core().activity().unwrap().undelivered, 0);
    live.until("the old installation is gone", || live.core().devices().unwrap().len() == 2);
    mac.core().send_text("after".into(), Some(live.id())).unwrap();
    live.until_texts(&["before", "after"]);
}

#[test]
fn a_removed_device_is_out_even_if_it_was_away() {
    let (mac, pc) = pair();
    mac.core().send_text("together".into(), None).unwrap();
    pc.until_texts(&["together"]);
    let original = mac.own_file("shared.txt", b"already here");
    mac.send_file(&original);
    let received = pc.until_here("shared.txt");
    pc.core().pause();
    mac.until("the PC is away", || !mac.sees_online(&pc));
    mac.core().remove_device(pc.id()).unwrap();
    mac.core().send_text("private".into(), None).unwrap();
    mac.send_file(&mac.own_file("later.txt", b"after removal"));

    pc.core().start().unwrap();
    pc.until("it learns that it was removed", || pc.core().devices().unwrap().len() == 1);
    assert_eq!(pc.texts(), ["together"], "nothing sent after the removal reaches it");
    assert_eq!(fs::read(original).unwrap(), b"already here");
    assert_eq!(fs::read(received).unwrap(), b"already here");
    assert!(pc.find_file("later.txt").is_none());
    assert_eq!(mac.core().devices().unwrap().len(), 1);

    pc.join(&mac);
    pc.until_texts(&["together", "private"]);
    assert_eq!(fs::read(pc.until_here("later.txt")).unwrap(), b"after removal");
}

#[test]
fn a_device_that_joins_again_is_not_turned_away_by_one_that_has_not_heard() {
    let (mac, pc) = pair();
    let phone = Device::new("Phone");
    phone.join(&mac);
    phone.until("it heard of the PC", || phone.core().devices().unwrap().len() == 3);
    phone.core().remove_device(pc.id()).unwrap();
    pc.until("it was removed", || pc.core().devices().unwrap().len() == 1);

    phone.core().pause();
    pc.join(&mac);
    mac.core().pause();
    phone.core().start().unwrap();
    pc.core().found_at(&phone.id(), phone.address()).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(!pc.sees_online(&phone), "the phone still believes the PC is out");
    assert_eq!(pc.core().devices().unwrap().len(), 3, "but the PC knows better");

    mac.core().start().unwrap();
    phone.until("it heard that the PC is back", || phone.core().devices().unwrap().len() == 3);
    pc.core().send_text("back".into(), None).unwrap();
    phone.until_texts(&["back"]);
}

#[test]
fn a_device_restored_from_a_backup_still_reaches_the_others() {
    let (mac, mut pc) = pair();
    pc.core().send_text("one".into(), None).unwrap();
    mac.until_texts(&["one"]);
    let (data, backup) = (pc.home.path().join("data"), pc.home.path().join("backup"));
    pc.core = None;
    fs::create_dir(&backup).unwrap();
    for entry in fs::read_dir(&data).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), backup.join(entry.file_name())).unwrap();
    }
    pc.open();
    pc.core().send_text("two".into(), None).unwrap();
    mac.until_texts(&["one", "two"]);

    pc.core = None;
    mac.core().pause();
    fs::remove_dir_all(&data).unwrap();
    fs::rename(&backup, &data).unwrap();
    pc.open();
    pc.core().send_text("three".into(), None).unwrap();
    mac.core().start().unwrap();
    mac.until_texts(&["one", "two", "three"]);
    pc.until("it is confirmed", || pc.messages().iter().all(|m| m.waiting_for.is_empty()));
}

#[test]
fn a_removed_device_gets_nothing_more_from_one_that_had_not_heard() {
    let (mac, pc) = pair();
    let phone = Device::new("Phone");
    phone.join(&mac);
    mac.core().send_text("together".into(), None).unwrap();
    pc.until_texts(&["together"]);
    phone.until_texts(&["together"]);
    for device in [&mac, &pc] {
        device.core().pause();
    }
    phone.core().remove_device(pc.id()).unwrap();
    phone.core().send_text("without the PC".into(), None).unwrap();
    phone.core().pause();

    mac.core().start().unwrap();
    pc.core().start().unwrap();
    mac.until("the Mac, which has not heard, lets the PC in", || mac.sees_online(&pc));
    phone.core().start().unwrap();
    mac.until_texts(&["together", "without the PC"]);
    pc.until("it learns that it was removed", || pc.core().devices().unwrap().len() == 1);
    assert_eq!(pc.texts(), ["together"]);
}

#[test]
fn devices_show_the_local_ip_and_keep_the_last_connected_peer_ip() {
    let mac = Device::new("Mac");
    mac.core().network_changed();
    mac.until("the network change refreshes devices even when alone", || {
        mac.heard.0.lock().unwrap().contains(&Event::Devices)
    });
    let local = mac.core().devices().unwrap().remove(0);
    assert!(local.is_this);
    let invitation = mac.core().invite().unwrap();
    let address = invitation.address.map(|a| a.parse::<std::net::SocketAddr>().unwrap());
    assert_eq!(local.ip, address.map(|a| a.ip().to_string()));
    mac.core().stop_inviting();

    let pc = Device::new("PC");
    pc.join(&mac);
    for online in [true, false] {
        if !online {
            pc.core().pause();
            mac.until("the PC is away", || !mac.sees_online(&pc));
        }
        let devices = mac.core().devices().unwrap();
        assert_eq!(devices[0], local);
        assert_eq!(devices[1].online, online);
        assert_eq!(devices[1].ip.as_deref(), Some("127.0.0.1"));
    }
}

#[test]
fn devices_meet_again_after_every_short_pause() {
    let (mac, pc) = pair();
    for round in 0..10 {
        pc.core().pause();
        pc.core().start().unwrap();
        pc.core().send_text(format!("{round}"), None).unwrap();
        mac.until("the message arrived", || mac.texts().len() == round + 1);
        pc.until("the Mac is online", || pc.sees_online(&mac));
    }
}

#[test]
fn sending_tells_the_shell_that_an_absent_device_is_behind() {
    let (mac, pc) = pair();
    pc.core().pause();
    mac.until("the PC is away", || !mac.sees_online(&pc));
    mac.heard.0.lock().unwrap().clear();
    mac.core().send_text("later".into(), None).unwrap();
    mac.until("the devices changed", || mac.heard.0.lock().unwrap().contains(&Event::Devices));
    let devices = mac.core().devices().unwrap();
    assert_eq!(devices.iter().find(|d| !d.is_this).unwrap().behind, 1);
}

/// The "Locked" box in Finder stands in for whatever keeps a file from being moved.
#[cfg(target_os = "macos")]
#[test]
fn one_locked_file_does_not_stop_the_cleanup() {
    let lock = |path: &std::path::Path, flag: &str| {
        assert!(std::process::Command::new("chflags")
            .arg(flag)
            .arg(path)
            .status()
            .unwrap()
            .success());
    };
    let (mac, pc) = pair();
    for (name, fill) in [("locked.bin", 1u8), ("old.bin", 2), ("new.bin", 3)] {
        mac.send_file(&mac.own_file(name, &[fill; 1000]));
        pc.until_here(name);
    }
    let locked = pc.until_here("locked.bin");
    lock(&locked, "uchg");
    pc.change(|s| s.folder_limit = Some(1500));
    pc.until("the next one is removed", || matches!(pc.file("old.bin").here, Here::Removed { .. }));
    for text in ["a", "b", "c"] {
        mac.core().send_text(text.into(), None).unwrap();
    }
    pc.until_texts(&["a", "b", "c"]);
    let problems =
        || pc.heard.0.lock().unwrap().iter().filter(|e| matches!(e, Event::Problem { .. })).count();
    pc.until("the user is told", || problems() > 0);
    assert_eq!(problems(), 1, "once");
    lock(&locked, "nouchg");
}

#[test]
fn removed_files_survive_a_change_of_folder_and_a_crash() {
    let (mac, mut pc) = pair();
    for (name, fill) in [("first.bin", 1u8), ("second.bin", 2)] {
        mac.send_file(&mac.own_file(name, &[fill; 1000]));
        pc.until_here(name);
    }
    pc.change(|s| s.folder_limit = Some(1500));
    let is_removed = |pc: &Device, name: &str| matches!(pc.file(name).here, Here::Removed { .. });
    pc.until("the first is removed", || is_removed(&pc, "first.bin"));
    let second = pc.until_here("second.bin");

    // As if it crashed after moving the file and before recording that.
    pc.core = None;
    let hash = |pc: &Device, name: &str| pc.file(name).hash;
    let removed = pc.home.path().join("folder/.selfecho/removed");
    pc.open();
    let second_hash = hash(&pc, "second.bin");
    pc.core = None;
    fs::rename(&second, removed.join(&second_hash)).unwrap();
    pc.open();
    assert!(is_removed(&pc, "second.bin"));

    let elsewhere = pc.home.path().join("elsewhere");
    pc.change(|s| {
        s.folder_limit = None;
        s.folder = elsewhere.to_string_lossy().into_owned();
    });
    assert_eq!(pc.core().removed_files().unwrap().len(), 2);
    for (name, fill) in [("first.bin", 1u8), ("second.bin", 2)] {
        pc.core().put_back(hash(&pc, name)).unwrap();
        let path = pc.until_here(name);
        assert!(path.starts_with(pc.home.path().join("folder")), "back where it came from");
        assert_eq!(fs::read(path).unwrap(), [fill; 1000]);
    }
    assert!(pc.core().removed_files().unwrap().is_empty());
}

#[test]
fn recall_targets_one_send_and_only_reclaims_the_last_unchanged_copy() {
    let (mac, pc) = pair();
    let first = mac.core().send_text("repeat".into(), None).unwrap();
    let second = mac.core().send_text("repeat".into(), None).unwrap();
    pc.until_texts(&["repeat", "repeat"]);
    pc.core().recall(first.id).unwrap();
    mac.until_texts(&["repeat"]);
    assert_eq!(mac.messages()[0].id, second.id);
    mac.core().recall(second.id).unwrap();
    pc.until_texts(&[]);

    let original = mac.own_file("report.txt", b"original");
    let a = mac.send_file(&original);
    let saved = pc.until_here("report.txt");
    let b = mac.send_file(&original);
    pc.until("both cards", || pc.messages().len() == 2);
    pc.core().recall(a.id).unwrap();
    mac.until("one card", || mac.messages().len() == 1);
    assert_eq!(fs::read(&saved).unwrap(), b"original");
    mac.core().recall(b.id).unwrap();
    pc.until("recall deleted the copy", || {
        pc.messages().is_empty() && !saved.exists() && pc.recoverable() == 0
    });
    assert!(pc.core().removed_files().unwrap().is_empty());
    assert_eq!(fs::read(&original).unwrap(), b"original");

    let resent = mac.send_file(&original);
    let saved = pc.until_here("report.txt");
    assert_eq!(fs::read(&saved).unwrap(), b"original");
    fs::write(&saved, b"modified").unwrap();
    pc.core().recall(resent.id).unwrap();
    mac.until("no cards", || mac.messages().is_empty());
    assert_eq!(fs::read(&saved).unwrap(), b"modified");
    assert_eq!(fs::read(&original).unwrap(), b"original");
}

#[test]
fn recall_cancels_a_transfer_and_does_not_resume_it_after_restart() {
    let (mac, mut pc) = pair();
    pc.change(|s| s.save_files = false);
    let original = mac.own_file("stream.bin", &vec![7; 8 << 20]);
    let message = mac.send_file(&original);
    pc.until("the file is available", || pc.find_file("stream.bin").is_some_and(|f| f.can_get));
    let hash = pc.file("stream.bin").hash;
    let partial = pc.home.path().join("folder/.selfecho/incoming").join(&hash);
    pc.core().get_file(hash.clone()).unwrap();
    pc.core().recall(message.id.clone()).unwrap();
    pc.until("the transfer stopped", || {
        pc.core().activity().unwrap().receiving.files == 0 && !partial.exists()
    });
    mac.until("the sender has no message", || mac.messages().is_empty());
    assert!(pc
        .heard
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|e| { matches!(e, Event::Expired { ids } if ids.contains(&message.id)) }));
    pc.restart();
    assert!(pc.messages().is_empty());
    assert!(pc.core().get_file(hash).is_err());
    assert!(!pc.home.path().join("folder/stream.bin").exists());
    assert!(original.exists());
}

#[test]
fn recall_reaches_every_connected_device_and_removes_pasted_files_at_both_ends() {
    let (mac, pc) = pair();
    let phone = Device::new("Phone");
    phone.join(&mac);
    let message = mac.core().send_data("paste.txt".into(), b"pasted".to_vec(), None, None).unwrap();
    let copies = [&mac, &pc, &phone].map(|device| device.until_here("paste.txt"));
    mac.core().set_kept(message.id.clone(), true).unwrap();
    pc.core().recall(message.id).unwrap();
    for (device, copy) in [&mac, &pc, &phone].into_iter().zip(copies) {
        device.until("pasted file recalled", || {
            !copy.exists() && device.messages().is_empty() && device.recoverable() == 0
        });
        assert!(device.core().search("paste".into(), 10).unwrap().is_empty());
    }
}

#[test]
fn image_ocr_text_and_markdown_sync_search_validate_and_forward() {
    let (mac, pc) = pair();
    let preview = Some(FilePreview::Image(ImagePreview {
        width: 1200,
        height: 800,
        bytes: vec![0x89, 0x50, 0x4E, 0x47],
    }));
    let shot = mac
        .core()
        .send_data("Screenshot.png".into(), b"fake-png-bytes".to_vec(), preview, None)
        .unwrap();
    pc.until("offline OCR offered after the original arrives", || {
        pc.heard
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, Event::ImageReady { id } if *id == shot.id))
    });
    assert!(matches!(pc.file("Screenshot.png").here, Here::Yes { .. }));
    let note = mac.core().send_text("plain note".into(), None).unwrap();

    for (label, message, text, markdown) in [
        ("a text message", note.id.clone(), Some("hi".into()), None),
        ("only white space", shot.id.clone(), Some("   ".into()), Some(String::new())),
        ("too long", shot.id.clone(), Some("a".repeat(MAX_TEXT_BYTES + 1)), None),
    ] {
        let refused = mac.core().set_image_ocr(message, text, markdown);
        assert!(matches!(refused, Err(SelfEchoError::Invalid(_))), "{label}: {refused:?}");
    }

    let plain = "Probe Calibration\nCH-01 14.20 PASS";
    let markdown = "# Probe Calibration\n\n| Channel | Depth |\n| --- | --- |\n| CH-01 | 14.20 |";
    mac.core().set_image_ocr(shot.id.clone(), Some(plain.into()), Some(markdown.into())).unwrap();

    pc.until("PC receives image text and markdown", || {
        pc.find_file("Screenshot.png").is_some_and(|card| {
            card.image.as_ref().is_some_and(|img| {
                img.text.as_deref() == Some(plain) && img.markdown.as_deref() == Some(markdown)
            })
        })
    });
    assert_eq!(pc.core().search("Calibration".into(), 10).unwrap().len(), 1);
    assert_eq!(
        pc.heard
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|event| { matches!(event, Event::ImageReady { id } if *id == shot.id) })
            .count(),
        1,
        "OCR updates must not trigger another reading"
    );
    // A file on its way would change the card between the two readings.
    pc.until_here("Screenshot.png");
    assert_eq!(pc.core().message(shot.id.clone()).unwrap(), pc.messages()[0]);
    mac.core().recall(note.id.clone()).unwrap();
    let gone = mac.core().message(note.id);
    assert!(matches!(gone, Err(SelfEchoError::NotFound(_))), "{gone:?}");

    // Forwarding an image inherits its OCR text and Markdown.
    let forwarded = pc.core().forward(shot.id.clone(), Some(mac.id())).unwrap();
    let Content::File { file } = forwarded.content else { panic!("expected file") };
    let img = file.image.expect("expected image info");
    assert_eq!(img.text.as_deref(), Some(plain));
    assert_eq!(img.markdown.as_deref(), Some(markdown));

    // Saving what is already stored writes nothing, so it cannot overrule a newer reading.
    pc.core().pause();
    mac.until("the PC is away", || !mac.sees_online(&pc));
    pc.core().set_image_ocr(shot.id.clone(), Some("read on the PC".into()), None).unwrap();
    mac.core().set_image_ocr(shot.id.clone(), Some(plain.into()), Some(markdown.into())).unwrap();
    pc.core().start().unwrap();
    mac.until("the newer reading is kept", || {
        let shown = mac.core().message(shot.id.clone()).unwrap();
        let Content::File { file } = shown.content else { panic!("a file") };
        file.image.is_some_and(|img| img.text.as_deref() == Some("read on the PC"))
    });
}

#[test]
fn a_direct_forward_keeps_content_offered_after_the_original_is_recalled() {
    let (mac, pc) = pair();
    let phone = Device::new("Phone");
    phone.join(&mac);
    phone.until("it heard of the PC", || phone.core().devices().unwrap().len() == 3);
    phone.core().found_at(&pc.id(), pc.address()).unwrap();
    phone.until("it is connected to the PC", || phone.sees_online(&pc));
    for device in [&pc, &phone] {
        device.change(|s| s.save_files = false);
    }

    let original = mac.own_file("figure.png", b"figure bytes");
    let sent = mac.send_file(&original);
    pc.until("the PC has the card", || pc.find_file("figure.png").is_some());
    let forward = pc.core().forward(sent.id.clone(), Some(phone.id())).unwrap();
    pc.core().send_text("after the forward".into(), None).unwrap();
    mac.until_texts(&["after the forward"]);
    mac.core().recall(sent.id).unwrap();
    phone.until("the original is gone", || phone.messages().len() == 2);
    let Content::File { file: card } = &forward.content else { panic!("a file") };
    phone.core().get_file(card.hash.clone()).unwrap();
    let copy = phone.until_here("figure.png");
    assert_eq!(fs::read(&copy).unwrap(), b"figure bytes");

    // The Mac only carried the direct message: recalled, it leaves the Mac's original in place.
    pc.core().recall(forward.id).unwrap();
    phone.until("the recall deleted its copy", || !copy.exists() && phone.recoverable() == 0);
    mac.until("the Mac has the recall", || mac.texts() == ["after the forward"]);
    assert_eq!(fs::read(&original).unwrap(), b"figure bytes");
}

#[test]
fn recalled_content_sent_again_comes_back_by_one_rule() {
    let (mac, pc) = pair();
    let original = mac.own_file("plan.txt", b"the plan");
    let first = mac.send_file(&original);
    let saved = pc.until_here("plan.txt");
    mac.core().recall(first.id).unwrap();
    pc.until("the recall deleted its copy for good", || {
        !saved.exists() && pc.messages().is_empty() && pc.recoverable() == 0
    });

    // Sent again, it is fetched as new. A copy cleanup already moved goes for good with a recall.
    let second = mac.send_file(&original);
    assert_eq!(fs::read(pc.until_here("plan.txt")).unwrap(), b"the plan");
    mac.send_file(&mac.own_file("later.txt", b"newer"));
    let later = pc.until_here("later.txt");
    pc.change(|s| s.folder_limit = Some(1));
    pc.until("cleanup removed it", || pc.recoverable() == 1);
    mac.core().recall(second.id).unwrap();
    pc.until("the recall deleted the removed copy", || pc.recoverable() == 0);
    assert!(pc.core().removed_files().unwrap().is_empty());
    assert!(later.exists());

    pc.change(|s| s.folder_limit = None);
    mac.send_file(&original);
    assert_eq!(fs::read(pc.until_here("plan.txt")).unwrap(), b"the plan");
    assert_eq!(fs::read(&original).unwrap(), b"the plan", "the sender's original stays");
}
