//! Staging surface for layers, bookmarks, links, fields, redaction and signing.
//!
//! The dialog reads inventories through core and stages writer instructions on
//! `AppState`. It opens no PDF on the render thread, rasterises nothing and
//! writes no file: every staged value reaches disk only through Save and the
//! single write path.

use eframe::egui;

use crate::a11y;
use crate::state::ui::DocumentToolsSection;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let section = state.ui.document_tools.section;
    ui.horizontal_wrapped(|ui| {
        for candidate in DocumentToolsSection::ALL {
            if ui
                .selectable_label(candidate == section, candidate.label())
                .clicked()
            {
                state.ui.document_tools.section = candidate;
                state.ui.document_tools.notice = None;
                let _ = state.refresh_document_tools();
            }
        }
    });
    ui.separator();

    let staged = state.staged_document_edit_count();
    ui.label(
        egui::RichText::new(format!(
            "{staged} change{} staged for the next Save.",
            if staged == 1 { "" } else { "s" }
        ))
        .size(theme::TYPE_SMALL),
    );
    if let Some(notice) = &state.ui.document_tools.notice {
        ui.add_space(theme::SPACE_1);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    egui::ScrollArea::vertical()
        .max_height(360.0)
        .show(ui, |ui| match section {
            DocumentToolsSection::Layers => layers(ui, state),
            DocumentToolsSection::Bookmarks => bookmarks(ui, state),
            DocumentToolsSection::Links => links(ui, state),
            DocumentToolsSection::Fields => fields(ui, state),
            DocumentToolsSection::Redact => redact(ui, state),
            DocumentToolsSection::Sign => sign(ui, state),
        });

    ui.add_space(theme::SPACE_2);
    inventory(ui, state);
}

fn inventory(ui: &mut egui::Ui, state: &mut AppState) {
    let text = state.ui.document_tools.inventory.clone();
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Read from the source").strong());
        if ui.button("Refresh").clicked() {
            if let Err(reason) = state.refresh_document_tools() {
                state.ui.document_tools.notice = Some(reason);
            }
        }
    });
    egui::ScrollArea::vertical()
        .max_height(120.0)
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(theme::TYPE_SMALL).monospace());
        });
}

fn layers(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label("Layer names are matched exactly. Changes edit /D /OFF and each selected page's /Properties; content streams are not rewritten.");
    a11y::describe(ui, "Layer name");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.document_tools.layer_name)
            .id(egui::Id::new("tools-layer-name"))
            .desired_width(260.0),
    );
    ui.checkbox(
        &mut state.ui.document_tools.layer_visible,
        "Show layer (uncheck to hide)",
    );
    a11y::describe(ui, "Pages receiving the property map, all or a page list");
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.document_tools.layer_pages)
            .id(egui::Id::new("tools-layer-pages"))
            .desired_width(260.0),
    );
    if ui.button("Stage layer change").clicked() {
        let visible = state.ui.document_tools.layer_visible;
        if let Err(reason) = state.stage_layer(visible) {
            state.ui.document_tools.notice = Some(reason);
        }
    }
}

fn bookmarks(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label("Titles are matched exactly. A bookmark points at an output page; nesting names an existing title.");
    text_field(ui, "Title", "tools-bookmark-title", &mut state.ui.document_tools.bookmark_title);
    text_field(ui, "Page", "tools-bookmark-page", &mut state.ui.document_tools.bookmark_page);
    text_field(
        ui,
        "Parent title (optional)",
        "tools-bookmark-parent",
        &mut state.ui.document_tools.bookmark_parent,
    );
    ui.horizontal(|ui| {
        if ui.button("Stage bookmark").clicked() {
            if let Err(reason) = state.stage_bookmark_add() {
                state.ui.document_tools.notice = Some(reason);
            }
        }
        if ui.button("Stage removal").clicked() {
            if let Err(reason) = state.stage_bookmark_remove() {
                state.ui.document_tools.notice = Some(reason);
            }
        }
    });
}

