# Architecture

## Layers

```text
shells      apple/ (SwiftUI)        windows/ (Tauri v2, React)        crates/node (no window)
               |  UniFFI (crates/ffi)      |  tauri-specta (feature tauri)  |
interface   crates/core::api  --------------------------------------------
engine      crates/core::engine
parts       store        folder        net        discovery
vocabulary  model
```

An arrow only ever points down. The four parts do not know each other: `net` hands a verified `DeviceId` to the engine, and the engine asks `store` whether it is a member.

### Shells

A shell shows what the core reports and passes on what the user does; rules live in the core. Each shell keeps a window in step the same way: a read carries the number of the last event the shell had passed on when it began (`AsOf`), and events arrive numbered, so a read never overwrites a newer event (`Timeline.swift` on Apple, `src/model/timeline.ts` on Windows).

On Windows the Rust host in `windows/src-tauri` owns the core, the notification-area icon, notifications and the network-change callbacks. Closing the window destroys its WebView, so only the host stays resident; previews reach the page through the `selfecho` URI scheme rather than inside messages. `src/bindings.ts` is generated from the host's commands and the core's `tauri` feature, which derives `serde` and `specta` for the API types.

Each desktop keeps its own shortcuts. The Mac offers the Dock, the menu bar and a screen edge. Windows offers the taskbar and a screen edge, with the notification area menu always available. At least one shortcut stays selected. The edge icon uses a native window cropped to half the icon until the pointer enters it, so the other half never covers a neighboring display. Dropping files on the edge or choosing Send clipboard from a shortcut sends to all devices immediately. Dragging the icon itself moves it freely until release, when it settles on the nearest edge. When the Windows chat window closes, a minimized native window keeps the selected taskbar shortcut available without keeping WebView2 alive.

Windows DNS-SD (`discovery/src/windows.rs`) does not pass on a record that changes later, so a Windows device learns that a peer is showing a code only when it resolves that peer again. Its join page therefore lists every nearby device, those known to be showing a code first.

## Identity and trust

- A device's id is the BLAKE3 hash of its self-signed certificate. The key lives in the same database as the log, so a lost database is a new device, never an old device that restarts its sequence at 1. A database restored from a backup is the same device with its last entries forgotten. So that it never gives their numbers out again, numbers after a start begin at the time in milliseconds.
- Every connection is TLS 1.3 with certificates from both sides. Membership decides what a peer may do; a stranger may only pair.
- All devices belong to one person, so members trust each other: entries are not signed, and any member may relay another's log, add a device or remove one.
- Pairing uses six digits through SPAKE2, bound to both certificates (`net::pairing`). A code works once, for 5 minutes and 5 attempts.
- A removed device is told so with `Frame::Removed`: at once when it is connected, else when it next connects. It gets no entry after that, also from a member that learns of the removal while connected to it. It keeps what it has, stops syncing, and can join the same group again with a new code. The log alone never tells it, because a device that joined again reads its old removal before the entry that adds it back. The frame carries the removal's stamp for the same reason: a member that has not heard of the return still sends the old one.

## Sync

Each device appends entries to its own log and keeps a copy of every other log. What a device has is one number per author.

1. Two connected devices exchange `Hello`, with what each has.
2. Each sends the other the `Batch`es it is missing, whoever wrote them. That is how a device catches up while the author sleeps.
3. A new entry goes to every connected peer at once, and a peer passes on what others lack.
4. A batch names the stretch it covers, `(after, upto]`. One that does not connect to what the receiver has is refused and asked for again with `Need`, so the one number stays true.
5. `Have` confirms what was stored. It is the delivery receipt the interface shows.

Entries of an unknown kind are stored and passed on unread. A version that learns a kind reads the ones it stored before, as the store's schema version 2 does for direct messages.

### Direct messages

