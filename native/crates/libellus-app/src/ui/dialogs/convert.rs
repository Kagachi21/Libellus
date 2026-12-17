//! One export dialog over the shared export job model.
//!
//! The dialog collects a format, a page range and a destination. It does not
//! extract text, rasterise a page or write a file: `AppState::queue_export`
//! builds one `ExportSpec`, the render worker encodes it through core, and the
//! job worker writes the prepared bytes. Every format therefore uses the same
//! progress slot and the same Cancel button as Save and Tools.

use eframe::egui;
use libellus_core::export::job::ExportFormat;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let mut format = ExportFormat::parse(&state.ui.export.format).unwrap_or(ExportFormat::Txt);

    if state.job.is_some() {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
        ui.add_space(theme::SPACE_2);
    }

    egui::ComboBox::from_label("Format")
        .selected_text(format.label())
        .show_ui(ui, |ui| {
            for candidate in ExportFormat::ALL {
                let label = candidate.label();
                ui.selectable_value(
                    &mut state.ui.export.format,
                    candidate.as_str().to_string(),
                    label,
                );
            }
        });

    a11y::describe(ui, "Pages, 1-based");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.export.pages)
            .id(egui::Id::new("export-pages"))
            .desired_width(360.0)
            .hint_text("1,3-5 or leave empty for every page"),
    );

    let destination_label = if format.is_per_page() {
        "Destination folder"
    } else {
        "Output file"
    };
    a11y::describe(ui, destination_label);
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.export.output)
            .id(egui::Id::new("export-output"))
            .desired_width(360.0),
    );

    if format.needs_raster() {
        ui.horizontal(|ui| {
            a11y::describe(ui, "DPI");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.export.dpi)
                    .id(egui::Id::new("export-dpi"))
                    .desired_width(64.0),
            );
        });
        if format == ExportFormat::Jpeg {
            ui.horizontal(|ui| {
                a11y::describe(ui, "JPEG quality");
                ui.add(
                    egui::TextEdit::singleline(&mut state.ui.export.jpeg_quality)
                        .id(egui::Id::new("export-quality"))
                        .desired_width(64.0),
                );
            });
        }
    }

    ui.add_space(theme::SPACE_1);
    ui.label(egui::RichText::new(format.limitation()).size(theme::TYPE_SMALL));
    if format.is_per_page() {
        ui.label(
            egui::RichText::new(
                "Each page keeps its own name and order. The folder is created if it is missing; existing files are kept under a new name.",
            )
            .size(theme::TYPE_SMALL),
        );
    } else {
        ui.label(
            egui::RichText::new(
                "The format is chosen by the option above. A typed extension is not the format.",
            )
            .size(theme::TYPE_SMALL),
        );
    }

    if let Some(notice) = &state.ui.export.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    let queued = format!(
        "Queue {} export",
        format.label().to_ascii_lowercase()
    );
    if ui.button(queued).clicked() {
        match state.queue_export() {
            Ok(()) => {
                state.ui.export.notice = None;
                state.ui.notice = Some("Export queued.".to_string());
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(reason) => state.ui.export.notice = Some(reason),
        }
    }

    if ExportFormat::parse(&state.ui.export.format) != Some(format) {
        state.ui.export.notice = None;
    }
}
