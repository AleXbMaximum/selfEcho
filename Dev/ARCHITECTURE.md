# Architecture

## Layers

```text
shells      Apple SwiftUI               Windows WPF           crates/node
                    |                      | private pipes        |
                    | UniFFI               v                      |
                    |              Rust host (native -> ipc)      |
                    v                      v                      v
interface   crates/core::api ------------------------------------------
engine      crates/core::engine
parts       store        folder        net        discovery
vocabulary  model
```

An arrow only ever points down. The four parts do not know each other: `net` hands a verified `DeviceId` to the engine, and the engine asks `store` whether it is a member.

### Shells

A shell shows what the core reports and passes on what the user does; rules live in the core. Each shell keeps a window in step the same way: a read carries the number of the last event the shell had passed on when it began (`AsOf`), and events arrive numbered, so a read never overwrites a newer event (`Timeline.swift` on Apple, `native/Timeline.cs` on Windows).

On macOS a transparent AppKit window hosts SwiftUI. One behind-window visual effect supplies the desktop blur. The split view, conversation and composer let that material through. Controls use system glass where available. Increased contrast or reduced transparency switches the window to a solid system background.

On Windows the Tauri v2 host in `windows/src-tauri` owns the core, tray, notifications, launchers and network change callbacks. It starts an adjacent `selfEcho.Window.exe` on demand. The WPF window in `windows/native` uses Desktop Acrylic through DWM and a solid background when transparency is unavailable or disabled. Closing the window ends that process and leaves the host resident. The window exits when its host pipe closes.

The window and `src-tauri/src/native.rs` exchange one UTF-8 JSON object per line over inherited standard streams. Request IDs match commands to replies while numbered events share the return pipe. The adapter calls the same functions in `ipc.rs` as the development interface. Never log frames. The Windows build compiles WPF with the .NET Framework compiler, bundles the companion and skips Vite and WebView installation. React remains available for browser demos and non-Windows development. Its generated `src/bindings.ts` comes from the Rust commands and the core's `tauri` feature.

One person owns the group. A deliberate action in the interface runs once without a second approval step. Show the target and consequences on the control itself. Pairing, operating system permissions and the core's validation of incoming data still apply.

Each desktop keeps its own shortcuts. The Mac offers the Dock, the menu bar and a screen edge. Windows offers the taskbar and a screen edge, with the notification area menu always available. At least one shortcut stays selected. The edge icon uses a native window cropped to half the icon until the pointer enters it, so the other half never covers a neighboring display. Dropping files on the edge sends them to everyone immediately. The menu bar and notification area commands explicitly send the clipboard to everyone. Pasting an attachment into the editor sends it immediately to the conversation that was open at paste time. Each conversation keeps its own draft in memory. Dragging the icon itself moves it freely until release, when it settles on the nearest edge. When the Windows chat window closes, a minimized native window keeps the selected taskbar shortcut available without keeping the chat window alive.

Windows DNS-SD (`discovery/src/windows.rs`) does not pass on a record that changes later, so a Windows device learns that a peer is showing a code only when it resolves that peer again. Its join page therefore lists every nearby device, those known to be showing a code first.

## Identity and trust

- A device's id is the BLAKE3 hash of its self-signed certificate. The key lives in the same database as the log, so a lost database is a new device, never an old device that restarts its sequence at 1. A database restored from a backup is the same device with its last entries forgotten. So that it never gives their numbers out again, numbers after a start begin at the time in milliseconds.
- Every connection is TLS 1.3 with certificates from both sides. Membership decides what a peer may do; a stranger may only pair.
- All devices belong to one person, so members trust each other: entries are not signed, and any member may relay another's log, add a device or remove one.
- Pairing uses six digits through SPAKE2, bound to both certificates (`net::pairing`). A code works once, for 5 minutes and 5 attempts. An invitation made while this device's network addresses cannot be read is refused with the reason, never shown without them.
- A removed device is told so with `Frame::Removed`: at once when it is connected, else when it next connects. It gets no entry after that, also from a member that learns of the removal while connected to it. It keeps what it has, stops syncing, and can join the same group again with a new code. The log alone never tells it, because a device that joined again reads its old removal before the entry that adds it back. The frame carries the removal's stamp for the same reason: a member that has not heard of the return still sends the old one.

## Sync

Each device appends entries to its own log and keeps a copy of every other log. What a device has is one number per author.

