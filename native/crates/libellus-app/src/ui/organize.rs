//! The page-organising surface.
//!
//! The grid is laid out from the same plan rows the viewer uses, so reordering
//! a page changes what both surfaces call page 2. Selection holds identities,
//! not positions, and every edit still goes through `AppState::run`, which asks
//! the registry before touching the plan.
//!
//! Thumbnails are small and numerous, so they use the dedicated cache in
//! `ViewerState`. The reader's high-resolution cache is untouched by this screen.

use eframe::egui;

use libellus_core::geom::Rotation;
use libellus_core::plan::Uid;
use libellus_core::source::SourceKey;

use crate::format;
use crate::input::commands::{CommandContext, CommandId};
use crate::render::texture_cache::SlotState;
use crate::render::viewer_state::{ViewerPage, ViewerState};
use crate::render::visible::PageExtent;
use crate::state::AppState;
use crate::theme;
use crate::ui::shell::command_button;
use crate::ui::viewer;

const CELL_WIDTH: f32 = 132.0;
const THUMB_HEIGHT: f32 = 156.0;
const CELL_LABEL_HEIGHT: f32 = 28.0;

struct Row {
    number: u32,
    uid: Uid,
    key: SourceKey,
    index: u32,
    rotation: Rotation,
}

enum Pick {
    Only(Uid),
    Toggle(Uid),
    Range(Uid),
}

pub fn show(ctx: &egui::Context, state: &mut AppState, viewer: &mut ViewerState) {
    let Some((rows, signature)) = prepare(state, ctx.screen_rect().width()) else {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("No document is open.").size(theme::TYPE_UI));
            });
        });
        return;
    };

    if rows.is_empty() {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("This document has no pages.").size(theme::TYPE_UI));
            });
        });
        return;
    }

    let context = state.command_context();
    let dark = theme::is_dark(state.prefs.theme);
    let palette = theme::palette(dark);
    let selected_count = state
        .active_tab()
        .map(|tab| tab.selected_uids().len())
        .unwrap_or(0);

    egui::CentralPanel::default().show(ctx, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Organize pages").strong());
            ui.separator();
            let count = format::page_count(rows.len() as u32);
            ui.label(egui::RichText::new(count).size(theme::TYPE_SMALL));
            ui.separator();
            ui.label(
                egui::RichText::new(format!("{selected_count} selected"))
                    .size(theme::TYPE_SMALL),
            );
        });

        ui.add_space(theme::SPACE_2);
        let mut run = None;
        ui.horizontal_wrapped(|ui| {
            for id in [
                CommandId::RotatePageCounterClockwise,
                CommandId::RotatePageClockwise,
                CommandId::MovePagesLeft,
                CommandId::MovePagesRight,
                CommandId::ReversePages,
                CommandId::DuplicatePages,
                CommandId::ExtractPages,
                CommandId::DeletePages,
            ] {
                if command_button(ui, &context, id) {
                    run = Some(id);
                }
            }
        });
        ui.add_space(theme::SPACE_2);

        let available = ui.available_size();
        let pages: Vec<ViewerPage> = rows
            .iter()
            .map(|row| ViewerPage {
                uid: row.uid,
                key: row.key.clone(),
                index: row.index,
                rotation: row.rotation,
            })
            .collect();
        let extents = page_extents(&rows);
        viewer.sync(signature, pages.clone(), extents, available.y);

        let mut picks = Vec::new();
        let mut visible_pages = Vec::new();
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (row, page) in rows.iter().zip(pages.iter()) {
                    let selected = state
                        .active_tab()
                        .is_some_and(|tab| tab.is_selected(row.uid));
                    ui.vertical(|ui| {
                        let text = if selected {
                            format!("Page {}  selected", row.number)
                        } else {
                            format!("Page {}", row.number)
                        };
                        let mut button =
                            egui::Button::new(text).min_size(egui::vec2(CELL_WIDTH, CELL_LABEL_HEIGHT));
                        if selected {
                            button = button.fill(palette.accent_wash);
                        }
                        let response = ui.add(button);
                        if response.clicked() {
                            let modifiers = ui.input(|input| input.modifiers);
                            if modifiers.shift {
                                picks.push(Pick::Range(row.uid));
                            } else if modifiers.ctrl || modifiers.command {
                                picks.push(Pick::Toggle(row.uid));
                            } else {
                                picks.push(Pick::Only(row.uid));
                            }
                        }

                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(CELL_WIDTH, THUMB_HEIGHT),
                            egui::Sense::hover(),
                        );
                        if rect.intersects(ui.clip_rect()) {
                            visible_pages.push(page.clone());
                        }
                        paint_thumbnail(ui, rect, row, viewer, palette);
                    });
                    ui.add_space(theme::SPACE_3);
                }
            });
        });
        viewer.request_thumbnails(state, &visible_pages);

        for pick in picks {
            if let Some(tab) = state.active_tab_mut() {
                match pick {
                    Pick::Only(uid) => tab.select_only(uid),
                    Pick::Toggle(uid) => tab.toggle_selection(uid),
                    Pick::Range(uid) => tab.select_range(uid),
                }
            }
        }
        if let Some(id) = run {
            state.run(id, None);
        }
    });
}

fn prepare(state: &AppState, width: f32) -> Option<(Vec<Row>, String)> {
    let tab = state.active_tab()?;
    let plan = viewer::plan_pages(tab);
    let signature = viewer::plan_signature(
        tab,
        &plan,
        &format!("organize|{}|{}", width as u64, tab.view_rotation().degrees()),
    );
    let rows = plan
        .into_iter()
        .enumerate()
        .map(|(position, (uid, key, index, rotation, _))| Row {
            number: position as u32 + 1,
            uid,
            key,
            index,
            rotation: viewer::requested_rotation(tab, rotation),
        })
        .collect();
    Some((rows, signature))
}

fn page_extents(rows: &[Row]) -> Vec<PageExtent> {
    let step = (THUMB_HEIGHT + CELL_LABEL_HEIGHT + theme::SPACE_3) as f64;
    rows.iter()
        .enumerate()
        .map(|(index, row)| PageExtent::new(row.uid, index as f64 * step, THUMB_HEIGHT as f64))
        .collect()
}

fn paint_thumbnail(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    row: &Row,
    viewer: &ViewerState,
    palette: &theme::Palette,
) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(theme::RADIUS_FOCUS),
        theme::PAGE,
    );
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(theme::RADIUS_FOCUS),
        egui::Stroke::new(theme::HAIRLINE, palette.line_strong),
        egui::StrokeKind::Inside,
    );

    if let Some(texture) = viewer.thumbnail(row.uid) {
        painter.image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        return;
    }

    if viewer.thumbnail_state(row.uid) == SlotState::Failed {
        let message = viewer
            .failure(row.uid)
            .map(|(_, message)| message.as_str())
            .unwrap_or("This page could not be drawn.");
        let badge = egui::Rect::from_center_size(
            rect.center(),
            egui::vec2(CELL_WIDTH - theme::SPACE_4, THUMB_HEIGHT - theme::SPACE_4),
        );
        painter.rect_filled(
            badge,
            egui::CornerRadius::same(theme::RADIUS_CONTROL),
            palette.danger,
        );
        ui.put(
            badge,
            egui::Label::new(
                egui::RichText::new(message)
                    .size(theme::TYPE_SMALL)
                    .color(theme::PAGE),
            ),
        );
        return;
    }

    let label = format!("Rendering {}", row.number);
    ui.put(
        rect,
        egui::Label::new(
            egui::RichText::new(label)
                .size(theme::TYPE_SMALL)
                .color(palette.text_muted),
        ),
    );
}
