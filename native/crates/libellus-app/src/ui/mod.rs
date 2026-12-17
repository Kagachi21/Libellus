//! Screen routing and the overlay mounts.
//!
//! `AppState::screen` decides what is shown and this function draws it. The startup
//! panel is a variant of that decision rather than a check here, which is what makes
//! it "the only screen reachable" when the renderer is unusable
//! (`native/docs/PLAN.md` T-33 acceptance 2): there is no branch that could draw a
//! workspace over a missing library, because the match has no such arm.
//!
//! Overlays are mounted after the screen, in layer order — palette over modal —
//! because both are `egui::Window`s and the one drawn last is the one on top.

pub mod comment_panel;
pub mod dialogs;
pub mod home;
pub mod organize;
pub mod page_paint;
pub mod palette;
pub mod shell;
pub mod startup_error;
pub mod studio;
pub mod tabs;
pub mod text_layer;
pub mod viewer;

use eframe::egui;

use crate::render::viewer_state::ViewerState;
use crate::state::{AppState, Screen};

pub fn show(ctx: &egui::Context, state: &mut AppState, viewer: &mut ViewerState) {
    // `screen` returns an owned value, so the match does not hold a borrow on
    // `state` while an arm takes `&mut state`. Both the home state and the
    // workspace are drawn inside the studio shell, so the sidebar and topbar
    // stay put while a document opens.
    match state.screen() {
        Screen::StartupError(reason) => startup_error::show(ctx, &reason),
        Screen::Home | Screen::Workspace => studio::show(ctx, state, viewer),
    }

    palette::show(ctx, state);
    dialogs::show(ctx, state);
}
