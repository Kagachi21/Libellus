//! FR-99: remove text from a region, then prove it is gone.
//!
//! A black rectangle over live text is not redaction. The glyphs are still in
//! the file and still extractable, and the person who asked for the redaction
//! believes they are gone. This module therefore removes the glyph-showing
//! operators first, re-reads the bytes it produced, and only then paints the
//! opaque rectangle. A removal it cannot prove refuses the whole write.
//!
//! Operator removal lives in `edit::stream`; this file owns the region, the
//! proof, and the paint. There is no second tokenizer here.

use lopdf::{Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

use crate::edit::stream;
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::pdf::append::append_to_page;
use crate::pdf::content::ContentBuilder;
use crate::pdf::inherit;
use crate::pdf::objects;
use crate::source::SourceKey;
use crate::traits::{TextLine, TextProvider};
use crate::Refusal;

/// What this operation does and does not remove.
///
/// A dialog and a CLI report both print this sentence rather than each writing
/// its own claim about pixels. FR-100 is the requirement for image pixels; a
/// text-only claim here must not quietly promise it.
pub const REDACTION_LIMITATION: &str =
    "Redaction removes text glyphs and paints over the region. It does not remove pixels inside an image.";

/// One region to redact on one page. `page` is 1-based at the boundary.
///
/// `rect` is the region the writer scans for glyph origins. The CLI widens the
/// caller's rectangle to cover the boxes of every glyph it found, so a glyph
/// whose pen origin sits on the edge is not skipped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RedactionSpec {
    pub page: u32,
    pub rect: PdfRect,
}

/// What the write path actually did, filled by the write path itself.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactionReport {
    pub page: u32,
    pub rect: PdfRect,
    pub removed_operators: u32,
}

/// One glyph that re-extraction still found in a redacted region.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Survivor {
    pub page: u32,
    pub ch: char,
    pub box_: PdfRect,
}

/// A condition specific to redaction. Text-layout conditions come from
/// [`Refusal`] so both features refuse the same page in the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedactionRefusal {
    InvalidRect,
    PageNotFound,
    NoText,
    UnreadableContent,
    RemainingText { count: u32 },
}

