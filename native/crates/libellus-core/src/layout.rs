//! The one paragraph model for FR-92.
//!
//! Lines come from the renderer's `TextProvider`. This module never groups
//! characters into lines again; it only decides which of those lines belong to
//! the same block. DOCX export, table extraction and text reflow must all read
//! [`Block`] from here, because a second clustering rule would disagree with the
//! first on the same page.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::{PdfPoint, PdfRect};
use crate::source::SourceKey;
use crate::traits::{TextChar, TextLine, TextProvider};

/// A line whose left edge differs by no more than this from the line above it
/// stays in the same block.
pub const BLOCK_LEFT_TOLERANCE_PT: f64 = 12.0;

/// A line whose top is more than this many font sizes below the line above it
/// starts a new block.
pub const BLOCK_GAP_FACTOR: f64 = 1.4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Font {
    pub name: String,
    pub size_pt: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutLine {
    #[serde(rename = "box")]
    pub box_: PdfRect,
    pub font: Font,
    pub text: String,
    pub char_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub index: u32,
    #[serde(rename = "box")]
    pub box_: PdfRect,
    pub font: Font,
    pub line_count: u32,
    pub text: String,
    pub lines: Vec<LayoutLine>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageLayout {
    pub page: u32,
    pub blocks: Vec<Block>,
}

/// Builds the model for one source page.
pub fn page(provider: &dyn TextProvider, key: &SourceKey, index: u32) -> CoreResult<PageLayout> {
    let lines = provider.extract(key, index)?;
    Ok(PageLayout {
        page: index.saturating_add(1),
        blocks: blocks(&lines)?,
    })
}

/// Turns provider lines into blocks. This is the only block-clustering function.
pub fn blocks(lines: &[TextLine]) -> CoreResult<Vec<Block>> {
    let mut shaped: Vec<LayoutLine> = Vec::with_capacity(lines.len());
    for line in lines {
        if let Some(shaped_line) = shape_line(line)? {
            shaped.push(shaped_line);
        }
    }

    shaped.sort_by(|a, b| {
        b.box_
            .lly
            .partial_cmp(&a.box_.lly)
            .unwrap_or(Ordering::Equal)
            .then_with(|| {
                a.box_
                    .llx
                    .partial_cmp(&b.box_.llx)
                    .unwrap_or(Ordering::Equal)
            })
    });

    let mut groups: Vec<Vec<LayoutLine>> = Vec::new();
    for line in shaped {
        match groups.last_mut() {
            Some(group) if continues(group.last(), &line) => group.push(line),
            _ => groups.push(vec![line]),
        }
    }

    Ok(groups
        .into_iter()
        .enumerate()
        .map(|(index, lines)| block_of(index, lines))
        .collect())
}

fn shape_line(line: &TextLine) -> CoreResult<Option<LayoutLine>> {
    if line.chars.is_empty() {
        return Ok(None);
    }
    Ok(Some(LayoutLine {
        box_: line_box(&line.chars)?,
        font: dominant_char_font(&line.chars)?,
        text: line.text.clone(),
        char_count: count(line.chars.len()),
    }))
}

fn continues(previous: Option<&LayoutLine>, next: &LayoutLine) -> bool {
    let Some(previous) = previous else {
        return false;
    };
    let gap = previous.box_.lly - next.box_.ury;
    let left = (previous.box_.llx - next.box_.llx).abs();
    let size = previous.font.size_pt.max(next.font.size_pt);
    gap <= size * BLOCK_GAP_FACTOR && left <= BLOCK_LEFT_TOLERANCE_PT
}

fn block_of(index: usize, lines: Vec<LayoutLine>) -> Block {
    let mut box_ = lines[0].box_;
    for line in lines.iter().skip(1) {
        box_ = union(box_, line.box_);
    }
    let font = dominant_line_font(&lines);

    Block {
        index: count(index),
        box_,
        font,
        line_count: count(lines.len()),
        text: lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        lines,
    }
}

fn line_box(chars: &[TextChar]) -> CoreResult<PdfRect> {
    let mut box_: Option<PdfRect> = None;
    for character in chars {
        if !character.left.is_finite()
            || !character.bottom.is_finite()
            || !character.right.is_finite()
            || !character.top.is_finite()
        {
            return Err(font_error("a glyph box contains a non-finite coordinate"));
        }
        let glyph = PdfRect::from_corners(
            PdfPoint::new(
                character.left.min(character.right),
                character.bottom.min(character.top),
            ),
            PdfPoint::new(
                character.left.max(character.right),
                character.bottom.max(character.top),
            ),
        );
        box_ = Some(match box_ {
            Some(current) => union(current, glyph),
            None => glyph,
        });
    }
    box_.ok_or_else(|| font_error("a line has no glyphs to measure"))
}

fn union(a: PdfRect, b: PdfRect) -> PdfRect {
    PdfRect::new(
        a.llx.min(b.llx),
        a.lly.min(b.lly),
        a.urx.max(b.urx),
        a.ury.max(b.ury),
    )
}

#[derive(Clone)]
struct FontVote {
    font: Font,
    glyphs: usize,
}

fn dominant_char_font(chars: &[TextChar]) -> CoreResult<Font> {
    let mut votes: Vec<FontVote> = Vec::new();
    for character in chars {
        let font = char_font(character)?;
        add_vote(&mut votes, font, 1);
    }
    votes
        .into_iter()
        .max_by_key(|vote| vote.glyphs)
        .map(|vote| vote.font)
        .ok_or_else(|| font_error("a line has no font metadata"))
}

fn dominant_line_font(lines: &[LayoutLine]) -> Font {
    let mut votes: Vec<FontVote> = Vec::new();
    for line in lines {
        add_vote(&mut votes, line.font.clone(), line.char_count as usize);
    }
    votes
        .into_iter()
        .max_by_key(|vote| vote.glyphs)
        .map(|vote| vote.font)
        .unwrap_or_else(|| Font {
            name: "unavailable".to_string(),
            size_pt: 0.0,
        })
}

fn char_font(character: &TextChar) -> CoreResult<Font> {
    let name = character
        .font_name
        .as_deref()
        .ok_or_else(|| font_error("the renderer did not supply a font name"))?;
    let size_pt = character
        .font_size_pt
        .ok_or_else(|| font_error("the renderer did not supply a font size"))?;
    if name.trim().is_empty() || !size_pt.is_finite() || size_pt <= 0.0 {
        return Err(font_error("a glyph carries unusable font metadata"));
    }
    Ok(Font {
        name: name.to_string(),
        size_pt,
    })
}

fn add_vote(votes: &mut Vec<FontVote>, font: Font, glyphs: usize) {
    if let Some(vote) = votes.iter_mut().find(|vote| same_font(&vote.font, &font)) {
        vote.glyphs = vote.glyphs.saturating_add(glyphs);
    } else {
        votes.push(FontVote { font, glyphs });
    }
}

fn same_font(a: &Font, b: &Font) -> bool {
    a.name == b.name && (a.size_pt - b.size_pt).abs() < 0.01
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn font_error(detail: &str) -> CoreError {
    CoreError::new(ErrorCode::Unsupported)
        .with_message("The paragraph model cannot report a font for this page.")
        .with_detail(format!("FR-92 does not guess fonts: {detail}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(ch: char, left: f64, bottom: f64, font: &str, size: f64) -> TextChar {
        TextChar::new(
            ch,
            left,
            bottom,
            left + 5.0,
            bottom + size,
            Some(font.to_string()),
            Some(size),
        )
    }

    fn line(text: &str, left: f64, bottom: f64) -> TextLine {
        TextLine::new(
            text,
            text.chars()
                .enumerate()
                .map(|(index, ch)| glyph(ch, left + index as f64 * 5.0, bottom, "Helvetica", 10.0))
                .collect(),
        )
    }

    #[test]
    fn lines_with_a_small_gap_and_a_nearby_left_edge_form_one_block() {
        let model = blocks(&[
            line("First", 10.0, 700.0),
            line("Second", 12.0, 688.0),
            line("Third", 12.0, 650.0),
        ])
        .expect("three lines");

        assert_eq!(model.len(), 2);
        assert_eq!(model[0].line_count, 2);
        assert_eq!(model[0].text, "First\nSecond");
        assert_eq!(model[1].line_count, 1);
        assert_eq!(model[0].font.name, "Helvetica");
        assert_eq!(model[0].font.size_pt, 10.0);
    }

    #[test]
    fn a_line_without_font_metadata_is_refused_instead_of_guessed() {
        let mut chars = vec![glyph('a', 10.0, 700.0, "Helvetica", 10.0)];
        chars[0].font_size_pt = None;
        let failure = blocks(&[TextLine::new("a", chars)]).err();

        assert_eq!(failure.map(|error| error.code), Some(ErrorCode::Unsupported));
    }
}
