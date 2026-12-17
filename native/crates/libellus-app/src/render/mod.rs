//! Module wiring for the app's worker side.
//!
//! Two threads live here. [`render_thread`] owns pdfium and the `Renderer`;
//! [`job_thread`] owns file writes. The UI never constructs either one, so a
//! missing native library becomes a state the shell can draw rather than a
//! startup crash (`native/docs/ADR.md` ADR-05, ADR-14).
//!
//! [`texture_cache`] and [`visible`] are the pure pieces the render thread
//! drives. Texture handles stay in `viewer_state.rs`, outside `AppState`,
//! because a GPU resource is not a document fact.

#[cfg(not(target_arch = "wasm32"))]
pub mod job_thread;
#[cfg(not(target_arch = "wasm32"))]
pub mod render_thread;
pub mod texture_cache;
pub mod viewer_state;
pub mod visible;

use std::sync::mpsc::{self, Receiver, Sender, SyncSender};

use libellus_core::limits::RENDER_COMMAND_QUEUE;
use libellus_core::message::{Command, Event};

/// The app side of the protocol.
///
/// Commands go one way and events come back; keeping them in one struct means a
/// caller cannot swap the ends of two different channels and then spend a frame
/// wondering why no page rendered.
#[derive(Debug)]
pub struct Channels {
    pub command_tx: SyncSender<Command>,
    pub event_rx: Receiver<Event>,
}

impl Channels {
    /// Builds the app side and returns the worker side with it.
    ///
    /// Commands are bounded at [`RENDER_COMMAND_QUEUE`], so a stuck render thread
    /// applies backpressure instead of growing memory (ADR-05). Events stay on an
    /// unbounded channel because the worker must never block on reporting, and
    /// the app drains them with `try_recv` every frame.
    pub fn new() -> (Self, Receiver<Command>, Sender<Event>) {
        let (command_tx, command_rx) = mpsc::sync_channel(RENDER_COMMAND_QUEUE);
        let (event_tx, event_rx) = mpsc::channel();
        (
            Self {
                command_tx,
                event_rx,
            },
            command_rx,
            event_tx,
        )
    }
}
