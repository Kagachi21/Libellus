//! FR-63: portfolio attachments — add, list and extract `/Names /EmbeddedFiles`.
//!
//! The list is what the open file already carries, read from the first pinned
//! source. Adding a file stages it for the next Save; extracting writes the
//! decoded bytes straight to the chosen path with the atomic byte writer.

use eframe::egui;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    if state.active_tab().is_none() {
        ui.label(egui::RichText::new("Open a document first.").size(theme::TYPE_SMALL));
        return;
    }

    ui.horizontal(|ui| {
        let count = state.ui.attachments.items.len();
        ui.label(egui::RichText::new(format!("Attachments in this file ({count})")).strong());
        if ui.button("Refresh").clicked() {
            let _ = state.refresh_attachments();
        }
    });
    if state.ui.attachments.items.is_empty() {
        ui.label(
            egui::RichText::new("No attachments were found in this file.")
                .size(theme::TYPE_SMALL),
        );
    }
    let mut choose = None;
    egui::ScrollArea::vertical()
        .id_salt("attachments-list")
        .max_height(120.0)
        .show(ui, |ui| {
            for (index, item) in state.ui.attachments.items.iter().enumerate() {
                let selected = state.ui.attachments.selected == Some(index);
                let state_label = if item.readable {
                    format!("{} bytes", item.size)
                } else {
                    format!("{} bytes — unreadable filter, extraction will refuse", item.size)
                };
                let label = format!("{}  ·  {}", item.name, state_label);
                if ui.selectable_label(selected, label).clicked() {
                    choose = Some(index);
                }
            }
        });
    if let Some(index) = choose {
        state.select_attachment(index);
    }

    ui.separator();
    ui.label(egui::RichText::new("Extract an attachment").strong());
    ui.horizontal(|ui| {
        ui.label("Name");
        a11y::describe(ui, "Attachment name to extract");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.attachments.name)
                .id(egui::Id::new("attachments-extract-name"))
                .desired_width(180.0)
                .hint_text("notes.txt"),
        );
    });
    ui.horizontal(|ui| {
        ui.label("Save to");
        a11y::describe(ui, "Destination path for the extracted attachment");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.attachments.extract_path)
                .id(egui::Id::new("attachments-extract-path"))
                .desired_width(320.0)
                .hint_text("C:\\Docs\\notes.txt"),
        );
    });
    if ui.button("Extract").clicked() {
        if let Err(reason) = state.extract_attachment_to() {
            state.ui.attachments.notice = Some(reason);
        }
    }
    ui.label(
        egui::RichText::new("An existing file at the destination is kept; the extracted copy gets a numbered name and the notice names the path written.")
            .size(theme::TYPE_SMALL),
    );

    ui.separator();
    ui.label(egui::RichText::new("Attach a file (written on the next Save)").strong());
    ui.horizontal(|ui| {
        ui.label("File");
        a11y::describe(ui, "File to attach");
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.ui.attachments.add_path)
                .id(egui::Id::new("attachments-add-path"))
                .desired_width(320.0)
                .hint_text("C:\\Docs\\appendix.pdf"),
        );
        if response.changed() && !state.ui.attachments.add_name_edited {
            state.ui.attachments.add_name =
                AppState::suggest_attachment_name(&state.ui.attachments.add_path);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Name");
        a11y::describe(ui, "Attachment name in the PDF");
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.ui.attachments.add_name)
                .id(egui::Id::new("attachments-add-name"))
                .desired_width(220.0)
                .hint_text("Taken from the file name"),
        );
        if response.changed() {
            state.ui.attachments.add_name_edited = true;
        }
    });
    ui.horizontal(|ui| {
        if ui.button("Stage attachment").clicked() {
            if let Err(reason) = state.stage_attachment() {
                state.ui.attachments.notice = Some(reason);
            }
        }
        let staged = state.staged_attachment_count();
        if staged > 0 {
            ui.label(
                egui::RichText::new(format!("{staged} staged for Save")).size(theme::TYPE_SMALL),
            );
            if ui.button("Clear staged").clicked() {
                state.clear_staged_attachments();
                state.ui.attachments.notice =
                    Some("Staged attachments were cleared.".to_string());
            }
        }
    });

    ui.add_space(theme::SPACE_2);
    ui.label(
        egui::RichText::new(libellus_core::PORTFOLIO_LIMITATION).size(theme::TYPE_SMALL),
    );
    if let Some(notice) = &state.ui.attachments.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(
            egui::RichText::new(notice)
                .size(theme::TYPE_SMALL)
                .color(ui.visuals().warn_fg_color),
        );
    }
}
