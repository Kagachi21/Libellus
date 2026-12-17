//! The document viewer: one centred, continuous page column.
//!
//! Page order comes from the plan. The source page's own `/Rotate`, the plan
//! rotation and the view rotation are composed once for the display box; only
//! the plan and view rotations are sent to the renderer, which folds the source
//! rotation in itself. Passing it twice would double-rotate the pixels — the
//! defect this architecture was rebuilt to remove.
//!
//! The rail and inspector are views of the same tab, not owners of state. They
//! read page status from `ViewerState` and never keep a second copy of the
//! document's geometry.

use eframe::egui;

use libellus_core::annot;
use libellus_core::color::Rgb;
use libellus_core::geom::{PageTransform, Rotation};
use libellus_core::limits::DPI_BUCKETS;
use libellus_core::plan::Uid;
use libellus_core::source::SourceKey;
use libellus_core::traits::PageBox;

use crate::format;
use crate::render::texture_cache::SlotState;
use crate::render::viewer_state::{ViewerPage, ViewerState};
use crate::render::visible::PageExtent;
use crate::state::ui::{FindState, Mode};
use crate::state::AppState;
use crate::theme;
use crate::ui::tabs::Tab;
use crate::ui::{
    page_paint,
    page_paint::{CapturePaint, MarkPaint},
    text_layer,
};

/// A page box that carries no geometry is shown at a readable placeholder
/// size. This is not a guessed PDF page size: it is the size of a loading
/// rectangle, and the failure badge says why no real page arrived.
const PLACEHOLDER_WIDTH_PT: f64 = 612.0;
const PLACEHOLDER_HEIGHT_PT: f64 = 792.0;

/// The margin around the page column, from the token scale.
const COLUMN_MARGIN: f32 = theme::SPACE_6;

/// One plan row with the source geometry the renderer reported for it.
pub type PlanPage = (Uid, SourceKey, u32, Rotation, PageBox);

/// Builds the plan rows once. Both the viewer and Organize read this, so a
/// reorder cannot make one surface use another page's geometry.
pub fn plan_pages(tab: &Tab) -> Vec<PlanPage> {
    tab.model()
        .pages
        .iter()
        .map(|page| {
            (
                page.uid,
                page.source_key.clone(),
                page.source_index,
                page.rotation,
                tab.page_box(&page.source_key, page.source_index)
                    .unwrap_or_default(),
            )
        })
        .collect()
}

/// Rotation sent to the renderer: plan plus view, never the source `/Rotate`,
/// which `Renderer::rasterize` folds in itself.
pub fn requested_rotation(tab: &Tab, page_rotation: Rotation) -> Rotation {
    page_rotation.add(tab.view_rotation())
}

/// Rotation that sizes the white page rectangle. The source `/Rotate` belongs
/// here; it does not belong in the render request.
pub fn drawn_rotation(tab: &Tab, source_rotation: Rotation, page_rotation: Rotation) -> Rotation {
    source_rotation.add(requested_rotation(tab, page_rotation))
}

/// A cache signature that changes when any page's identity, source or rotation
/// changes. Counting pages alone would let a rotated page keep its old pixels.
pub fn plan_signature(tab: &Tab, plan: &[PlanPage], layout: &str) -> String {
    let mut signature = format!("{}|{}|", tab.id().raw(), layout);
    for (uid, key, index, rotation, _) in plan {
        signature.push_str(&format!(
            "{}:{}:{}:{};",
            uid.raw(),
            key.as_str(),
            index,
            rotation.degrees()
        ));
    }
    signature
}

