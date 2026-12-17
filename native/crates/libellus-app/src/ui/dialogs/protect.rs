//! Protect a copy with AES-256 encryption and permissions.
//!
//! The dialog collects the open password, an optional owner password and the
//! four permission switches. Nothing is written here: `queue_protect` sets the
//! encryption spec on the materialisation and hands the copy to the shared save
//! job, so the protected file is produced by the one write path.

use eframe::egui;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(
        egui::RichText::new(
            "The protected copy is written through the shared save job. The original file is not changed. Permissions are advisory: readers that ignore them can still open a file with an empty password.",
        )
        .size(theme::TYPE_SMALL),
    );
    ui.add_space(theme::SPACE_3);

    a11y::describe(ui, "Open password");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.protect.password)
            .id(egui::Id::new("protect-password"))
            .password(true)
            .hint_text("leave empty for permissions only")
            .desired_width(320.0),
    );
    ui.add_space(theme::SPACE_2);
    a11y::describe(ui, "Owner password");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.protect.owner_password)
            .id(egui::Id::new("protect-owner"))
            .password(true)
            .hint_text("optional; defaults to the open password")
            .desired_width(320.0),
    );
    ui.add_space(theme::SPACE_3);

    ui.label(egui::RichText::new("Permissions").strong());
    ui.checkbox(&mut state.ui.protect.allow_print, "Allow printing");
    ui.checkbox(&mut state.ui.protect.allow_copy, "Allow copying text and images");
    ui.checkbox(&mut state.ui.protect.allow_edit, "Allow editing");
    ui.checkbox(&mut state.ui.protect.allow_annotate, "Allow annotating");
    ui.add_space(theme::SPACE_3);

    a11y::describe(ui, "Protected copy destination");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.protect.output)
            .id(egui::Id::new("protect-output"))
            .hint_text(r"C:\Docs\protected.pdf")
            .desired_width(420.0),
    );

    if let Some(notice) = &state.ui.protect.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_4);
    if ui.button("Protect and save copy").clicked() {
        match state.queue_protect() {
            Ok(()) => {
                state.ui.protect.notice = None;
                if let Some(focus) = state.ui.close_modal() {
                    ui.memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(notice) => state.ui.protect.notice = Some(notice),
        }
    }
}
