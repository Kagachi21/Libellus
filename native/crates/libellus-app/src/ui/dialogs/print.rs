//! Print imposition dialog (FR-87).
//!
//! The dialog never drives a printer. It builds one `PrintJob` from the shared
//! core enums and queues a save whose `Materialisation.print` imposes the sheets
//! inside the single write path. The sentence in the dialog says where the OS
//! handoff begins, so the button cannot be mistaken for a Print command.

use eframe::egui;

use libellus_core::print::{Marks, Orientation, SheetSize};

use crate::a11y;
use crate::state::AppState;
use crate::theme;

/// The sentence that keeps the handoff honest.
pub const PRINT_HANDOFF: &str =
    "Libellus writes a print-ready PDF. The operating system's print dialog sends it to a printer.";

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let form = &mut state.ui.print;

    egui::ComboBox::from_label("Sheet size")
        .selected_text(form.sheet.to_uppercase())
        .show_ui(ui, |ui| {
            for value in SheetSize::ALL {
                ui.selectable_value(&mut form.sheet, value.as_str().to_string(), value.as_str().to_uppercase());
            }
        });

    egui::ComboBox::from_label("Orientation")
        .selected_text(form.orientation.clone())
        .show_ui(ui, |ui| {
            for value in Orientation::ALL {
                let label = match value {
                    Orientation::Portrait => "Portrait",
                    Orientation::Landscape => "Landscape",
                };
                ui.selectable_value(&mut form.orientation, label.to_ascii_lowercase(), label);
            }
        });

    ui.horizontal(|ui| {
        a11y::describe(ui, "Pages per sheet");
        ui.add(
            egui::TextEdit::singleline(&mut form.nup)
                .id(egui::Id::new("print-nup"))
                .desired_width(72.0)
                .hint_text("2x2"),
        );
        ui.label(egui::RichText::new("columns x rows, up to 4x4").size(theme::TYPE_SMALL));
    });

    ui.checkbox(&mut form.booklet, "Booklet order (two pages per landscape sheet)");

    egui::ComboBox::from_label("Marks")
        .selected_text(mark_label(&form.marks))
        .show_ui(ui, |ui| {
            for value in Marks::ALL {
                ui.selectable_value(&mut form.marks, value.as_str().to_string(), mark_label(value.as_str()));
            }
        });

    a11y::describe(ui, "Pages");
    ui.add(
        egui::TextEdit::singleline(&mut form.pages)
            .id(egui::Id::new("print-pages"))
            .desired_width(360.0)
            .hint_text("Blank prints every page; 1,3-5 prints a range"),
    );

    a11y::describe(ui, "Output PDF");
    ui.add(
        egui::TextEdit::singleline(&mut form.output)
            .id(egui::Id::new("print-output"))
            .desired_width(360.0),
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(PRINT_HANDOFF).size(theme::TYPE_SMALL));
    if let Some(notice) = &form.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    // Preview: the imposition plan the current form describes. Built from the
    // same job the write would queue, so it cannot show a different job.
    ui.add_space(theme::SPACE_3);
    ui.label(egui::RichText::new("Pratinjau").strong());
    let sheet_name = state.ui.print.sheet.to_uppercase();
    let orientation_name = state.ui.print.orientation.clone();
    match state.print_plan() {
        Err(reason) => {
            ui.label(
                egui::RichText::new(format!("Pratinjau belum bisa dibuat: {reason}"))
                    .size(theme::TYPE_SMALL),
            );
        }
        Ok(plan) => {
            ui.label(
                egui::RichText::new(format!(
                    "{} halaman → {} lembar {} {}",
                    plan.selected_pages,
                    plan.sheets.len(),
                    sheet_name,
                    orientation_name
                ))
                .size(theme::TYPE_SMALL),
            );
            ui.add_space(6.0);
            let dark = ui.visuals().dark_mode;
            egui::ScrollArea::vertical()
                .id_salt("print-preview-scroll")
                .max_height(230.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for sheet in plan.sheets.iter().take(24) {
                            draw_sheet(ui, sheet, dark);
                            ui.add_space(6.0);
                        }
                        if plan.sheets.len() > 24 {
                            ui.label(
                                egui::RichText::new(format!(
                                    "… dan {} lembar lagi",
                                    plan.sheets.len() - 24
                                ))
                                .size(theme::TYPE_SMALL),
                            );
                        }
                    });
                });
            ui.label(
                egui::RichText::new(
                    "Pratinjau tidak menulis file. Tekan Write print-ready PDF untuk menulisnya.",
                )
                .size(theme::TYPE_SMALL),
            );
        }
    }

    ui.add_space(theme::SPACE_3);
    if ui.button("Write print-ready PDF").clicked() {
        match state.queue_print() {
            Ok(()) => {
                state.ui.print.notice = None;
                state.ui.notice = Some("Print-ready PDF queued.".to_string());
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(reason) => {
                state.ui.print.notice = Some(reason);
            }
        }
    }
}