1. Two connected devices exchange `Hello`, with what each has.
2. Each sends the other the `Batch`es it is missing, whoever wrote them. That is how a device catches up while the author sleeps.
3. A new entry goes to every connected peer at once, and a peer passes on what others lack.
4. A batch names the stretch it covers, `(after, upto]`. One that does not connect to what the receiver has is refused and asked for again with `Need`, so the one number stays true.
5. `Have` confirms what was stored. It is the delivery receipt the interface shows.

Entries of an unknown kind are stored and passed on unread.

While selfEcho is experimental the store has one schema and no upgrade path. Its version (`VERSION` in `crates/store/src/schema.rs`) goes up with any change to the tables or to how entries fold, also when a build learns a new kind. A database of an earlier build is replaced with an empty one when the app opens, and the user is told: the device's key and pairing live in it, so the device starts over and must be paired again, and it receives the log anew. A database of a later build is refused.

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

A recall names one message by its existing author and sequence number. Each repeated send has a different ID. A file hash identifies shared bytes across those sends. The interface offers to recall a message this device shows, but the log does not check who wrote a recall: entries are not signed and members trust each other (see Identity and trust), so any member can recall any message it can name. The recall travels in the normal log, so a device that was away processes it when it reconnects. A device running an older version keeps the unknown entry and passes it on.

The store removes the message, its search text and preview, and every entry that names it (image text, Markdown, keep marks), and remembers the recalled ID, so a late copy of any of them is dropped as it arrives and the log ends the same in every arrival order. The store lists each entry that names a message, so a recall finds them without reading the log. It records pending cleanup in the same transaction, using only the hash of a message stored here, never one the recall names. A device has cleanup to do only where it showed the message or holds its content.

While any stored message still carries the content, also a forward or a direct message between two other devices that fetch it from here, nothing changes. Otherwise the last reference cancels any pending download and discards what arrived of it, and selfEcho's own unchanged copy is deleted for good on every device, the one that recalled included: from the folder, or from the recovery area where a cleanup had already moved it. A recall takes the content back from every device, so it skips the recovery area. The copy is moved out of the folder and checked before it is deleted, so a file the user saved over it meanwhile stays. Its record goes with it, so content sent again is fetched like any new file, also when a message carrying it arrives while the copy is being deleted. The sender's original, a file selfEcho did not write and an edited file stay where they are and are only no longer offered.

## Files

Content is addressed by its BLAKE3 hash. A message carries the hash, name, size and, for an image, a small preview, for a video its size, length and a poster, so the card shows at once. The file follows on its own connection from any device that holds it, resumes after a break, and enters the folder only when the whole file matches its hash. One that fails is tried five times with growing waits, and again at the next connection.

A file from another device enters the folder carrying the system's mark for a download, so that opening a program, script or shortcut in it asks first. On macOS it is the `com.apple.quarantine` attribute, which Gatekeeper reads. On Windows it is the Mark of the Web, a `Zone.Identifier` stream with zone 3 (the Internet), which SmartScreen and the Attachment Manager read. The mark is written before the file enters the folder. When the system refuses it, as on a Windows folder on a FAT or exFAT drive, the file stays out: the user is told why, as for a full disk, and it is tried again at the next start or once the settings change, such as to a folder on another drive. A file this device saved or sent is never marked, and iOS has no such mark.

Each file is of one kind, by one rule (`model::FileKind::of`): an image has a preview; a video has video information or the extension mp4, mov, m4v, webm, mkv or avi; a PDF ends in `.pdf`; anything else is another file. The store keeps the kind in an indexed column, so each kind's page and count is one query.

Only the recipient of a direct file fetches or saves it; a third device keeps the message but never shows or fetches the file. One that holds the same content anyway, such as the sender of the original, keeps offering it while the message exists. Forwarding a file sends a new message with the same hash, so nothing is copied; an image's recognized text and Markdown go with it in the same write.

Devices tell each other which files they can serve. A file that was changed, moved or deleted since is found out when it is asked for or shown, and is then no longer offered. A file older than this device keeps files is not fetched by itself, so a new device does not download years of them.

## Shortcuts, screenshots and OCR

Global shortcuts and screenshot preferences belong to each device separately, because key combinations and display scales differ across operating systems. Both register through the operating system with no idle polling: macOS through Carbon `RegisterEventHotKey`, Windows through Win32 `RegisterHotKey` on the resident UI thread. Windows reports a combination another app holds, at startup and when one is chosen; saving a shortcut ends its recording, and so does closing the window. macOS does not: registration succeeds and both apps receive the press, and `kEventHotKeyExclusive` detects only another exclusive registration while silencing every app that registers after it, so selfEcho does not use it. The Mac therefore refuses the combinations other apps most likely use (a letter, digit or Space with Command alone; a function key without Command, Option or Control) and one combination for two actions.

