//! Password prompt for an encrypted file.
//!
//! The worker answers `NeedsPassword` or `WrongPassword`; the state keeps the
//! path and opens this sheet. Submitting retries the same `Open` command with
//! the typed password, and the sheet closes when `Opened` arrives.

use eframe::egui;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(
        egui::RichText::new(format!(
            "{} is encrypted. Type its password to open it.",
            state.ui.password.path
        ))
        .size(theme::TYPE_SMALL),
    );
    ui.add_space(theme::SPACE_3);

    a11y::describe(ui, "Document password");
    let response = ui.add(
        egui::TextEdit::singleline(&mut state.ui.password.password)
            .id(egui::Id::new("password-input"))
            .password(true)
            .hint_text("password")
            .desired_width(320.0),
    );
    if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
        if let Err(notice) = state.submit_password() {
            state.ui.password.notice = Some(notice);
        }
    }

    if let Some(notice) = &state.ui.password.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_4);
    if ui.button("Unlock").clicked() {
        if let Err(notice) = state.submit_password() {
            state.ui.password.notice = Some(notice);
        }
    }
}
