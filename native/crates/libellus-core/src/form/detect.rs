//! FR-103: propose fields from the paragraph model.
//!
//! Detection reads only the FR-92 paragraph model. It does not parse content
//! streams for drawn rules or box outlines, so its evidence is the label text
//! and the blank space beside it. Every candidate is a suggestion: nothing is
//! written until a caller selects an id.

use crate::geom::PdfRect;
use crate::layout::{Block, LayoutLine, PageLayout};

pub const FIELD_DETECTION_LIMITATION: &str = "Detection reads the paragraph model only. It proposes a box to the right of a label that ends with a colon, and a checkbox where a line is a lone square marker. Drawn rules, underlines and box outlines are not inspected, so a form whose labels lack a colon is not detected, and a box trimmed by nearby text is narrower than the paper's margin. Every candidate is a suggestion the user confirms before a field is created. No accuracy figure is claimed because none is measured.";

/// Gap between the label and the proposed box, in font sizes.
const GAP_FACTOR: f64 = 0.5;
/// The narrowest box worth proposing, in font sizes.
const MIN_WIDTH_FACTOR: f64 = 6.0;
/// Box width when the page width is unavailable, in font sizes.
const DEFAULT_WIDTH_FACTOR: f64 = 12.0;
/// Space kept between a proposed box and the next block on its right, in font
/// sizes.
const CLEARANCE_FACTOR: f64 = 0.5;

const CHECKBOX_MARKERS: [&str; 4] = ["[ ]", "[]", "\u{2610}", "\u{25A1}"];

#[derive(Debug, Clone, PartialEq)]
pub struct FieldCandidate {
    /// 1-based, unique across the whole run.
    pub id: u32,
    /// 1-based page number.
    pub page: u32,
    #[allow(clippy::struct_field_names)]
    pub box_: PdfRect,
    pub proposed_type: String,
    pub label: String,
    pub basis: String,
}

/// `widths` is aligned with `layouts` by position and carries each page's
/// width in points.
pub fn detect(layouts: &[PageLayout], widths: &[f64]) -> Vec<FieldCandidate> {
    let mut candidates: Vec<FieldCandidate> = Vec::new();
    let mut next_id = 1u32;
    for (index, layout) in layouts.iter().enumerate() {
        let page_width = widths
            .get(index)
            .copied()
            .filter(|width| width.is_finite() && *width > 0.0);
        for block in &layout.blocks {
            let Some(mut candidate) = propose(block, page_width, &layout.blocks) else {
                continue;
            };
            candidate.id = next_id;
            candidate.page = layout.page;
            candidates.push(candidate);
            next_id = next_id.saturating_add(1);
        }
    }
    candidates
}

fn propose(block: &Block, page_width: Option<f64>, blocks: &[Block]) -> Option<FieldCandidate> {
    let line = block.lines.last()?;
    let trimmed = line.text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let size = font_size(line)?;
    let gap = size * GAP_FACTOR;

    if CHECKBOX_MARKERS.contains(&trimmed) {
        let side = line
            .box_
            .height()
            .max(size)
            .max(8.0);
        let left = line.box_.urx + gap;
        let box_ = PdfRect::new(left, line.box_.lly, left + side, line.box_.lly + side);
        return Some(FieldCandidate {
            id: 0,
            page: 0,
            box_,
            proposed_type: "checkbox".to_string(),
            label: trimmed.to_string(),
            basis: format!(
                "a lone square marker {trimmed:?} with no text after it; a {side:.1} pt square is proposed"
            ),
        });
    }

    let Some(label_text) = trimmed.strip_suffix(':') else {
        return None;
    };
    let label = label_text.trim();
    if label.is_empty() {
        return None;
    }

    let left = line.box_.urx + gap;
    let min_width = size * MIN_WIDTH_FACTOR;
    let mut right = match page_width {
        Some(width) => (width - line.box_.llx).max(left + min_width),
        None => left + size * DEFAULT_WIDTH_FACTOR,
    };

    let top = line.box_.ury;
    let bottom = line.box_.lly;
    let clearance = size * CLEARANCE_FACTOR;
    for other in blocks {
        if other.index == block.index {
            continue;
        }
        let overlaps_vertically = other.box_.lly < top && other.box_.ury > bottom;
        if overlaps_vertically && other.box_.llx > left {
            right = right.min(other.box_.llx - clearance);
        }
    }

    let width = right - left;
    if width < min_width {
        return None;
    }
    Some(FieldCandidate {
        id: 0,
        page: 0,
        box_: PdfRect::new(left, bottom, right, top),
        proposed_type: "text".to_string(),
        label: label.to_string(),
        basis: format!(
            "label ends with a colon; the box spans {width:.1} pt of blank space to its right"
        ),
    })
}

/// A label becomes a field name: ASCII letters and digits kept, everything
/// else collapsed to `_`, and a name that would be empty becomes `field`.
///
/// One implementation for every surface that turns a detected label into a
/// field: the CLI and the app must not each invent their own spelling.
pub fn field_name_from_label(label: &str) -> String {
    let mut out = String::new();
    let mut last_underscore = false;
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_underscore = false;
        } else if !last_underscore && !out.is_empty() {
            out.push('_');
            last_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "field".to_string()
    } else {
        out
    }
}

