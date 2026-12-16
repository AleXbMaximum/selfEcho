//! What this device is doing for the group, told to the shell when it changes.
//!
//! Every change is an event that already happened: a transfer starting, its bytes, a peer
//! confirming. A burst of them is told once at most every `EVERY`, the last of it by a one-shot
//! wait that only a change starts, so an idle device schedules nothing.

use super::{failed, Engine, Result};
use crate::api::{Activity, Event, Flow};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Pace {
    told: Option<(Instant, Activity)>,
    /// A wait is running that tells the newest state when it ends.
    waiting: bool,
}

/// Files other devices are fetching from this one, each under its own number.
#[derive(Default)]
pub struct Serving(Mutex<HashMap<u64, Served>>);

struct Served {
    sent: Arc<AtomicU64>,
    size: u64,
}

impl Serving {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, Served>> {
        self.0.lock().expect("a thread panicked while holding the files being sent")
    }

    /// Counts the file until `stop` is called with the number this returns. `sent` holds the
    /// bytes it has so far, which starts at the offset the receiver asked for.
    pub fn start(&self, sent: Arc<AtomicU64>, size: u64) -> u64 {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        self.lock().insert(number, Served { sent, size });
        number
    }

    pub fn stop(&self, number: u64) {
        self.lock().remove(&number);
    }

    fn flow(&self) -> Flow {
        let served = self.lock();
        Flow {
            files: served.len() as u32,
            done_bytes: served.values().map(|s| s.sent.load(Ordering::Relaxed)).sum(),
            total_bytes: served.values().map(|s| s.size).sum(),
        }
    }
}

impl Engine {
    pub fn activity(&self) -> Result<Activity> {
        let undelivered =
            if self.has_left() { 0 } else { self.store.undelivered(self.me).map_err(failed)? };
        Ok(Activity { receiving: self.transfers.flow(), sending: self.serving.flow(), undelivered })
    }

    /// Something `activity` reports may have changed. Never call it holding the transfer queue or
    /// the files being sent: telling reads both.
    pub(super) fn activity_changed(&self) {
        let mut pace = self.pace();
        if pace.waiting {
            return;
        }
        let wait =
            pace.told.as_ref().map_or(Duration::ZERO, |(at, _)| EVERY.saturating_sub(at.elapsed()));
        if wait.is_zero() {
            self.tell_activity(&mut pace);
            return;
        }
        pace.waiting = true;
        let engine = self.this.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(engine) = engine.upgrade() {
                let mut pace = engine.pace();
                pace.waiting = false;
                engine.tell_activity(&mut pace);
            }
        });
    }

    /// Read and sent under the lock, so that a newer state is never overtaken by an older one.
    fn tell_activity(&self, pace: &mut Pace) {
        let Some(now) = self.report(self.activity()) else { return };
        if pace.told.as_ref().is_some_and(|(_, told)| *told == now) {
            return;
        }
        pace.told = Some((Instant::now(), now));
        self.events.send(Event::Activity { activity: now });
    }

    fn pace(&self) -> MutexGuard<'_, Pace> {
        self.pace.lock().expect("a thread panicked while telling what this device is doing")
    }
}