impl RedactionRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            RedactionRefusal::InvalidRect => "invalid_rect",
            RedactionRefusal::PageNotFound => "page_not_found",
            RedactionRefusal::NoText => "no_text_in_rect",
            RedactionRefusal::UnreadableContent => "unreadable_content",
            RedactionRefusal::RemainingText { .. } => "remaining_text",
        }
    }

    pub fn message(&self) -> String {
        match self {
            RedactionRefusal::InvalidRect => {
                "The redaction rectangle is empty or not in page order.".to_string()
            }
            RedactionRefusal::PageNotFound => {
                "The requested page is not in this document.".to_string()
            }
            RedactionRefusal::NoText => {
                "No text was found in this region, so nothing was redacted.".to_string()
            }
            RedactionRefusal::UnreadableContent => {
                "A content stream uses an encoding this build cannot decode, so the region was not redacted."
                    .to_string()
            }
            RedactionRefusal::RemainingText { count } => format!(
                "Re-reading the edited stream still found {count} glyph operator(s) in the region, so nothing was written."
            ),
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

/// Removes the glyphs in every region and paints the region opaque.
///
/// All regions refuse or all apply. A caller never receives a file with one
/// redaction applied and another silently skipped: that is indistinguishable
/// from a redaction the user believed they had asked for.
pub fn materialise(
    doc: &mut Document,
    page_ids: &[ObjectId],
    specs: &[RedactionSpec],
) -> CoreResult<Vec<RedactionReport>> {
    let mut reports = Vec::with_capacity(specs.len());

    for spec in specs {
        validate(spec.rect)?;
        let index = spec.page.saturating_sub(1) as usize;
        let page_id = *page_ids
            .get(index)
            .ok_or_else(|| RedactionRefusal::PageNotFound.error())?;

        let rotate = inherit::resolve(doc, page_id).rotate;
        if rotate != 0 {
            return Err(Refusal::RotatedPage { rotate }.error());
        }

        let entries = crate::edit::normalise_contents(doc, page_id)?;
        let mut replacements: Vec<Option<ObjectId>> = vec![None; entries.len()];
        let mut removed = 0u32;

        for (position, stream_id) in entries.iter().enumerate() {
            let (bytes, dict, decoded) = {
                let reference = objects::ref_of(*stream_id);
                let Some(stream) = objects::as_stream(doc, &reference) else {
                    return Err(RedactionRefusal::UnreadableContent.error());
                };
                let (content, decoded) = objects::stream_content(stream);
                (content.into_owned(), stream.dict.clone(), decoded)
            };
            if !decoded {
                return Err(RedactionRefusal::UnreadableContent.error());
            }

            let edited = stream::remove_block_text(&bytes, spec.rect)?;
            removed = removed.saturating_add(edited.removed_operators);
            if edited.removed_operators == 0 {
                continue;
            }

            let remaining = stream::remaining_in_rect(&edited.bytes, spec.rect)?;
            if remaining != 0 {
                return Err(RedactionRefusal::RemainingText { count: remaining }.error());
            }

            let new_id = objects::add_object(
                doc,
                Object::Stream(objects::decoded_stream(&dict, edited.bytes)),
            );
            replacements[position] = Some(new_id);
        }

        if removed == 0 {
            return Err(RedactionRefusal::NoText.error());
        }
        crate::edit::replace_contents(doc, page_id, &entries, &replacements)?;

        let mut paint = ContentBuilder::new();
        paint.save_state();
        paint.set_fill_colour(0.0, 0.0, 0.0);
        paint.fill_rect(spec.rect);
        paint.restore_state();
        append_to_page(doc, page_id, paint.as_str().as_bytes())?;

        reports.push(RedactionReport {
            page: spec.page,
            rect: spec.rect,
            removed_operators: removed,
        });
    }

    Ok(reports)
}

/// Re-extracts one page and lists glyphs whose boxes still enter `rect`.
///
/// This is the repeatable proof a user can run later on a saved file. It uses
/// the one `TextProvider` seam, so it sees what the text command sees rather
/// than trusting a count written into the PDF.
pub fn verify(
    provider: &dyn TextProvider,
    key: &SourceKey,
    page: u32,
    rect: PdfRect,
) -> CoreResult<Vec<Survivor>> {
    let mut survivors = Vec::new();
    for line in provider.extract(key, page.saturating_sub(1))? {
        for ch in line.chars {
            if box_intersects(rect, ch.left, ch.bottom, ch.right, ch.top) {
                survivors.push(Survivor {
                    page,
                    ch: ch.ch,
                    box_: PdfRect::new(ch.left, ch.bottom, ch.right, ch.top),
                });
            }
        }
    }
    Ok(survivors)
}

/// The smallest box covering every glyph whose ink enters `rect`.
///
/// `None` means the page has no text in the region. The apply command uses this
/// as the writer's region: a glyph's pen origin lies inside its own box, so
/// every glyph the verifier will check is one the remover will see.
pub fn covering_rect(rect: PdfRect, lines: &[TextLine]) -> Option<PdfRect> {
    let mut found: Option<PdfRect> = None;
    for line in lines {
        for ch in &line.chars {
            if !box_intersects(rect, ch.left, ch.bottom, ch.right, ch.top) {
                continue;
            }
            let box_ = PdfRect::new(ch.left, ch.bottom, ch.right, ch.top);
            found = Some(match found {
                None => box_,
                Some(previous) => PdfRect::new(
                    previous.llx.min(box_.llx),
                    previous.lly.min(box_.lly),
                    previous.urx.max(box_.urx),
                    previous.ury.max(box_.ury),
                ),
            });
        }
    }
    found
}

/// True when a glyph box and a region share any area.
///
/// One definition, used by both the region selector and the verifier. Using
/// "any area" rather than "origin inside" is what stops a glyph that crosses
/// the edge from being reported as clean while still being readable.
pub fn box_intersects(rect: PdfRect, left: f64, bottom: f64, right: f64, top: f64) -> bool {
    left < rect.urx && right > rect.llx && bottom < rect.ury && top > rect.lly
}

fn validate(rect: PdfRect) -> CoreResult<()> {
    if !rect.is_finite() || !rect.is_normalized() || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return Err(RedactionRefusal::InvalidRect.error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traits::TextChar;

    #[test]
    fn a_glyph_crossing_the_edge_counts_as_inside() {
        let rect = PdfRect::new(10.0, 10.0, 20.0, 20.0);
        assert!(box_intersects(rect, 19.0, 15.0, 25.0, 17.0));
        assert!(!box_intersects(rect, 21.0, 15.0, 25.0, 17.0));
    }

    #[test]
    fn the_covering_box_grows_to_include_every_hit() {
        let rect = PdfRect::new(10.0, 10.0, 20.0, 20.0);
        let lines = vec![TextLine::new(
            "ab",
            vec![
                TextChar::new('a', 9.0, 11.0, 12.0, 19.0, None, None),
                TextChar::new('b', 15.0, 11.0, 18.0, 19.0, None, None),
                TextChar::new('c', 40.0, 11.0, 43.0, 19.0, None, None),
            ],
        )];
        assert_eq!(
            covering_rect(rect, &lines),
            Some(PdfRect::new(9.0, 11.0, 18.0, 19.0))
        );
    }

    #[test]
    fn an_empty_or_inverted_rectangle_is_refused() {
        assert_eq!(
            validate(PdfRect::new(5.0, 5.0, 5.0, 20.0))
                .expect_err("a refusal")
                .detail
                .as_deref(),
            Some(RedactionRefusal::InvalidRect.code())
        );
    }
}
