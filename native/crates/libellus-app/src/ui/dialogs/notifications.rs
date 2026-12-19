//! The notification centre behind the topbar bell.
//!
//! Every message the status line has shown this session — a finished job, a
//! refused command, a failed open — is kept here, newest first. The list is a
//! session log capped at `NOTIFICATION_LIMIT`; it is not written to disk.
//!
//! Opening the centre marks every entry read, and entries that arrive while it
//! is open are read on the same frame, so the bell's badge counts exactly what
//! the user has not seen.

use eframe::egui;

use crate::state::notifications::{NoticeEntry, NOTIFICATION_LIMIT};
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    state.ui.notifications.mark_all_read();
    let entries: Vec<NoticeEntry> = state
        .ui
        .notifications
        .entries()
        .iter()
        .rev()
        .cloned()
        .collect();
    if entries.is_empty() {
        ui.label("No notifications yet. Job results and refusals appear here.");
        ui.add_space(theme::SPACE_2);
        ui.label(
            egui::RichText::new(format!(
                "This list keeps the last {NOTIFICATION_LIMIT} messages for this session only."
            ))
            .size(theme::TYPE_SMALL),
        );
        return;
    }

    let now = crate::format::now_ms();
    let mut clear = false;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!(
                "{} notification{}",
                entries.len(),
                if entries.len() == 1 { "" } else { "s" }
            ))
            .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Clear all").clicked() {
                clear = true;
            }
        });
    });
    ui.add_space(theme::SPACE_2);
    egui::ScrollArea::vertical()
        .id_salt("notifications-list")
        .max_height(320.0)
        .show(ui, |ui| {
            for entry in &entries {
                ui.horizontal_top(|ui| {
                    ui.label(entry.kind.glyph());
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(&entry.message).size(13.0));
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}",
                                entry.kind.label(),
                                crate::format::relative_time(now, entry.at_ms)
                            ))
                            .size(theme::TYPE_SMALL),
                        );
                    });
                });
                ui.separator();
            }
        });
    if clear {
        state.ui.notifications.clear();
        // The status line repeats the latest notification; clearing the list
        // without it would leave the bar naming a message the centre no longer has.
        state.ui.notice = None;
    }
}
