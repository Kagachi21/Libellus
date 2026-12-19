//! FR-97: replace, crop, rotate, resize or set opacity on one placed image.
//!
//! The dialog lists the image XObjects core's inventory found on the typed
//! page. Choosing a row fills the resource name; every other field is optional
//! and at least one operation is required to stage. Nothing is written here:
//! `Stage image edit` records an `ImageEditSpec` for the next Save.

use eframe::egui;

use crate::a11y;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    if state.active_tab().is_none() {
        ui.label(egui::RichText::new("Open a document first.").size(theme::TYPE_SMALL));
        return;
    }

    ui.label(egui::RichText::new("Page").strong());
    ui.horizontal(|ui| {
        a11y::describe(ui, "Page number");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.image_edit.page)
                .id(egui::Id::new("image-edit-page"))
                .desired_width(60.0),
        );
        if ui.button("Load images").clicked() {
            let _ = state.refresh_image_edit();
        }
    });

    ui.add_space(theme::SPACE_2);
    let count = state.ui.image_edit.images.len();
    ui.label(egui::RichText::new(format!("Images on this page ({count})")).strong());
    if count == 0 {
        ui.label(
            egui::RichText::new("No images are listed. Choose a page and press Load images.")
                .size(theme::TYPE_SMALL),
        );
    }
    let mut choose = None;
    egui::ScrollArea::vertical()
        .id_salt("image-edit-list")
        .max_height(110.0)
        .show(ui, |ui| {
            for (index, item) in state.ui.image_edit.images.iter().enumerate() {
                let selected = state.ui.image_edit.selected == Some(index);
                let label = format!(
                    "{}  ·  {}×{} px  ·  {}  ·  {} bytes",
                    item.name, item.width, item.height, item.filter, item.stored_len
                );
                if ui.selectable_label(selected, label).clicked() {
                    choose = Some(index);
                }
            }
        });
    if let Some(index) = choose {
        state.select_image_edit(index);
    }

    ui.separator();
    ui.label(egui::RichText::new("Resource name").strong());
    a11y::describe(ui, "Image resource name");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.image_edit.name)
            .id(egui::Id::new("image-edit-name"))
            .desired_width(220.0)
            .hint_text("Im0"),
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new("Replace with a PNG or JPEG file").strong());
    a11y::describe(ui, "Replacement image file");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.image_edit.replace_path)
            .id(egui::Id::new("image-edit-replace"))
            .desired_width(400.0)
            .hint_text("C:\\Images\\replacement.png"),
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new("Crop (pixels: left,top,right,bottom, top from top)").strong());
    a11y::describe(ui, "Crop rectangle in image pixels");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.image_edit.crop)
            .id(egui::Id::new("image-edit-crop"))
            .desired_width(220.0)
            .hint_text("0,0,100,100"),
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new("Rotate clockwise (degrees, multiple of 90)").strong());
    ui.horizontal(|ui| {
        let current = state
            .ui
            .image_edit
            .rotate
            .trim()
            .parse::<i32>()
            .unwrap_or(0);
        for degrees in [0, 90, 180, 270] {
            let label = if degrees == 0 {
                "None".to_string()
            } else {
                format!("{degrees}°")
            };
            if ui.selectable_label(current == degrees, label).clicked() {
                state.ui.image_edit.rotate = if degrees == 0 {
                    String::new()
                } else {
                    degrees.to_string()
                };
            }
        }
    });

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new("Resize (points: width,height)").strong());
    a11y::describe(ui, "Displayed width and height in points");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.image_edit.resize)
            .id(egui::Id::new("image-edit-resize"))
            .desired_width(160.0)
            .hint_text("200,120"),
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new("Opacity (percent 0–100)").strong());
    a11y::describe(ui, "Opacity percent");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.image_edit.opacity)
            .id(egui::Id::new("image-edit-opacity"))
            .desired_width(70.0)
            .hint_text("100"),
    );

    ui.add_space(theme::SPACE_2);
    ui.label(
        egui::RichText::new(libellus_core::IMAGE_EDIT_LIMITATION).size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_3);
    ui.horizontal(|ui| {
        if ui.button("Stage image edit").clicked() {
            if let Err(reason) = state.stage_image_edit() {
                state.ui.image_edit.notice = Some(reason);
            }
        }
        let staged = state.staged_image_edit_count();
        if staged > 0 {
            ui.label(
                egui::RichText::new(format!("{staged} staged for Save")).size(theme::TYPE_SMALL),
            );
            if ui.button("Clear staged").clicked() {
                state.clear_staged_image_edits();
                state.ui.image_edit.notice =
                    Some("Staged image edits were cleared.".to_string());
            }
        }
    });

    if let Some(notice) = &state.ui.image_edit.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(
            egui::RichText::new(notice)
                .size(theme::TYPE_SMALL)
                .color(ui.visuals().warn_fg_color),
        );
    }
}
