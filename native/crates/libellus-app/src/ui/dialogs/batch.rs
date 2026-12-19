//! Batch dialog: one operation across a list of files (FR-70).
//!
//! The dialog collects the operation, the files and the output folder. It never
//! touches a file: `AppState::queue_batch` validates the form and drives the
//! batch one file at a time, and each file's result is appended to the list
//! below while the batch runs. Cancel is the same job-slot cancel every other
//! job uses; it stops the batch at the next file boundary.

use eframe::egui;
use libellus_core::compress::CompressPreset;
use libellus_core::export::job::ExportFormat;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let running = state.ui.batch.running;

    if state.job.is_some() && !running {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
        ui.add_space(theme::SPACE_2);
    }

    ui.add_enabled_ui(!running, |ui| {
        let operation_label = if state.ui.batch.operation == "compress" {
            "Compress"
        } else {
            "Convert"
        };
        egui::ComboBox::from_label("Operation")
            .selected_text(operation_label)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut state.ui.batch.operation,
                    "convert".to_string(),
                    "Convert to Word, Excel, TIFF or PowerPoint",
                );
                ui.selectable_value(
                    &mut state.ui.batch.operation,
                    "compress".to_string(),
                    "Compress",
                );
            });

        if state.ui.batch.operation == "compress" {
            let preset =
                CompressPreset::parse(&state.ui.batch.preset).unwrap_or(CompressPreset::Web);
            egui::ComboBox::from_label("Preset")
                .selected_text(preset.as_str())
                .show_ui(ui, |ui| {
                    for candidate in CompressPreset::ALL {
                        ui.selectable_value(
                            &mut state.ui.batch.preset,
                            candidate.as_str().to_string(),
                            candidate.as_str(),
                        );
                    }
                });
            ui.horizontal(|ui| {
                a11y::describe(ui, "Image quality (1-100, empty keeps the preset default)");
                ui.add(
                    egui::TextEdit::singleline(&mut state.ui.batch.quality)
                        .id(egui::Id::new("batch-quality"))
                        .desired_width(64.0),
                );
            });
        } else {
            let format = ExportFormat::parse(&state.ui.batch.format).unwrap_or(ExportFormat::Docx);
            egui::ComboBox::from_label("Format")
                .selected_text(format.label())
                .show_ui(ui, |ui| {
                    for candidate in libellus_core::batch::BATCH_CONVERT_FORMATS {
                        ui.selectable_value(
                            &mut state.ui.batch.format,
                            candidate.as_str().to_string(),
                            candidate.label(),
                        );
                    }
                });
            ui.horizontal(|ui| {
                a11y::describe(ui, "DPI");
                ui.add(
                    egui::TextEdit::singleline(&mut state.ui.batch.dpi)
                        .id(egui::Id::new("batch-dpi"))
                        .desired_width(64.0),
                );
            });
        }

        a11y::describe(ui, "Input files, one path per line");
        ui.add(
            egui::TextEdit::multiline(&mut state.ui.batch.inputs)
                .id(egui::Id::new("batch-inputs"))
                .desired_width(360.0)
                .desired_rows(4)
                .hint_text("One PDF path per line"),
        );
        if ui.button("Add open documents").clicked() {
            let added = state.add_open_documents_to_batch();
            state.ui.batch.notice = if added == 0 {
                Some("No open document has a file path to add.".to_string())
            } else {
                None
            };
        }

        a11y::describe(ui, "Output folder");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.batch.out_dir)
                .id(egui::Id::new("batch-out-dir"))
                .desired_width(360.0),
        );
    });

    ui.add_space(theme::SPACE_1);
    ui.label(egui::RichText::new(libellus_core::batch::BATCH_LIMITATION).size(theme::TYPE_SMALL));

    if let Some(notice) = &state.ui.batch.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice.as_str()).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!running, egui::Button::new("Start batch"))
            .clicked()
        {
            match state.queue_batch() {
                Ok(()) => state.ui.batch.notice = None,
                Err(reason) => state.ui.batch.notice = Some(reason),
            }
        }
        if running {
            if ui.button("Cancel batch").clicked() {
                state.cancel_job();
            }
            ui.label(
                egui::RichText::new("Cancel stops after the file in progress.")
                    .size(theme::TYPE_SMALL),
            );
        }
    });

    if let Some(summary) = &state.ui.batch.summary {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(summary.as_str()));
    }

    if !state.ui.batch.results.is_empty() {
        ui.add_space(theme::SPACE_2);
        ui.separator();
        for result in &state.ui.batch.results {
            let name = result
                .input
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| result.input.display().to_string());
            let (tag, colour) = if result.ok {
                ("Done", ui.visuals().weak_text_color())
            } else {
                ("Failed", ui.visuals().error_fg_color)
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(tag)
                        .size(theme::TYPE_SMALL)
                        .color(colour)
                        .strong(),
                );
                ui.label(egui::RichText::new(name.as_str()).size(theme::TYPE_SMALL));
                ui.label(
                    egui::RichText::new(result.message.as_str()).size(theme::TYPE_SMALL),
                );
            });
        }
    }
}
