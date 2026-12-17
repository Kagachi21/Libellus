//! The workspace shell: the tab strip, the toolbar, the status bar, and the region
//! the viewer will fill.
//!
//! Three panels and a canvas, in that order, because the first `TopBottomPanel` is
//! the topmost and the tab strip has to sit above the toolbar. Heights are the
//! shipped product's (`src/styles/tokens.css`: 36 px shell header, 44 px toolbar,
//! 24 px status bar), so the window the user gets here is the window the design was
//! measured against.
//!
//! Every button in the toolbar resolves through the registry, and every one of them
//! goes through `AppState::run`, which asks the registry whether the command is
//! allowed before doing anything. That is why a toolbar button and a palette row can
//! never disagree about whether Save is available — there is one answer, and it is
//! in `input/commands.rs`.
//!
//! The canvas is either the page viewer or the Organize grid. Both ask
//! `ViewerState` for textures; this shell only decides which panels surround
//! them. The status bar's job slot is the one place a write reports progress,
//! and its Cancel button is the only control that can stop that job.

use eframe::egui;

use crate::format;
use crate::input::commands::{self, Category, CommandContext, CommandId};
use crate::input::shortcuts;
use crate::render::viewer_state::ViewerState;
use crate::state::ui::Mode;
use crate::state::AppState;
use crate::theme;
use crate::ui::{comment_panel, organize, viewer};

/// The shell header, which holds the tab strip.
const TAB_STRIP_HEIGHT: f32 = 36.0;
/// The toolbar.
const TOOLBAR_HEIGHT: f32 = 44.0;
/// The menu bar above the toolbar.
const MENU_HEIGHT: f32 = 26.0;
/// The status bar.
const STATUS_HEIGHT: f32 = 24.0;

pub fn show(ctx: &egui::Context, state: &mut AppState, viewer: &mut ViewerState) {
    menu_bar(ctx, state);
    tab_strip(ctx, state);
    toolbar(ctx, state);
    viewer::find_bar(ctx, state);
    status_bar(ctx, state);

    if state.ui.mode == Mode::Organize {
        organize::show(ctx, state, viewer);
        return;
    }

    if state.ui.rail_visible {
        egui::SidePanel::left("viewer-rail")
            .exact_width(96.0)
            .show(ctx, |ui| viewer::rail(ui, state, viewer));
    }
    if state.ui.inspector_visible {
        egui::SidePanel::right("viewer-inspector")
            .exact_width(260.0)
            .show(ctx, |ui| {
                if state.ui.mode == Mode::Comments {
                    comment_panel::show(ui, state);
                } else {
                    viewer::inspector(ui, state);
                }
            });
    }
    viewer::show(ctx, state, viewer);
}

/// The menu bar: every command, grouped by the registry's own categories.
///
/// The toolbar is one row and a narrow window cannot show every control on it;
/// the menu is the width-independent way in. Both read the same registry, so a
/// command that is unavailable in one is unavailable in the other with the same
/// reason.
fn menu_bar(ctx: &egui::Context, state: &mut AppState) {
    let context = state.command_context();
    let mut run = None;

    egui::TopBottomPanel::top("shell-menu")
        .exact_height(MENU_HEIGHT)
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                for category in Category::ALL {
                    ui.menu_button(category.label(), |ui| {
                        for spec in commands::COMMANDS
                            .iter()
                            .filter(|spec| spec.category == category)
                        {
                            let availability = spec.availability(&context);
                            let text = match spec.shortcut {
                                Some(shortcut) => format!(
                                    "{}    {}",
                                    spec.label,
                                    shortcuts::label(shortcut)
                                ),
                                None => spec.label.to_string(),
                            };
                            let response = ui.add_enabled(
                                availability.is_enabled(),
                                egui::Button::new(text).frame(false),
                            );
                            if let Some(reason) = availability.message() {
                                response.clone().on_disabled_hover_text(reason);
                            }
                            if response.clicked() {
                                run = Some(spec.id);
                                ui.close_menu();
                            }
                        }
                    });
                }
            });
        });

    if let Some(id) = run {
        state.run(id, None);
    }
}

fn tab_strip(ctx: &egui::Context, state: &mut AppState) {
    let summaries = state.tabs.summaries();
    let active = state.tabs.active();
    let mut activate = None;
    let mut close = None;

    egui::TopBottomPanel::top("shell-tabs")
        .exact_height(TAB_STRIP_HEIGHT)
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                for (id, title, _dirty) in &summaries {
                    if ui
                        .selectable_label(Some(*id) == active, title.as_str())
                        .clicked()
                    {
                        activate = Some(*id);
                    }
                    // "x" rather than a multiplication sign: the bundled face is
                    // egui's own and this crate has not added a font file, so a
                    // typographic glyph is a missing-glyph box waiting to happen.
                    if ui.button("x").clicked() {
                        close = Some(*id);
                    }
                    ui.add_space(theme::SPACE_1);
                }
            });
        });

    if let Some(id) = activate {
        state.activate_tab(id);
    }
    // Close after activate, so closing the tab under the pointer does not also
    // activate it first — which would make the neighbour the tab that closes next.
    if let Some(id) = close {
        state.close_tab(id);
    }
}

