//! One dialog for every mark baked into page content.
//!
//! A watermark, a stamp, a header, a Bates label, a background and a quick
//! signature all end at the same single write path. This form only collects
//! values and stages core specs; it never opens a PDF for writing and never
//! paints a mark into a texture. The permanence sentence comes from core so
//! every surface says the same thing before a user stages one.

use eframe::egui;

use crate::a11y;
use crate::state::ui::OverlayKind;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let staged = state
        .active_tab()
        .map(|tab| tab.staged_mark_count())
        .unwrap_or(0);
    if staged == 0 {
        ui.label(
            egui::RichText::new("Nothing is staged yet. Stage a mark here, then use Save to write it.")
                .size(theme::TYPE_SMALL),
        );
    } else {
        ui.label(
            egui::RichText::new(format!(
                "{staged} baked mark{} waiting. Save writes them all in one pass.",
                if staged == 1 { "" } else { "s" }
            ))
            .size(theme::TYPE_SMALL),
        );
        if ui.button("Clear staged marks").clicked() {
            if let Some(tab) = state.active_tab_mut() {
                tab.clear_staged_marks();
            }
            state.ui.notice = Some("Staged marks cleared. The document is unchanged.".to_string());
        }
    }

    ui.add_space(theme::SPACE_3);
    a11y::describe(ui, "Pages, 1-based; empty means every page");
    let field = egui::Id::new("overlay-pages");
    if ui.memory(|memory| memory.focused()).is_none() {
        ui.memory_mut(|memory| memory.request_focus(field));
    }
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.overlay.pages)
            .id(field)
            .hint_text("1,3-5 or empty for all pages"),
    );

    ui.add_space(theme::SPACE_2);
    let previous = state.ui.overlay.kind;
    egui::ComboBox::from_label("Mark")
        .selected_text(state.ui.overlay.kind.label())
        .show_ui(ui, |ui| {
            for kind in OverlayKind::ALL {
                if ui
                    .selectable_value(&mut state.ui.overlay.kind, kind, kind.label())
                    .clicked()
                    && kind != previous
                {
                    state.ui.overlay.font_size = kind.default_font_size().to_string();
                }
            }
        });

    if state.ui.overlay.kind != OverlayKind::Background {
        ui.add_space(theme::SPACE_2);
        let anchor = state.ui.overlay.anchor.clone();
        egui::ComboBox::from_label("Anchor")
            .selected_text(anchor.replace('-', " "))
            .show_ui(ui, |ui| {
                for candidate in libellus_core::overlay::Anchor::ALL {
                    let text = candidate.as_str();
                    ui.selectable_value(
                        &mut state.ui.overlay.anchor,
                        text.to_string(),
                        text.replace('-', " "),
                    );
                }
            });
    }

    ui.add_space(theme::SPACE_2);
    ui.horizontal(|ui| {
        number(ui, "Opacity %", "overlay-opacity", &mut state.ui.overlay.opacity, 64.0);
        if state.ui.overlay.kind != OverlayKind::Background {
            number(
                ui,
                "Font pt",
                "overlay-font-size",
                &mut state.ui.overlay.font_size,
                56.0,
            );
        }
    });
    ui.add_space(theme::SPACE_2);
    path(ui, "Date", "overlay-date", &mut state.ui.overlay.date, "YYYY-MM-DD");

    ui.add_space(theme::SPACE_3);
    ui.separator();
    ui.add_space(theme::SPACE_2);
    match state.ui.overlay.kind {
        OverlayKind::Text => {
            a11y::describe(ui, "Watermark text");
            ui.add(
                egui::TextEdit::singleline(&mut state.ui.overlay.text)
                    .id(egui::Id::new("overlay-text"))
                    .hint_text("CONFIDENTIAL"),
            );
        }
        OverlayKind::Stamp => {
            let current = state.ui.overlay.stamp_kind.clone();
            egui::ComboBox::from_label("Stamp")
                .selected_text(current.clone())
                .show_ui(ui, |ui| {
                    for kind in ["approved", "draft", "custom"] {
                        ui.selectable_value(&mut state.ui.overlay.stamp_kind, kind.to_string(), kind);
                    }
                });
            if state.ui.overlay.stamp_kind == "custom" {
                path(
                    ui,
                    "Stamp text",
                    "overlay-stamp-text",
                    &mut state.ui.overlay.stamp_text,
                    "Reviewed",
                );
            }
        }
        OverlayKind::Image => {
            path(
                ui,
                "Image file (PNG or JPEG)",
                "overlay-image-path",
                &mut state.ui.overlay.image_path,
                "C:\\Images\\logo.png",
            );
            ui.horizontal(|ui| {
                number(
                    ui,
                    "Width mm",
                    "overlay-image-width",
                    &mut state.ui.overlay.image_width_mm,
                    72.0,
                );
                number(
                    ui,
                    "Height mm",
                    "overlay-image-height",
                    &mut state.ui.overlay.image_height_mm,
                    72.0,
                );
            });
            ui.label(
                egui::RichText::new("Leave a size empty to keep the image's own proportions.")
                    .size(theme::TYPE_SMALL),
            );
        }
        OverlayKind::HeaderFooter => {
            a11y::describe(ui, "Header slots");
            slots(ui, "header", &mut state.ui.overlay.header);
            a11y::describe(ui, "Footer slots");
            slots(ui, "footer", &mut state.ui.overlay.footer);
            ui.horizontal(|ui| {
                number(
                    ui,
                    "Margin mm",
                    "overlay-margin",
                    &mut state.ui.overlay.margin_mm,
                    64.0,
                );
            });
            tokens(ui);
        }
        OverlayKind::Bates => {
            path(
                ui,
                "Prefix",
                "overlay-bates-prefix",
                &mut state.ui.overlay.bates_prefix,
                "ACME-",
            );
            path(
                ui,
                "Suffix",
                "overlay-bates-suffix",
                &mut state.ui.overlay.bates_suffix,
                "-CONF",
            );
            ui.horizontal(|ui| {
                number(
                    ui,
                    "Digits",
                    "overlay-bates-width",
                    &mut state.ui.overlay.bates_width,
                    56.0,
                );
                number(
                    ui,
                    "Next value",
                    "overlay-bates-start",
                    &mut state.ui.overlay.bates_start,
                    72.0,
                );
            });
            ui.label(
                egui::RichText::new("The next value advances after each staged Bates batch.")
                    .size(theme::TYPE_SMALL),
            );
        }
        OverlayKind::PageNumber => {
            path(
                ui,
                "Format",
                "overlay-page-format",
                &mut state.ui.overlay.page_format,
                "{page} / {total}",
            );
            ui.horizontal(|ui| {
                number(
                    ui,
                    "Prefix",
                    "overlay-page-prefix",
                    &mut state.ui.overlay.page_prefix,
                    72.0,
                );
                number(
                    ui,
                    "Suffix",
                    "overlay-page-suffix",
                    &mut state.ui.overlay.page_suffix,
                    72.0,
                );
            });
            ui.horizontal(|ui| {
                number(
                    ui,
                    "Start at",
                    "overlay-page-start",
                    &mut state.ui.overlay.page_start,
                    72.0,
                );
                ui.checkbox(&mut state.ui.overlay.page_skip_first, "Skip first page");
            });
            tokens(ui);
        }
        OverlayKind::Background => {
            path(
                ui,
                "Colour",
                "overlay-background-colour",
                &mut state.ui.overlay.background_colour,
                "#FFF8E1",
            );
            ui.label(
                egui::RichText::new("Leave the colour empty to use a JPEG file instead.")
                    .size(theme::TYPE_SMALL),
            );
            path(
                ui,
                "JPEG file",
                "overlay-background-image",
                &mut state.ui.overlay.background_image,
                "C:\\Images\\paper.jpg",
            );
            ui.label(
                egui::RichText::new(
                    "A background sits behind the page's own content. An opaque rectangle in the source can cover it; this does not remove content.",
                )
                .size(theme::TYPE_SMALL),
            );
        }
        OverlayKind::QuickSign => {
            path(
                ui,
                "Name",
                "overlay-sign-name",
                &mut state.ui.overlay.sign_name,
                "Signed by",
            );
            path(
                ui,
                "Signature image (PNG or JPEG)",
                "overlay-sign-image",
                &mut state.ui.overlay.sign_image,
                "C:\\Images\\signature.png",
            );
            ui.horizontal(|ui| {
                number(
                    ui,
                    "Width mm",
                    "overlay-sign-width",
                    &mut state.ui.overlay.sign_width_mm,
                    64.0,
                );
                number(
                    ui,
                    "Height mm",
                    "overlay-sign-height",
                    &mut state.ui.overlay.sign_height_mm,
                    64.0,
                );
            });
            ui.label(
                egui::RichText::new(
                    "A quick signature is a visible image and caption. It is not a certificate and adds no /Sig field.",
                )
                .size(theme::TYPE_SMALL),
            );
        }
    }

    ui.add_space(theme::SPACE_3);
    ui.label(
        egui::RichText::new(libellus_core::overlay::STAMP_PERMANENCE).size(theme::TYPE_SMALL),
    );

    if let Some(notice) = &state.ui.overlay.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_4);
    if ui.button("Stage mark").clicked() {
        match state.stage_overlay() {
            Ok(count) => {
                state.ui.notice = Some(format!(
                    "{} baked mark{} staged. Save writes them.",
                    count,
                    if count == 1 { "" } else { "s" }
                ));
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(notice) => state.ui.overlay.notice = Some(notice),
        }
    }
}

fn path(ui: &mut egui::Ui, label: &str, id: &str, value: &mut String, hint: &str) {
    a11y::describe(ui, label);
    ui.add(
        egui::TextEdit::singleline(value)
            .id(egui::Id::new(id))
            .hint_text(hint),
    );
}

fn number(ui: &mut egui::Ui, label: &str, id: &str, value: &mut String, width: f32) {
    a11y::describe(ui, label);
    ui.add(
        egui::TextEdit::singleline(value)
            .id(egui::Id::new(id))
            .desired_width(width),
    );
}

fn slots(ui: &mut egui::Ui, edge: &str, values: &mut [String; 3]) {
    ui.horizontal(|ui| {
        for (index, value) in values.iter_mut().enumerate() {
            ui.label(["Left", "Centre", "Right"][index]);
            ui.add(
                egui::TextEdit::singleline(value)
                    .id(egui::Id::new(format!("overlay-{edge}-{index}")))
                    .desired_width(116.0),
            );
        }
    });
}

fn tokens(ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new("Tokens: {page}, {page:03}, {total}, {date}.")
            .size(theme::TYPE_SMALL),
    );
}
