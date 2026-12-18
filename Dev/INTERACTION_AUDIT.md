# Desktop interaction audit

The review covers the macOS Swift app and the Windows React, Tauri and native screenshot interfaces. This report records the original failures, changes made in the source tree and the boundary of the checks. The installed applications were left running or closed as found.

## Everyday actions

| Surface | macOS and Windows |
|---|---|
| Received pictures | Hover for **Copy image**. Right-click for **Copy image** to paste upright pixels into an editor or **Copy file** to paste the original file into Finder or Explorer. Use the file action to preserve encoding, metadata and animation. |
| Other attachments | Local originals offer **Copy file**, **Save As…** and reveal. **Open** uses the default app for documents. Videos retain playback controls and copy as files. Save As creates a new copy and refuses to overwrite an existing file. |
| Preview or transfer in progress | A preview is never exported as the original. **Get** downloads a missing original when available. **Put back** restores a recoverable copy. Stored OCR text and Markdown can be copied even before download. |
| Selection | Command-click or Ctrl-click toggles a message. Shift-click extends the selection. The selection bar, context menu and Command/Ctrl+C copy available attachments. One picture defaults to pixels. Multiple files copy in chat order. Mixed or incomplete batches have no bulk copy action. |
| Text | Drag over words to select them. Copy the selection with the system shortcut. The message menu copies the whole message. A separate handle forwards the message to another conversation. |
| Dragging files | Drag the file handle to export a copy to another app. Drag a card to a sidebar conversation to forward a message inside selfEcho. **Send to** remains available from the menu. |
| Search and detail | Open results refresh as originals and recognized text arrive. Windows compact results have their own menu. Mac search uses full cards. Mac **Inspect text & Markdown** is available before the first OCR run. Quick Look remains a system view. Windows viewer shortcuts respect selected text. |
| Sidebar | A peer menu copies the full device ID and current or last known IP address when available. Removing a device stops sync immediately. Its existing messages and files stay in place. |
| Composer | Enter sends after composition ends. Shift+Enter inserts a line break. Text paste edits the draft. Pasting attachments sends them immediately to the open conversation and leaves the text draft intact. |
| Sending destinations | Dropping on a conversation targets that conversation. The chat area targets the open chat. Dropping on the edge sends to everyone immediately. The explicit menu bar and tray clipboard commands send to everyone immediately. The Mac File menu clipboard command uses the open conversation. |
| Screenshots | The Mac defaults to the chat active at capture start. Windows defaults to everyone. Labels show the target and the device menu supports direct sends. |
| History | Keep protects a message. Recall acts on all devices immediately and can permanently remove selfEcho's unchanged copy. Shorter retention options show the local expiry count inline. Applying a new duration changes history on every device. The seven-day recovery window for ordinary file cleanup does not restore expired messages. |

## Findings and fixes

The Windows draft loss and the Mac out-of-order partial drop were reproduced with isolated inputs. Further findings came from tracing the controls through both hosts and the Rust core.

| Finding | Change and verification |
|---|---|
| High · File and image copy missing | [Mac clipboard](apple/Packages/SelfEchoKit/Sources/SelfEchoKit/Model/AttachmentCopy.swift) and [Windows host](windows/src-tauri/src/files.rs) resolve originals by message ID. A failed lookup aborts the batch before replacing clipboard content. A Mac change-count check protects newer clipboard content during decode. Windows clears stale formats while holding the clipboard open. Native readback covered file order, pixels and stale formats. |
| High · Drafts lost on search or carried between chats | The [Mac editor](apple/Mac/Main/Composer.swift) and [Windows editor](windows/src/views/chat/Composer.tsx) use drafts keyed by conversation above the editor. They survive navigation in memory. Tests cover isolation and clearing. Windows tests also switch chats during a send and preserve a failed draft. |
| High · Mac batch sent items 3 and 1 while silently losing item 2 | [DroppedFiles](apple/Packages/SelfEchoKit/Sources/SelfEchoKit/Model/DroppedFiles.swift) collects provider results on the main actor by original index. A failed provider prevents the entire send. A separate send failure after processing begins reports how many succeeded. Tests delay the first provider, fail the second and also check a successful batch. |
| Medium · Attachment destinations | The [Mac composer](apple/Mac/Main/Composer.swift) and [Windows sender](windows/src-tauri/src/sending.rs) send directly to the chat open at paste time. Main and sidebar drop indicators identify the destination. Both edge launchers send to the group. |
| Medium · Long Windows OCR output clipped | The [native panel](windows/src-tauri/src/screenshot/native.rs) measures the wrapped text, clips drawing to the panel and shows a scroll indicator. Wheel, arrows, Page Up/Down, Home and End move through the result. Changing the selection or output mode resets the offset. Native GDI tests cover short and long content at 100%, 150% and 200%. |
| Medium · Duplicate OCR requests or invisible failures | Card, search and viewer use shared per-message progress and errors. Repeating an active request does no extra work. A failed manual request can be retried. The React suite covers failure, retry and overlap with automatic recognition. |
| Medium · Forwarding prevented text selection | [Mac cards](apple/Packages/SelfEchoKit/Sources/SelfEchoKit/Views/MessageViews.swift) and [Windows cards](windows/src/views/messages/MessageView.tsx) separate selecting words from dragging a message. Pointer tests cover text, the forward handle, media previews and action buttons. |
| Low · Inconsistent full-width pairing digits | [Mac](apple/Mac/Settings/PairingPane.swift) and [Windows](windows/src/views/pairing/AddDevicePage.tsx) accept full-width digits and whitespace and identify invalid characters or extra digits. Tests use synthetic input and check field state without recording codes. |
| Additional gaps · File export, peer details and history | Native export offers copy only. Windows tests check that Save As preserves the download mark and refuses overwrites. Peer menu tests check full ID and last IP. The [preview query](crates/store/src/log.rs) shares the expiry filter, skips kept messages and excludes relayed conversations invisible on this device. Tests check inline previews and immediate application of the selected duration. |

