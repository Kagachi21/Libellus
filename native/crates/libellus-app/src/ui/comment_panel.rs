//! The comment panel over the one annotation scan.
//!
//! Foreign annotations stay in the list and are marked read only. A report that
//! omitted a comment a reader can see would be lying about the document. The
//! panel sorts and filters flat records from `libellus_core::annot::summary`; it
//! never rescans the PDF and never keeps a second copy of a mark.

use eframe::egui;
use libellus_core::annot::summary;
use libellus_core::annot::SortKey;

use crate::a11y;
use crate::input::commands::CommandId;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(egui::RichText::new("Comments").strong());
    ui.add_space(theme::SPACE_2);

    if state.active_tab().is_none() {
        ui.label(egui::RichText::new("Open a document first.").size(theme::TYPE_SMALL));
        return;
    }
    if ui.button("Add markup").clicked() {
        state.run(CommandId::Annotate, None);
    }
    ui.add_space(theme::SPACE_2);

    egui::ComboBox::from_label("Sort")
        .selected_text(state.ui.comment_sort.as_str())
        .show_ui(ui, |ui| {
            for key in [SortKey::Page, SortKey::Author, SortKey::Date] {
                ui.selectable_value(&mut state.ui.comment_sort, key, key.as_str());
            }
        });

    let mut state_index = match state.ui.comment_state {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    egui::ComboBox::from_label("State")
        .show_index(ui, &mut state_index, 3, |index| {
            ["All", "Open", "Resolved"][index].to_string()
        });
    state.ui.comment_state = match state_index {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    };

    a11y::describe(ui, "Author filter");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.comment_author)
            .id(egui::Id::new("comment-author"))
            .hint_text("Any author"),
    );

    let mut records = state
        .active_tab()
        .map(|tab| tab.comments().to_vec())
        .unwrap_or_default();
    let author = state.ui.comment_author.trim().to_string();
    if !author.is_empty() {
        records = summary::filter_author(&records, &author);
    }
    if let Some(resolved) = state.ui.comment_state {
        records = summary::filter_resolved(&records, resolved);
    }
    summary::sort(&mut records, state.ui.comment_sort);

    ui.add_space(theme::SPACE_2);
    if records.is_empty() {
        let empty = if state.active_tab().is_some_and(|tab| tab.comments().is_empty()) {
            "This document has no comments. Add markup to stage one, then save."
        } else {
            "No comments match these filters. Clear the author field or show both states."
        };
        ui.label(egui::RichText::new(empty).size(theme::TYPE_SMALL));
        return;
    }

    let mut toggle = Vec::new();
    let mut delete = Vec::new();
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (index, record) in records.iter().enumerate() {
            ui.add_space(theme::SPACE_2);
            ui.label(
                egui::RichText::new(format!(
                    "Page {}  {}",
                    record.page, record.subtype
                ))
                .strong(),
            );
            if !record.author.is_empty() {
                ui.label(
                    egui::RichText::new(record.author.as_str()).size(theme::TYPE_SMALL),
                );
            }
            if !record.date.is_empty() {
                ui.label(egui::RichText::new(record.date.as_str()).size(theme::TYPE_SMALL));
            }
            if record.body.trim().is_empty() {
                ui.label(
                    egui::RichText::new("No comment text.").size(theme::TYPE_SMALL).weak(),
                );
            } else {
                ui.label(record.body.as_str());
            }
            if !record.editable {
                ui.label(
                    egui::RichText::new("Read only. This mark belongs to another application.")
                        .size(theme::TYPE_SMALL)
                        .weak(),
                );
            } else if state.annotation_pending_removal(&record.nm) {
                ui.label(
                    egui::RichText::new("Will be removed on save. Undo restores it.")
                        .size(theme::TYPE_SMALL),
                );
            } else {
                ui.horizontal(|ui| {
                    let verb = if record.resolved { "Reopen" } else { "Resolve" };
                    if ui.button(verb).clicked() {
                        toggle.push(record.nm.clone());
                    }
                    if ui.button("Edit").clicked() {
                        state.ui.comment_edit_nm = Some(record.nm.clone());
                        state.ui.comment_edit_author = record.author.clone();
                        state.ui.comment_edit_body = record.body.clone();
                    }
                    if ui.button("Delete").clicked() {
                        delete.push(record.nm.clone());
                    }
                });
            }
            if index + 1 < records.len() {
                ui.separator();
            }
        }
    });

    if let Some(nm) = state.ui.comment_edit_nm.clone() {
        ui.add_space(theme::SPACE_3);
        ui.label(egui::RichText::new("Edit comment").strong());
        a11y::describe(ui, "Author");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.comment_edit_author)
                .id(egui::Id::new("comment-edit-author"))
                .hint_text("Optional"),
        );
        a11y::describe(ui, "Comment text");
        ui.add(
            egui::TextEdit::multiline(&mut state.ui.comment_edit_body)
                .id(egui::Id::new("comment-edit-body"))
                .desired_rows(3),
        );
        ui.horizontal(|ui| {
            if ui.button("Save edit").clicked() {
                let author = state.ui.comment_edit_author.clone();
                let body = state.ui.comment_edit_body.clone();
                if let Err(notice) = state.edit_annotation_text(&nm, author, body) {
                    state.ui.notice = Some(notice);
                } else {
                    state.ui.comment_edit_nm = None;
                    state.ui.comment_edit_author.clear();
                    state.ui.comment_edit_body.clear();
                }
            }
            if ui.button("Cancel edit").clicked() {
                state.ui.comment_edit_nm = None;
                state.ui.comment_edit_author.clear();
                state.ui.comment_edit_body.clear();
            }
        });
    }

    for nm in toggle {
        state.toggle_comment_resolved(&nm);
    }
    for nm in delete {
        if let Err(notice) = state.delete_annotation(&nm) {
            state.ui.notice = Some(notice);
        }
    }
}
