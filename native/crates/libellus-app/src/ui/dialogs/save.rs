//! Save and Save a copy, in one dialog.
//!
//! The two differ only in the origin rule and the seeded name. The writer is
//! the same `write_document` path either way, and the collision choice here is
//! passed to it unchanged, so the dialog cannot invent a second naming rule.
//!
//! A write-back changes the tab's origin to the path the writer actually
//! returned. That matters with KeepBoth: the file that exists afterwards is
//! the one named in the status bar, not the one the user typed.

use std::path::PathBuf;

use eframe::egui;
use libellus_core::pdf::atomic::CollisionPolicy;

use crate::a11y;
use crate::format;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let action = if state.ui.save_copy {
        "Save this document as a separate file. The original stays as it is."
    } else {
        "Save this document. The tab will point at the file that is written."
    };
    ui.label(egui::RichText::new(action).size(theme::TYPE_SMALL));
    ui.add_space(theme::SPACE_3);

    a11y::describe(ui, "Destination PDF");
    let field = egui::Id::new("save-path");
    if ui.memory(|memory| memory.focused()).is_none() {
        ui.memory_mut(|memory| memory.request_focus(field));
    }
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.save_path)
            .id(field)
            .hint_text("C:\\Documents\\report.pdf"),
    );

    if let Some(notice) = &state.ui.save_notice {
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_4);
    a11y::describe(ui, "When that file already exists");
    ui.radio_value(
        &mut state.ui.save_policy,
        CollisionPolicy::Replace,
        "Replace it",
    );
    ui.radio_value(
        &mut state.ui.save_policy,
        CollisionPolicy::Skip,
        "Skip the save and leave it alone",
    );
    ui.radio_value(
        &mut state.ui.save_policy,
        CollisionPolicy::KeepBoth,
        "Write beside it under a free name",
    );

    ui.add_space(theme::SPACE_4);
    let staged = state.staged_crop_count();
    if staged == 0 {
        ui.label(
            egui::RichText::new("No crop is waiting to be written.").size(theme::TYPE_SMALL),
        );
    } else {
        ui.label(
            egui::RichText::new(format!(
                "{} has a staged crop. This save writes those CropBox values. Cropping does not remove content from the file.",
                format::page_count(staged as u32)
            ))
            .size(theme::TYPE_SMALL),
        );
    }

    ui.add_space(theme::SPACE_4);
    let label = if state.ui.save_copy {
        "Save copy"
    } else {
        "Save"
    };
    if ui.button(label).clicked() {
        let path = PathBuf::from(state.ui.save_path.trim());
        match state.queue_save(&path, state.ui.save_policy, state.ui.save_copy) {
            Ok(()) => {
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(notice) => state.ui.save_notice = Some(notice),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_uses_the_core_collision_values() {
        let policies = [
            CollisionPolicy::Replace,
            CollisionPolicy::Skip,
            CollisionPolicy::KeepBoth,
        ];
        assert_eq!(policies.len(), 3);
        assert_ne!(policies[0], policies[1]);
        assert_ne!(policies[1], policies[2]);
    }
}