/// Paints one preview sheet: its grid and the page number in each slot. An
/// empty slot is drawn as a dash, which is how a booklet's blank half-sheet
/// reads.
fn draw_sheet(ui: &mut egui::Ui, sheet: &libellus_core::print::SheetPlan, dark: bool) {
    let p = theme::palette(dark);
    let width = 150.0_f32.min(ui.available_width()).max(80.0);
    let aspect = (sheet.height_pt / sheet.width_pt) as f32;
    let height = (width * aspect).clamp(60.0, 260.0);
    ui.vertical(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, p.surface_2);
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        let inner = rect.shrink(5.0);
        let columns = sheet.columns.max(1);
        let rows = sheet.rows.max(1);
        let cell_w = inner.width() / columns as f32;
        let cell_h = inner.height() / rows as f32;
        for row in 0..rows {
            for column in 0..columns {
                let min = egui::pos2(
                    inner.left() + column as f32 * cell_w,
                    inner.top() + row as f32 * cell_h,
                );
                let cell =
                    egui::Rect::from_min_size(min, egui::vec2(cell_w, cell_h)).shrink(1.5);
                painter.rect_filled(cell, 2.0, p.surface);
                painter.rect_stroke(
                    cell,
                    2.0,
                    egui::Stroke::new(1.0, p.line),
                    egui::StrokeKind::Inside,
                );
                let slot = sheet
                    .slots
                    .iter()
                    .find(|slot| slot.column == column && slot.row == row);
                match slot {
                    Some(slot) => {
                        painter.text(
                            cell.center(),
                            egui::Align2::CENTER_CENTER,
                            slot.page.to_string(),
                            egui::FontId::proportional(12.0),
                            p.text,
                        );
                    }
                    None => {
                        painter.text(
                            cell.center(),
                            egui::Align2::CENTER_CENTER,
                            "–",
                            egui::FontId::proportional(12.0),
                            p.text_faint,
                        );
                    }
                }
            }
        }
        ui.label(
            egui::RichText::new(format!("Lembar {}", sheet.number))
                .size(11.0)
                .color(p.text_muted),
        );
    });
}

fn mark_label(value: &str) -> String {
    mark_label_for(Marks::parse(value))
}

fn mark_label_for(value: Option<Marks>) -> String {
    match value {
        Some(Marks::Crop) => "Crop marks".to_string(),
        Some(Marks::None) | None => "No marks".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handoff_sentence_names_the_operating_system_dialog() {
        assert!(PRINT_HANDOFF.contains("operating system's print dialog"));
    }

    #[test]
    fn a_mark_label_never_claims_marks_that_were_not_chosen() {
        assert_eq!(mark_label("crop"), "Crop marks");
        assert_eq!(mark_label("none"), "No marks");
        assert_eq!(mark_label("other"), "No marks");
    }
}
