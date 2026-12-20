//! Scanner handoff (FR-110).
//!
//! The platform module owns the device list and the one-page capture. This
//! dialog chooses a device and output, then queues one `ImagesToPdf` job. It
//! never constructs `Renderer` and never writes a PDF of its own.

use eframe::egui;
use libellus_core::{SCAN_CLEAN_LIMITATION, SCAN_LIMITATION};

use crate::a11y;
use crate::state::AppState;
use crate::theme;

/// The dialog body: a device, an output name, then one queued job.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    if state.job.is_some() {
        ui.label(
            egui::RichText::new("A job is running. Wait for it to finish before starting another.")
                .size(theme::TYPE_SMALL),
        );
        ui.add_space(theme::SPACE_2);
    }

    let devices = state.ui.scan.devices.clone();
    let selected = if state.ui.scan.device.trim().is_empty() {
        "No scanner selected".to_string()
    } else {
        devices
            .iter()
            .find(|device| device.id == state.ui.scan.device)
            .map(|device| device.name.clone())
            .unwrap_or_else(|| state.ui.scan.device.clone())
    };
    a11y::describe(ui, "Scanner device");
    egui::ComboBox::from_label("Scanner")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            if devices.is_empty() {
                ui.label("No scanner was listed.");
            }
            for device in &devices {
                ui.selectable_value(
                    &mut state.ui.scan.device,
                    device.id.clone(),
                    &device.name,
                );
            }
        });
    if ui.button("Refresh device list").clicked() {
        state.refresh_scanners();
    }

    if devices.is_empty() && state.ui.scan.notice.is_none() {
        ui.add_space(theme::SPACE_2);
        ui.label(
            egui::RichText::new(
                "No scanner was listed. Connect one and refresh, or save a page as PNG and use Import image.",
            )
            .size(theme::TYPE_SMALL),
        );
    }

    ui.add_space(theme::SPACE_2);
    a11y::describe(ui, "Output PDF");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.scan.output)
            .id(egui::Id::new("scan-output"))
            .desired_width(360.0),
    );
    ui.horizontal(|ui| {
        a11y::describe(ui, "DPI");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.scan.dpi)
                .id(egui::Id::new("scan-dpi"))
                .desired_width(64.0),
        );
    });
    ui.checkbox(
        &mut state.ui.scan.keep_both,
        "Keep the original if this output name is taken",
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new("Scan cleanup (applied before the PDF page is written)").strong());
    ui.checkbox(
        &mut state.ui.scan.clean_deskew,
        "Deskew — straighten a tilted page",
    );
    ui.checkbox(
        &mut state.ui.scan.clean_despeckle,
        "Despeckle — remove isolated dark specks",
    );
    ui.checkbox(
        &mut state.ui.scan.clean_sharpen,
        "Sharpen — unsharp mask on edges",
    );
    ui.label(
        egui::RichText::new(SCAN_CLEAN_LIMITATION).size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new(SCAN_LIMITATION).size(theme::TYPE_SMALL));
    if let Some(notice) = &state.ui.scan.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    if ui.button("Queue one scanned page").clicked() {
        match state.queue_scan() {
            Ok(()) => {
                state.ui.scan.notice = None;
                state.ui.notice = Some("One scanned page queued.".to_string());
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(reason) => state.ui.scan.notice = Some(reason),
        }
    }
}