fn links(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label("The rectangle is in unrotated page space, in points, with y up.");
    text_field(ui, "Page", "tools-link-page", &mut state.ui.document_tools.link_page);
    rect_fields(ui, "Rectangle", "tools-link-rect", &mut state.ui.document_tools.link_rect);
    a11y::describe(ui, "Link target kind");
    egui::ComboBox::from_id_source("tools-link-kind")
        .selected_text(state.ui.document_tools.link_target_kind.clone())
        .show_ui(ui, |ui| {
            for kind in ["page", "uri"] {
                ui.selectable_value(
                    &mut state.ui.document_tools.link_target_kind,
                    kind.to_string(),
                    kind,
                );
            }
        });
    text_field(ui, "Target", "tools-link-target", &mut state.ui.document_tools.link_target);
    if ui.button("Stage link").clicked() {
        if let Err(reason) = state.stage_link() {
            state.ui.document_tools.notice = Some(reason);
        }
    }
}

fn fields(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label("Fill changes a field that already exists. Add creates a merged field-and-widget annotation on the named output page.");
    text_field(ui, "Field name", "tools-field-name", &mut state.ui.document_tools.field_name);
    text_field(ui, "Value", "tools-field-value", &mut state.ui.document_tools.field_value);
    ui.horizontal(|ui| {
        if ui.button("Stage fill").clicked() {
            if let Err(reason) = state.stage_field_fill() {
                state.ui.document_tools.notice = Some(reason);
            }
        }
        if ui.button("Stage new field").clicked() {
            if let Err(reason) = state.stage_field_add() {
                state.ui.document_tools.notice = Some(reason);
            }
        }
    });
    ui.add_space(theme::SPACE_2);
    ui.label(
        "Radio: the name is the group and the value is this button's option; another radio with the same group name adds a button to it. Pushbutton: the value is the caption and the submit URL is required.",
    );
    a11y::describe(ui, "New field kind");
    egui::ComboBox::from_id_source("tools-field-kind")
        .selected_text(state.ui.document_tools.field_kind.clone())
        .show_ui(ui, |ui| {
            for kind in ["text", "checkbox", "dropdown", "radio", "pushbutton"] {
                ui.selectable_value(
                    &mut state.ui.document_tools.field_kind,
                    kind.to_string(),
                    kind,
                );
            }
        });
    text_field(ui, "New field page", "tools-field-page", &mut state.ui.document_tools.field_page);
    rect_fields(ui, "New field rect", "tools-field-rect", &mut state.ui.document_tools.field_rect);
    ui.checkbox(
        &mut state.ui.document_tools.field_required,
        "Required: refuse the Save while this field has no value",
    );
    text_field(
        ui,
        "Max length (text fields only, optional)",
        "tools-field-maxlen",
        &mut state.ui.document_tools.field_max_length,
    );
    text_field(
        ui,
        "Dropdown options, comma separated",
        "tools-field-options",
        &mut state.ui.document_tools.field_options,
    );
    text_field(
        ui,
        "Submit URL (pushbutton)",
        "tools-field-url",
        &mut state.ui.document_tools.field_submit_url,
    );

    ui.add_space(theme::SPACE_3);
    ui.separator();
    ui.label(egui::RichText::new("Calculations").strong());
    ui.label(format!(
        "Write target=expression using field names, numbers and {} — for example total=A+B or fee=ROUND(A*0.11, 2). The value is computed by Libellus when the file is saved.",
        libellus_core::form::CALC_FUNCTIONS.join(", ")
    ));
    text_field(ui, "Calculation", "tools-calc-notation", &mut state.ui.document_tools.calc_notation);
    ui.horizontal(|ui| {
        if ui.button("Stage calculation").clicked() {
            if let Err(reason) = state.stage_calculation() {
                state.ui.document_tools.notice = Some(reason);
            }
        }
        let staged = state.staged_calculation_count();
        if staged > 0 {
            ui.label(
                egui::RichText::new(format!("{staged} staged for Save")).size(theme::TYPE_SMALL),
            );
            if ui.button("Clear staged calculations").clicked() {
                state.clear_staged_calculations();
                state.ui.document_tools.notice =
                    Some("Staged calculations were cleared.".to_string());
            }
        }
    });
    let notations: Vec<String> = state
        .staged_calculations()
        .iter()
        .map(|calc| calc.notation.clone())
        .collect();
    for notation in notations {
        ui.label(
            egui::RichText::new(format!("· {notation}")).size(theme::TYPE_SMALL).monospace(),
        );
    }
    ui.label(
        egui::RichText::new(libellus_core::CALC_LIMITATION).size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_3);
    ui.separator();
    ui.label(egui::RichText::new("Detect field areas").strong());
    ui.label("Detection reads the page's paragraph model: a label ending with a colon proposes a text box to its right, and a lone square marker proposes a checkbox. Nothing is created until you choose candidates and stage them.");
    ui.horizontal(|ui| {
        if ui.button("Detect fields").clicked() {
            state.detect_form_fields();
        }
        if state.ui.document_tools.detect_loading {
            ui.label(egui::RichText::new("Reading page text…").size(theme::TYPE_SMALL));
        }
    });
    let candidates = state.ui.document_tools.detect_candidates.clone();
    if !candidates.is_empty() {
        let selected = state.ui.document_tools.detect_selected.clone();
        let mut toggles: Vec<u32> = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("tools-field-candidates")
            .max_height(140.0)
            .show(ui, |ui| {
                for candidate in &candidates {
                    let mut checked = selected.contains(&candidate.id);
                    let label = format!(
                        "#{} · page {} · {} · {} · [{:.1}, {:.1}, {:.1}, {:.1}] pt",
                        candidate.id,
                        candidate.page,
                        candidate.proposed_type,
                        candidate.label,
                        candidate.box_.llx,
                        candidate.box_.lly,
                        candidate.box_.urx,
                        candidate.box_.ury
                    );
                    if ui
                        .checkbox(&mut checked, label)
                        .on_hover_text(&candidate.basis)
                        .changed()
                    {
                        toggles.push(candidate.id);
                    }
                }
            });
        for id in toggles {
            state.toggle_detected_field(id);
        }
        ui.horizontal(|ui| {
            if ui.button("Stage selected fields").clicked() {
                if let Err(reason) = state.stage_detected_fields() {
                    state.ui.document_tools.notice = Some(reason);
                }
            }
            let chosen = state.ui.document_tools.detect_selected.len();
            ui.label(
                egui::RichText::new(format!("{chosen} of {} selected", candidates.len()))
                    .size(theme::TYPE_SMALL),
            );
        });
    }
    ui.label(
        egui::RichText::new(libellus_core::FIELD_DETECTION_LIMITATION).size(theme::TYPE_SMALL),
    );
}

