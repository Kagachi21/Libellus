//! Offset preflight dialog (FR-111 and FR-69).
//!
//! Every check reads the page tree and resource dictionaries through core, so
//! this dialog binds no renderer and mutates nothing. The report is built once
//! from core's findings and printed verbatim; there is no second severity
//! vocabulary in the shell.

use eframe::egui;

use libellus_core::PREFLIGHT_LIMITATION;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    // The form is copied out before any button can borrow `state` again. The
    // copied strings are the values painted this frame, not a second store.
    let profile = state.ui.preflight.profile.clone();
    let mut min_dpi = state.ui.preflight.min_dpi.clone();
    let notice = state.ui.preflight.notice.clone();
    let report = state.ui.preflight.report.clone();

    a11y::describe(ui, "Profile");
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(profile.as_str()).size(theme::TYPE_UI));
        ui.label(egui::RichText::new("offset is the only profile in this build").size(theme::TYPE_SMALL));
    });

    a11y::describe(ui, "Minimum image DPI");
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut min_dpi)
                .id(egui::Id::new("preflight-min-dpi"))
                .desired_width(80.0)
                .hint_text("Blank skips the image check"),
        );
    });
    state.ui.preflight.min_dpi = min_dpi;

    if let Some(notice) = &notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_2);
    if ui.button("Run preflight").clicked() {
        match state.run_preflight() {
            Ok(()) => state.ui.preflight.notice = None,
            Err(reason) => {
                state.ui.preflight.notice = Some(reason);
            }
        }
    }

    if !report.is_empty() {
        ui.add_space(theme::SPACE_3);
        ui.label(egui::RichText::new("Report").strong());
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                ui.label(egui::RichText::new(report.as_str()).size(theme::TYPE_SMALL));
            });
    }

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(PREFLIGHT_LIMITATION).size(theme::TYPE_SMALL));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_states_that_no_pixels_are_checked() {
        assert!(
            PREFLIGHT_LIMITATION.contains("Painted colours and total ink coverage are not parsed")
        );
    }
}
