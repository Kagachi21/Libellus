//! Markup form for a note, text box, text mark or ink stroke.
//!
//! A submission stages a mark in the plan and its full payload in the side
//! store. Nothing is written to a PDF until Save, which is why this dialog says
//! "staged" rather than "added" and why a failed save leaves the form's result
//! intact.
//!
//! Typed geometry is in unrotated PDF points, y up, and works before a raster
//! arrives. Drawing on a page uses the same form for author, colour and opacity;
//! its rectangle or stroke comes from the pointer through `PageTransform`.

use eframe::egui;

use crate::a11y;
use crate::format;
use crate::state::ui::MarkKind;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    a11y::describe(ui, "Pages, 1-based");
    let field = egui::Id::new("annotate-pages");
    if ui.memory(|memory| memory.focused()).is_none() {
        ui.memory_mut(|memory| memory.request_focus(field));
    }
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.annotate_pages)
            .id(field)
            .hint_text("1 or 2,4-6"),
    );

    ui.add_space(theme::SPACE_2);
    egui::ComboBox::from_label("Mark type")
        .selected_text(state.ui.annotate_kind.label())
        .show_ui(ui, |ui| {
            for kind in MarkKind::ALL {
                ui.selectable_value(&mut state.ui.annotate_kind, kind, kind.label());
            }
        });

    ui.add_space(theme::SPACE_2);
    ui.horizontal(|ui| {
        a11y::describe(ui, "Colour");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.annotate_colour)
                .id(egui::Id::new("annotate-colour"))
                .desired_width(96.0)
                .hint_text("#FFE25C"),
        );
        a11y::describe(ui, "Opacity");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.annotate_opacity)
                .id(egui::Id::new("annotate-opacity"))
                .desired_width(56.0)
                .hint_text("0.4"),
        );
    });

    ui.add_space(theme::SPACE_2);
    ui.checkbox(
        &mut state.ui.annotate_centre,
        "Place at page centre",
    );
    if state.ui.annotate_centre {
        ui.label(
            egui::RichText::new(
                "The rectangle below sets the mark size. Each page is centred from its own box.",
            )
            .size(theme::TYPE_SMALL),
        );
    }

    ui.horizontal(|ui| {
        a11y::describe(ui, "Left");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.annotate_rect[0])
                .id(egui::Id::new("annotate-left"))
                .desired_width(56.0),
        );
        a11y::describe(ui, "Bottom");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.annotate_rect[1])
                .id(egui::Id::new("annotate-bottom"))
                .desired_width(56.0),
        );
    });
    ui.horizontal(|ui| {
        a11y::describe(ui, "Right");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.annotate_rect[2])
                .id(egui::Id::new("annotate-right"))
                .desired_width(56.0),
        );
        a11y::describe(ui, "Top");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.annotate_rect[3])
                .id(egui::Id::new("annotate-top"))
                .desired_width(56.0),
        );
    });
    ui.label(
        egui::RichText::new(
            "Coordinates are unrotated PDF points, y up. Save checks that the mark lies inside its page.",
        )
        .size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_2);
    a11y::describe(ui, "Author");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.annotate_author)
            .id(egui::Id::new("annotate-author"))
            .hint_text("Optional"),
    );
    a11y::describe(ui, "Comment");
    ui.add(
        egui::TextEdit::multiline(&mut state.ui.annotate_contents)
            .id(egui::Id::new("annotate-contents"))
            .desired_rows(3)
            .hint_text("Optional"),
    );

    if let Some(notice) = &state.ui.annotate_notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_4);
    ui.label(
        egui::RichText::new(
            "Draw uses the mark type above. Drag once to stage one mark; press Escape to finish.",
        )
        .size(theme::TYPE_SMALL),
    );
    ui.horizontal(|ui| {
        if ui
            .button(format!("Draw {} on page", state.ui.annotate_kind.label()))
            .clicked()
        {
            state.start_markup_drawing();
            if let Some(focus) = state.ui.close_modal() {
                ui.ctx().memory_mut(|memory| memory.request_focus(focus));
            }
        }
        if ui.button("Stage markup").clicked() {
            match state.stage_annotation() {
                Ok(count) => {
                    state.ui.notice = Some(format!(
                        "{} staged. Save writes the markup.",
                        format::page_count(count as u32)
                    ));
                    if let Some(focus) = state.ui.close_modal() {
                        ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                    }
                }
                Err(notice) => state.ui.annotate_notice = Some(notice),
            }
        }
    });
}
