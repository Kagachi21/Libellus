//! Two-file comparison dialog (FR-68).
//!
//! The dialog collects two paths and shows the report produced by the render
//! worker through the same core function the CLI calls. It never opens a PDF,
//! extracts text or rasterises a page: all three belong to the worker that owns
//! pdfium (ADR-05).

use eframe::egui;

use libellus_core::COMPARE_LIMITATION;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let notice = state.ui.compare.notice.clone();
    let report = state.ui.compare.report.clone();

    a11y::describe(ui, "First PDF");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.compare.first)
            .id(egui::Id::new("compare-first"))
            .desired_width(360.0),
    );
    a11y::describe(ui, "Second PDF");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.compare.second)
            .id(egui::Id::new("compare-second"))
            .desired_width(360.0),
    );
    if let Some(notice) = &notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    if state.job.is_some() {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new("A job is running. Wait for it to finish.").size(theme::TYPE_SMALL));
    }

    if ui.button("Compare").clicked() {
        if let Err(reason) = state.run_compare() {
            state.ui.compare.notice = Some(reason);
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
    ui.label(egui::RichText::new(COMPARE_LIMITATION).size(theme::TYPE_SMALL));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limitation_names_the_render_dpi_and_the_text_layer_boundary() {
        assert!(COMPARE_LIMITATION.contains("150 DPI"));
        assert!(COMPARE_LIMITATION.contains("no text layer"));
    }
}
