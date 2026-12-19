//! OCR dialog: make a scanned document searchable (FR-15…FR-19, FR-107, FR-108).
//!
//! The dialog only collects the form. `AppState::queue_ocr` validates it, the
//! render worker loads the local language packs and recognises pages through
//! pdfium, and the job worker writes the copy through the single write path.
//! Nothing is downloaded: a pack is a folder the user imported from a local
//! file, and a missing pack is reported with the paths searched.

use eframe::egui;
use libellus_core::ocr::{
    FONT_FIT_LIMITATION, OCR_ENGINE_LIMITATION, OCR_QUALITY_CAVEAT, WORD_BOX_LIMITATION,
};

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let running = state.ui.ocr.running;

    if state.job.is_some() && !running {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
        ui.add_space(theme::SPACE_2);
    }

    ui.add_enabled_ui(!running, |ui| {
        ui.horizontal(|ui| {
            a11y::describe(ui, "Language codes (comma separated, e.g. en, id)");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ocr.languages)
                    .id(egui::Id::new("ocr-languages"))
                    .desired_width(140.0),
            );
        });
        ui.horizontal(|ui| {
            a11y::describe(ui, "Pages (blank means pages with no text layer)");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ocr.pages)
                    .id(egui::Id::new("ocr-pages"))
                    .desired_width(180.0)
                    .hint_text("e.g. 1-3, 7"),
            );
        });
        ui.horizontal(|ui| {
            a11y::describe(ui, "Resolution (DPI)");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ocr.dpi)
                    .id(egui::Id::new("ocr-dpi"))
                    .desired_width(64.0),
            );
        });
        ui.horizontal(|ui| {
            a11y::describe(ui, "Language pack folder (blank searches the default folders)");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ocr.pack_root)
                    .id(egui::Id::new("ocr-pack-root"))
                    .desired_width(360.0),
            );
        });
        ui.horizontal(|ui| {
            a11y::describe(ui, "Substitute face name");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ocr.font_name)
                    .id(egui::Id::new("ocr-face-name"))
                    .desired_width(160.0),
            );
        });
        ui.horizontal(|ui| {
            a11y::describe(ui, "Substitute face file (.ttf)");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ocr.font_path)
                    .id(egui::Id::new("ocr-face-path"))
                    .desired_width(360.0),
            );
        });
        ui.checkbox(
            &mut state.ui.ocr.show_layer,
            "Show the layer (render mode 0, for alignment checks)",
        );
        ui.horizontal(|ui| {
            a11y::describe(ui, "Output copy");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ocr.output)
                    .id(egui::Id::new("ocr-output"))
                    .desired_width(360.0),
            );
        });
    });

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(OCR_QUALITY_CAVEAT).size(theme::TYPE_SMALL));
    ui.label(egui::RichText::new(OCR_ENGINE_LIMITATION).size(theme::TYPE_SMALL));
    ui.label(egui::RichText::new(WORD_BOX_LIMITATION).size(theme::TYPE_SMALL));
    ui.label(egui::RichText::new(FONT_FIT_LIMITATION).size(theme::TYPE_SMALL));

    if let Some(status) = &state.ui.ocr.status {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(status.as_str()).size(theme::TYPE_SMALL));
    }
    if let Some(notice) = &state.ui.ocr.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice.as_str()).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!running, egui::Button::new("Make searchable"))
            .clicked()
        {
            match state.queue_ocr() {
                Ok(()) => state.ui.ocr.notice = None,
                Err(reason) => state.ui.ocr.notice = Some(reason),
            }
        }
        if running {
            if ui.button("Cancel recognition").clicked() {
                state.cancel_job();
            }
            ui.label(
                egui::RichText::new(
                    "Cancel stops after the page in progress; finished pages are kept.",
                )
                .size(theme::TYPE_SMALL),
            );
        }
    });
}
