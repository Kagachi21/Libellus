//! The path-based Open dialog.
//!
//! There is no native file-picker dependency in this build. That is not an
//! omission hidden from the user: the dialog says the path is typed, and the
//! recent list is one click away. A picker would make the binary heavier and
//! would not work in the browser preview, while a path field works in both.
//!
//! Validation stops at "is this an existing file". Whether the bytes are a PDF
//! is the worker's question, and its answer comes back as `Event::OpenFailed`
//! with the error code and the sentence to show.

use std::path::PathBuf;

use eframe::egui;

use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(
        egui::RichText::new("Type the full path to a PDF, or choose a recent file.")
            .size(theme::TYPE_SMALL),
    );
    ui.add_space(theme::SPACE_2);

    let field = egui::Id::new("open-path");
    if ui.memory(|memory| memory.focused()).is_none() {
        ui.memory_mut(|memory| memory.request_focus(field));
    }
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.open_path)
            .id(field)
            .hint_text("C:\\Documents\\report.pdf"),
    );

    ui.add_space(theme::SPACE_2);
    if let Some(notice) = &state.ui.open_notice {
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    ui.label(egui::RichText::new("Recent").strong());
    if state.prefs.recents.is_empty() {
        ui.label(
            egui::RichText::new("No recent files yet.").size(theme::TYPE_SMALL),
        );
    } else {
        for entry in state.prefs.recents.iter().take(5) {
            if ui
                .button(entry.path.to_string_lossy().to_string())
                .clicked()
            {
                state.ui.open_path = entry.path.to_string_lossy().to_string();
            }
        }
    }

    ui.add_space(theme::SPACE_3);
    if ui.button("Open").clicked() {
        let path = PathBuf::from(state.ui.open_path.trim());
        match state.queue_open(&path) {
            Ok(()) => {
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(notice) => state.ui.open_notice = Some(notice),
        }
    }
}
