//! Crop margins staged for the next save.
//!
//! The dialog collects margins, not absolute coordinates. A PDF media box does
//! not have to start at `(0, 0)`, so absolute numbers typed from a viewer would
//! be a guess about the page's origin. `CropRequest::Margins` is resolved by the
//! write path against the page it will actually change.
//!
//! Nothing is written here. Staging a crop and saving are two steps so one Save
//! can carry a crop with every other pending edit in one atomic write.

use std::collections::BTreeSet;

use eframe::egui;
use libellus_core::crop::CropRequest;

use crate::a11y;
use crate::format;
use crate::state::AppState;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    let staged = state.staged_crop_count();
    if staged == 0 {
        ui.label(
            egui::RichText::new("No crop is waiting. Stage one here, then use Save to write it.")
                .size(theme::TYPE_SMALL),
        );
    } else {
        ui.label(
            egui::RichText::new(format!(
                "{} has a staged crop. Save writes it; Close leaves the document unchanged.",
                format::page_count(staged as u32)
            ))
            .size(theme::TYPE_SMALL),
        );
        if ui.button("Clear staged crops").clicked() {
            state.clear_crop();
            state.ui.notice = Some("Staged crops cleared. The document is unchanged.".to_string());
        }
    }
    ui.add_space(theme::SPACE_4);

    a11y::describe(ui, "Pages, 1-based");
    let field = egui::Id::new("crop-pages");
    if ui.memory(|memory| memory.focused()).is_none() {
        ui.memory_mut(|memory| memory.request_focus(field));
    }
    ui.add(
        egui::TextEdit::singleline(&mut state.ui.crop_pages)
            .id(field)
            .hint_text("1,3-5 or leave empty for all pages"),
    );
    ui.label(
        egui::RichText::new("Ranges are inclusive. Empty means every page in the document.")
            .size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_3);
    ui.checkbox(&mut state.ui.crop_reset, "Reset crop on these pages");
    if state.ui.crop_reset {
        ui.label(
            egui::RichText::new("Reset writes a CropBox equal to the MediaBox. No margin is needed.")
                .size(theme::TYPE_SMALL),
        );
    } else {
        a11y::describe(ui, "Margins in PDF points, from each edge");
        ui.horizontal(|ui| {
            for (label, value, id) in [
                ("L", &mut state.ui.crop_left, "crop-left"),
                ("T", &mut state.ui.crop_top, "crop-top"),
                ("R", &mut state.ui.crop_right, "crop-right"),
                ("B", &mut state.ui.crop_bottom, "crop-bottom"),
            ] {
                ui.label(label);
                ui.add(
                    egui::TextEdit::singleline(value)
                        .id(egui::Id::new(id))
                        .desired_width(56.0)
                        .hint_text("0"),
                );
            }
        });
        ui.label(
            egui::RichText::new(
                "A crop changes what a reader shows. Cropped content stays in the file; it is not redaction.",
            )
            .size(theme::TYPE_SMALL),
        );
    }

    if let Some(notice) = &state.ui.crop_notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_4);
    if ui.button("Stage crop").clicked() {
        let outcome = match state.active_tab() {
            Some(tab) => {
            let page_count = tab.model().page_count() as u32;
            let pages = parse_pages(&state.ui.crop_pages, page_count);
            let request = if state.ui.crop_reset {
                Ok(CropRequest::WholePage)
            } else {
                margin("Left", &state.ui.crop_left).and_then(|left| {
                    margin("Top", &state.ui.crop_top).and_then(|top| {
                        margin("Right", &state.ui.crop_right).and_then(|right| {
                            margin("Bottom", &state.ui.crop_bottom).map(|bottom| {
                                CropRequest::Margins {
                                    left,
                                    top,
                                    right,
                                    bottom,
                                }
                            })
                        })
                    })
                })
            };
            pages.and_then(|pages| request.map(|request| (pages, request)))
            }
            None => Err("Open a document first.".to_string()),
        };

        match outcome {
            Ok((pages, request)) => {
                let count = pages.len();
                state.stage_crop(&pages, request);
                state.ui.notice = Some(format!(
                    "{} staged. Save writes the crop.",
                    format::page_count(count as u32)
                ));
                if let Some(focus) = state.ui.close_modal() {
                    ui.ctx().memory_mut(|memory| memory.request_focus(focus));
                }
            }
            Err(notice) => state.ui.crop_notice = Some(notice),
        }
    }
}

/// Parses a 1-based page list into 0-based output page indices.
///
/// The Markup dialog uses the same grammar, so one page list means one thing in
/// both places.
pub(crate) fn parse_pages(text: &str, page_count: u32) -> Result<Vec<u32>, String> {
    if text.trim().is_empty() {
        return Ok((0..page_count).collect());
    }

    let mut pages = BTreeSet::new();
    for part in text.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.split_once('-') {
            Some((first, last)) => {
                let first = parse_page(first, page_count)?;
                let last = parse_page(last, page_count)?;
                if first > last {
                    return Err(format!("{part} runs backwards."));
                }
                for page in first..=last {
                    pages.insert(page);
                }
            }
            None => {
                pages.insert(parse_page(part, page_count)?);
            }
        }
    }

    if pages.is_empty() {
        return Err("Type at least one page, or leave the field empty for all pages.".to_string());
    }
    Ok(pages.into_iter().collect())
}

fn parse_page(token: &str, page_count: u32) -> Result<u32, String> {
    let one_based = token.trim().parse::<u32>().map_err(|_| {
        format!("{token} is not a page number. Use a number or a range such as 3-5.")
    })?;
    if one_based == 0 || one_based > page_count {
        return Err(format!(
            "Page {one_based} is outside this document, which has {} pages.",
            format::page_count(page_count)
        ));
    }
    Ok(one_based - 1)
}

fn margin(name: &str, text: &str) -> Result<f64, String> {
    let value = text
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("{name} margin must be a number of points."))?;
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{name} margin must be zero or a positive number."));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_page_list_means_every_page() {
        assert_eq!(parse_pages("", 3).expect("all pages"), vec![0, 1, 2]);
        assert_eq!(parse_pages("  ", 2).expect("all pages"), vec![0, 1]);
    }

    #[test]
    fn page_ranges_are_inclusive_and_deduplicated() {
        assert_eq!(
            parse_pages("1,3-5,4", 6).expect("pages"),
            vec![0, 2, 3, 4]
        );
    }

    #[test]
    fn bad_page_lists_name_the_problem() {
        assert!(parse_pages("0", 5).unwrap_err().contains("outside"));
        assert!(parse_pages("6", 5).unwrap_err().contains("outside"));
        assert!(parse_pages("4-2", 5).unwrap_err().contains("backwards"));
        assert!(parse_pages("x", 5).unwrap_err().contains("not a page number"));
    }

    #[test]
    fn margins_must_be_finite_and_not_negative() {
        assert_eq!(margin("Left", "12.5").expect("margin"), 12.5);
        assert_eq!(margin("Left", " 0 ").expect("zero"), 0.0);
        assert!(margin("Left", "-1").is_err());
        assert!(margin("Left", "NaN").is_err());
    }
}
