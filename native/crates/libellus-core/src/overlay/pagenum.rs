//! Page numbers and Bates numbering.
//!
//! A page number is a text stamp whose string is computed instead of typed, so
//! this module owns the tokens and delegates every placement and emission detail
//! to `watermark`. That is not a shortcut: a second `BT`/`Tf`/`Tm` sequence would
//! be a second place for a rotation sign to be wrong.
//!
//! **Tokens are refused, not passed through.** `{pgae}` in a format string
//! produces an error naming the token, because the alternative is a page footer
//! that reads `{pgae} 3 of 40` on every page of a document someone is about to
//! send to a client.
//!
//! **Bates numbering is the same engine** with a different format string
//! (`ACME-{page:6}`), which is why it is not a separate feature: a legal exhibit
//! stamp and a page footer differ in what they say, not in how they are placed.

use crate::color::Rgb;
use crate::error::CoreError;

use super::watermark::{self, TextStamp};
use super::{PageContext, Placement, RenderedOverlay};

/// Point size of a page number when the caller names none.
pub const DEFAULT_FONT_SIZE: f64 = 10.0;

/// How a page number reads.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberSpec {
    /// Tokens: `{page}`, `{page:03}`, `{total}`, `{date}`.
    pub format: String,
    pub prefix: String,
    pub suffix: String,
    /// The number printed on the first page of the range.
    pub start_at: u32,
    /// Leave the first page of the document unnumbered, which is what a title
    /// page wants and what a reader expects.
    pub skip_first: bool,
    pub font_size: f64,
    pub colour: Rgb,
}

impl NumberSpec {
    pub fn new(format: impl Into<String>) -> Self {
        Self {
            format: format.into(),
            prefix: String::new(),
            suffix: String::new(),
            start_at: 1,
            skip_first: false,
            font_size: DEFAULT_FONT_SIZE,
            colour: Rgb::grey(60),
        }
    }
}

impl Default for NumberSpec {
    fn default() -> Self {
        Self::new("{page} / {total}")
    }
}

/// The string this page's number reads as.
pub fn format_page_number(spec: &NumberSpec, context: &PageContext) -> Result<String, CoreError> {
    let printed = spec.start_at.saturating_add(context.number.saturating_sub(1));
    let body = super::template::format(&spec.format, printed, context.total, &context.date)?;
    Ok(format!("{}{}{}", spec.prefix, body, spec.suffix))
}

/// Renders the number for one page, or `None` when this page is skipped.
pub(crate) fn render(
    spec: &NumberSpec,
    placement: &Placement,
    opacity: f64,
    context: &PageContext,
) -> Result<Option<RenderedOverlay>, CoreError> {
    if spec.skip_first && context.number == 1 {
        return Ok(None);
    }
    let text = format_page_number(spec, context)?;
    let stamp = TextStamp {
        text,
        font_size: spec.font_size,
        colour: spec.colour,
        tile: false,
    };
    watermark::render_text(&stamp, placement, opacity, context).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::geom::Rotation;
    use crate::overlay::Anchor;

    fn context(number: u32) -> PageContext {
        PageContext {
            width_pt: 595.0,
            height_pt: 842.0,
            rotation: Rotation::R0,
            number,
            total: 10,
            date: "11 December 2026".to_string(),
        }
    }

    #[test]
    fn the_default_format_reads_page_of_total() {
        let spec = NumberSpec::default();
        assert_eq!(format_page_number(&spec, &context(3)).expect("formatted"), "3 / 10");
    }

    #[test]
    fn a_start_value_offsets_the_printed_number() {
        let mut spec = NumberSpec::default();
        spec.start_at = 5;
        assert_eq!(format_page_number(&spec, &context(1)).expect("formatted"), "5 / 10");
        assert_eq!(format_page_number(&spec, &context(3)).expect("formatted"), "7 / 10");
    }

    #[test]
    fn a_width_suffix_zero_pads_the_number() {
        let spec = NumberSpec::new("ACME-{page:6}");
        assert_eq!(
            format_page_number(&spec, &context(2)).expect("formatted"),
            "ACME-000002"
        );
    }

    #[test]
    fn the_date_token_comes_from_the_context_and_not_from_a_clock() {
        let spec = NumberSpec::new("Page {page} of {total} — {date}");
        assert_eq!(
            format_page_number(&spec, &context(1)).expect("formatted"),
            "Page 1 of 10 — 11 December 2026"
        );
    }

    #[test]
    fn a_prefix_and_suffix_wrap_the_whole_body() {
        let mut spec = NumberSpec::new("{page}");
        spec.prefix = "[".to_string();
        spec.suffix = "]".to_string();
        assert_eq!(format_page_number(&spec, &context(4)).expect("formatted"), "[4]");
    }

    #[test]
    fn an_unknown_token_is_refused_and_named() {
        let spec = NumberSpec::new("{pgae} / {total}");
        let error = format_page_number(&spec, &context(1)).err().expect("refused");
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert!(error.message.contains("{pgae}"), "{}", error.message);
    }

    #[test]
    fn an_unterminated_token_is_refused() {
        let spec = NumberSpec::new("{page");
        assert!(format_page_number(&spec, &context(1)).is_err());
    }

    #[test]
    fn a_width_of_zero_is_refused_rather_than_ignored() {
        let spec = NumberSpec::new("{page:0}");
        assert!(format_page_number(&spec, &context(1)).is_err());
    }

    #[test]
    fn the_first_page_is_skipped_when_asked() {
        let mut spec = NumberSpec::default();
        spec.skip_first = true;
        let placement = Placement::new(Anchor::BottomCentre);
        assert!(render(&spec, &placement, 1.0, &context(1)).expect("rendered").is_none());
        assert!(render(&spec, &placement, 1.0, &context(2)).expect("rendered").is_some());
    }

    #[test]
    fn a_rendered_number_is_a_text_object_at_the_anchor() {
        let spec = NumberSpec::default();
        let rendered = render(&spec, &Placement::new(Anchor::BottomCentre), 1.0, &context(1))
            .expect("rendered")
            .expect("not skipped");
        let text = String::from_utf8(rendered.content).expect("utf-8");
        assert!(text.contains("(1 / 10) Tj"));
        assert!(!rendered.needs_alpha);
    }
}
