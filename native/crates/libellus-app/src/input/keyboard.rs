//! Turning a keystroke into a command.
//!
//! One scan over the registry, in table order, returning the first command whose
//! chord was pressed *and* is enabled. That ordering is the whole dispatch rule and
//! it is why there is no chord-to-command map: `Ctrl+R` is bound to two commands,
//! and which one fires depends on whether a page is selected — a fact a map cannot
//! express without a mode argument it would then have to keep in step with the
//! registry (`native/docs/PLAN.md` T-33).
//!
//! When nothing is enabled but something was pressed, the first disabled match is
//! returned rather than `None`. That is what lets the shell say "Select at least one
//! page" instead of swallowing the keystroke: a shortcut that does nothing and says
//! nothing is indistinguishable from a broken one.
//!
//! A chord without `Mod` is suppressed while a text field has focus. Otherwise
//! `Delete` in a rename field would delete pages, which is the one class of bug that
//! makes a keyboard-first interface dangerous rather than fast.

use eframe::egui;

use crate::input::commands::{self, Availability, CommandContext, CommandId};
use crate::input::shortcuts;

/// What a keystroke resolved to, whether or not it can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dispatch {
    pub command: CommandId,
    pub availability: Availability,
}

/// The command this frame's keystroke names, if any.
pub fn dispatch(ctx: &egui::Context, context: &CommandContext) -> Option<Dispatch> {
    let text_focused = ctx.wants_keyboard_input();
    let mut blocked: Option<Dispatch> = None;

    for command in commands::all() {
        let Some(shortcut) = command.shortcut else {
            continue;
        };
        for chord in shortcuts::chords(shortcut) {
            if text_focused && !chord.has_command() {
                continue;
            }
            if !ctx.input(|input| chord.pressed(input)) {
                continue;
            }
            let availability = command.availability(context);
            if availability.is_enabled() {
                return Some(Dispatch {
                    command: command.id,
                    availability,
                });
            }
            blocked.get_or_insert(Dispatch {
                command: command.id,
                availability,
            });
        }
    }

    blocked
}

/// Whether Escape was pressed this frame.
///
/// The precedence chain — palette, then modal, then selection, then mode
/// (`docs/PRD.md` §7.2) — belongs to the state that owns those layers, so this
/// answers only the key question. See `AppState::escape`.
pub fn escape(ctx: &egui::Context) -> bool {
    pressed(ctx, egui::Key::Escape)
}

/// Whether `key` was pressed this frame.
///
/// The palette's own navigation uses this rather than reading input itself, so
/// every key the shell listens for is read in one file.
pub fn pressed(ctx: &egui::Context, key: egui::Key) -> bool {
    ctx.input(|input| input.key_pressed(key))
}
