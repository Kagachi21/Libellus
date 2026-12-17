//! Home: the wordmark, the ways in, the recent list, and the footer.
//!
//! This screen is what the product shows when no document is open, and it is the
//! screen `AppState::screen` returns to the moment the last tab closes — a window
//! that fell back to an empty canvas instead would leave the user looking at the
//! place a document used to be.
//!
//! The five ways in resolve through the command registry, so a disabled entry
//! says why instead of looking live and doing nothing (`docs/PRD.md` R-32:
//! unavailable commands are shown with a reason rather than hidden). Open and
//! Merge need no open document, Compare takes two typed paths, Scan produces
//! one, and Cloud and services reports its prerequisites, so all five are
//! reachable from this screen. The drop block uses the same Open route as a
//! typed path; an affordance that invites a gesture it cannot accept would be a
//! lie about the window's state.

use eframe::egui;

use crate::format;
use crate::input::commands::{self, CommandContext, CommandId};
use crate::state::AppState;
use crate::theme;

pub fn show(ctx: &egui::Context, state: &mut AppState) {
    // A drop is a gesture, so it goes through the same validation and the same
    // `Command::Open` as typing a path. No second open route is allowed to
    // bypass the error reporting.
    let dropped = ctx.input(|input| {
        input
            .raw
            .dropped_files
            .first()
            .and_then(|file| file.path.clone())
    });
    if let Some(path) = dropped {
        if let Err(notice) = state.queue_open(&path) {
            state.ui.notice = Some(notice);
        }
    }

    let context = state.command_context();
    let now = format::now_ms();
    let mut run = None;
    let mut open_recent = None;

    egui::CentralPanel::default().show(ctx, |ui| {
        ui.add_space(theme::SPACE_7);
        ui.vertical_centered(|ui| {
            ui.set_max_width(640.0);

            // The wordmark, in the UI face at 20 px. `native/docs/ADR.md` ADR-13
            // records the downgrade: the serif wordmark needs a font file this
            // repository does not ship, so it is set in what is compiled in.
            ui.heading(egui::RichText::new("Libellus").size(theme::TYPE_DISPLAY));
            ui.label(
                egui::RichText::new("A PDF workspace that stays on this machine.")
                    .size(theme::TYPE_BODY),
            );

            ui.add_space(theme::SPACE_6);

            ui.horizontal(|ui| {
                if entry_button(ui, &context, CommandId::Open) {
                    run = Some(CommandId::Open);
                }
                if entry_button(ui, &context, CommandId::Merge) {
                    run = Some(CommandId::Merge);
                }
                if entry_button(ui, &context, CommandId::Compare) {
                    run = Some(CommandId::Compare);
                }
                if entry_button(ui, &context, CommandId::Scan) {
                    run = Some(CommandId::Scan);
                }
                if entry_button(ui, &context, CommandId::Connections) {
                    run = Some(CommandId::Connections);
                }
            });

            ui.add_space(theme::SPACE_2);
            if let Some(notice) = &state.ui.notice {
                ui.label(
                    egui::RichText::new(notice.as_str())
                        .color(ui.visuals().error_fg_color)
                        .size(theme::TYPE_BODY),
                );
            }
            if let Some(reason) = commands::spec(CommandId::Open).availability(&context).message() {
                ui.label(egui::RichText::new(reason).size(theme::TYPE_SMALL));
            }

            ui.add_space(theme::SPACE_6);
            ui.label(egui::RichText::new("Drop a PDF here").size(theme::TYPE_BODY));
            ui.label(
                egui::RichText::new("Dropped files are read locally and never uploaded.")
                    .size(theme::TYPE_SMALL),
            );

            ui.add_space(theme::SPACE_6);
            ui.separator();
            ui.add_space(theme::SPACE_3);
            ui.label(egui::RichText::new("Recent").strong());
            if state.prefs.recents.is_empty() {
                ui.label(
                    egui::RichText::new("No recent files yet.").size(theme::TYPE_SMALL),
                );
            } else {
                for entry in &state.prefs.recents {
                    ui.horizontal(|ui| {
                        if ui
                            .button(entry.file_name())
                            .on_hover_text(entry.path.to_string_lossy().to_string())
                            .clicked()
                        {
                            open_recent = Some(entry.path.clone());
                        }
                        ui.label(
                            egui::RichText::new(entry.path.to_string_lossy().to_string())
                                .size(theme::TYPE_SMALL),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(
                                    egui::RichText::new(format::relative_time(
                                        now,
                                        entry.last_opened_ms,
                                    ))
                                    .size(theme::TYPE_SMALL),
                                );
                            },
                        );
                    });
                }
            }

            ui.add_space(theme::SPACE_7);
            ui.label(
                egui::RichText::new(format!(
                    "Libellus {}   Local tools send nothing",
                    env!("CARGO_PKG_VERSION")
                ))
                .size(theme::TYPE_SMALL),
            );
        });
    });

    if let Some(id) = run {
        state.run(id, None);
    }
    if let Some(path) = open_recent {
        if let Err(notice) = state.queue_open(&path) {
            state.ui.notice = Some(notice);
        }
    }
}

/// One of the five ways in.
///
/// Sized rather than a bare `button`: the entry points at 100×32 are the
/// primary actions of this screen, and a default-height button next to a heading
/// reads as a link. Compare, Scan and Cloud and services join Open and Merge
/// because none needs an open document. The size is the token scale rather than
/// a pixel value chosen here.
fn entry_button(ui: &mut egui::Ui, context: &CommandContext, id: CommandId) -> bool {
    let availability = commands::spec(id).availability(context);
    let mut response = ui.add_enabled(
        availability.is_enabled(),
        egui::Button::new(commands::label(id)).min_size(egui::vec2(100.0, 32.0)),
    );
    if let Some(reason) = availability.message() {
        response = response.on_disabled_hover_text(reason);
    }
    response.clicked()
}
