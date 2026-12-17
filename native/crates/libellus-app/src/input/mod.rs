//! Input wiring.
//!
//! Three files, three jobs that must not merge: `shortcuts.rs` owns the chords,
//! `commands.rs` owns what they do, and `keyboard.rs` is the one place a keystroke
//! is read. A widget that reads `ctx.input` directly is a second dispatch path, and
//! a second dispatch path is how one shortcut ends up doing two things in two
//! modes.

pub mod commands;
pub mod keyboard;
pub mod shortcuts;
