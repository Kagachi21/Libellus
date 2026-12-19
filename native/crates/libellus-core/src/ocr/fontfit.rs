//! FR-108: fit a substitute face to the recognised word boxes.
//!
//! The scan's original typeface cannot be recovered from pixels, so this module
//! does not try. It embeds a user-supplied substitute face through FR-94's
//! subsetter, sizes each word so its advance width matches the recognised box,
//! places the baseline so the face's ascender/descender span is centred on the
//! box, and writes the words into one content stream in render mode 3
//! (`Tr 3`, invisible but extractable). `--show-layer` writes mode 0 instead
//! so a person can see the alignment.
//!
//! The report carries the substitute face's name, the fact that it is a
//! substitute, and the largest edge deviation between a fitted box and the
//! recognised box. A deviation above [`FONT_FIT_TOLERANCE_PT`] is reported as
//! `withinTolerance: false` rather than hidden: a short line of text in a tall
//! box cannot be fitted to both dimensions by one font size.

use lopdf::{Document, ObjectId};
use serde::{Deserialize, Serialize};

use crate::edit::{logical_actual, prepare_line};
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::font_subset::{self, FontFace};
use crate::geom::PdfRect;
use crate::pdf::append::append_to_page;
use crate::pdf::content::ContentBuilder;

use super::RecognisedWord;

/// How close a fitted word box must sit to the recognised box.
pub const FONT_FIT_TOLERANCE_PT: f64 = 1.0;

/// What font reconstruction does not claim.
pub const FONT_FIT_LIMITATION: &str = "The face is a substitute chosen for its metrics, not the scanned typeface, which cannot be recovered from pixels. Word boxes are fitted to the recognised boxes; the substitute face is named in the report.";

/// One page's layer request.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrLayerSpec {
    /// 1-based output page.
    pub page: u32,
    pub words: Vec<RecognisedWord>,
    pub face: FontFace,
    /// False writes render mode 3 (invisible, extractable); true writes mode 0.
    pub show_layer: bool,
}

/// What one layer write did, per page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontFitReport {
    pub page: u32,
    pub words: u32,
    pub substitute_face: String,
    pub base_font: String,
    /// Always true: the face was chosen for its metrics, not recovered.
    pub substitute: bool,
    pub render_mode: u8,
    pub resource: String,
    pub glyphs_embedded: u32,
    pub max_deviation_pt: f64,
    pub within_tolerance: bool,
    pub note: String,
}

struct FittedWord {
    visual: String,
    logical: String,
    rtl: bool,
    size: f64,
    baseline: f64,
}

/// Applies every layer request to the grafted document.
pub fn materialise(
    doc: &mut Document,
    page_ids: &[ObjectId],
    specs: &[OcrLayerSpec],
) -> CoreResult<Vec<FontFitReport>> {
    let mut reports = Vec::with_capacity(specs.len());
    for spec in specs {
        reports.push(fit_and_write(doc, page_ids, spec)?);
    }
    Ok(reports)
}

/// Writes one page's fitted layer and returns what it did.
pub fn fit_and_write(
    doc: &mut Document,
    page_ids: &[ObjectId],
    spec: &OcrLayerSpec,
) -> CoreResult<FontFitReport> {
    let index = spec.page.saturating_sub(1) as usize;
    let page_id = *page_ids.get(index).ok_or_else(|| {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(format!(
                "Page {} was asked to receive an OCR layer, but the document has {} page(s), so nothing was written.",
                spec.page,
                page_ids.len()
            ))
            .with_detail("page_not_found")
    })?;

    if spec.words.is_empty() {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message(format!(
                "Page {} has no recognised words to fit, so no layer was written.",
                spec.page
            ))
            .with_detail("no_recognised_words"));
    }

    // Prepare each word first: the visual string is what is drawn and subset,
    // the logical string is what /ActualText carries for extraction.
    let prepared: Vec<(String, String, bool)> = spec
        .words
        .iter()
        .map(|word| {
            let line = prepare_line(&word.text);
            let logical = if line.rtl {
                logical_actual(&line.logical)
            } else {
                line.logical.clone()
            };
            (line.visual, logical, line.rtl)
        })
        .collect();
    let mut subset_text = String::new();
    for (visual, _, _) in &prepared {
        subset_text.push_str(visual);
    }

    let embedded = font_subset::embed(doc, page_id, spec.page, &spec.face, &subset_text)?;

    let font_bytes = std::fs::read(&spec.face.path).map_err(|_| {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(format!(
                "The face file {} could not be read again for its metrics, so no layer was written.",
                spec.face.path.display()
            ))
            .with_detail("font_file_unreadable")
    })?;
    let metrics = libellus_text::FontMetrics::parse(&font_bytes)
        .map_err(|refusal| font_subset::from_text_refusal(refusal).error())?;
    let ascender = metrics.ascender_ratio();
    let descender = metrics.descender_ratio();

    let mut fitted: Vec<FittedWord> = Vec::with_capacity(spec.words.len());
    let mut max_deviation: f64 = 0.0;

    for (word, (visual, logical, rtl)) in spec.words.iter().zip(prepared.into_iter()) {
        let advance_per_em = advance_per_em(&visual, &embedded);
        let Some((size, baseline, deviation)) =
            fit_box(&word.rect, advance_per_em, ascender, descender)
        else {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "A recognised word on page {} has an empty box or no advance width, so no layer was written.",
                    spec.page
                ))
                .with_detail(format!("word={:?}", word.text)));
        };
        if deviation.is_finite() {
            max_deviation = max_deviation.max(deviation);
        }
        fitted.push(FittedWord {
            visual,
            logical,
            rtl,
            size,
            baseline,
        });
    }

    let render_mode: u8 = if spec.show_layer { 0 } else { 3 };
    let mut builder = ContentBuilder::new();
    builder.save_state();
    builder.begin_text();
    builder.set_render_mode(render_mode);
    for (word, item) in spec.words.iter().zip(fitted.iter()) {
        builder.set_font(&embedded.resource, item.size);
        builder.set_text_matrix(1.0, 0.0, 0.0, 1.0, word.rect.llx, item.baseline);
        let codes: Vec<u16> = item
            .visual
            .chars()
            .filter_map(|ch| embedded.codes.get(&ch).copied())
            .collect();
        if item.rtl {
            builder.begin_actual_text(&item.logical);
            builder.show_codes(&codes);
            builder.end_marked_content();
        } else {
            builder.show_codes(&codes);
        }
    }
    builder.end_text();
    builder.restore_state();
    append_to_page(doc, page_id, builder.as_str().as_bytes())?;

    Ok(FontFitReport {
        page: spec.page,
        words: u32::try_from(fitted.len()).unwrap_or(u32::MAX),
        substitute_face: spec.face.name.clone(),
        base_font: embedded.base_font,
        substitute: true,
        render_mode,
        resource: embedded.resource,
        glyphs_embedded: embedded.glyph_count,
        max_deviation_pt: max_deviation,
        within_tolerance: max_deviation <= FONT_FIT_TOLERANCE_PT,
        note: FONT_FIT_LIMITATION.to_string(),
    })
}

