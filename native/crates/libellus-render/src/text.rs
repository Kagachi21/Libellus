//! Per-character text extraction.
//!
//! The `TextProvider` implementation lives here so the adapter never names a
//! pdfium type. Boxes are copied once into unrotated page space, points, y up:
//! pdfium already reports them in that frame (`native/docs/ADR.md` ADR-02), so
//! rotating them here would apply the page's `/Rotate` a second time.

use libellus_core::error::{CoreError, ErrorCode};
use libellus_core::source::SourceKey;
use libellus_core::traits::{TextChar, TextLine, TextProvider};
use pdfium_render::prelude::*;

use crate::adapter::Renderer;
use crate::doc;

impl TextProvider for Renderer {
    fn extract(&self, key: &SourceKey, index: u32) -> Result<Vec<TextLine>, CoreError> {
        let mut cache = self.documents().borrow_mut();
        let document = cache.get(key).ok_or_else(|| {
            CoreError::new(ErrorCode::SourceMissing)
                .with_message("This page's text cannot be read because its document is not open.")
                .with_detail("call Renderer::open_source with the pinned bytes first")
        })?;
        let page = doc::page(document, index)?;
        let text_page = page.text().map_err(|err| {
            CoreError::new(ErrorCode::Internal)
                .with_message("pdfium could not read this page's text.")
                .with_detail(err.to_string())
        })?;

        let mut chars = Vec::new();
        for character in text_page.chars().iter() {
            let box_ = char_box(&character)?;
            chars.push(TextChar {
                ch: character.unicode_char().unwrap_or('\u{fffd}'),
                left: box_.left().value as f64,
                bottom: box_.bottom().value as f64,
                right: box_.right().value as f64,
                top: box_.top().value as f64,
                font_name: Some(character.font_name()),
                font_size_pt: Some(character.unscaled_font_size().value as f64),
            });
        }
        Ok(group_lines(chars))
    }
}

/// The one line that depends on the binding's char-box accessor. Its units are
/// a `[VERIFY]` question recorded in `VERIFY.md`.
fn char_box(character: &PdfPageTextChar<'_>) -> Result<PdfRect, CoreError> {
    character
        .loose_bounds()
        .or_else(|_| character.tight_bounds())
        .map_err(|error| {
            CoreError::new(ErrorCode::Damaged)
                .with_message("pdfium could not measure a glyph on this page.")
                .with_detail(error.to_string())
        })
}

/// Characters arrive in content-stream order, which is not reading order.
/// Bottom edges within one baseline band form a line; the band is a display
/// grouping, not a claim about the document's paragraph structure.
const LINE_TOLERANCE_PT: f64 = 2.0;

fn group_lines(chars: Vec<TextChar>) -> Vec<TextLine> {
    if chars.is_empty() {
        return Vec::new();
    }
    let mut sorted = chars;
    sorted.sort_by(|a, b| {
        b.bottom
            .partial_cmp(&a.bottom)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut lines: Vec<Vec<TextChar>> = Vec::new();
    for character in sorted {
        match lines.last_mut() {
            Some(line)
                if (line[0].bottom - character.bottom).abs() <= LINE_TOLERANCE_PT =>
            {
                line.push(character)
            }
            _ => lines.push(vec![character]),
        }
    }

    lines
        .into_iter()
        .map(|line| {
            let text: String = line.iter().map(|character| character.ch).collect();
            TextLine::new(text, line)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(ch: char, left: f64, bottom: f64) -> TextChar {
        TextChar::new(
            ch,
            left,
            bottom,
            left + 5.0,
            bottom + 10.0,
            Some("Helvetica".to_string()),
            Some(10.0),
        )
    }

    #[test]
    fn characters_on_one_baseline_form_one_line_in_left_to_right_order() {
        let lines = group_lines(vec![
            character('b', 20.0, 700.0),
            character('a', 10.0, 700.4),
            character('c', 5.0, 680.0),
        ]);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "ab");
        assert_eq!(lines[1].text, "c");
        assert_eq!(lines[0].chars.len(), 2);
    }

    #[test]
    fn an_empty_page_produces_no_lines() {
        assert!(group_lines(Vec::new()).is_empty());
    }
}