/// Builds the one transform per drawn page and the marks staged on it.
///
/// A staged footprint is drawn as a flat outline, not as the annotation's final
/// appearance. The file still owns the appearance stream; the viewer only says
/// where a pending mark sits, using the same `PageTransform` the rest of the
/// product uses for page-space geometry.
fn page_overlays(tab: &Tab, plan: &[PlanPage]) -> (Vec<PageTransform>, Vec<Vec<MarkPaint>>) {
    let mut transforms = Vec::with_capacity(plan.len());
    let mut marks_by_page = Vec::with_capacity(plan.len());

    for (uid, _key, _index, page_rotation, source_box) in plan {
        let drawn = drawn_rotation(tab, source_box.rotation, *page_rotation);
        let width = if source_box.width_pt > 0.0 {
            source_box.width_pt
        } else {
            PLACEHOLDER_WIDTH_PT
        };
        let height = if source_box.height_pt > 0.0 {
            source_box.height_pt
        } else {
            PLACEHOLDER_HEIGHT_PT
        };
        transforms.push(PageTransform::new(drawn, width, height));

        let mut marks = Vec::new();
        if let Some(footprints) = tab.model().annots.get(uid) {
            for footprint in footprints {
                let Some(serial) = annot::parse_nm(&footprint.id) else {
                    continue;
                };
                let Some(mark) = tab.annotations().get(annot::AnnotationId(serial)) else {
                    continue;
                };
                marks.push(MarkPaint {
                    rect: footprint.rect,
                    colour: mark.colour,
                    opacity: mark.opacity,
                });
            }
        }
        marks_by_page.push(marks);
    }

    (transforms, marks_by_page)
}

/// Find highlights, grouped by plan row.
///
/// A hit names a source page index, because that is the address the renderer
/// extracted text from. The plan may show that source more than once, so each
/// matching row gets a highlight; grouping is done here, not in the painter.
fn find_marks(find: &FindState, plan: &[PlanPage]) -> Vec<Vec<MarkPaint>> {
    let mut by_page: Vec<Vec<MarkPaint>> = vec![Vec::new(); plan.len()];
    for (position, page) in plan.iter().enumerate() {
        for (order, hit) in find.hits.iter().enumerate() {
            if hit.page != page.2 {
                continue;
            }
            let current = order == find.current;
            by_page[position].push(MarkPaint {
                rect: hit.rect,
                colour: if current {
                    Rgb::HIGHLIGHT_YELLOW
                } else {
                    Rgb::new(224, 176, 64)
                },
                opacity: if current { 0.55 } else { 0.26 },
            });
        }
    }
    by_page
}

