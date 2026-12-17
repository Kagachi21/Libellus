//! Print imposition dialog (FR-87).
//!
//! The dialog never drives a printer. It builds one `PrintJob` from the shared
//! core enums and queues a save whose `Materialisation.print` imposes the sheets
//! inside the single write path. The sentence in the dialog says where the OS
//! handoff begins, so the button cannot be mistaken for a Print command.

use eframe::egui;

use libellus_core::print::{Marks, Orientation, SheetSize};

use crate::a11y;
use crate::state::AppState;
use crate::theme;

/// The sentence that keeps the handoff honest.
pub const PRINT_HANDOFF: &str =
    "Libellus writes a print-ready PDF. The operating system's print dialog sends it to a printer.";

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let form = &mut state.ui.print;

    egui::ComboBox::from_label("Sheet size")
        .selected_text(form.sheet.to_uppercase())
        .show_ui(ui, |ui| {
            for value in SheetSize::ALL {
                ui.selectable_value(&mut form.sheet, value.as_str().to_string(), value.as_str().to_uppercase());
            }
        });

    egui::ComboBox::from_label("Orientation")
        .selected_text(form.orientation.clone())
        .show_ui(ui, |ui| {
            for value in Orientation::ALL {
                let label = match value {
                    Orientation::Portrait => "Portrait",
                    Orientation::Landscape => "Landscape",
                };
                ui.selectable_value(&mut form.orientation, label.to_ascii_lowercase(), label);
            }
        });

    ui.horizontal(|ui| {
        a11y::describe(ui, "Pages per sheet");
        ui.add(
            egui::TextEdit::singleline(&mut form.nup)
                .id(egui::Id::new("print-nup"))
                .desired_width(72.0)
                .hint_text("2x2"),
        );
        ui.label(egui::RichText::new("columns x rows, up to 4x4").size(theme::TYPE_SMALL));
    });

    ui.checkbox(&mut form.booklet, "Booklet order (two pages per landscape sheet)");

    egui::ComboBox::from_label("Marks")
        .selected_text(mark_label(&form.marks))
        .show_ui(ui, |ui| {
            for value in Marks::ALL {
                ui.selectable_value(&mut form.marks, value.as_str().to_string(), mark_label(value.as_str()));
            }
        });

    a11y::describe(ui, "Pages");
    ui.add(
        egui::TextEdit::singleline(&mut form.pages)
            .id(egui::Id::new("print-pages"))
            .desired_width(360.0)
            .hint_text("Blank prints every page; 1,3-5 prints a range"),
    );

    a11y::describe(ui, "Output PDF");
    ui.add(
        egui::TextEdit::singleline(&mut form.output)
            .id(egui::Id::new("print-output"))
            .desired_width(360.0),
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(PRINT_HANDOFF).size(theme::TYPE_SMALL));
    if let Some(notice) = &form.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    if ui.button("Write print-ready PDF").clicked() {
        match state.queue_print() {
            Ok(()) => {
                state.ui.print.notice = None;
                state.ui.notice = Some("Print-ready PDF queued.".to_string());
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(reason) => {
                state.ui.print.notice = Some(reason);
            }
        }
    }
}

fn mark_label(value: &str) -> String {
    mark_label_for(Marks::parse(value))
}

fn mark_label_for(value: Option<Marks>) -> String {
    match value {
        Some(Marks::Crop) => "Crop marks".to_string(),
        Some(Marks::None) | None => "No marks".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handoff_sentence_names_the_operating_system_dialog() {
        assert!(PRINT_HANDOFF.contains("operating system's print dialog"));
    }

    #[test]
    fn a_mark_label_never_claims_marks_that_were_not_chosen() {
        assert_eq!(mark_label("crop"), "Crop marks");
        assert_eq!(mark_label("none"), "No marks");
        assert_eq!(mark_label("other"), "No marks");
    }
}
