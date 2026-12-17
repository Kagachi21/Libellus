//! Create a blank PDF from a standard page size and a page count.
//!
//! The file is built by `import::blank::blank_pdf`, which writes through the
//! single write path, and then opened like any other document.

use eframe::egui;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(
        egui::RichText::new(
            "A blank document is written to the destination below and opened in the editor. It is a real PDF, so every page tool works on it immediately.",
        )
        .size(theme::TYPE_SMALL),
    );
    ui.add_space(theme::SPACE_3);

    a11y::describe(ui, "Page size");
    let current = libellus_core::import::PAGE_SIZES
        .get(state.ui.new_doc.size)
        .map(|size| size.name)
        .unwrap_or("a4");
    egui::ComboBox::from_id_source("new-doc-size")
        .selected_text(current.to_uppercase())
        .show_ui(ui, |ui| {
            for (index, size) in libellus_core::import::PAGE_SIZES.iter().enumerate() {
                ui.selectable_value(&mut state.ui.new_doc.size, index, size.name.to_uppercase());
            }
        });
    ui.add_space(theme::SPACE_2);

    a11y::describe(ui, "Pages");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.new_doc.pages)
            .id(egui::Id::new("new-doc-pages"))
            .hint_text("number of pages")
            .desired_width(120.0),
    );
    ui.add_space(theme::SPACE_2);

    a11y::describe(ui, "Destination path");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.new_doc.output)
            .id(egui::Id::new("new-doc-output"))
            .hint_text(r"C:\Docs\new-document.pdf")
            .desired_width(420.0),
    );

    if let Some(notice) = &state.ui.new_doc.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_4);
    if ui.button("Create document").clicked() {
        match state.queue_new_doc() {
            Ok(()) => {
                state.ui.new_doc.notice = None;
                if let Some(focus) = state.ui.close_modal() {
                    ui.memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(notice) => state.ui.new_doc.notice = Some(notice),
        }
    }
}
