//! Image import into a PDF page (FR-62).
//!
//! The file route reads a saved PNG and queues one `ImagesToPdf` job. That job
//! calls the same `images_to_pdf` entry point screenshot capture and scanner
//! pages use, so there is no second raster decoder and no second PDF writer.
//!
//! The clipboard route asks the platform for an image and writes it to a
//! scratch PNG; both routes then queue the same `ImagesToPdf` job.

use eframe::egui;
use libellus_core::PLATFORM_LIMITATION;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

/// The dialog body: a file path or a clipboard button, then one shared job.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    if state.job.is_some() {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
        ui.add_space(theme::SPACE_2);
    }

    a11y::describe(ui, "Saved PNG image");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.import.input)
            .id(egui::Id::new("import-input"))
            .desired_width(360.0)
            .hint_text("C:\\Pictures\\scan.png"),
    );

    a11y::describe(ui, "Output PDF");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.import.output)
            .id(egui::Id::new("import-output"))
            .desired_width(360.0),
    );

    ui.horizontal(|ui| {
        a11y::describe(ui, "DPI");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.import.dpi)
                .id(egui::Id::new("import-dpi"))
                .desired_width(64.0),
        );
    });
    ui.checkbox(
        &mut state.ui.import.keep_both,
        "Keep the original if this output name is taken",
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(PLATFORM_LIMITATION).size(theme::TYPE_SMALL));
    if let Some(notice) = &state.ui.import.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    ui.horizontal(|ui| {
        if ui.button("Queue image import").clicked() {
            match state.queue_image_import() {
                Ok(()) => {
                    state.ui.import.notice = None;
                    state.ui.notice = Some("Image import queued.".to_string());
                    if let Some(focus) = state.ui.close_modal() {
                        ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                    }
                }
                Err(reason) => state.ui.import.notice = Some(reason),
            }
        }
        if ui.button("Import clipboard image").clicked() {
            match state.queue_clipboard_import() {
                Ok(()) => {
                    state.ui.import.notice = None;
                    state.ui.notice = Some("Clipboard image queued.".to_string());
                    if let Some(focus) = state.ui.close_modal() {
                        ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                    }
                }
                Err(reason) => state.ui.import.notice = Some(reason),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_platform_sentence_names_the_saved_png_fallback() {
        assert!(PLATFORM_LIMITATION.contains("Save the image as PNG"));
    }
}
