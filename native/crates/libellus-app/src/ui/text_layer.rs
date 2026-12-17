//! The text-selection panel.
//!
//! This is a real selection surface, not a simulated one: the text comes from
//! pdfium through `Command::ExtractText`, and egui's own label lets the user
//! drag across it and copy. Drawing a second invisible hit-test over the raster
//! would be a second implementation of page-space hit testing, which is the
//! defect class `geom::PageTransform` exists to prevent.
//!
//! A scanned page has no text. The panel says so and names OCR rather than
//! showing an empty box that looks like a rendering failure.

use eframe::egui;

use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(egui::RichText::new("Text").strong());
    ui.add_space(theme::SPACE_2);

    let Some(tab) = state.active_tab() else {
        ui.label(egui::RichText::new("Open a document first.").size(theme::TYPE_SMALL));
        return;
    };
    let index = tab.text_page();
    let count = tab.model().page_count() as u32;
    let lines = tab.text(index).to_vec();
    let text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    ui.horizontal(|ui| {
        let previous = ui.add_enabled(index > 0, egui::Button::new("Previous")).clicked();
        let next = ui
            .add_enabled(index.saturating_add(1) < count, egui::Button::new(">"))
            .clicked();
        ui.label(
            egui::RichText::new(format!("Page {}", index.saturating_add(1)))
                .size(theme::TYPE_SMALL),
        );
        if previous || next {
            let target = if next {
                index.saturating_add(1)
            } else {
                index.saturating_sub(1)
            };
            state.request_text_page(target);
        }
    });

    ui.add_space(theme::SPACE_2);
    if text.trim().is_empty() {
        ui.label(
            egui::RichText::new(
                "No selectable text on this page. If it is a scan, use Make searchable (OCR).",
            )
            .size(theme::TYPE_SMALL),
        );
        return;
    }

    if ui.button("Copy page text").clicked() {
        // [VERIFY] `Output::copied_text` is egui's dependency-free clipboard
        // route. If the pinned egui moved it, the fallback is the platform
        // clipboard crate, which this build deliberately does not depend on.
        ui.ctx().output_mut(|output| output.copied_text = text.clone());
    }
    ui.add_space(theme::SPACE_2);
    ui.add(
        egui::ScrollArea::vertical()
            .max_height(280.0)
            .show(ui, |ui| {
                ui.label(text);
            })
            .inner,
    );
}
