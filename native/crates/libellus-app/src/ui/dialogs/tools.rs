//! One dialog for the five file tools.
//!
//! The tool buttons queue jobs. None of them writes on the UI thread, and none
//! of them invents a writer: merge, compress, metadata and sanitise go through
//! `SaveWith`, while split calls the same `write_document` once per output. A
//! refusal stays in the dialog until the form changes, so the reason can be read
//! without catching a disappearing message.

use eframe::egui;

use crate::a11y;
use crate::state::ui::ToolKind;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let mut kind = state.ui.tools.kind;
    ui.horizontal_wrapped(|ui| {
        for candidate in ToolKind::ALL {
            if ui
                .selectable_label(kind == candidate, candidate.label())
                .clicked()
            {
                kind = candidate;
            }
        }
    });
    ui.separator();

    if state.job.is_some() {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
    }

    match kind {
        ToolKind::Merge => merge(ui, state),
        ToolKind::Split => split(ui, state),
        ToolKind::Compress => compress(ui, state),
        ToolKind::Metadata => metadata(ui, state),
        ToolKind::Sanitise => sanitise(ui, state),
    }

    if state.ui.tools.kind != kind {
        state.ui.tools.kind = kind;
        state.ui.tools.notice = None;
    }
}

fn notice(ui: &mut egui::Ui, text: Option<&String>) {
    if let Some(text) = text {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(text).color(ui.visuals().error_fg_color));
    }
}

fn run(result: Result<(), String>, queued: &str, state: &mut AppState) {
    match result {
        Ok(()) => {
            state.ui.tools.notice = None;
            state.ui.notice = Some(queued.to_string());
        }
        Err(reason) => state.ui.tools.notice = Some(reason),
    }
}

fn merge(ui: &mut egui::Ui, state: &mut AppState) {
    a11y::describe(ui, "One PDF path per line, in output order");
    ui.add(
        egui::TextEdit::multiline(&mut state.ui.tools.merge_inputs)
            .id(egui::Id::new("tools-merge-inputs"))
            .desired_rows(4)
            .hint_text("C:\\Documents\\part-1.pdf\nC:\\Documents\\part-2.pdf"),
    );
    path(ui, "Output file", "tools-merge-output", &mut state.ui.tools.merge_output);
    limitation(
        ui,
        "The merge builds one page plan from pinned sources. It does not concatenate file bytes.",
    );
    notice(ui, state.ui.tools.notice.as_ref());
    if ui.button("Queue merge").clicked() {
        let result = state.queue_merge();
        run(result, "Merge queued.", state);
    }
}

fn split(ui: &mut egui::Ui, state: &mut AppState) {
    path(
        ui,
        "Page ranges",
        "tools-split-ranges",
        &mut state.ui.tools.split_ranges,
    );
    ui.label(
        egui::RichText::new("For example 1-10,11-24,25. Ranges must ascend without overlap.")
            .size(theme::TYPE_SMALL),
    );
    path(
        ui,
        "Output folder",
        "tools-split-dir",
        &mut state.ui.tools.split_dir,
    );
    limitation(ui, libellus_core::split::SPLIT_LIMITATION);
    notice(ui, state.ui.tools.notice.as_ref());
    if ui.button("Queue split").clicked() {
        let result = state.queue_split();
        run(result, "Split queued.", state);
    }
}

fn compress(ui: &mut egui::Ui, state: &mut AppState) {
    egui::ComboBox::from_label("Preset")
        .selected_text(state.ui.tools.compress_preset.clone())
        .show_ui(ui, |ui| {
            for preset in libellus_core::compress::CompressPreset::ALL {
                let label = preset.as_str();
                ui.selectable_value(
                    &mut state.ui.tools.compress_preset,
                    label.to_string(),
                    label,
                );
            }
        });
    path(
        ui,
        "Image quality, blank uses preset",
        "tools-compress-quality",
        &mut state.ui.tools.compress_quality,
    );
    path(
        ui,
        "Output file",
        "tools-compress-output",
        &mut state.ui.tools.compress_output,
    );
    limitation(ui, libellus_core::COMPRESS_LIMITATION);
    notice(ui, state.ui.tools.notice.as_ref());
    if ui.button("Queue compression").clicked() {
        let result = state.queue_compress();
        run(result, "Compression queued.", state);
    }
    if let Some(report) = &state.ui.tools.compress_report {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(report).strong());
    }
}

fn metadata(ui: &mut egui::Ui, state: &mut AppState) {
    let labels = ["Title", "Author", "Subject", "Keywords", "Creator"];
    for (index, label) in labels.iter().enumerate() {
        path(
            ui,
            *label,
            &format!("tools-metadata-{index}"),
            &mut state.ui.tools.metadata_value[index],
        );
    }
    ui.horizontal(|ui| {
        ui.label("Producer");
        ui.label(&state.ui.tools.metadata_producer);
    });
    path(
        ui,
        "Output file",
        "tools-metadata-output",
        &mut state.ui.tools.metadata_output,
    );
    limitation(
        ui,
        "Only fields you changed are written. /Producer is read from the source and never replaced.",
    );
    notice(ui, state.ui.tools.notice.as_ref());
    if ui.button("Queue metadata edit").clicked() {
        let result = state.queue_metadata();
        run(result, "Metadata edit queued.", state);
    }
}

fn sanitise(ui: &mut egui::Ui, state: &mut AppState) {
    ui.checkbox(
        &mut state.ui.tools.sanitise_metadata,
        "Remove document metadata except /Producer",
    );
    ui.checkbox(
        &mut state.ui.tools.sanitise_scripts,
        "Remove document scripts",
    );
    ui.checkbox(
        &mut state.ui.tools.sanitise_hidden_layers,
        "Remove hidden optional-content layers",
    );
    ui.checkbox(
        &mut state.ui.tools.sanitise_embedded_files,
        "Remove embedded files",
    );
    path(
        ui,
        "Output file",
        "tools-sanitise-output",
        &mut state.ui.tools.sanitise_output,
    );
    limitation(ui, libellus_core::SANITISE_LIMITATION);
    notice(ui, state.ui.tools.notice.as_ref());
    if ui.button("Queue sanitise").clicked() {
        let result = state.queue_sanitise();
        run(result, "Sanitise queued.", state);
    }
}

fn path(ui: &mut egui::Ui, label: &str, id: &str, value: &mut String) {
    a11y::describe(ui, label);
    ui.add(
        egui::TextEdit::singleline(value)
            .id(egui::Id::new(id))
            .desired_width(360.0),
    );
}

fn limitation(ui: &mut egui::Ui, text: &str) {
    ui.add_space(theme::SPACE_1);
    ui.label(egui::RichText::new(text).size(theme::TYPE_SMALL));
}
