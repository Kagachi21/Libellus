//! FR-15…FR-19 and FR-107/FR-108: recognition, language suggestion and font
//! reconstruction.
//!
//! Language detection and font reconstruction work from *recognised words* —
//! text with a box on the page. Where those words came from is deliberately not
//! their business: [`engine::OcrEngine`] sits behind the same seam as the
//! renderer, and [`text_layer`] turns its lines into the boxes those two
//! features consume. That keeps the page loop, the detector and the font fitter
//! testable without a model pack and without a window.
//!
//! **Language detection is a suggestion, never a verdict.** It reports the
//! script counts and the words or characters that led to the suggestion, and a
//! page whose evidence points two ways is reported `ambiguous` rather than
//! guessed. The pack actually used is resolved separately and reported per
//! page, so a suggestion can never silently become the pack that ran.
//!
//! **Font reconstruction is a claim about alignment, not about the typeface.**
//! The scan's original face cannot be recovered from pixels. `fontfit` fits a
//! substitute face's metrics to each recognised box and says in its report
//! that the face is a substitute.

pub mod detect;
pub mod engine;
pub mod fontfit;
pub mod pack;
pub mod text_layer;

pub use detect::{detect, LanguageScore, LanguageSuggestion, ScriptCount, DETECT_LIMITATION};
pub use engine::{
    load_for_language, load_for_languages, pack_root_hint, GlyphOcrEngine, OcrEngine, OcrLine,
    OCR_ENGINE_LIMITATION, OCR_QUALITY_CAVEAT,
};
pub use fontfit::{
    fit_and_write, materialise, FontFitReport, OcrLayerSpec, FONT_FIT_LIMITATION,
    FONT_FIT_TOLERANCE_PT,
};
pub use text_layer::{
    pages_without_text, recognise_page, recognise_pages, WORD_BOX_LIMITATION,
};

use crate::geom::PdfRect;
use crate::traits::{TextChar, TextLine};

/// What the OCR features do not claim.
pub const OCR_LIMITATION: &str = "Language detection is a suggestion from recognised characters, and font reconstruction aligns a substitute face to the recognised boxes; neither recovers the scanned typeface.";

/// One recognised word and the box it was recognised in, in page points.
#[derive(Debug, Clone, PartialEq)]
pub struct RecognisedWord {
    pub text: String,
    pub rect: PdfRect,
}

/// Groups extracted lines into words, each with the union of its characters'
/// boxes.
///
/// A word boundary is a whitespace character in the extracted text. A line
/// whose characters carry no whitespace at all is kept as one word: splitting
/// it on a guessed gap would invent boundaries the extractor did not report.
pub fn words_from_lines(lines: &[TextLine]) -> Vec<RecognisedWord> {
    let mut words = Vec::new();
    for line in lines {
        let mut current: Vec<&TextChar> = Vec::new();
        for ch in &line.chars {
            if ch.ch.is_whitespace() {
                flush_word(&mut current, &mut words);
            } else {
                current.push(ch);
            }
        }
        flush_word(&mut current, &mut words);
    }
    words.retain(|word| word.rect.width() > 0.0 && word.rect.height() > 0.0);
    words
}

fn flush_word(current: &mut Vec<&TextChar>, words: &mut Vec<RecognisedWord>) {
    if current.is_empty() {
        return;
    }
    let text: String = current.iter().map(|ch| ch.ch).collect();
    let left = current.iter().map(|ch| ch.left).fold(f64::INFINITY, f64::min);
    let bottom = current.iter().map(|ch| ch.bottom).fold(f64::INFINITY, f64::min);
    let right = current
        .iter()
        .map(|ch| ch.right)
        .fold(f64::NEG_INFINITY, f64::max);
    let top = current.iter().map(|ch| ch.top).fold(f64::NEG_INFINITY, f64::max);
    if left.is_finite() && bottom.is_finite() && right.is_finite() && top.is_finite() {
        words.push(RecognisedWord {
            text,
            rect: PdfRect::new(left, bottom, right, top),
        });
    }
    current.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(character: char, left: f64, right: f64) -> TextChar {
        TextChar::new(character, left, 100.0, right, 110.0, None, None)
    }

    #[test]
    fn a_space_splits_a_line_into_words_with_union_boxes() {
        let line = TextLine::new(
            "Hi there",
            vec![
                ch('H', 10.0, 18.0),
                ch('i', 18.0, 22.0),
                ch(' ', 22.0, 25.0),
                ch('t', 25.0, 30.0),
                ch('h', 30.0, 36.0),
                ch('e', 36.0, 41.0),
                ch('r', 41.0, 45.0),
                ch('e', 45.0, 50.0),
            ],
        );
        let words = words_from_lines(&[line]);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "Hi");
        assert_eq!(words[0].rect, PdfRect::new(10.0, 100.0, 22.0, 110.0));
        assert_eq!(words[1].text, "there");
        assert_eq!(words[1].rect, PdfRect::new(25.0, 100.0, 50.0, 110.0));
    }

    #[test]
    fn a_line_without_whitespace_stays_one_word() {
        let line = TextLine::new("word", vec![ch('w', 0.0, 5.0), ch('o', 5.0, 10.0)]);
        let words = words_from_lines(&[line]);
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].text, "wo");
    }

    #[test]
    fn a_zero_area_word_is_dropped_rather_than_fitted() {
        let line = TextLine::new("x", vec![TextChar::new('x', 5.0, 100.0, 5.0, 110.0, None, None)]);
        assert!(words_from_lines(&[line]).is_empty());
    }
}