fn font_size(line: &LayoutLine) -> Option<f64> {
    let declared = line.font.size_pt;
    let size = if declared.is_finite() && declared > 0.0 {
        declared
    } else {
        line.box_.height()
    };
    if size.is_finite() && size > 0.0 {
        Some(size)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Font, LayoutLine};

    fn line(text: &str, left: f64, bottom: f64, size: f64) -> LayoutLine {
        LayoutLine {
            box_: PdfRect::new(left, bottom, left + text.len() as f64 * size * 0.5, bottom + size),
            font: Font {
                name: "Helvetica".to_string(),
                size_pt: size,
            },
            text: text.to_string(),
            char_count: text.chars().count() as u32,
        }
    }

    fn block(index: u32, lines: Vec<LayoutLine>) -> Block {
        let mut box_ = lines[0].box_;
        for line in lines.iter().skip(1) {
            box_ = PdfRect::new(
                box_.llx.min(line.box_.llx),
                box_.lly.min(line.box_.lly),
                box_.urx.max(line.box_.urx),
                box_.ury.max(line.box_.ury),
            );
        }
        let font = lines[0].font.clone();
        Block {
            index,
            box_,
            font,
            line_count: lines.len() as u32,
            text: lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            lines,
        }
    }

    fn page(number: u32, blocks: Vec<Block>) -> PageLayout {
        PageLayout {
            page: number,
            blocks,
        }
    }

    #[test]
    fn a_colon_label_proposes_a_text_box_to_its_right() {
        let label = line("Name:", 50.0, 700.0, 10.0);
        let label_right = label.box_.urx;
        let layout = page(1, vec![block(0, vec![label])]);

        let candidates = detect(&[layout], &[600.0]);

        assert_eq!(candidates.len(), 1);
        let candidate = &candidates[0];
        assert_eq!(candidate.id, 1);
        assert_eq!(candidate.page, 1);
        assert_eq!(candidate.proposed_type, "text");
        assert_eq!(candidate.label, "Name");
        assert!((candidate.box_.llx - (label_right + 5.0)).abs() < 0.001);
        assert!((candidate.box_.lly - 700.0).abs() < 0.001);
        assert!((candidate.box_.ury - 710.0).abs() < 0.001);
        assert!((candidate.box_.urx - (600.0 - 50.0)).abs() < 0.001);
        assert!(candidate.basis.contains("colon"));
    }

    #[test]
    fn a_label_without_a_colon_proposes_nothing() {
        let layout = page(1, vec![block(0, vec![line("Name", 50.0, 700.0, 10.0)])]);

        assert!(detect(&[layout], &[600.0]).is_empty());
    }

    #[test]
    fn a_lone_square_marker_proposes_a_checkbox() {
        let marker = line("[ ]", 50.0, 700.0, 10.0);
        let marker_right = marker.box_.urx;
        let layout = page(1, vec![block(0, vec![marker])]);

        let candidates = detect(&[layout], &[600.0]);

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].proposed_type, "checkbox");
        assert_eq!(candidates[0].label, "[ ]");
        assert!((candidates[0].box_.llx - (marker_right + 5.0)).abs() < 0.001);
        assert!((candidates[0].box_.width() - 10.0).abs() < 0.001);
        assert!((candidates[0].box_.height() - 10.0).abs() < 0.001);
    }

    #[test]
    fn a_box_is_trimmed_before_a_block_on_its_right() {
        let label = line("Total:", 50.0, 700.0, 10.0);
        let neighbour = line("USD", 300.0, 700.0, 10.0);
        let layout = page(
            1,
            vec![block(0, vec![label]), block(1, vec![neighbour])],
        );

        let candidates = detect(&[layout], &[600.0]);

        assert_eq!(candidates.len(), 1);
        assert!((candidates[0].box_.urx - 295.0).abs() < 0.001);
        assert!(candidates[0].basis.contains("blank space"));
    }

    #[test]
    fn a_label_with_no_room_left_is_skipped() {
        let label = line("Total:", 50.0, 700.0, 10.0);
        let neighbour = line("USD", 95.0, 700.0, 10.0);
        let layout = page(
            1,
            vec![block(0, vec![label]), block(1, vec![neighbour])],
        );

        assert!(detect(&[layout], &[600.0]).is_empty());
    }

    #[test]
    fn ids_count_across_pages_and_pages_are_one_based() {
        let first = page(1, vec![block(0, vec![line("Name:", 50.0, 700.0, 10.0)])]);
        let second = page(
            2,
            vec![
                block(0, vec![line("Email:", 50.0, 700.0, 10.0)]),
                block(1, vec![line("[ ]", 50.0, 650.0, 10.0)]),
            ],
        );

        let candidates = detect(&[first, second], &[600.0, 600.0]);

        assert_eq!(candidates.len(), 3);
        assert_eq!(candidates[0].id, 1);
        assert_eq!(candidates[0].page, 1);
        assert_eq!(candidates[1].id, 2);
        assert_eq!(candidates[1].page, 2);
        assert_eq!(candidates[2].id, 3);
        assert_eq!(candidates[2].page, 2);
        assert_eq!(candidates[2].proposed_type, "checkbox");
    }

    #[test]
    fn a_missing_page_width_falls_back_to_a_bounded_box() {
        let label = line("Name:", 50.0, 700.0, 10.0);
        let layout = page(1, vec![block(0, vec![label])]);

        let candidates = detect(&[layout], &[]);

        assert_eq!(candidates.len(), 1);
        assert!((candidates[0].box_.width() - 120.0).abs() < 0.001);
    }

    #[test]
    fn a_bare_colon_proposes_nothing() {
        let layout = page(1, vec![block(0, vec![line(":", 50.0, 700.0, 10.0)])]);

        assert!(detect(&[layout], &[600.0]).is_empty());
    }

    #[test]
    fn a_label_becomes_a_safe_field_name() {
        assert_eq!(field_name_from_label("Full Name"), "full_name");
        assert_eq!(field_name_from_label("  E-mail:  "), "e_mail");
        assert_eq!(field_name_from_label("[ ]"), "field");
        assert_eq!(field_name_from_label("A__B 2"), "a_b_2");
    }
}
