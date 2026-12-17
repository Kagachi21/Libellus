//! Header and footer blocks: three slots per edge, independent of page numbers.
//!
//! A header is left, centre and right slots on the top edge; a footer is the
//! same three on the bottom. Each slot is its own `TextStamp` at its own anchor,
//! rendered through the one watermark path, so the corner a slot lands in is
//! the same arithmetic a watermark uses and cannot drift from it.
//!
//! **Independent of the page-number spec.** A header slot may contain
//! `{page}`, `{total}` or `{date}`, and those tokens resolve against the page's
//! own number and the caller's date. It does not read `NumberSpec`'s `start_at`
//! or `skip_first`: a footer that says `{page} / {total}` is describing the
//! page, not continuing a numbering scheme.
//!
//! **An excluded page produces nothing.** The overlay spec's page selection is
//! checked before this module runs, so a page outside the range has no header
//! operator at all rather than an empty form.

use crate::color::Rgb;
use crate::error::CoreError;

use super::template;
use super::watermark::{self, TextStamp};
use super::{Anchor, PageContext, Placement, RenderedOverlay};

/// Distance from the page edge when a caller has no preference, in millimetres.
pub const DEFAULT_MARGIN_MM: f64 = 12.0;

/// Point size of a header or footer slot when the caller names none.
pub const DEFAULT_FONT_SIZE: f64 = 9.0;

/// The six slots of a header/footer block.
///
/// Index order is left, centre, right for each edge. `None` is a slot with no
/// text; an empty string is treated the same, because a blank stamp is a stamp
/// that draws nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterSpec {
    pub header: [Option<String>; 3],
    pub footer: [Option<String>; 3],
    pub font_size: f64,
    pub colour: Rgb,
    /// Distance inward from the top or bottom edge, in millimetres.
    pub margin_mm: f64,
}

impl Default for HeaderFooterSpec {
    fn default() -> Self {
        Self {
            header: [None, None, None],
            footer: [None, None, None],
            font_size: DEFAULT_FONT_SIZE,
            colour: Rgb::grey(60),
            margin_mm: DEFAULT_MARGIN_MM,
        }
    }
}

impl HeaderFooterSpec {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.header
            .iter()
            .chain(self.footer.iter())
            .all(|slot| slot.as_deref().map(str::trim).unwrap_or("").is_empty())
    }

    /// True when any slot asks for `{date}`, so a caller knows to require one.
    pub fn uses_date(&self) -> bool {
        self.header
            .iter()
            .chain(self.footer.iter())
            .any(|slot| slot.as_deref().map(|text| text.contains("{date}")).unwrap_or(false))
    }
}

/// The anchor a slot sits at: column 0/1/2, row 0 for a header and 2 for a footer.
fn slot_anchor(header: bool, column: usize) -> Anchor {
    match (header, column) {
        (true, 0) => Anchor::TopLeft,
        (true, 1) => Anchor::TopCentre,
        (true, 2) => Anchor::TopRight,
        (false, 0) => Anchor::BottomLeft,
        (false, 1) => Anchor::BottomCentre,
        _ => Anchor::BottomRight,
    }
}

pub(crate) fn render(
    spec: &HeaderFooterSpec,
    opacity: f64,
    context: &PageContext,
) -> Result<Option<RenderedOverlay>, CoreError> {
    if spec.is_empty() {
        return Ok(None);
    }

    let mut content: Vec<u8> = Vec::new();
    let mut needs_alpha = false;
    let mut needs_font = false;
    let mut substitutions = 0usize;

    for (header, slots) in [(true, &spec.header), (false, &spec.footer)] {
        for (column, slot) in slots.iter().enumerate() {
            let Some(template_text) = slot.as_deref() else {
                continue;
            };
            if template_text.trim().is_empty() {
                continue;
            }
            let text = template::format(template_text, context.number, context.total, &context.date)?;
            if text.trim().is_empty() {
                continue;
            }
            let mut placement = Placement::new(slot_anchor(header, column));
            placement.offset_mm = (0.0, spec.margin_mm);
            let stamp = TextStamp {
                text,
                font_size: spec.font_size,
                colour: spec.colour,
                tile: false,
            };
            let rendered = watermark::render_text(&stamp, &placement, opacity, context)?;
            content.extend_from_slice(&rendered.content);
            needs_alpha |= rendered.needs_alpha;
            needs_font |= rendered.needs_font;
            substitutions = substitutions.saturating_add(rendered.substitutions);
        }
    }

    if content.is_empty() {
        return Ok(None);
    }
    Ok(Some(RenderedOverlay {
        content,
        needs_alpha,
        needs_font,
        substitutions,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rotation;

    fn context() -> PageContext {
        PageContext {
            width_pt: 595.0,
            height_pt: 842.0,
            rotation: Rotation::R0,
            number: 2,
            total: 3,
            date: "2026-12-11".to_string(),
        }
    }

    #[test]
    fn an_empty_block_renders_nothing() {
        let spec = HeaderFooterSpec::new();
        assert!(spec.is_empty());
        assert!(render(&spec, 1.0, &context()).expect("rendered").is_none());
    }

    #[test]
    fn each_slot_is_one_text_object_with_its_tokens_resolved() {
        let mut spec = HeaderFooterSpec::new();
        spec.header[0] = Some("Draft".to_string());
        spec.header[2] = Some("Page {page} of {total}".to_string());
        spec.footer[1] = Some("{date}".to_string());
        let rendered = render(&spec, 1.0, &context())
            .expect("rendered")
            .expect("selected");
        let text = String::from_utf8(rendered.content).expect("utf-8");
        assert_eq!(text.matches("BT\n").count(), 3);
        assert!(text.contains("(Draft) Tj"), "{text}");
        assert!(text.contains("(Page 2 of 3) Tj"), "{text}");
        assert!(text.contains("(2026-12-11) Tj"), "{text}");
    }

    #[test]
    fn a_date_slot_is_reported_as_using_the_date() {
        let mut spec = HeaderFooterSpec::new();
        assert!(!spec.uses_date());
        spec.footer[0] = Some("Printed {date}".to_string());
        assert!(spec.uses_date());
    }

    #[test]
    fn a_slot_with_an_unknown_token_is_refused() {
        let mut spec = HeaderFooterSpec::new();
        spec.header[1] = Some("{pgae}".to_string());
        assert!(render(&spec, 1.0, &context()).is_err());
    }
}