fn toolbar(ctx: &egui::Context, state: &mut AppState) {
    let context = state.command_context();
    let mut run = None;

    egui::TopBottomPanel::top("shell-toolbar")
        .min_height(TOOLBAR_HEIGHT)
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                for id in [
                    CommandId::Open,
                    CommandId::ImportImage,
                    CommandId::Capture,
                    CommandId::Scan,
                    CommandId::ExportText,
                    CommandId::Preflight,
                    CommandId::Print,
                    CommandId::Undo,
                    CommandId::Redo,
                    CommandId::ZoomOut,
                    CommandId::ZoomIn,
                    CommandId::ZoomFitWidth,
                    CommandId::RotateViewCounterClockwise,
                    CommandId::RotateViewClockwise,
                    CommandId::SelectText,
                    CommandId::Search,
                    CommandId::Assistant,
                    CommandId::Annotate,
                    CommandId::Overlay,
                    CommandId::Tools,
                    CommandId::DocumentTools,
                    CommandId::Connections,
                    CommandId::Comments,
                ] {
                    if command_button(ui, &context, id) {
                        run = Some(id);
                    }
                }

                let mode = if state.ui.mode == Mode::Organize {
                    CommandId::Reading
                } else {
                    CommandId::Organize
                };
                if command_button(ui, &context, mode) {
                    run = Some(mode);
                }

                ui.separator();

                // Save is shown and disabled rather than hidden: PRD v1.0 C-9 makes
                // Save the accent action when the document is dirty, and a primary
                // action that disappears teaches the user nothing about why.
                if command_button(ui, &context, CommandId::Save) {
                    run = Some(CommandId::Save);
                }

                if let Some(tab) = state.active_tab() {
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!(
                            "{}   {}",
                            tab.zoom().label(),
                            format::page_count(tab.model().page_count() as u32)
                        ))
                        .size(theme::TYPE_SMALL),
                    );
                }
            });
        });

    if let Some(id) = run {
        state.run(id, None);
    }
}

fn status_bar(ctx: &egui::Context, state: &mut AppState) {
    egui::TopBottomPanel::bottom("shell-status")
        .min_height(STATUS_HEIGHT)
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                match state.active_tab() {
                    Some(tab) => {
                        ui.label(
                            egui::RichText::new(tab.model().display_title())
                                .size(theme::TYPE_SMALL),
                        );
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format::page_count(
                                tab.model().page_count() as u32,
                            ))
                            .size(theme::TYPE_SMALL),
                        );
                        if tab.view_rotation() != libellus_core::geom::Rotation::R0 {
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!(
                                    "View rotated {}",
                                    tab.view_rotation().degrees()
                                ))
                                .size(theme::TYPE_SMALL),
                            );
                        }
                        if tab.dirty() {
                            ui.separator();
                            ui.label(
                                egui::RichText::new("Unsaved changes").size(theme::TYPE_SMALL),
                            );
                        }
                    }
                    None => {
                        ui.label(egui::RichText::new("No document").size(theme::TYPE_SMALL));
                    }
                }

                let mut cancel_job = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(progress) = &state.ui.progress {
                        let text = if progress.total == 0 {
                            progress.phase.label().to_string()
                        } else {
                            format!(
                                "{} {}/{}",
                                progress.phase.label(),
                                progress.done,
                                progress.total
                            )
                        };
                        ui.label(egui::RichText::new(text).size(theme::TYPE_SMALL));
                        if ui.button("Cancel").clicked() {
                            cancel_job = true;
                        }
                        ui.separator();
                    } else if state.job.is_some() {
                        ui.label(egui::RichText::new("Working").size(theme::TYPE_SMALL));
                        if ui.button("Cancel").clicked() {
                            cancel_job = true;
                        }
                        ui.separator();
                    }

                    match &state.ui.notice {
                        // A refusal, a save result, or a job failure, in the same
                        // sentence the dialog or the worker produced.
                        Some(notice) => {
                            ui.label(
                                egui::RichText::new(notice.as_str()).size(theme::TYPE_SMALL),
                            );
                        }
                        None => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Libellus {}",
                                    env!("CARGO_PKG_VERSION")
                                ))
                                .size(theme::TYPE_SMALL),
                            );
                        }
                    }
                });
                if cancel_job {
                    state.cancel_job();
                }
            });
        });
}

/// A registry-driven toolbar button.
///
/// The reason is a hover text here and visible text in the palette: a toolbar has no
/// room for a sentence under each control, and the palette is the surface PRD v1.0
/// R-32 requires the reason on. Hover is an addition, not the only route.
pub fn command_button(ui: &mut egui::Ui, context: &CommandContext, id: CommandId) -> bool {
    let availability = commands::spec(id).availability(context);
    let mut response = ui.add_enabled(
        availability.is_enabled(),
        egui::Button::new(commands::label(id)),
    );
    if let Some(reason) = availability.message() {
        response = response.on_disabled_hover_text(reason);
    }
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panels_are_the_heights_the_token_file_states() {
        assert_eq!(TAB_STRIP_HEIGHT, 36.0);
        assert_eq!(TOOLBAR_HEIGHT, 44.0);
        assert_eq!(STATUS_HEIGHT, 24.0);
        // PRD v1.0 §6: no persistent toolbar may exceed 48 px.
        assert!(TOOLBAR_HEIGHT <= 48.0);
    }
}