pub fn show(ctx: &egui::Context, state: &mut AppState, viewer: &mut ViewerState) {
    if state.active_tab().is_none() {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new("No document is open.").size(theme::TYPE_UI),
                );
            });
        });
        return;
    }

    let dark = theme::is_dark(state.prefs.theme);
    let (zoom, view_rotation, plan, transforms, marks_by_page) = {
        let tab = state.active_tab().expect("the active tab was checked");
        // A page box belongs to a source page, not to a position in the plan.
        // Looking it up by `source_index` is what keeps the viewer honest after
        // Organize reorders pages.
        let plan = plan_pages(tab);
        let (transforms, marks_by_page) = page_overlays(tab, &plan);
        (tab.zoom(), tab.view_rotation(), plan, transforms, marks_by_page)
    };
    let highlights = find_marks(&state.ui.find, &plan);
    let drawing = state.ui.annotate_drawing;
    let capture_uid = state.ui.mark_capture.uid_raw;
    let capture_points = state.ui.mark_capture.points.clone();
    let capture_colour = Rgb::parse_hex(&state.ui.annotate_colour).unwrap_or(Rgb::HIGHLIGHT_YELLOW);
    let capture_opacity = state
        .ui
        .annotate_opacity
        .trim()
        .parse::<f64>()
        .unwrap_or(0.4)
        .clamp(0.0, 1.0);

    egui::CentralPanel::default().show(ctx, |ui| {
        if plan.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("This document has no pages.").size(theme::TYPE_UI));
            });
            return;
        }

        let available = ui.available_size();
        let (scale, sizes, extents, viewer_pages) = {
            let tab = state.active_tab().expect("the active tab was checked");
            layout(tab, &plan, available.x)
        };

        let signature = {
            let tab = state.active_tab().expect("the active tab was checked");
            plan_signature(
                tab,
                &plan,
                &format!("pages|{zoom:?}|{}|{}", view_rotation.degrees(), available.y as u64),
            )
        };

        let scroll = egui::ScrollArea::vertical().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(theme::SPACE_4);
                for (position, page) in plan.iter().enumerate() {
                    let mut page_marks = marks_by_page[position].clone();
                    page_marks.extend(highlights[position].iter().copied());
                    let capture = if drawing
                        && capture_uid == page.0.raw()
                        && !capture_points.is_empty()
                    {
                        Some(CapturePaint {
                            points: &capture_points,
                            colour: capture_colour,
                            opacity: capture_opacity,
                        })
                    } else {
                        None
                    };
                    let response = page_paint::show(
                        ui,
                        page_paint::PagePaint {
                            uid: page.0,
                            number: position as u32 + 1,
                            size: egui::vec2(sizes[position].0, sizes[position].1),
                            transform: transforms[position],
                            marks: &page_marks,
                            capture,
                            viewer,
                            dark,
                        },
                    );
                    if state.ui.find.jump == Some(page.2) {
                        // [VERIFY] egui 0.31 scrolls the enclosing ScrollArea
                        // from `Ui::scroll_to_rect`; only the call site changes
                        // if the pinned version names it differently.
                        ui.scroll_to_rect(response.rect, Some(egui::Align::Center));
                        state.ui.find.jump = None;
                    }
                    if drawing {
                        if response.hover_pos().is_some() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                        }
                        if response.dragged() || response.drag_released() {
                            if let Some(pointer) = response.interact_pointer_pos() {
                                state.capture_mark_point(
                                    page.0,
                                    response.rect,
                                    transforms[position],
                                    pointer,
                                );
                            }
                        }
                        if response.drag_released() {
                            if let Err(notice) = state.finish_mark_capture(transforms[position]) {
                                state.ui.notice = Some(notice);
                            }
                        }
                    }
                    ui.add_space(theme::SPACE_4);
                }
            });
        });

        // [VERIFY] `ScrollArea` output exposes `state.offset` in egui 0.31 as
        // `output.state.offset`. If the pinned version names it
        // `output.offset`, only this line changes.
        let offset = scroll.state.offset.y as f64;
        if let Some(active) = state.active_tab_mut() {
            active.set_scroll_offset(offset);
        }

        viewer.sync(signature, viewer_pages, extents, available.y);
        let bucket = bucket_for(scale);
        viewer.request(state, bucket, format::now_ms() as u64);
    });
}

/// The find bar, mounted directly under the toolbar.
///
/// Typing queues a new pass; Enter and the arrows move between results instead,
/// so a fast typist is not fighting a search that restarts on navigation. The
/// bar is not a modal — the page and the result inspector stay usable while a
/// pass streams in.
pub fn find_bar(ctx: &egui::Context, state: &mut AppState) {
    if !state.ui.find.open {
        return;
    }

    let query_id = egui::Id::new("find-query");
    let mut changed = false;
    let mut closed = false;
    let mut step = 0isize;

    egui::TopBottomPanel::top("shell-find-bar")
        .exact_height(44.0)
        .show(ctx, |ui| {
            if state.ui.find.focus_pending {
                ui.ctx().memory_mut(|memory| memory.request_focus(query_id));
                state.ui.find.focus_pending = false;
            }
            ui.horizontal_centered(|ui| {
                let field = ui.add(
                    egui::TextEdit::singleline(&mut state.ui.find.query)
                        .id(query_id)
                        .hint_text("Find in this document")
                        .desired_width(320.0),
                );
                changed |= field.changed();
                if field.has_focus()
                    && ui.input(|input| {
                        input.key_pressed(egui::Key::Enter)
                            && !input.modifiers.shift
                    })
                {
                    step = 1;
                }
                changed |= ui
                    .checkbox(&mut state.ui.find.case_sensitive, "Match case")
                    .changed();

                let count = state.ui.find.hits.len();
                let position = if count == 0 {
                    0
                } else {
                    state.ui.find.current + 1
                };
                let label = if count == 0 {
                    state.ui.find.status.clone()
                } else {
                    format!("{position} of {count}")
                };
                ui.label(egui::RichText::new(label).size(theme::TYPE_SMALL));

                if ui.button("Previous").clicked() {
                    step = -1;
                }
                if ui.button("Next").clicked() {
                    step = 1;
                }
                if ui.button("Close").clicked() {
                    closed = true;
                }
            });
        });

    if changed {
        state.queue_search();
    }
    if step != 0 {
        state.ui.find.move_current(step);
    }
    if closed {
        let _ = state.close_find();
    }
}

