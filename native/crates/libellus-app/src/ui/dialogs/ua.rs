//! PDF/UA dialog: write a tagged copy of an open document.
//!
//! The dialog collects the language, title, page list and one alt text per
//! image draw. `AppState::queue_ua` validates the form and queues one `SaveWith`
//! job; core writes the structure tree through the single write path. No
//! conformance claim is made here — the limitation sentence travels with the
//! feature and is shown verbatim.

use eframe::egui;
use libellus_core::UA_LIMITATION;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let running = state.ui.ua.running;

    if state.job.is_some() && !running {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
        ui.add_space(theme::SPACE_2);
    }

    ui.add_enabled_ui(!running, |ui| {
        ui.horizontal(|ui| {
            a11y::describe(ui, "Document language (BCP-47, e.g. en or id)");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ua.language)
                    .id(egui::Id::new("ua-language"))
                    .desired_width(140.0),
            );
        });
        ui.horizontal(|ui| {
            a11y::describe(ui, "Document title");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ua.title)
                    .id(egui::Id::new("ua-title"))
                    .desired_width(360.0),
            );
        });
        ui.horizontal(|ui| {
            a11y::describe(ui, "Pages (blank means every page)");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ua.pages)
                    .id(egui::Id::new("ua-pages"))
                    .desired_width(180.0)
                    .hint_text("e.g. 1-3, 7"),
            );
        });
        a11y::describe(ui, "Alt text, one image per line, in drawing order");
        ui.add(
            egui::TextEdit::multiline(&mut state.ui.ua.alts)
                .id(egui::Id::new("ua-alts"))
                .desired_width(440.0)
                .desired_rows(4)
                .hint_text("A chart of quarterly sales\nA signed approval stamp"),
        );
        ui.horizontal(|ui| {
            a11y::describe(ui, "Output copy");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.ua.output)
                    .id(egui::Id::new("ua-output"))
                    .desired_width(360.0),
            );
        });
        ui.checkbox(
            &mut state.ui.ua.keep_both,
            "Keep the original if this output name is taken",
        );
    });

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(UA_LIMITATION).size(theme::TYPE_SMALL));
    if let Some(notice) = &state.ui.ua.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice.as_str()).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!running, egui::Button::new("Make accessible"))
            .clicked()
        {
            match state.queue_ua() {
                Ok(()) => state.ui.ua.notice = None,
                Err(reason) => state.ui.ua.notice = Some(reason),
            }
        }
        if running && ui.button("Cancel tagging").clicked() {
            state.cancel_job();
        }
    });
}
