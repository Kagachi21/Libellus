//! The shortcut sheet, generated from the registry.
//!
//! `docs/PRD.md` F-3 and R-33 are the requirement: the sheet is built from the
//! live bindings rather than from a hardcoded duplicate list, because a sheet that
//! can disagree with the keyboard is worse than no sheet — it teaches the user a
//! key that does nothing and hides one that works.
//!
//! Every command appears, including the ones with no chord: a row saying "No
//! shortcut" is how the user learns that Merge lives in the palette, and omitting
//! it would make the sheet look complete while the product is not.

use eframe::egui;

use crate::input::commands::{self, Category};
use crate::input::shortcuts;
use crate::theme;

pub fn show(ui: &mut egui::Ui) {
    for category in Category::ALL {
        let mut printed_heading = false;
        for command in commands::all() {
            if command.category != category {
                continue;
            }
            if !printed_heading {
                ui.add_space(theme::SPACE_2);
                ui.label(egui::RichText::new(category.label()).strong());
                printed_heading = true;
            }
            ui.horizontal(|ui| {
                ui.label(command.label);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let text = match command.shortcut {
                        Some(id) => shortcuts::label(id),
                        None => "No shortcut".to_string(),
                    };
                    ui.label(egui::RichText::new(text).monospace().size(theme::TYPE_SMALL));
                });
            });
        }
    }

    ui.add_space(theme::SPACE_3);
    // `docs/PRD.md` C-10 requires the sheet to say this, because a user who
    // expects undo to survive a restart edits differently in the last minute of a
    // session than one who does not.
    ui.label(
        egui::RichText::new(
            "Undo history is kept for the session only. Closing Libellus, and reopening a document, starts a new history.",
        )
        .size(theme::TYPE_SMALL),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_appears_in_exactly_one_section() {
        // A command in no section is invisible in the sheet; a category missing
        // from `Category::ALL` is the way that happens, and it is one edit away.
        let mut counted = 0;
        for category in Category::ALL {
            counted += commands::all()
                .iter()
                .filter(|command| command.category == category)
                .count();
        }
        assert_eq!(counted, commands::all().len());
    }

    #[test]
    fn every_row_has_something_to_put_in_the_key_column() {
        for command in commands::all() {
            let text = match command.shortcut {
                Some(id) => shortcuts::label(id),
                None => "No shortcut".to_string(),
            };
            assert!(!text.is_empty(), "{:?} has an empty key column", command.id);
        }
    }
}