/// The result list in the inspector while the find bar is open.
///
/// Rows are built as values before any click is applied: the list borrows
/// `state.ui.find.hits`, and selecting a row needs `&mut state`.
pub fn find_results(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(egui::RichText::new("Find results").strong());
    ui.add_space(theme::SPACE_2);
    ui.label(
        egui::RichText::new(state.ui.find.status.as_str()).size(theme::TYPE_SMALL),
    );
    if state.ui.find.scanning {
        ui.add_space(theme::SPACE_1);
        ui.label(egui::RichText::new("Still searching...").size(theme::TYPE_SMALL));
    }
    ui.add_space(theme::SPACE_2);

    let rows: Vec<(usize, u32, String)> = state
        .ui
        .find
        .hits
        .iter()
        .enumerate()
        .map(|(order, hit)| (order, hit.page, hit.snippet.clone()))
        .collect();
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (order, page, snippet) in rows {
            let selected = order == state.ui.find.current;
            if ui.selectable_label(selected, format!("{}   {}", page + 1, snippet)).clicked() {
                state.ui.find.current = order;
                state.ui.find.jump = Some(page);
            }
        }
    });
}

/// Computes page sizes and vertical extents in display points.
fn layout(
    tab: &Tab,
    plan: &[PlanPage],
    viewport_width: f32,
) -> (
    f32,
    Vec<(f32, f32)>,
    Vec<PageExtent>,
    Vec<ViewerPage>,
) {
    let zoom = tab.zoom();
    let usable = (viewport_width - COLUMN_MARGIN * 2.0).max(theme::SPACE_7);
    let first = plan[0].4;
    let first_rotation = drawn_rotation(tab, first.rotation, plan[0].3);
    let first_base = base_size(first, first_rotation);
    let fit_width = usable / (first_base.0.max(1.0) as f32);
    let fit_page = fit_width.min(usable / (first_base.1.max(1.0) as f32));
    let scale = match zoom {
        crate::ui::tabs::Zoom::FitWidth => fit_width,
        crate::ui::tabs::Zoom::FitPage => fit_page,
        crate::ui::tabs::Zoom::Percent(percent) => percent as f32 / 100.0,
    }
    .max(0.05);

    let mut sizes = Vec::with_capacity(plan.len());
    let mut extents = Vec::with_capacity(plan.len());
    let mut viewer_pages = Vec::with_capacity(plan.len());
    let mut top = 0.0f64;

    for (uid, key, index, page_rotation, source_box) in plan.iter() {
        let source_box = *source_box;
        // The source page's own `/Rotate` is in `PageBox`. It belongs in the
        // display box, but not in `ViewerPage::rotation`: `rasterize` folds it
        // in itself, and passing it again would double-rotate the pixels.
        let drawn = drawn_rotation(tab, source_box.rotation, *page_rotation);
        let requested = requested_rotation(tab, *page_rotation);
        let (width_pt, height_pt) = base_size(source_box, drawn);
        let size = (width_pt as f32 * scale, height_pt as f32 * scale);
        extents.push(PageExtent::new(*uid, top, size.1 as f64));
        viewer_pages.push(ViewerPage {
            uid: *uid,
            key: key.clone(),
            index: *index,
            rotation: requested,
        });
        sizes.push(size);
        top += size.1 as f64 + theme::SPACE_4 as f64;
    }

    (scale, sizes, extents, viewer_pages)
}

fn base_size(page: PageBox, rotation: Rotation) -> (f64, f64) {
    let width = if page.width_pt.is_finite() && page.width_pt > 0.0 {
        page.width_pt
    } else {
        PLACEHOLDER_WIDTH_PT
    };
    let height = if page.height_pt.is_finite() && page.height_pt > 0.0 {
        page.height_pt
    } else {
        PLACEHOLDER_HEIGHT_PT
    };
    if rotation.swaps_axes() {
        (height, width)
    } else {
        (width, height)
    }
}

