//! Delivers events to the shell from one thread, so they arrive in order and a slow listener holds
//! up neither the network nor a caller.

use crate::api::{Event, Listener};
use std::sync::{mpsc, Arc};

pub struct Events(mpsc::Sender<Event>);

impl Events {
    /// The thread ends when this is dropped.
    pub fn start(listener: Arc<dyn Listener>) -> Self {
        let (send, receive) = mpsc::channel();
        std::thread::Builder::new()
            .name("selfecho-events".into())
            .spawn(move || receive.iter().for_each(|event| listener.on_event(event)))
            .expect("the system cannot start a thread");
        Self(send)
    }

    pub fn send(&self, event: Event) {
        // Fails only when the listener panicked, which its own thread already reported.
        let _ = self.0.send(event);
    }
}
