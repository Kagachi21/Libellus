//! Settings: theme, reduced motion, where files go, and the way to the shortcut
//! sheet.
//!
//! Deliberately four things. `docs/PRD.md` F-7 and R-39 say the surface covers
//! theme, the default save directory and the shortcut reference and nothing else —
//! no account, no sync, no telemetry opt-in — and the reason is not minimalism for
//! its own sake: this product's promise is that it does not talk to anything, and a
//! settings page with a network section would be a settings page implying one
//! exists.
//!
//! The theme row states its own limit. `System` is the default and the OS query is
//! not in this build, so the row says so rather than showing a "follows the system"
//! label that is false (`crate::theme::is_dark`).

use eframe::egui;

use crate::a11y;
use crate::state::prefs::{Settings, ThemeChoice};
use crate::theme;

pub fn show(ui: &mut egui::Ui, prefs: &mut Settings, open_shortcuts: &mut bool) {
    a11y::describe(ui, "Theme");
    ui.radio_value(
        &mut prefs.theme,
        ThemeChoice::System,
        "System (dark until the OS setting is read)",
    );
    ui.radio_value(&mut prefs.theme, ThemeChoice::Light, "Light");
    ui.radio_value(&mut prefs.theme, ThemeChoice::Dark, "Dark");

    ui.add_space(theme::SPACE_4);
    a11y::describe(ui, "Motion");
    ui.checkbox(&mut prefs.reduced_motion, "Reduce motion");
    ui.label(
        egui::RichText::new("Turns off every transition. There is no OS setting to follow.")
            .size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_4);
    a11y::describe(ui, "Default save directory");
    match &prefs.last_save_dir {
        Some(dir) => {
            ui.label(dir.to_string_lossy().to_string());
        }
        None => {
            ui.label("Not saved yet. The Save dialog starts in the last folder used.");
        }
    }
    ui.label(
        egui::RichText::new("This folder is remembered after a successful save. This build has no folder picker, so the Save dialog uses a typed path.")
            .size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_4);
    if ui.button("Keyboard shortcuts").clicked() {
        *open_shortcuts = true;
    }

    ui.add_space(theme::SPACE_4);
    // The `Settings.window` decision of `native/docs/ARCHITECTURE.md` §3.5, made in
    // this task: geometry lives in this file, and the row says where it is kept.
    ui.label(
        egui::RichText::new(
            "Window size and position are remembered, along with the theme, in settings.json.",
        )
        .size(theme::TYPE_SMALL),
    );
}