fn redact(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label("A redaction removes content and proves it is gone. It is not a black rectangle drawn over live text.");
    text_field(ui, "Page", "tools-redact-page", &mut state.ui.document_tools.redact_page);
    rect_fields(ui, "Rectangle", "tools-redact-rect", &mut state.ui.document_tools.redact_rect);
    ui.checkbox(
        &mut state.ui.document_tools.redact_images,
        "Clear pixels in images instead of removing text glyphs",
    );
    if ui.button("Stage redaction").clicked() {
        if let Err(reason) = state.stage_redaction() {
            state.ui.document_tools.notice = Some(reason);
        }
    }
}

fn sign(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label("A certificate signature reserves one /Sig field and signs the saved bytes. It does not claim the certificate is trusted.");
    ui.horizontal(|ui| {
        let to_file = ui
            .selectable_value(
                &mut state.ui.document_tools.sign_source,
                "file".to_string(),
                "PKCS#12 file",
            )
            .clicked();
        if to_file {
            state.ui.document_tools.notice = None;
        }
        let to_store = ui
            .selectable_value(
                &mut state.ui.document_tools.sign_source,
                "store".to_string(),
                "Windows certificate store",
            )
            .clicked();
        if to_store && state.ui.document_tools.sign_store_certs.is_empty() {
            state.refresh_store_certificates();
        }
    });
    if state.ui.document_tools.sign_source == "store" {
        ui.label("The key stays in the Windows store and is never exported. A key that needs a PIN prompt is refused.");
        if ui.button("Load certificates").clicked() {
            state.refresh_store_certificates();
        }
        let selected = state.ui.document_tools.sign_store_thumbprint.clone();
        let selected_label = state
            .ui
            .document_tools
            .sign_store_certs
            .iter()
            .find(|certificate| certificate.thumbprint == selected)
            .map(|certificate| certificate.label())
            .unwrap_or_else(|| "No certificate selected".to_string());
        a11y::describe(ui, "Certificate from the Windows store");
        egui::ComboBox::from_id_source("tools-sign-store-cert")
            .selected_text(selected_label)
            .width(360.0)
            .show_ui(ui, |ui| {
                let certificates = state.ui.document_tools.sign_store_certs.clone();
                for certificate in certificates {
                    ui.selectable_value(
                        &mut state.ui.document_tools.sign_store_thumbprint,
                        certificate.thumbprint.clone(),
                        certificate.label(),
                    );
                }
            });
        ui.label(
            egui::RichText::new(libellus_certstore::CERTSTORE_LIMITATION)
                .size(theme::TYPE_SMALL),
        );
    } else {
        text_field(ui, "PKCS#12 file", "tools-sign-cert", &mut state.ui.document_tools.sign_cert);
        a11y::describe(ui, "Certificate password");
        ui.add(
            egui::TextEdit::singleline(&mut state.ui.document_tools.sign_password)
                .id(egui::Id::new("tools-sign-password"))
                .password(true)
                .desired_width(260.0),
        );
    }
    text_field(ui, "Page", "tools-sign-page", &mut state.ui.document_tools.sign_page);
    rect_fields(ui, "Signature rect", "tools-sign-rect", &mut state.ui.document_tools.sign_rect);
    text_field(ui, "Field name", "tools-sign-field", &mut state.ui.document_tools.sign_field);
    text_field(ui, "Name (blank uses certificate subject)", "tools-sign-name", &mut state.ui.document_tools.sign_name);
    text_field(ui, "Reason", "tools-sign-reason", &mut state.ui.document_tools.sign_reason);
    text_field(ui, "Location", "tools-sign-location", &mut state.ui.document_tools.sign_location);
    text_field(ui, "Date", "tools-sign-date", &mut state.ui.document_tools.sign_date);
    if ui.button("Stage signature").clicked() {
        if let Err(reason) = state.stage_signature() {
            state.ui.document_tools.notice = Some(reason);
        }
    }
}

fn text_field(ui: &mut egui::Ui, label: &str, id: &str, value: &mut String) {
    a11y::describe(ui, label);
    ui.add(
        egui::TextEdit::singleline(value)
            .id(egui::Id::new(id))
            .desired_width(260.0),
    );
}

fn rect_fields(ui: &mut egui::Ui, label: &str, id: &str, values: &mut [String; 4]) {
    a11y::describe(ui, label);
    ui.horizontal(|ui| {
        for (index, name) in ["llx", "lly", "urx", "ury"].iter().enumerate() {
            ui.label(egui::RichText::new(*name).size(theme::TYPE_SMALL));
            ui.add(
                egui::TextEdit::singleline(&mut values[index])
                    .id(egui::Id::new(format!("{id}-{index}")))
                    .desired_width(64.0),
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_has_a_distinct_label() {
        let labels: Vec<&str> = DocumentToolsSection::ALL
            .iter()
            .map(|section| section.label())
            .collect();
        assert_eq!(labels.len(), 6);
        let mut unique = labels.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), labels.len());
    }
}
