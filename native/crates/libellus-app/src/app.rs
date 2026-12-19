//! The `eframe::App`: the per-frame order, the event drain and the window's own
//! state.
//!
//! The order is `input → state → paint`, which `native/docs/ARCHITECTURE.md` §2.4
//! states and this file enforces in three lines: drain the channel, run at most one
//! command, then draw. Nothing paints before the state it reads has been settled for
//! the frame, so a screen can never show a document one keystroke behind the model.
//!
//! **No renderer is constructed here.** The command and event channel pair is
//! handed to a dedicated worker in [`crate::render::render_thread`]. The worker
//! binds pdfium when the first command arrives, so a fresh clone still opens a
//! window and a missing library becomes a designed panel (ADR-14).

#[cfg(not(target_arch = "wasm32"))]
use std::thread::JoinHandle;

use eframe::egui;
use libellus_core::message::Event;

use crate::input::keyboard;
use crate::render::viewer_state::ViewerState;
use crate::render::{Channels, EventSink};
#[cfg(not(target_arch = "wasm32"))]
use crate::render::{job_thread, render_thread};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
use crate::state::notifications::NoticeKind;
use crate::state::prefs::{AccentChoice, Settings, WindowGeometry};
use crate::state::{AppState, CommandOutcome, EscapeOutcome};
use crate::{theme, ui};

pub struct LibellusApp {
    state: AppState,
    channels: Channels,
    job_channels: Channels,
    /// Uploaded pages and the visible set. Kept beside the state rather than in
    /// it because a texture is a GPU resource, not a document fact.
    viewer: ViewerState,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<JoinHandle<()>>,
    #[cfg(not(target_arch = "wasm32"))]
    job_worker: Option<JoinHandle<()>>,
    /// The last theme actually installed, so `apply` runs on a change rather than
    /// every frame.
    applied: Option<(bool, bool, AccentChoice)>,
    /// The window's geometry as of the last frame, written to `settings.json` on
    /// save. Captured here because `save` is not given a context.
    geometry: Option<WindowGeometry>,
}

