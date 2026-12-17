//! Text matching over lines the renderer already extracted.
//!
//! Extraction is not done here. `libellus-render` owns pdfium and hands this
//! module the same `TextLine` values the text panel shows, so a search result and
//! a selected character cannot come from two different readings of a page.
//! What this module owns is the question "where does this query occur in these
//! lines, and which glyph boxes does it cover".
//!
//! Boxes are in unrotated page space, points, y up — the frame
//! `crate::geom::PageTransform` consumes. No display coordinate appears here.

use crate::geom::PdfRect;
use crate::traits::TextLine;

/// A find query. Kept as a value so the render thread and the find bar cannot
/// each carry a private copy of the case-sensitivity rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
}

impl Query {
    pub fn new(text: impl Into<String>, case_sensitive: bool) -> Self {
        Self {
            text: text.into(),
            case_sensitive,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The query folded the same way a line is folded in [`match_line`].
    ///
    /// Folding is per character so the returned string keeps a stable relation
    /// to the original characters. Some characters lowercase into two characters
    /// (`İ`, for example); the relation is recorded by `fold`, not guessed here.
    fn folded(&self) -> String {
        fold(&self.text, self.case_sensitive).text
    }
}

/// Character offsets into a line's `text`, not byte offsets.
///
/// A byte offset would be wrong the moment a page contains a non-ASCII glyph,
/// and the same page would then highlight the wrong characters while the snippet
/// looked correct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HitRange {
    pub start: usize,
    pub end: usize,
}

/// One match, with the union of the glyph boxes it covers.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub rect: PdfRect,
    pub snippet: String,
    pub range: HitRange,
}

/// A folded string and, for every folded character, the original character it
/// came from. This is the only place that knows how a fold changes length.
struct Folded {
    text: String,
    owners: Vec<usize>,
}

fn fold(text: &str, case_sensitive: bool) -> Folded {
    let mut folded = Folded {
        text: String::with_capacity(text.len()),
        owners: Vec::with_capacity(text.chars().count()),
    };
    for (owner, ch) in text.chars().enumerate() {
        if case_sensitive {
            folded.text.push(ch);
            folded.owners.push(owner);
        } else {
            for lower in ch.to_lowercase() {
                folded.text.push(lower);
                folded.owners.push(owner);
            }
        }
    }
    folded
}

/// Finds every occurrence of `query` in one line.
///
/// A match with no complete set of glyph boxes is dropped rather than drawn at
/// a guessed rectangle. A damaged page can carry text without usable geometry;
/// showing a highlight somewhere else on the page would be worse than omitting
/// that one occurrence.
pub fn match_line(query: &Query, line: &TextLine) -> Vec<Hit> {
    if query.is_empty() || line.text.is_empty() {
        return Vec::new();
    }
    let needle = query.folded();
    if needle.is_empty() {
        return Vec::new();
    }
    let haystack = fold(&line.text, query.case_sensitive);
    let snippet = line.text.trim().to_string();
    let mut hits = Vec::new();
    let mut from = 0usize;

    while let Some(at) = haystack.text[from..].find(&needle) {
        let folded_start = from + at;
        let folded_end = folded_start + needle.len();
        let first_folded_char = haystack.text[..folded_start].chars().count();
        let last_folded_char = haystack.text[..folded_end].chars().count();
        let start = haystack.owners[first_folded_char];
        let end = haystack.owners[last_folded_char - 1] + 1;

        if let Some(rect) = union_boxes(&line.chars[start..end]) {
            hits.push(Hit {
                rect,
                snippet: snippet.clone(),
                range: HitRange { start, end },
            });
        }

        from = if folded_end > folded_start {
            folded_end
        } else {
            folded_start + 1
        };
        if from >= haystack.text.len() {
            break;
        }
    }
    hits
}

/// Finds occurrences across lines, in reading order. Overlapping lines are not
/// merged: each result row in the find bar points at one place on the page.
pub fn match_lines(query: &Query, lines: &[TextLine]) -> Vec<Hit> {
    lines
        .iter()
        .flat_map(|line| match_line(query, line))
        .collect()
}

/// The smallest rectangle containing every character, or `None` when any box
/// is missing or non-finite.
fn union_boxes(chars: &[crate::traits::TextChar]) -> Option<PdfRect> {
    let first = chars.first()?;
    let mut rect = PdfRect::new(
        first.left,
        first.bottom,
        first.right,
        first.top,
    );
    for ch in chars {
        let values = [ch.left, ch.bottom, ch.right, ch.top];
        if !values.iter().all(|value| value.is_finite()) || ch.right < ch.left || ch.top < ch.bottom {
            return None;
        }
        rect = PdfRect::new(
            rect.llx.min(ch.left),
            rect.lly.min(ch.bottom),
            rect.urx.max(ch.right),
            rect.ury.max(ch.top),
        );
    }
    Some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traits::TextChar;

    fn line(text: &str) -> TextLine {
        let chars = text
            .chars()
            .enumerate()
            .map(|(index, ch)| {
                TextChar::new(
                    ch,
                    index as f64 * 10.0,
                    0.0,
                    index as f64 * 10.0 + 10.0,
                    12.0,
                    None,
                    None,
                )
            })
            .collect();
        TextLine::new(text, chars)
    }

    #[test]
    fn a_query_finds_every_occurrence_with_character_ranges() {
        let text = line("Revenue rose, revenue fell.");
        let hits = match_lines(&Query::new("revenue", false), &[text]);

        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].range, HitRange { start: 0, end: 7 });
        assert_eq!(hits[1].range, HitRange { start: 15, end: 22 });
        assert_eq!(hits[1].rect.llx, 150.0);
        assert_eq!(hits[1].rect.urx, 220.0);
        assert_eq!(hits[0].snippet, "Revenue rose, revenue fell.");
    }

    #[test]
    fn case_sensitive_keeps_the_two_readings_apart() {
        let text = line("Revenue revenue");
        let strict = match_lines(&Query::new("Revenue", true), &[text.clone()]);
        let loose = match_lines(&Query::new("revenue", false), &[text]);

        assert_eq!(strict.len(), 1);
        assert_eq!(strict[0].range, HitRange { start: 0, end: 7 });
        assert_eq!(loose.len(), 2);
    }

    #[test]
    fn an_empty_query_never_matches() {
        let text = line("anything");
        assert!(match_lines(&Query::new("", false), &[text]).is_empty());
        assert!(Query::new("", false).is_empty());
    }

    #[test]
    fn a_match_without_usable_glyph_boxes_is_dropped() {
        let mut text = line("needle");
        text.chars[2].left = f64::NAN;
        assert!(match_lines(&Query::new("needle", false), &[text]).is_empty());
    }

    #[test]
    fn character_offsets_survive_a_case_fold_that_changes_length() {
        // The dotted capital folds to two characters. The offsets reported to
        // the caller must still name characters in the original line, or the
        // highlight and the snippet would disagree.
        let text = line("AİB needle");
        let hits = match_lines(&Query::new("i̇b", false), &[text]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].range, HitRange { start: 1, end: 3 });
    }
}
