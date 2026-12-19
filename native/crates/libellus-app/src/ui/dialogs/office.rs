//! Office → PDF (FR-109): DOCX, XLSX and PPTX through a converter binary the
//! user names.
//!
//! The dialog lists the three supported formats and, beside each one, whether
//! a converter is usable for it. A legacy, macro-enabled, OpenDocument or RTF
//! file is refused with the sentence that names what it is and which supported
//! extension to save it as. No converter is bundled and nothing is downloaded.

use std::path::Path;

use eframe::egui;
use libellus_core::{format_converter_sentence, OfficeFormat, IMPORT_LIMITATION};

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    if state.job.is_some() {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
        ui.add_space(theme::SPACE_2);
    }

    // Supported formats and the converter state for each. One sentence per
    // format, so "no converter" is never a single banner that could be read as
    // applying to all three or to none.
    ui.label(egui::RichText::new("Supported Office formats").strong());
    let converter_text = state.ui.office.converter.trim().to_string();
    let converter = if converter_text.is_empty() {
        None
    } else {
        Some(Path::new(converter_text.as_str()))
    };
    for format in OfficeFormat::ALL {
        ui.label(
            egui::RichText::new(format_converter_sentence(format, converter))
                .size(theme::TYPE_SMALL),
        );
    }
    ui.add_space(theme::SPACE_2);

    if let Some(expected) = state.ui.office.expected {
        ui.label(
            egui::RichText::new(format!(
                "This route converts a {}. Choose a file of that format.",
                expected.label()
            ))
            .size(theme::TYPE_SMALL),
        );
    }

    a11y::describe(ui, "Office file");
    let input_response = ui.add(
        egui::TextEdit::singleline(&mut state.ui.office.input)
            .id(egui::Id::new("office-input"))
            .desired_width(380.0)
            .hint_text("C:\\Docs\\report.docx"),
    );
    if input_response.changed() && !state.ui.office.output_edited {
        state.ui.office.output = AppState::suggest_office_output(&state.ui.office.input);
    }
    let typed = state.ui.office.input.trim().to_string();
    if !typed.is_empty() {
        match OfficeFormat::from_path(Path::new(&typed)) {
            Ok(format) => {
                ui.label(
                    egui::RichText::new(format!("Detected: {}", format.label()))
                        .size(theme::TYPE_SMALL),
                );
            }
            Err(refusal) => {
                ui.label(
                    egui::RichText::new(refusal.message())
                        .size(theme::TYPE_SMALL)
                        .color(ui.visuals().warn_fg_color),
                );
            }
        }
    }

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new("Converter binary").strong());
    a11y::describe(ui, "Converter binary");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.office.converter)
            .id(egui::Id::new("office-converter"))
            .desired_width(380.0)
            .hint_text("C:\\Tools\\office2pdf.exe"),
    );
    ui.label(
        egui::RichText::new(format!(
            "Stored as the `{}` setting. Started as `<converter> <input> <output.pdf>` with no shell.",
            libellus_core::CONVERTER_SETTING_KEY
        ))
        .size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_2);
    a11y::describe(ui, "Output PDF");
    let output_response = ui.add(
        egui::TextEdit::singleline(&mut state.ui.office.output)
            .id(egui::Id::new("office-output"))
            .desired_width(380.0),
    );
    if output_response.changed() {
        state.ui.office.output_edited = true;
    }
    ui.checkbox(
        &mut state.ui.office.keep_both,
        "Keep the original if this output name is taken",
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(IMPORT_LIMITATION).size(theme::TYPE_SMALL));
    if let Some(notice) = &state.ui.office.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    ui.horizontal(|ui| {
        if ui.button("Convert to PDF").clicked() {
            match state.queue_office_import() {
                Ok(()) => {
                    state.ui.office.notice = None;
                    state.ui.notice = Some("Office import queued.".to_string());
                    if let Some(focus) = state.ui.close_modal() {
                        ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                    }
                }
                Err(reason) => state.ui.office.notice = Some(reason),
            }
        }
    });
}
