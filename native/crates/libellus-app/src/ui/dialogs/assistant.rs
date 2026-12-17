//! Local document assistant dialog (FR-78, FR-79, FR-114).
//!
//! Core owns every operation and every report. This file only collects a pack
//! directory, the operation and the fields it needs, then prints the report.
//! There is no socket call, no download path and no second text extractor.

use eframe::egui;

use crate::a11y;
use crate::state::ui::AssistantOperation;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let operation = state.ui.assistant.operation;
    let notice = state.ui.assistant.notice.clone();
    let report = state.ui.assistant.report.clone();
    let languages = state.ui.assistant.languages.clone();

    ui.horizontal_wrapped(|ui| {
        for candidate in AssistantOperation::ALL {
            if ui
                .selectable_label(operation == candidate, candidate.label())
                .clicked()
            {
                state.ui.assistant.operation = candidate;
                state.ui.assistant.notice = None;
            }
        }
    });
    ui.separator();

    a11y::describe(ui, "Model pack directory");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.assistant.pack_dir)
            .id(egui::Id::new("assistant-pack-dir"))
            .desired_width(360.0)
            .hint_text("ai-packs, or a folder holding pack.json"),
    );
    ui.horizontal(|ui| {
        if ui.button("Load pack").clicked() {
            match state.refresh_assistant_pack() {
                Ok(()) => state.ui.assistant.notice = None,
                Err(reason) => state.ui.assistant.notice = Some(reason),
            }
        }
        if state.ui.assistant.languages.is_empty() {
            ui.label("No pack loaded. Type a local directory, then choose Load pack.");
        } else {
            ui.label(state.ui.assistant.loaded_pack.clone());
        }
    });

    match operation {
        AssistantOperation::Summary => {
            a11y::describe(ui, "Summary length in sentences");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.assistant.summary_limit)
                    .id(egui::Id::new("assistant-summary-limit"))
                    .desired_width(80.0),
            );
            ui.label("The summary takes sentences in turn from each cited page.");
        }
        AssistantOperation::Ask => {
            a11y::describe(ui, "Question");
            ui.add(
                egui::TextEdit::multiline(&mut state.ui.assistant.question)
                    .id(egui::Id::new("assistant-question"))
                    .desired_rows(3)
                    .hint_text("What does the document say about the payment term?"),
            );
        }
        AssistantOperation::Translate => {
            if languages.is_empty() {
                ui.label("Load a pack to see the target languages it offers.");
            } else {
                egui::ComboBox::from_label("Target language")
                    .selected_text(if state.ui.assistant.target.is_empty() {
                        "Choose a pack target".to_string()
                    } else {
                        state.ui.assistant.target.clone()
                    })
                    .show_ui(ui, |ui| {
                        for target in &languages {
                            ui.selectable_value(
                                &mut state.ui.assistant.target,
                                target.clone(),
                                target.as_str(),
                            );
                        }
                    });
            }
            ui.label("Only the pack's own pairs are offered. No language count is claimed.");
        }
    }

    if let Some(notice) = &notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    if ui.button("Run locally").clicked() {
        match state.run_assistant() {
            Ok(next) => {
                state.ui.assistant.report = next;
                state.ui.assistant.notice = None;
            }
            Err(reason) => {
                state.ui.assistant.report.clear();
                state.ui.assistant.notice = Some(reason);
            }
        }
    }

    ui.add_space(theme::SPACE_3);
    if report.is_empty() {
        ui.label(
            egui::RichText::new("No report yet. Load a pack, then choose Run locally.")
                .size(theme::TYPE_SMALL),
        );
    } else {
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                ui.label(egui::RichText::new(report.as_str()).size(theme::TYPE_SMALL));
            });
    }

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(libellus_core::AI_LIMITATION).size(theme::TYPE_SMALL));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limitation_states_the_local_and_extractive_boundary() {
        assert!(libellus_core::AI_LIMITATION.contains("no socket is opened"));
        assert!(libellus_core::AI_LIMITATION.contains("extractive"));
    }
}