impl LibellusApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        prefs: Settings,
        startup: Option<std::path::PathBuf>,
    ) -> Self {
        let (channels, command_rx, event_tx) = Channels::new();
        let (job_channels, job_command_rx, job_event_tx) = Channels::new();

        // Every worker event wakes the UI. Without this, egui keeps showing the
        // previous frame until the next mouse or key input, so an open or a
        // finished job looks like nothing happened.
        #[cfg(not(target_arch = "wasm32"))]
        let wake: Arc<dyn Fn() + Send + Sync> = {
            let ctx = cc.egui_ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        #[cfg(not(target_arch = "wasm32"))]
        let worker = Some(render_thread::spawn(
            command_rx,
            EventSink::new(event_tx, Arc::clone(&wake)),
        ));
        #[cfg(not(target_arch = "wasm32"))]
        let job_worker = Some(job_thread::spawn(
            job_command_rx,
            EventSink::new(job_event_tx, wake),
        ));
        #[cfg(target_arch = "wasm32")]
        let _ = (command_rx, event_tx, job_command_rx, job_event_tx);

        let mut state = AppState::new(prefs);
        #[cfg(target_arch = "wasm32")]
        {
            state.render = crate::state::RenderStatus::Unavailable(
                libellus_core::RenderUnavailableReason::Other(
                    "The browser preview cannot load the native renderer. Open Libellus on the desktop to view PDFs."
                        .to_string(),
                ),
            );
        }

        // A path given on the command line opens as soon as the first frame
        // runs, so double-clicking a file or dropping one on the executable
        // lands in the document instead of the home screen.
        if let Some(path) = startup {
            if let Err(message) = state.queue_open(&path) {
                state.notify(NoticeKind::Error, message);
            }
        }

        Self {
            state,
            channels,
            job_channels,
            viewer: ViewerState::default(),
            #[cfg(not(target_arch = "wasm32"))]
            worker,
            #[cfg(not(target_arch = "wasm32"))]
            job_worker,
            applied: None,
            geometry: None,
        }
    }

    /// Applies the commands this frame's keystroke names.
    ///
    /// One command per frame: two shortcuts pressed in the same frame is a
    /// key-repeat artefact, and running both makes the second act on a state the
    /// user did not see. The first match wins, in registry order.
    fn handle_input(&mut self, ctx: &egui::Context) {
        if keyboard::escape(ctx) {
            if let EscapeOutcome::Consumed(focus) = self.state.escape() {
                if let Some(id) = focus {
                    ctx.memory_mut(|memory| memory.request_focus(id));
                }
            }
        }

        let context = self.state.command_context();
        if let Some(dispatch) = keyboard::dispatch(ctx, &context) {
            let outcome = self.state.run(dispatch.command, ctx.memory(|memory| memory.focused()));
            if outcome == CommandOutcome::Quit {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Reads the window's position and size from the viewport.
    ///
    /// [VERIFY] `ViewportInfo::outer_rect` is the outer window rectangle in points.
    /// If the pinned egui does not expose it, the fallback is size only, from
    /// `ctx.screen_rect()`: position is lost and the window reopens centred, which is
    /// a smaller loss than not persisting a size at all.
    fn capture_geometry(ctx: &egui::Context) -> Option<WindowGeometry> {
        let rect = ctx.input(|input| input.viewport().outer_rect)?;
        Some(WindowGeometry {
            x: rect.min.x,
            y: rect.min.y,
            width: rect.width(),
            height: rect.height(),
            // Maximised state is not read: a restored maximised window whose
            // restore-size was never captured reopens maximised at the size of the
            // screen it was on, which is a worse failure than not restoring it.
            maximised: false,
        })
    }
}

impl eframe::App for LibellusApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The viewer sees a render reply before the state consumes the event,
        // because uploading pixels needs the context. Both then see the same
        // event value; the state only handles the facts it owns.
        let mut events: Vec<Event> = self.channels.event_rx.try_iter().collect();
        events.extend(self.job_channels.event_rx.try_iter());
        let had_events = !events.is_empty();
        for event in events {
            self.viewer.apply_event(ctx, &event);
            self.state.apply_event(event);
        }
        // An event applied during this frame can queue a render request or
        // change the screen; keep frames coming until the queue settles.
        if had_events {
            ctx.request_repaint();
        }

        // A panic is a screen, not a crash. The hook in `main.rs` put the message
        // here; drawing it is the "shows a message rather than aborting silently"
        // half of T-33's panic requirement.
        if let Some(message) = crate::panic_message() {
            panic_panel(ctx, message);
            return;
        }

        self.handle_input(ctx);
        self.state.prune_selection();

        if let Some(geometry) = Self::capture_geometry(ctx) {
            self.geometry = Some(geometry);
        }

        let dark = theme::is_dark(self.state.prefs.theme);
        let reduced = self.state.prefs.reduced_motion;
        let accent = self.state.prefs.accent;
        if self.applied != Some((dark, reduced, accent)) {
            // The accent is installed before `apply` reads the palette, so the
            // egui visuals and every later `palette(dark)` agree on one accent.
            theme::set_accent(accent);
            theme::apply(ctx, self.state.prefs.theme, reduced);
            self.applied = Some((dark, reduced, accent));
        }

        ui::show(ctx, &mut self.state, &mut self.viewer);

        // A command queued while a dialog or a shortcut was handled is sent
        // after paint, so the worker never sees state from half a frame.
        for command in self.state.take_commands() {
            let sent = match command {
                libellus_core::Command::Run { .. } => {
                    self.job_channels.command_tx.try_send(command)
                }
                // An export reads on the render thread and writes on the job
                // thread, so Cancel has to reach both. Each worker ignores a
                // job id it does not own.
                libellus_core::Command::Cancel { job } => {
                    let job_result = self
                        .job_channels
                        .command_tx
                        .try_send(libellus_core::Command::Cancel { job });
                    let render_result = self
                        .channels
                        .command_tx
                        .try_send(libellus_core::Command::Cancel { job });
                    job_result.and(render_result)
                }
                _ => self.channels.command_tx.try_send(command),
            };
            if sent.is_err() {
                self.state.notify(
                    NoticeKind::Error,
                    "The worker is busy. Wait for the current task and try again.",
                );
            }
        }
    }

    /// Writes `settings.json`.
    ///
    /// eframe calls this periodically and on exit. A failure is reported on stderr
    /// and nowhere else: a preference that could not be saved is not worth an error
    /// panel over the document the user is working in.
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        if let Some(geometry) = self.geometry {
            self.state.prefs.window = Some(geometry);
        }
        if let Err(err) = self.state.prefs.store() {
            eprintln!("libellus: settings were not written: {err}");
        }
    }
}

impl Drop for LibellusApp {
    fn drop(&mut self) {
        let _ = self
            .channels
            .command_tx
            .try_send(libellus_core::Command::Shutdown);
        let _ = self
            .job_channels
            .command_tx
            .try_send(libellus_core::Command::Shutdown);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = self.job_worker.take() {
            let _ = worker.join();
        }
    }
}

/// The panel a caught panic leaves behind.
fn panic_panel(ctx: &egui::Context, message: &str) {
    egui::CentralPanel::default().show(ctx, |ui| {
        ui.add_space(theme::SPACE_7);
        ui.vertical_centered(|ui| {
            ui.set_max_width(640.0);
            ui.heading(egui::RichText::new("Libellus stopped.").size(theme::TYPE_HEADING));
            ui.add_space(theme::SPACE_3);
            ui.label(
                "The window stayed open so this can be read. The same detail was written to stderr.",
            );
            ui.add_space(theme::SPACE_4);
            ui.label(
                egui::RichText::new(message)
                    .monospace()
                    .size(theme::TYPE_SMALL),
            );
            ui.add_space(theme::SPACE_5);
            if ui.button("Quit Libellus").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    });
}
