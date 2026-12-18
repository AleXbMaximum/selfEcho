//! The one selfEcho device this app runs, and the numbered events it reports to the window.
//!
//! The core lives as long as the process; the window comes and goes. While no window is open,
//! events still drive notifications and the tray, and otherwise have nowhere to go: a window that
//! opens reads everything afresh. Only problems are held for it, since they cannot be read again.

use selfecho_core::api::{Event, Listener, Platform, SelfEcho, Setup};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{ipc::Channel, AppHandle};

/// A value read after the window had been sent every event up to `as_of`. An event changes what
/// the window shows only when its number is greater, so a read and the events around it can arrive
/// in any order.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AsOf<T> {
    pub value: T,
    pub as_of: u64,
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Phase {
    Opening,
    Ready { paused: bool },
    Failed { text: String },
}

/// Where a click on a notification sends the window.
#[derive(Debug, Clone, Copy, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    Chat,
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum HostEvent {
    /// The device opened and started.
    Ready { paused: bool },
    /// It could not start; `text` says why, for the user.
    Failed { text: String },
    /// From the core, numbered from 1 in the order the core sent them.
    Core { number: u64, event: Event },
    /// The resident host keeps receiving originals after the window closes.
    OcrStatus { id: String, running: bool, error: Option<String> },
    /// Show this place. One asked for while no page listened comes right after `subscribe`.
    Go { to: Place },
    /// Something the host could not do, in words for the user.
    Problem { text: String },
}

enum State {
    Opening,
    Ready(Arc<SelfEcho>),
    Failed(String),
}

struct Inner {
    state: Mutex<State>,
    window: Mutex<Window>,
    last: AtomicU64,
    recognition: Mutex<Recognition>,
}

#[derive(Default)]
struct Recognition {
    queue: std::collections::VecDeque<String>,
    running: bool,
}

#[derive(Default)]
struct Window {
    channel: Option<Channel<HostEvent>>,
    /// Where the window goes once its page subscribes.
    place: Option<Place>,
    /// Problems the core reported while no page listened, which the next page shows, as the Mac
    /// app's store keeps them for its window.
    problems: Vec<String>,
}

/// Problems held for a window that has not opened yet; beyond this the oldest go.
const HELD_PROBLEMS: usize = 20;

/// Held by Tauri as managed state, and by the core's listener.
#[derive(Clone)]
pub struct Shared(Arc<Inner>);