Screenshots freeze all displays at full resolution (ScreenCaptureKit on macOS at each display's backing scale, Per-Monitor V2 `BitBlt` on Windows, whose DPI awareness tao sets) before offering region or window selection, a floating toolbar (`Send`, direct-device menu, `Copy`, instant `OCR / MD`, and quick quality switching), and encoding as either lossless RGB PNG or tunable-quality JPEG at native or 1x logical scale. On macOS selfEcho's own windows, such as the edge icon, are left out of the capture. Recognized text belongs to the selection it was read from: moving or redrawing the selection drops it. The WPF viewer requests images by message ID. Rust applies orientation and bounds the displayed copy to 2560 pixels on its longer side. Copy, Save As and OCR still use the original. Windows plays local videos with MediaElement. The development WebView uses the `selfecho` URI scheme for images and video ranges.

The presets and the JPEG quality each encodes at come from the core (`api::screenshot_jpeg_quality`), and a custom quality outside `api::custom_jpeg_quality_range` is an error, never clamped.

Text recognition runs strictly offline on-device: macOS uses Apple Vision (`RecognizeDocumentsRequest` with `RecognizeTextRequest` fallback), and Windows uses `Windows.Media.Ocr`. What either found becomes text in one place, `api::read_ocr`. The Mac sends Vision's lines, or the blocks `RecognizeDocumentsRequest` already found, and Windows sends lines, all in pixels of the image from its top left. The Mac reads at most about 8 megapixels, scaling a larger image down evenly first; Windows scales an image larger than its recognizer reads down to fit. Lines are read as columns only where most consecutive rows hold a long line that fills its column on each side of the same gutter, so a table of short cells, a file list or chat bubbles on alternate sides read across the page. Then they are read as rows, and the rows as tables, code, lists, headings and paragraphs. Plain text keeps a line for each row the image shows, so an address or a verse keeps its breaks; Markdown joins the rows of a paragraph. Plain text travels in `image-text` (feeding FTS5 search and compact previews) and structured GitHub-Flavored Markdown travels in `image-markdown`. Both go with their message when it expires or is recalled, and saving the text already stored writes nothing.

Receipt and paste are separate device preferences. A verified original arriving for a received image with no stored text or Markdown emits `ImageReady`, including when another message already holds the file here. The desktop queues those messages by ID when automatic recognition is enabled. Pasted image files and pasted pixels use the same queue under the paste preference. The queue processes one original at a time and rechecks the preference, message, original path and missing text before saving. There is no startup scan of old messages. Manual recognition can replace earlier text.

```text
verified received original -> ImageReady -+
                                           +-> local OCR -> text and Markdown -> search and sync
clipboard image -> sent message ----------+
```

## Cleanup

Nothing runs on a timer. A round runs after a file arrives and on the first start or event of a day. Recalled files are also cleaned when the app opens and as soon as a recall is written or arrives.

| | Mac, Windows | iPhone |
|---|---|---|
| Files are removed after | 30 days | 7 days |
| or when the folder passes | 20 GB, oldest first | 2 GB, oldest first |
| Saved without asking | every file | files up to 500 MB |
| Messages are kept for | 1 year, one setting for the group | same |

- Files are cleaned on each device separately. The message stays, and the file can be fetched again from a device that still has it.
- Never touched: a kept file, a file the user changed, a file selfEcho did not write, the original of a sent file. An iPhone also keeps a file no other device is known to hold.
- A removed file can be put back for 7 days. It stays on the disk it was on, and goes back to the folder it came from, also after the user chose another folder. A copy a recall deleted is gone for good (see Recall).
- A file that cannot be moved or deleted, because it is locked or open elsewhere, is skipped and reported once, also for a recall. A recall that fails for another reason is reported once too, and the round goes on. The next round tries again.
- The file is moved first and recorded after. A start looks for moved files without a record, so a crash in between loses nothing.
- Both desktops display local expiry counts inline for shorter retention options. Saving the setting applies the change across devices in one step. The count uses the expiry query and omits kept messages and direct messages only relayed here. Messages expire by their stamp, so every device drops the same ones. A kept message stays. Their sequence numbers leave holes, which rule 4 above allows for.