fn bucket_for(scale: f32) -> u16 {
    if scale >= 2.0 {
        288
    } else if scale >= 1.25 {
        192
    } else if scale >= 0.8 {
        144
    } else {
        96
    }
}

/// The thumbnail rail: status and page order, without a second page painter.
pub fn rail(ui: &mut egui::Ui, state: &AppState, viewer: &ViewerState) {
    ui.label(egui::RichText::new("Pages").strong());
    ui.add_space(theme::SPACE_2);
    let Some(tab) = state.active_tab() else {
        ui.label(egui::RichText::new("No document.").size(theme::TYPE_SMALL));
        return;
    };
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (position, page) in tab.model().pages.iter().enumerate() {
            let ready = matches!(
                viewer.state(page.uid),
                SlotState::Draft | SlotState::Settled
            );
            let label = format!("{}", position + 1);
            let mut button = egui::Button::new(label).min_size(egui::vec2(48.0, 44.0));
            if ready {
                button = button.fill(theme::palette(theme::is_dark(state.prefs.theme)).surface_2);
            }
            let _ = ui.add(button);
        }
    });
}

/// The drawing inspector. It says which mark a drag will place and has a real
/// exit, because a mode that can only be left by guessing Escape is a trap.
fn markup_inspector(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(egui::RichText::new("Markup drawing").strong());
    ui.add_space(theme::SPACE_2);
    ui.label(
        egui::RichText::new(format!("Tool: {}", state.ui.annotate_kind.label()))
            .size(theme::TYPE_UI),
    );
    ui.label(
        egui::RichText::new(
            "Drag once on a page to stage one mark. Each drag is one undo step. Save writes the marks.",
        )
        .size(theme::TYPE_SMALL),
    );
    ui.add_space(theme::SPACE_3);
    if ui.button("Choose another mark").clicked() {
        state.open_annotate(None);
    }
    if ui.button("Finish drawing").clicked() {
        state.ui.annotate_drawing = false;
        state.ui.mark_capture = Default::default();
    }
}

/// The right inspector: text when selecting, markup while drawing, otherwise
/// document facts.
pub fn inspector(ui: &mut egui::Ui, state: &mut AppState) {
    if state.ui.find.open {
        find_results(ui, state);
        return;
    }
    if state.ui.mode == Mode::Text {
        text_layer::show(ui, state);
        return;
    }
    if state.ui.annotate_drawing {
        markup_inspector(ui, state);
        return;
    }
    ui.label(egui::RichText::new("Document").strong());
    ui.add_space(theme::SPACE_2);
    let Some(tab) = state.active_tab() else {
        ui.label(egui::RichText::new("No document.").size(theme::TYPE_SMALL));
        return;
    };
    ui.label(
        egui::RichText::new(tab.model().display_title()).size(theme::TYPE_UI),
    );
    ui.label(
        egui::RichText::new(format::page_count(tab.model().page_count() as u32))
            .size(theme::TYPE_SMALL),
    );
    if let Some(origin) = tab.origin() {
        ui.label(
            egui::RichText::new(origin.to_string_lossy().to_string())
                .size(theme::TYPE_SMALL)
                .weak(),
        );
    }

    ui.add_space(theme::SPACE_4);
    ui.label(egui::RichText::new("Multimedia").strong());
    let items = tab.media_inventory();
    if items.is_empty() {
        ui.label(
            egui::RichText::new("No multimedia objects in this document.").size(theme::TYPE_SMALL),
        );
    } else {
        for item in items {
            ui.label(
                egui::RichText::new(format!("page {}  {}", item.page, item.label))
                    .size(theme::TYPE_SMALL),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zoom_ladder_maps_to_declared_dpi_buckets() {
        for scale in [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0] {
            assert!(DPI_BUCKETS.contains(&bucket_for(scale)));
        }
    }

    #[test]
    fn a_rotated_page_swaps_its_display_box() {
        let page = PageBox::new(612.0, 792.0, Rotation::R0, 1.0);
        assert_eq!(base_size(page, Rotation::R0), (612.0, 792.0));
        assert_eq!(base_size(page, Rotation::R90), (792.0, 612.0));
        assert_eq!(base_size(page, Rotation::R180), (612.0, 792.0));
    }
}
