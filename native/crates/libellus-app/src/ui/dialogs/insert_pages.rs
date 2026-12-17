//! Insert pages from another PDF into the open document.
//!
//! The dialog only collects a path, a page range and a position. The render
//! worker reads the second file and reports its page count and boxes; the
//! insertion itself is a plan edit committed through the tab's session, so it
//! is undone like any other page operation and written only on Save.

use eframe::egui;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let pages = state
        .active_tab()
        .map(|tab| tab.model().page_count())
        .unwrap_or(0);
    ui.label(
        egui::RichText::new(format!(
            "The open document has {pages} page{}. Inserted pages join the plan; nothing is written until you Save.",
            if pages == 1 { "" } else { "s" }
        ))
        .size(theme::TYPE_SMALL),
    );
    ui.add_space(theme::SPACE_3);

    a11y::describe(ui, "File to insert from");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.insert_pages.path)
            .id(egui::Id::new("insert-pages-path"))
            .hint_text(r"C:\Docs\appendix.pdf")
            .desired_width(420.0),
    );
    ui.add_space(theme::SPACE_2);
    a11y::describe(ui, "Pages to insert");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.insert_pages.pages)
            .id(egui::Id::new("insert-pages-pages"))
            .hint_text("1,3-5 or empty for every page")
            .desired_width(260.0),
    );
    ui.add_space(theme::SPACE_2);
    a11y::describe(ui, "Insert after page");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.insert_pages.after_page)
            .id(egui::Id::new("insert-pages-after"))
            .hint_text("empty adds at the end")
            .desired_width(160.0),
    );

    if let Some(notice) = &state.ui.insert_pages.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_4);
    if ui.button("Insert pages").clicked() {
        if let Err(notice) = state.stage_insert_pages() {
            state.ui.insert_pages.notice = Some(notice);
        }
    }
}