A message to one device (`direct-text`, `direct-file`) is an entry like any other: every member stores it, relays it and confirms it with `Have`, so it reaches its recipient through whichever device is awake. Only its sender and its recipient show it (`model::shown_to`, which the store's queries repeat as `SHOWN`). On a third device it is in no page, search, count or notification, and its delivery waits only for the recipient. A device that lists the messages a peer lacks counts only those shown to both.

### Activity

`activity()` says what this device is doing for the group: the files arriving, the files other devices are fetching from it, and how many of its messages a device they are for does not have yet. Each value changes only with something that happened (a transfer starting, its bytes, a `Have`), and `Event::Activity` carries the new state at most every 250 ms: a change inside that time starts one wait that tells the newest state when it ends. An idle device schedules nothing.

### Connections

A device dials when it starts, when Bonjour sees a member, when the network changes, when a member is added, and when a connection ends. After five attempts over 40 seconds it waits for the next of these. Without Bonjour it uses the address it last reached the member at.

A device names its platform in its Bonjour record (`os`) and its invitation link, and members learn it from the log. When a Windows PC cannot be reached, for pairing or for a file, the error says that Windows Firewall on it may be blocking selfEcho, because selfEcho there offers to allow itself.

There is no heartbeat. Three things find a dead connection: TCP keepalive in the kernel, a batch that is not confirmed within 15 seconds, and a `Ping` sent only after a wake, a network change, or when Bonjour loses the peer.

Two devices can dial each other at the same moment. The connection dialed by the device with the lower id stays, but only between two that started together: a later connection means the peer lost the old one, and replaces it.

At most 48 connections from devices that have not proved who they are stay open at once, because any program on the network can open them and a Mac app has 256 file descriptors.

## Recall

A recall names one message by its existing author and sequence number. Each repeated send has a different ID. A file hash identifies shared bytes across those sends. A device can recall a message it can see. The recall travels in the normal log, so upgraded devices can also process it on reconnect. A device running an older version keeps the unknown entry until it upgrades.

The store removes the message, search text and preview and remembers the recalled ID so a late copy cannot reappear. It records pending cleanup in the same transaction, using only a locally known attachment hash. The last visible reference cancels any pending download. Unchanged files written by selfEcho go into the usual seven-day recovery area. Originals and edited files stay untouched. An explicit recall also removes a Keep mark on that message.

## Files

Content is addressed by its BLAKE3 hash. A message carries the hash, name, size and, for an image, a small preview, for a video its size, length and a poster, so the card shows at once. The file follows on its own connection from any device that holds it, resumes after a break, and enters the folder only when the whole file matches its hash. One that fails is tried five times with growing waits, and again at the next connection.

A file from another device enters the folder carrying the system's mark for a download, so that opening a program, script or shortcut in it asks first. On macOS it is the `com.apple.quarantine` attribute, which Gatekeeper reads. On Windows it is the Mark of the Web, a `Zone.Identifier` stream with zone 3 (the Internet), which SmartScreen and the Attachment Manager read. The mark is written before the file enters the folder. When the system refuses it, as on a Windows folder on a FAT or exFAT drive, the file stays out: the user is told why, as for a full disk, and it is tried again at the next start or once the settings change, such as to a folder on another drive. A file this device saved or sent is never marked, and iOS has no such mark.

Each file is of one kind, by one rule (`model::FileKind::of`): an image has a preview; a video has video information or the extension mp4, mov, m4v, webm, mkv or avi; a PDF ends in `.pdf`; anything else is another file. The store keeps the kind in an indexed column, so each kind's page and count is one query.

Only the recipient of a direct file fetches or saves it; a third device keeps the message but never shows, fetches or offers the file. Forwarding a file sends a new message with the same hash, so nothing is copied.

Devices tell each other which files they can serve. A file that was changed, moved or deleted since is found out when it is asked for or shown, and is then no longer offered. A file older than this device keeps files is not fetched by itself, so a new device does not download years of them.

## Shortcuts, screenshots and OCR

Global shortcuts and screenshot preferences belong to each device separately, because key combinations and display scales differ across operating systems. Both macOS (Carbon `RegisterEventHotKey`) and Windows (Win32 `RegisterHotKey` on the resident UI thread) register hotkeys through the operating system with zero idle polling and report registration conflicts directly.

Screenshots freeze all displays at their native physical pixel resolution (ScreenCaptureKit on macOS, Per-Monitor V2 `BitBlt` on Windows) before offering region or window selection, a floating toolbar (`Send`, direct-device menu, `Copy`, instant `OCR / MD`, and quick quality switching), and encoding as either lossless RGB PNG or tunable-quality JPEG at native or 1x logical scale. On Windows the `selfecho` URI scheme serves local original images alongside videos so the viewer displays full-resolution captures once they are on disk.

Text recognition runs strictly offline on-device: macOS uses Apple Vision (`RecognizeDocumentsRequest` with `RecognizeTextRequest` fallback), and Windows uses `Windows.Media.Ocr` paired with `selfecho_core::ocr_layout`. Plain text travels in `image-text` (feeding FTS5 search and compact previews) and structured GitHub-Flavored Markdown travels in `image-markdown` (schema version 4); both sweep with expiration and recall, and forwarding an image message carries its recognized text and Markdown along.

## Cleanup

Nothing runs on a timer. Cleanup runs after a file arrives and on the first event of a day.

| | Mac, Windows | iPhone |
|---|---|---|
| Files are removed after | 30 days | 7 days |
| or when the folder passes | 20 GB, oldest first | 2 GB, oldest first |
| Saved without asking | every file | files up to 500 MB |
| Messages are kept for | 1 year, one setting for the group | same |

- Files are cleaned on each device separately. The message stays, and the file can be fetched again from a device that still has it.
- Never touched: a kept file, a file the user changed, a file selfEcho did not write, the original of a sent file. An iPhone also keeps a file no other device is known to hold.
- A removed file can be put back for 7 days. It stays on the disk it was on, and goes back to the folder it came from, also after the user chose another folder.
- A file that cannot be moved, because it is locked or open elsewhere, is skipped and reported once. The next round tries again.
- The file is moved first and recorded after. A start looks for moved files without a record, so a crash in between loses nothing.
- Messages expire by their stamp, so every device drops the same ones. A kept message stays. Their sequence numbers leave holes, which rule 4 above allows for.