/// The word's advance in ems at size 1, from the widths of the embedded
/// subset — the same numbers written into the `/W` array, so the box a viewer
/// draws and the box this module fits cannot disagree.
fn advance_per_em(visual: &str, embedded: &font_subset::EmbeddedFont) -> f64 {
    let mut total = 0.0;
    for ch in visual.chars() {
        let Some(code) = embedded.codes.get(&ch).copied() else {
            continue;
        };
        let Some(width) = embedded.widths.get(code as usize).copied() else {
            continue;
        };
        total += width as f64 / 1000.0;
    }
    total
}

/// Fits one box: returns `(size, baseline_y, max_edge_deviation_pt)`.
///
/// The size makes the advance width match the box exactly. The baseline puts
/// the face's `[descender, ascender]` span centred on the box's vertical
/// centre, which halves the vertical error when the box's height differs from
/// the face's em span.
fn fit_box(
    rect: &PdfRect,
    advance_per_em: f64,
    ascender: f64,
    descender: f64,
) -> Option<(f64, f64, f64)> {
    if !rect.is_finite() || !rect.is_normalized() {
        return None;
    }
    if advance_per_em <= 0.0 || !advance_per_em.is_finite() {
        return None;
    }
    if !ascender.is_finite() || !descender.is_finite() {
        return None;
    }
    let width = rect.width();
    if width <= 0.0 {
        return None;
    }
    let size = width / advance_per_em;
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let centre = (rect.lly + rect.ury) / 2.0;
    let baseline = centre - (ascender + descender) / 2.0 * size;
    let fitted_bottom = baseline + descender * size;
    let fitted_top = baseline + ascender * size;
    let fitted_right = rect.llx + advance_per_em * size;
    let deviation = (fitted_bottom - rect.lly)
        .abs()
        .max((fitted_top - rect.ury).abs())
        .max((fitted_right - rect.urx).abs());
    Some((size, baseline, deviation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_matching_the_face_em_span_fits_with_no_deviation() {
        // Advance 3 em for the word; size 20 makes 60 pt wide. Height 20 is
        // exactly (0.8 - -0.2) * 20, so all four edges land on the box. The
        // box centre is 210; the em span is centred on it, so the baseline is
        // 210 - (0.8 - 0.2) / 2 * 20 = 204.
        let rect = PdfRect::new(100.0, 200.0, 160.0, 220.0);
        let (size, baseline, deviation) = fit_box(&rect, 3.0, 0.8, -0.2).expect("fits");
        assert!((size - 20.0).abs() < 1e-9, "size {size}");
        assert!((baseline - 204.0).abs() < 1e-9, "baseline {baseline}");
        assert!(deviation < 1e-9, "deviation {deviation}");
    }

    #[test]
    fn a_tall_box_reports_the_vertical_deviation_instead_of_hiding_it() {
        // Width still fixes size at 20 (em span 20), but the box is 26 tall,
        // so each vertical edge is 3 pt away: outside the 1 pt tolerance.
        let rect = PdfRect::new(0.0, 0.0, 60.0, 26.0);
        let (size, _, deviation) = fit_box(&rect, 3.0, 0.8, -0.2).expect("fits");
        assert!((size - 20.0).abs() < 1e-9);
        assert!((deviation - 3.0).abs() < 1e-9, "deviation {deviation}");
        assert!(deviation > FONT_FIT_TOLERANCE_PT);
    }

    #[test]
    fn a_degenerate_box_or_zero_advance_is_refused() {
        let rect = PdfRect::new(0.0, 0.0, 60.0, 10.0);
        assert!(fit_box(&rect, 0.0, 0.8, -0.2).is_none());
        let flat = PdfRect::new(0.0, 0.0, 0.0, 10.0);
        assert!(fit_box(&flat, 3.0, 0.8, -0.2).is_none());
    }
}
