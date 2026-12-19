//! FR-93/FR-94: replace one text block's words, face, size, colour and alignment.
//!
//! The dialog lists the FR-92 blocks core built from the page's extracted text.
//! Choosing a block seeds the fields with its current text and size. Nothing is
//! written here: `Stage text edit` records an `EditSpec` for the next Save, and
//! the single write path applies it or refuses the whole write.

use eframe::egui;
use libellus_core::edit::TextAlign;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

const EDIT_NOTE: &str = "Staged edits are written on the next Save. Only unrotated pages whose block font is embedded can be replaced; a refusal leaves the file untouched.";

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    if state.active_tab().is_none() {
        ui.label(
            egui::RichText::new("Open a document first.").size(theme::TYPE_SMALL),
        );
        return;
    }

    ui.label(egui::RichText::new("Page").strong());
    ui.horizontal(|ui| {
        a11y::describe(ui, "Page number");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.text_edit.page)
                .id(egui::Id::new("text-edit-page"))
                .desired_width(60.0),
        );
        if ui.button("Load blocks").clicked() {
            state.load_text_edit_page();
        }
        if state.ui.text_edit.loading {
            ui.label(
                egui::RichText::new("Reading the page's text…").size(theme::TYPE_SMALL),
            );
        }
    });

    ui.add_space(theme::SPACE_2);
    let count = state.ui.text_edit.blocks.len();
    ui.label(egui::RichText::new(format!("Text blocks ({count})")).strong());
    if count == 0 && !state.ui.text_edit.loading {
        ui.label(
            egui::RichText::new("No blocks are loaded. Choose a page and press Load blocks.")
                .size(theme::TYPE_SMALL),
        );
    }

    let mut choose = None;
    egui::ScrollArea::vertical()
        .id_salt("text-edit-blocks")
        .max_height(140.0)
        .show(ui, |ui| {
            for (index, block) in state.ui.text_edit.blocks.iter().enumerate() {
                let selected = state.ui.text_edit.selected == Some(index);
                let preview: String = block
                    .text
                    .replace('\n', " ")
                    .chars()
                    .take(44)
                    .collect();
                let label = format!(
                    "{}  ·  {} {:.1} pt  ·  {}",
                    block.index.saturating_add(1),
                    block.font.name,
                    block.font.size_pt,
                    preview
                );
                if ui.selectable_label(selected, label).clicked() {
                    choose = Some(index);
                }
            }
        });
    if let Some(index) = choose {
        state.select_text_edit_block(index);
    }

    let selected_block = state
        .ui
        .text_edit
        .selected
        .and_then(|index| state.ui.text_edit.blocks.get(index))
        .cloned();
    if let Some(block) = selected_block {
        ui.separator();
        ui.label(
            egui::RichText::new(format!(
                "Block {} — font {} at {:.2} pt, {} line(s)",
                block.index.saturating_add(1),
                block.font.name,
                block.font.size_pt,
                block.line_count
            ))
            .size(theme::TYPE_SMALL),
        );

        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new("Replacement text").strong());
        a11y::describe(ui, "Replacement text");
        ui.add(
            egui::TextEdit::multiline(&mut state.ui.text_edit.text)
                .id(egui::Id::new("text-edit-body"))
                .desired_rows(3)
                .desired_width(420.0),
        );

        ui.add_space(theme::SPACE_2);
        ui.horizontal(|ui| {
            ui.label("Font size");
            a11y::describe(ui, "Font size in points");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.text_edit.font_size)
                    .id(egui::Id::new("text-edit-size"))
                    .desired_width(70.0)
                    .hint_text("keep"),
            );
            ui.label("Colour");
            a11y::describe(ui, "Text colour as #RRGGBB");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.text_edit.colour)
                    .id(egui::Id::new("text-edit-colour"))
                    .desired_width(90.0)
                    .hint_text("#000000"),
            );
        });

        ui.horizontal(|ui| {
            ui.label("Alignment");
            for align in TextAlign::ALL {
                if ui
                    .selectable_label(state.ui.text_edit.align == align, align.label())
                    .clicked()
                {
                    state.ui.text_edit.align = align;
                }
            }
        });

        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new("Custom face (optional, TrueType only)").strong());
        ui.horizontal(|ui| {
            a11y::describe(ui, "Custom font face name");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.text_edit.font_name)
                    .id(egui::Id::new("text-edit-font-name"))
                    .desired_width(130.0)
                    .hint_text("Face name"),
            );
            a11y::describe(ui, "TrueType font file path");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.text_edit.font_path)
                    .id(egui::Id::new("text-edit-font-path"))
                    .desired_width(210.0)
                    .hint_text("C:\\Fonts\\Inter.ttf"),
            );
        });
        ui.label(
            egui::RichText::new(libellus_core::FONT_SUBSET_LIMITATION).size(theme::TYPE_SMALL),
        );

        ui.add_space(theme::SPACE_3);
        ui.horizontal(|ui| {
            if ui.button("Stage text edit").clicked() {
                if let Err(reason) = state.stage_text_edit() {
                    state.ui.text_edit.notice = Some(reason);
                }
            }
            let staged = state.staged_text_edit_count();
            if staged > 0 {
                ui.label(
                    egui::RichText::new(format!("{staged} staged for Save"))
                        .size(theme::TYPE_SMALL),
                );
                if ui.button("Clear staged").clicked() {
                    state.clear_staged_text_edits();
                    state.ui.text_edit.notice =
                        Some("Staged text edits were cleared.".to_string());
                }
            }
        });
    }

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(EDIT_NOTE).size(theme::TYPE_SMALL));
    if let Some(notice) = &state.ui.text_edit.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(
            egui::RichText::new(notice)
                .size(theme::TYPE_SMALL)
                .color(ui.visuals().warn_fg_color),
        );
    }
}