## Chinese text recognition

Three separate failures contributed to missing Chinese in search.

1. **No scan on arrival.** Previously an image could arrive without recognized text. Clipboard file lists also bypassed the pasted-pixel path. The [core](crates/core/src/engine/view.rs) signals when an incoming original is available here and lacks text and Markdown. The [Mac coordinator](apple/Mac/App/ScreenshotCoordinator.swift) and [Windows queue](windows/src-tauri/src/device.rs) process one image at a time and recheck the message before saving. Both clipboard representations honor the paste preference.
2. **Mac language order.** In a mixed heading the default Vision order returned `iX` for the Chinese portion. That nonempty result bypassed fallback. [Vision](apple/Packages/SelfEchoKit/Sources/SelfEchoKit/OCR/VisionRecognizer.swift) now prioritizes supported Simplified Chinese, Traditional Chinese and English in both requests. It removes overlapping title lines. Synthetic samples covered all three languages and mixed headings.
3. **Windows language selection.** The tested PC had `en-US` and `zh-Hans-CN`. The profile chose English and returned no text for a Chinese-only sample. The Chinese engine read it. [Automatic mode](windows/src-tauri/src/ocr.rs) on an English profile tries installed Chinese first and uses that result if it contains Han characters. Otherwise it uses the profile engine. An explicit language takes precedence. Settings flag unavailable language packs. Synthetic samples covered Simplified Chinese, English and mixed text.

```text
original available -> local OCR -> text and Markdown -> conversation sync and search
```

**Settings → Screenshots & OCR → Recognize text in received images** is enabled by default on each desktop. Recognition runs offline. Saved text follows the image through ordinary group sync. Existing history is left alone. To revisit an old or incorrect result, get the original and choose **Recognize text**. The [search tests](crates/store/tests/store.rs) cover stored Chinese and short queries.

OCR accuracy still depends on the image and installed languages. A Mac sample lost an occasional character and Windows confused similar Latin letters. Windows automatic mode can require two passes and can accept a false Han match. The **Windows OCR language** setting lets the user choose the engine explicitly. Pixel copy is limited to 67,108,864 pixels on Mac. The Windows decoder limits source and RGBA sizes to 512 MiB each. Copy file remains available for oversized or unsupported images.

## Verification

| Check | Result |
|---|---|
| Rust workspace | 130 passed. Two local-network discovery tests ignored by their existing attributes. [Two-device loopback](crates/core/tests/devices.rs) covers receipt, the image-ready event, text sync and absence of another OCR trigger from saving text. Workspace Clippy passed with warnings denied. |
| macOS | 39 Swift tests passed, including [private pasteboard readback](apple/Packages/SelfEchoKit/Tests/SelfEchoKitTests/AttachmentCopyTests.swift) and [ordered drops and drafts](apple/Packages/SelfEchoKit/Tests/SelfEchoKitTests/InteractionTests.swift). Debug and Release app source type checks passed. An isolated AppKit Command-V check with a mock sender covered PNG, TIFF, JPEG, a file, an image with text, text alone and an empty clipboard. Each attachment triggered one call to the original target and left the draft unchanged. |
| Windows window | TypeScript checks and 70 tests passed, including [React interactions](windows/src/views/messages/copy.test.tsx) and [peer menus](windows/src/views/frame/Sidebar.test.tsx). The test host isolates commands from real conversations. |
| Windows host | Native Windows Clippy passed with warnings denied. 26 tests passed. The live firewall and external video fixture tests remained ignored. The host also passed 23 tests and Clippy on Mac. Isolated Windows checks included clipboard readback across text, file and image formats. |

A live desktop pass is still needed for cross-application drag and paste into Finder, Explorer and document editors, real Chinese IME candidates, keyboard-only navigation, VoiceOver and Narrator, and visual inspection of the final OCR line on high-DPI displays. Loopback tests do not exercise a pair of installed desktop apps. This review did not install builds, restart selfEcho or send messages to the user's devices.
