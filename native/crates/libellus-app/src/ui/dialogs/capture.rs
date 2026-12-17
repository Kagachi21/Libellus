//! Screen capture handoff (FR-90).
//!
//! The platform module writes the screen to a scratch PNG; this dialog only
//! chooses the output name and DPI, then queues one `ImagesToPdf` job. There is
//! no raster encoder and no PDF writer behind this dialog, and the scratch file
//! is deleted when the job that read it finishes.

use eframe::egui;
use libellus_core::PLATFORM_LIMITATION;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

/// The dialog body. A missing capture utility is reported by the command with
/// the utility's name, so no control here is offered without a real route.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    if state.job.is_some() {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
        ui.add_space(theme::SPACE_2);
    }

    a11y::describe(ui, "Output PDF");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.capture.output)
            .id(egui::Id::new("capture-output"))
            .desired_width(360.0),
    );

    ui.horizontal(|ui| {
        a11y::describe(ui, "DPI");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.capture.dpi)
                .id(egui::Id::new("capture-dpi"))
                .desired_width(64.0),
        );
    });

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(PLATFORM_LIMITATION).size(theme::TYPE_SMALL));
    if let Some(notice) = &state.ui.capture.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    if ui.button("Capture and queue").clicked() {
        match state.queue_capture() {
            Ok(()) => {
                state.ui.capture.notice = None;
                state.ui.notice = Some("Screen capture queued.".to_string());
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(reason) => state.ui.capture.notice = Some(reason),
        }
    }
}
