//! FR-106: visual order and Arabic shaping for one line of text.
//!
//! Two callers share this module: a free-text annotation's `/AP`
//! (`annot/ap.rs`) and an edited block (`edit/paragraph.rs`). Both need the
//! same steps in the same order — shape the logical string, reorder it into
//! visual order, and keep the logical string for `/ActualText` — so the steps
//! live here once and the rules themselves live in `libellus-text`.
//!
//! **Visual order in the stream, logical order in extraction.** A glyph run
//! drawn for an Arabic line is in visual order; the span around it carries
//! `/ActualText` with the logical string, so an extractor returns what the
//! user typed rather than what was drawn left to right.

use libellus_text::{has_rtl, shape_arabic, visual_string, visual_to_logical};

/// One line prepared for drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedLine {
    /// The logical string exactly as the user wrote it.
    pub logical: String,
    /// The string to draw: shaped when Arabic and reordered into visual order.
    pub visual: String,
    /// True when the line contains a right-to-left character.
    pub rtl: bool,
}

/// Prepares one line for drawing.
pub fn prepare(line: &str) -> PreparedLine {
    if !has_rtl(line) {
        return PreparedLine {
            logical: line.to_string(),
            visual: line.to_string(),
            rtl: false,
        };
    }
    let shaped = shape_arabic(line);
    PreparedLine {
        logical: line.to_string(),
        visual: visual_string(&shaped),
        rtl: true,
    }
}

/// The shaped string in logical order: presentation forms where Arabic joining
/// applies. Used by the subsetter so the embedded face carries the forms that
/// will actually be drawn, and by the reflow so the widths measured are the
/// widths of those forms.
pub fn shaped_logical(line: &str) -> String {
    if has_rtl(line) {
        shape_arabic(line)
    } else {
        line.to_string()
    }
}

/// The logical string for `/ActualText` from a shaped line: presentation forms
/// mapped back to their base letters, keeping logical order.
pub fn logical_actual(line: &str) -> String {
    libellus_text::shape::unshape_arabic(line)
}

/// The caret after the last visual glyph of `line`, counted in characters of
/// the logical string.
///
/// For an RTL paragraph the last glyph in reading order is the leftmost one,
/// so "after the last visual glyph" is the visual left edge, which maps to the
/// logical end. For an LTR paragraph it is the visual right edge.
pub fn caret_after_last_visual(line: &str) -> usize {
    let shaped = shape_arabic(line);
    let count = shaped.chars().count();
    if count == 0 {
        return 0;
    }
    if libellus_text::paragraph_direction(&shaped).is_rtl() {
        visual_to_logical(&shaped, 0)
    } else {
        visual_to_logical(&shaped, count)
    }
}

/// The logical caret index for a click at `visual_offset` characters from the
/// visual line's left edge.
///
/// A click is in visual coordinates and a caret is an index into the logical
/// string the user typed, so every click-to-caret conversion goes through
/// here. For an RTL line the left edge is the logical end, which is why
/// `caret_from_visual(line, 0)` equals [`caret_after_last_visual`].
pub fn caret_from_visual(line: &str, visual_offset: usize) -> usize {
    let shaped = shape_arabic(line);
    if shaped.is_empty() {
        return 0;
    }
    visual_to_logical(&shaped, visual_offset)
}

/// A selection dragged from `visual_start` to `visual_end`, in characters of
/// the visual line, as a logical range `(start, end)` with `start <= end`.
///
/// The two ends can cross a direction boundary and come back in the opposite
/// order, so the pair is ordered before it is returned: a selection is a range,
/// not a direction of drag.
pub fn selection_from_visual(line: &str, visual_start: usize, visual_end: usize) -> (usize, usize) {
    let shaped = shape_arabic(line);
    if shaped.is_empty() {
        return (0, 0);
    }
    let first = visual_to_logical(&shaped, visual_start);
    let second = visual_to_logical(&shaped, visual_end);
    if first <= second {
        (first, second)
    } else {
        (second, first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_latin_line_is_left_untouched() {
        let prepared = prepare("plain text");
        assert!(!prepared.rtl);
        assert_eq!(prepared.visual, "plain text");
        assert_eq!(prepared.logical, "plain text");
    }

    #[test]
    fn an_arabic_line_is_shaped_and_reordered_visually() {
        // "سلم" shapes to seen-initial, lam-medial, meem-final; visual order
        // is the reverse of that.
        let prepared = prepare("\u{0633}\u{0644}\u{0645}");
        assert!(prepared.rtl);
        let visual: Vec<char> = prepared.visual.chars().collect();
        assert_eq!(visual, vec!['\u{FEE2}', '\u{FEE0}', '\u{FEB3}']);
        assert_eq!(prepared.logical, "\u{0633}\u{0644}\u{0645}");
    }

    #[test]
    fn the_actual_text_returns_the_base_letters_in_logical_order() {
        let shaped = shaped_logical("\u{0633}\u{0644}\u{0645}");
        assert_eq!(logical_actual(&shaped), "\u{0633}\u{0644}\u{0645}");
    }

    #[test]
    fn the_caret_after_the_last_visual_glyph_is_the_logical_end() {
        let line = "\u{0633}\u{0644}\u{0627}\u{0645}";
        assert_eq!(caret_after_last_visual(line), line.chars().count());
    }

    #[test]
    fn a_click_after_the_last_visual_glyph_places_the_caret_at_the_logical_end() {
        let line = "\u{0633}\u{0644}\u{0627}\u{0645}";
        let len = line.chars().count();
        assert_eq!(caret_from_visual(line, 0), len);
        assert_eq!(caret_from_visual(line, 0), caret_after_last_visual(line));
        assert_eq!(caret_from_visual(line, len), 0);
    }

    #[test]
    fn a_click_in_a_latin_line_keeps_its_offset() {
        assert_eq!(caret_from_visual("plain", 2), 2);
        assert_eq!(selection_from_visual("plain", 1, 4), (1, 4));
    }

    #[test]
    fn a_selection_over_a_whole_rtl_line_is_the_whole_logical_line_in_either_drag_order() {
        let line = "\u{0633}\u{0644}\u{0627}\u{0645}";
        let len = line.chars().count();
        assert_eq!(selection_from_visual(line, 0, len), (0, len));
        assert_eq!(selection_from_visual(line, len, 0), (0, len));
    }
}
