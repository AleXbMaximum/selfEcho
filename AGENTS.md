# selfEcho contributor guide

selfEcho is a private group chat between one person's own computers and phone, over the local network only: text, images and files arrive at once on every device, and each device saves files into a folder of its own. There is no server and no account. One Rust core does the work; the Mac and iPhone apps are native Swift, the Windows app uses WPF with a resident Tauri v2 host.

## Map

| Path | Purpose |
|---|---|
| `Dev/crates/model` | Ids, clock, log entries. No I/O. |
| `Dev/crates/store` | SQLite: the log and everything folded out of it, files on this device, settings. |
| `Dev/crates/folder` | The folder on this device: receiving, safe names, hashing, cleanup. |
| `Dev/crates/net` | TLS identity, frames, pairing, file streams. |
| `Dev/crates/discovery` | Finding devices through the system's Bonjour service. |
| `Dev/crates/core` | The engine that joins these, and `api`, the one interface every shell uses. |
| `Dev/crates/ffi` | Static library and UniFFI bindings for Swift. |
| `Dev/crates/node` | A device without a window, for tests between two processes or machines. |
| `Dev/apple` | XcodeGen project for the Mac app; the iPhone app will join it. |
| `Dev/windows` | The Windows app: Tauri v2 host in `src-tauri` (its own Cargo workspace), native WPF window in `native`, React preview in `src`. |
| `Dev/ARCHITECTURE.md` | Layers, the sync protocol, cleanup rules and their reasons. Read it before changing behavior. |

## Commands

Builds, development sessions, installers and launches of built apps go through the shared Builder, from the repository root; the checks and tests below stay direct. Read `../../0_devControl/builder/skills/builder-workflow/SKILL.md` before a Builder action, and run a real one only when the current request asks for it: a build stops a running selfEcho it replaces.

```text
./builder.command info|doctor|test     # macOS: the Swift Mac app, through Dev/apple/scripts/build.sh
./builder.command dev                  # Debug build, started with --demo
./builder.command build dist|max|release|123|installer
./builder.command app-self             # installs /Applications/selfEcho.app and starts it

.\builder.bat info|doctor|test         # Windows: the Rust host and WPF app in Dev/windows
.\builder.bat dev
.\builder.bat build dist|max|release|123|installer
```

The Builder keeps Cargo and Xcode output in the checkout (`Dev/target`, `Dev/apple/build`, `Dev/windows/src-tauri/target`), as `tools/builder/cleanup.toml` declares; `-c` after a build removes it. A Mac installer is the Release app and a `.dmg`, a Windows installer `selfEcho_<version>_x64-setup.exe`. On the Mac, an agent runs a Builder build from a copy of the checkout under `/Volumes/APFS/selfEcho-tmp`, then `clean purge --yes` there and deletes the copy.

```bash
cd Dev && cargo test --workspace
cd Dev && cargo clippy --workspace --all-targets -- -D warnings
Dev/apple/scripts/build.sh            # core, bindings, Xcode project and the Mac app
```

On the user's Mac, builds, test data and other temporary files go to the external volume, not the internal disk, and are deleted when the work is done:

```bash
export CARGO_TARGET_DIR=/Volumes/APFS/selfEcho-tmp/target TMPDIR=/Volumes/APFS/selfEcho-tmp/tmp SELFECHO_BUILD_DIR=/Volumes/APFS/selfEcho-tmp/mac
```

A Debug build of the Mac app takes `--data-dir`, `--folder`, `--name`, `--at-login` and `--demo`. A Release build ignores them and uses the real folders, so test one with `CFFIXED_USER_HOME` set to a scratch folder. Start the binary from a shell for that: opened from Finder, it waits for permission to use the external volume.

Windows app, from `Dev/windows`:

```bash
# On Windows, run the native window checks with a fresh scratch output folder.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File native\tests\check.ps1 -OutputDirectory D:\selfEcho-tmp\window-tests
npm run check && npm test             # browser preview types and tests
npm run bindings                      # after changing a command or a type it sends; writes src/bindings.ts
(cd src-tauri && cargo clippy --all-targets -- -D warnings && cargo test)
npm run dev                           # runs on a Mac too, with its data apart from the Mac app's
npm run build                         # release app and NSIS installer, on Windows
```

`src/bindings.ts` is generated from `src-tauri/src/ipc.rs` and the `tauri` feature of `selfecho-core`; never edit it. A Debug build of the Windows app takes `--data-dir`, `--folder`, `--name` and `--at-login`, like the Mac's. The native window builds on Windows using the .NET Framework compiler and ships alongside the host as `selfEcho.Window.exe`. In a plain browser, `npm run vite:dev` shows the React preview with demo data (`?demo=alone|opening|failed|paused|problem|firewall|public`); the demo never enters a build.

On the user's Windows PC (`ssh win`), `cargo.exe` and `rustc.exe` in `.cargo\bin` are rustup links that fail over SSH with os error 448. Put the toolchain's own folder first on `PATH` (`Split-Path (rustup which --toolchain stable rustc)`), use `npm.cmd` and `npx.cmd`, and keep builds and test data in `D:\selfEcho-tmp`, deleted afterwards. `builder.bat` puts `%USERPROFILE%\.cargo\bin` first on `PATH`, so over SSH run it with `USERPROFILE` pointed at an empty folder and `CARGO_HOME` and `RUSTUP_HOME` set to the real `.cargo` and `.rustup`. A program started over SSH has no desktop, and Windows Firewall blocks connections into it without asking. The Windows app writes warnings, and selfEcho's own information, to `selfEcho.log` in its data folder.


## Rules

- **Nothing leaves the local network.** No telemetry, update check, relay or cloud service.
- **Idle costs nothing.** No polling timer and no heartbeat. Work starts from an event: a frame, a Bonjour sighting, a network change, a user action. Anything periodic piggybacks on the first event of the day.
- **The user's files are theirs.** Only a file selfEcho wrote, unchanged since, may be cleaned up, and it is recoverable first; a recall deletes such a copy for good. A sent file is never moved, renamed or deleted.
- **Received data is untrusted until checked.** File names go through `folder::name::safe_name`, content through its hash, peers through membership. Sizes from the network are bounded before anything is allocated.
- **Fail loudly.** No default in place of a missing or failed value, no swallowed error, no partial result shown as complete. An error message says what happened in words a user understands.
- **Rules live in Rust.** Shells show state and send actions; they never decide what syncs, what is cleaned up or what a state means.
- Dependencies point one way, by crate edges: `model` <- `store`, `folder`, `net`, `discovery` <- `core` <- `ffi`, `node` and the shells. The middle four do not know each other.
- `rustls` uses the `ring` backend; `aws-lc` does not build on the Windows machine.
- The device's private key and pairing codes never reach a log, an error message or a test's output.
- Comments say what the code cannot (a reason, an invariant, a platform fact), never what it does.
- Tests protect behavior, safety boundaries and stored or wire formats. Same function, different inputs: one table-driven test.
- Code, comments, interface text and documents are English.

## Git

Commit only when the current request asks for it, on `main`, with explicit pathspecs. Push only when asked.