impl Shared {
    pub fn new() -> Self {
        Self(Arc::new(Inner {
            state: Mutex::new(State::Opening),
            window: Mutex::new(Window::default()),
            last: AtomicU64::new(0),
            recognition: Mutex::default(),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().expect("device state lock")
    }

    fn window(&self) -> MutexGuard<'_, Window> {
        self.0.window.lock().expect("window channel lock")
    }

    /// The number of the last core event sent to the window.
    pub fn last_event(&self) -> u64 {
        self.0.last.load(Ordering::SeqCst)
    }

    pub fn core(&self) -> Option<Arc<SelfEcho>> {
        match &*self.state() {
            State::Ready(core) => Some(core.clone()),
            State::Opening | State::Failed(_) => None,
        }
    }

    pub fn failed(&self) -> bool {
        matches!(&*self.state(), State::Failed(_))
    }

    /// A new page replaces the old one's channel. A new page shows no code, so an invitation the
    /// old one left open ends.
    pub fn subscribe(&self, events: Channel<HostEvent>) -> Phase {
        let mut window = self.window();
        if let Some(to) = window.place.take() {
            if events.send(HostEvent::Go { to }).is_err() {
                window.place = Some(to);
            }
        }
        for text in std::mem::take(&mut window.problems) {
            if let Err(error) = events.send(HostEvent::Problem { text: text.clone() }) {
                log::error!("{text} It could not be shown either: {error}");
            }
        }
        window.channel = Some(events);
        drop(window);
        for id in &self.0.recognition.lock().expect("OCR queue").queue {
            self.send(HostEvent::OcrStatus { id: id.clone(), running: true, error: None });
        }
        match &*self.state() {
            State::Opening => Phase::Opening,
            State::Ready(core) => {
                core.stop_inviting();
                Phase::Ready { paused: core.is_paused() }
            }
            State::Failed(text) => Phase::Failed { text: text.clone() },
        }
    }

    /// Sends to the window, and says whether one listened. A closed window's channel fails and
    /// is dropped.
    pub fn send(&self, event: HostEvent) -> bool {
        let mut window = self.window();
        let Some(channel) = window.channel.as_ref() else {
            return false;
        };
        let sent = channel.send(event).is_ok();
        if !sent {
            window.channel = None;
        }
        sent
    }

    /// Sends the window there now, or once its page subscribes.
    pub fn go(&self, to: Place) {
        if !self.send(HostEvent::Go { to }) {
            self.window().place = Some(to);
        }
    }

    /// Forgets the closed window's channel, and ends the invitation its page may have shown.
    /// Where the next window is to go stays: the tray may have asked while this one closed.
    /// Called on the main thread, which announcing the change must not hold up.
    pub fn window_closed(&self) {
        self.window().channel = None;
        if let Some(core) = self.core() {
            tauri::async_runtime::spawn_blocking(move || core.stop_inviting());
        }
    }

    fn send_core(&self, number: u64, event: Event) {
        let problem = match &event {
            Event::Problem { text } => Some(text.clone()),
            _ => None,
        };
        if self.send(HostEvent::Core { number, event }) {
            return;
        }
        if let Some(text) = problem {
            self.hold_problem(text);
        }
    }

    fn hold_problem(&self, text: String) {
        let mut window = self.window();
        if !window.problems.contains(&text) {
            if window.problems.len() == HELD_PROBLEMS {
                window.problems.remove(0);
            }
            window.problems.push(text);
        }
    }

    pub fn receiving_text(&self, id: &String) -> bool {
        self.0.recognition.lock().expect("OCR queue").queue.contains(id)
    }

    pub fn queue_image(&self, id: &String) {
        if !cfg!(windows) {
            return;
        }
        let mut work = self.0.recognition.lock().expect("OCR queue");
        if work.queue.contains(id) {
            return;
        }
        work.queue.push_back(id.clone());
        self.send(HostEvent::OcrStatus { id: id.clone(), running: true, error: None });
        drop(work);
        self.read_images();
    }

    /// A burst of photos must not allocate a full-size bitmap for each one at once.
    fn read_images(&self) {
        let Some(core) = self.core() else {
            return;
        };
        let mut work = self.0.recognition.lock().expect("OCR queue");
        if work.running || work.queue.is_empty() {
            return;
        }
        work.running = true;
        drop(work);
        let shared = self.clone();
        tauri::async_runtime::spawn_blocking(move || loop {
            let mut work = shared.0.recognition.lock().expect("OCR queue");
            let Some(id) = work.queue.front().cloned() else {
                work.running = false;
                return;
            };
            drop(work);
            let error = crate::ocr::read_queued(&core, &id).err();
            let mut work = shared.0.recognition.lock().expect("OCR queue");
            work.queue.pop_front();
            if !shared.send(HostEvent::OcrStatus { id, running: false, error: error.clone() }) {
                if let Some(text) = error {
                    shared.hold_problem(text);
                }
            }
        });
    }

    fn opened(&self, result: Result<Arc<SelfEcho>, String>) {
        let event = match result {
            Ok(core) => {
                let paused = core.is_paused();
                *self.state() = State::Ready(core);
                HostEvent::Ready { paused }
            }
            Err(text) => {
                *self.state() = State::Failed(text.clone());
                HostEvent::Failed { text }
            }
        };
        self.send(event);
        self.read_images();
    }
}

pub fn core(shared: &Shared) -> Result<Arc<SelfEcho>, String> {
    shared.core().ok_or_else(|| "selfEcho has not started yet.".to_owned())
}

/// Receives the core's events on the core's thread, one at a time.
struct Relay {
    shared: Shared,
    app: AppHandle,
}

impl Listener for Relay {
    fn on_event(&self, event: Event) {
        if let Event::ImageReady { id } = &event {
            if crate::screenshot::current_settings().auto_ocr_received_images {
                self.shared.queue_image(id);
            }
        }
        crate::resident::on_core_event(&self.app, &event);
        let number = self.shared.0.last.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.send_core(number, event);
    }
}

pub const THIS_PLATFORM: Platform =
    if cfg!(target_os = "macos") { Platform::Mac } else { Platform::Windows };

/// Works out the setup, then opens and starts the device, all off the main thread; the window
/// learns the outcome as an event.
pub fn open(
    app: &AppHandle,
    shared: &Shared,
    setup: impl FnOnce() -> Result<Setup, String> + Send + 'static,
) {
    let listener = Arc::new(Relay { shared: shared.clone(), app: app.clone() });
    let shared = shared.clone();
    let app = app.clone();
    std::thread::Builder::new()
        .name("selfecho-open".into())
        .spawn(move || {
            let result = (|| -> Result<Arc<SelfEcho>, String> {
                let setup = setup()?;
                std::fs::create_dir_all(&setup.data_dir)
                    .map_err(|e| format!("Could not create the folder {}: {e}", setup.data_dir))?;
                crate::logfile::start(std::path::Path::new(&setup.data_dir))?;
                let core = SelfEcho::open(setup, listener).map_err(|e| e.to_string())?;
                core.start().map_err(|e| e.to_string())?;
                Ok(core)
            })();
            let result = result.map_err(|text| format!("selfEcho could not start. {text}"));
            let core = result.as_ref().ok().cloned();
            shared.opened(result);
            crate::resident::opened(&app, core.as_ref());
        })
        .expect("spawn the thread that opens selfEcho");
}

pub fn host_info(app: &AppHandle) -> crate::ipc::HostInfo {
    crate::ipc::HostInfo {
        platform: THIS_PLATFORM,
        version: app.package_info().version.to_string(),
        media_base: crate::media::base_url(),
    }
}

pub async fn set_paused(app: &AppHandle, shared: &Shared, paused: bool) -> Result<bool, String> {
    let core = core(shared)?;
    let now = crate::background(move || {
        if paused {
            core.pause();
        } else {
            core.start().map_err(|e| e.to_string())?;
        }
        Ok::<_, String>(core.is_paused())
    })
    .await??;
    crate::resident::paused_changed(app);
    Ok(now)
}
