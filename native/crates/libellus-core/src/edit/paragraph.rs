//! FR-93: replace one layout block's text in its own font and width.
//!
//! The renderer produces the block; this module never re-clusters glyphs. It
//! removes the old glyph operators through `edit::stream`, measures the new text
//! with the font's embedded `/Widths`, and appends the reflowed lines at the
//! exact matrix the first removed line used. The page is a grafted copy, so a
//! refusal before the write leaves the user's file untouched.

use std::collections::BTreeMap;

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

use crate::color::Rgb;
use crate::error::CoreResult;
use crate::font_subset::{self, FontFace};
use crate::layout::{Block, Font};
use crate::pdf::append::append_to_page;
use crate::pdf::content::ContentBuilder;
use crate::pdf::inherit;
use crate::pdf::objects;

use super::rtl;
use super::stream::{self, TextMatrix};
use super::Refusal;

/// The leading used for reflowed lines, as a multiple of the font size.
const LEADING_FACTOR: f64 = 1.2;

/// Horizontal alignment of the reflowed lines inside the block's original width.
///
/// Left is the default because a replacement written where the old block started
/// is the least surprising result when the user changes only the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub const ALL: [TextAlign; 3] = [TextAlign::Left, TextAlign::Center, TextAlign::Right];

    pub fn label(self) -> &'static str {
        match self {
            TextAlign::Left => "Left",
            TextAlign::Center => "Centre",
            TextAlign::Right => "Right",
        }
    }
}

/// One requested replacement. `page` and `block` are 1-based at the boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct EditSpec {
    pub page: u32,
    pub block: u32,
    pub text: String,
    pub block_model: Block,
    /// FR-94. `None` keeps the block's own face; `Some` subsets and embeds this
    /// face, and the edit is written with two-byte CID codes.
    pub font_face: Option<FontFace>,
    /// `None` keeps the block's own size. The size is also what the new text is
    /// measured and wrapped at, so a larger size wraps earlier.
    pub font_size: Option<f64>,
    /// `None` leaves the page's fill colour untouched. `Some` writes `rg` before
    /// the text object, never inside it: colour is not a text-object operator.
    pub fill: Option<Rgb>,
    /// Where each reflowed line starts inside the block's original width.
    pub align: TextAlign,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditReport {
    pub page: u32,
    pub block: u32,
    pub removed_operators: u32,
    pub lines_written: u32,
    pub origin_x: f64,
    pub origin_y: f64,
    pub width_pt: f64,
    pub font_name: Option<String>,
    pub glyphs_embedded: u32,
}

#[derive(Clone)]
struct PreparedFont {
    resource: String,
    first_char: i32,
    widths: Vec<i64>,
    missing_width: i64,
    /// `None` for a face already in the document, whose text is written as a
    /// literal string. `Some` for an embedded subset, written as CID codes.
    codes: Option<BTreeMap<char, u16>>,
}

impl PreparedFont {
    fn width_of(&self, ch: char) -> i64 {
        match &self.codes {
            Some(codes) => codes
                .get(&ch)
                .and_then(|code| self.widths.get(*code as usize))
                .copied()
                .unwrap_or(self.missing_width),
            None => {
                let byte = ch as u32;
                if byte > u8::MAX as u32 {
                    return self.missing_width;
                }
                let index = byte as i32 - self.first_char;
                if index >= 0 && (index as usize) < self.widths.len() {
                    self.widths[index as usize]
                } else {
                    self.missing_width
                }
            }
        }
    }

    fn show(&self, builder: &mut ContentBuilder, line: &str) {
        match &self.codes {
            Some(codes) => {
                let values: Vec<u16> = line.chars().filter_map(|ch| codes.get(&ch).copied()).collect();
                builder.show_codes(&values);
            }
            None => {
                builder.show_text(line);
            }
        }
    }
}

/// Applies every edit to the grafted document. All edits refuse or all apply:
/// the caller does not receive a half-edited document.
pub fn materialise(
    doc: &mut Document,
    page_ids: &[ObjectId],
    edits: &[EditSpec],
) -> CoreResult<Vec<EditReport>> {
    let mut reports = Vec::with_capacity(edits.len());

    for spec in edits {
        let index = spec.page.saturating_sub(1) as usize;
        let page_id = *page_ids
            .get(index)
            .ok_or_else(|| Refusal::BlockNotFound.error())?;
        let inherited = inherit::resolve(doc, page_id);

        if inherited.rotate != 0 {
            return Err(Refusal::RotatedPage {
                rotate: inherited.rotate,
            }
            .error());
        }

        // FR-106: an RTL block is shaped before it is subset, measured and
        // wrapped, so the embedded face carries the presentation forms that
        // will actually be drawn and the widths are those forms' widths.
        let source_text = rtl::shaped_logical(&spec.text);
        let (resource, font_name, glyphs_embedded) = match &spec.font_face {
            Some(face) => {
                let embedded = font_subset::embed(doc, page_id, spec.page, face, &source_text)?;
                let prepared = PreparedFont {
                    resource: embedded.resource.clone(),
                    first_char: 0,
                    widths: embedded.widths.clone(),
                    missing_width: 0,
                    codes: Some(embedded.codes.clone()),
                };
                (prepared, Some(embedded.base_font.clone()), embedded.glyph_count)
            }
            None => (find_font(doc, page_id, &spec.block_model.font)?, None, 0),
        };
        let entries = normalise_contents(doc, page_id)?;
        let mut replacements: Vec<Option<ObjectId>> = vec![None; entries.len()];
        let mut removed = 0u32;
        let mut first: Option<TextMatrix> = None;

        for (position, stream_id) in entries.iter().enumerate() {
            let (bytes, dict, decoded) = {
                let reference = objects::ref_of(*stream_id);
                let Some(stream) = objects::as_stream(doc, &reference) else {
                    return Err(Refusal::UnreadableContent.error());
                };
                let (content, decoded) = objects::stream_content(stream);
                (content.into_owned(), stream.dict.clone(), decoded)
            };
            if !decoded {
                return Err(Refusal::UnreadableContent.error());
            }

            let edited = stream::remove_block_text(&bytes, spec.block_model.box_)?;
            removed = removed.saturating_add(edited.removed_operators);
            if edited.removed_operators > 0 {
                if first.is_none() {
                    first = edited.first_matrix;
                }
                let new_id = objects::add_object(
                    doc,
                    Object::Stream(objects::decoded_stream(&dict, edited.bytes)),
                );
                replacements[position] = Some(new_id);
            }
        }

        if removed == 0 {
            return Err(Refusal::BlockNotFound.error());
        }
        let matrix = first.ok_or_else(|| Refusal::BlockNotFound.error())?;

        replace_contents(doc, page_id, &entries, &replacements)?;

        let size = spec.font_size.unwrap_or(spec.block_model.font.size_pt);
        let width = spec.block_model.box_.width();
        if !size.is_finite() || size <= 0.0 || !width.is_finite() || width <= 0.0 {
            return Err(Refusal::FontMetricsUnavailable {
                name: spec.block_model.font.name.clone(),
            }
            .error());
        }
        let lines = wrap(&source_text, &resource, size, width);
        let origin = matrix.apply(0.0, 0.0);

        let mut builder = ContentBuilder::new();
        builder.save_state();
        if let Some(fill) = spec.fill {
            let (red, green, blue) = fill.as_f64();
            builder.set_fill_colour(red, green, blue);
        }
        builder.begin_text();
        builder.set_font(&resource.resource, size);
        let leading = size * LEADING_FACTOR;
        for (index, line) in lines.iter().enumerate() {
            let shift = align_shift(spec.align, measure(line, &resource, size), width);
            let at = matrix.translated(shift, -leading * index as f64);
            builder.set_text_matrix(at.a, at.b, at.c, at.d, at.e, at.f);
            let prepared = rtl::prepare(line);
            if prepared.rtl {
                builder.begin_actual_text(&rtl::logical_actual(line));
                resource.show(&mut builder, &prepared.visual);
                builder.end_marked_content();
            } else {
                resource.show(&mut builder, line);
            }
        }
        builder.end_text();
        builder.restore_state();

        append_to_page(doc, page_id, builder.as_str().as_bytes())?;

        reports.push(EditReport {
            page: spec.page,
            block: spec.block,
            removed_operators: removed,
            lines_written: count(lines.len()),
            origin_x: origin.0,
            origin_y: origin.1,
            width_pt: width,
            font_name,
            glyphs_embedded,
        });
    }

    Ok(reports)
}

/// Puts the rewritten streams back under the page's `/Contents`.
///
/// Shared with FR-99: both features replace whole streams in place, and a
/// second copy of that splice is one refactor away from dropping one.
pub(crate) fn replace_contents(
    doc: &mut Document,
    page_id: ObjectId,
    entries: &[ObjectId],
    replacements: &[Option<ObjectId>],
) -> CoreResult<()> {
    if !replacements.iter().any(Option::is_some) {
        return Ok(());
    }
    let page = objects::dictionary_mut(doc, page_id)
        .ok_or_else(|| Refusal::UnreadableContent.error())?;
    let refs: Vec<ObjectId> = entries
        .iter()
        .enumerate()
        .map(|(index, id)| replacements[index].unwrap_or(*id))
        .collect();
    if refs.len() == 1 {
        objects::set_ref(page, b"Contents", refs[0]);
    } else {
        objects::set_object(
            page,
            b"Contents",
            objects::array_object(refs.into_iter().map(objects::ref_of).collect()),
        );
    }
    Ok(())
}

pub(crate) fn normalise_contents(doc: &mut Document, page_id: ObjectId) -> CoreResult<Vec<ObjectId>> {
    let existing = objects::dictionary_of(doc, page_id)
        .and_then(|page| objects::dict_get(page, b"Contents").cloned());

    match existing {
        None => Ok(Vec::new()),
        Some(Object::Reference(id)) => match objects::object_at(doc, id) {
            Some(Object::Array(items)) => Ok(items.iter().filter_map(objects::object_id).collect()),
            _ => Ok(vec![id]),
        },
        Some(Object::Array(items)) => Ok(items.iter().filter_map(objects::object_id).collect()),
        Some(Object::Stream(stream)) => {
            let id = objects::add_object(doc, Object::Stream(stream));
            let page = objects::dictionary_mut(doc, page_id)
                .ok_or_else(|| Refusal::UnreadableContent.error())?;
            objects::set_ref(page, b"Contents", id);
            Ok(vec![id])
        }
        Some(_) => Err(Refusal::UnreadableContent.error()),
    }
}

fn find_font(doc: &Document, page_id: ObjectId, wanted: &Font) -> CoreResult<PreparedFont> {
    let inherited = inherit::resolve(doc, page_id);
    let resources = inherited
        .resources
        .as_ref()
        .ok_or_else(|| Refusal::FontResourceNotFound {
            name: wanted.name.clone(),
        }
        .error())?;
    let resource_dict = objects::dict_of(doc, resources);
    let font_dict = resource_dict
        .and_then(|dict| objects::dict_get(dict, b"Font"))
        .and_then(|value| objects::dict_of(doc, value))
        .ok_or_else(|| Refusal::FontResourceNotFound {
            name: wanted.name.clone(),
        }
        .error())?;

    for (key, value) in objects::dict_entries(font_dict) {
        let Some(font) = objects::dict_of(doc, value) else {
            continue;
        };
        let Some(base) = objects::get_name(font, b"BaseFont") else {
            continue;
        };
        if font_key(base) != font_key(&wanted.name) {
            continue;
        }
        return font_resource(doc, key, font, &wanted.name);
    }

    Err(Refusal::FontResourceNotFound {
        name: wanted.name.clone(),
    }
    .error())
}

fn font_resource(
    doc: &Document,
    key: &[u8],
    font: &Dictionary,
    wanted: &str,
) -> CoreResult<PreparedFont> {
    let subtype = objects::get_name(font, b"Subtype").unwrap_or("");
    if !matches!(subtype, "Type1" | "TrueType" | "MMType1") {
        return Err(Refusal::FontMetricsUnavailable {
            name: wanted.to_string(),
        }
        .error());
    }

    let descriptor = objects::dict_get(font, b"FontDescriptor")
        .and_then(|value| objects::dict_of(doc, value));
    let embedded = descriptor.map_or(false, |dict| {
        objects::dict_get(dict, b"FontFile").is_some()
            || objects::dict_get(dict, b"FontFile2").is_some()
            || objects::dict_get(dict, b"FontFile3").is_some()
    });
    if !embedded {
        return Err(Refusal::FontNotEmbedded {
            name: wanted.to_string(),
        }
        .error());
    }

    let widths: Vec<i64> = objects::get_array(font, b"Widths")
        .map(|items| items.iter().filter_map(object_number).map(|value| value as i64).collect())
        .unwrap_or_default();
    if widths.is_empty() {
        return Err(Refusal::FontMetricsUnavailable {
            name: wanted.to_string(),
        }
        .error());
    }

    Ok(PreparedFont {
        resource: String::from_utf8_lossy(key).into_owned(),
        first_char: objects::get_int(font, b"FirstChar").unwrap_or(0) as i32,
        widths,
        missing_width: descriptor
            .and_then(|dict| objects::get_int(dict, b"MissingWidth"))
            .unwrap_or(0),
        codes: None,
    })
}

fn object_number(value: &Object) -> Option<f64> {
    match value {
        Object::Integer(number) => Some(*number as f64),
        Object::Real(number) => Some(*number as f64),
        _ => None,
    }
}

fn font_key(name: &str) -> String {
    let trimmed = name.trim();
    let bare = trimmed.split_once('+').map(|(_, rest)| rest).unwrap_or(trimmed);
    bare.to_ascii_lowercase()
}

fn measure(text: &str, font: &PreparedFont, size: f64) -> f64 {
    text.chars()
        .map(|ch| font.width_of(ch) as f64 * size / 1000.0)
        .sum()
}

/// How far a line of `line_width` starts from the block's left edge.
///
/// A line wider than the block (a single word that could not wrap) is never
/// shifted left of the origin: `max(0.0)` keeps it inside the block's start.
fn align_shift(align: TextAlign, line_width: f64, width: f64) -> f64 {
    let spare = (width - line_width).max(0.0);
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => spare / 2.0,
        TextAlign::Right => spare,
    }
}

fn wrap(text: &str, font: &PreparedFont, size: f64, width: f64) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let words: Vec<&str> = paragraph.split_whitespace().collect();
        if words.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in words {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if line.is_empty() || measure(&candidate, font, size) <= width {
                line = candidate;
            } else {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> PreparedFont {
        PreparedFont {
            resource: "F1".to_string(),
            first_char: 32,
            widths: vec![500; 96],
            missing_width: 500,
            codes: None,
        }
    }

    #[test]
    fn words_wrap_at_the_block_width() {
        let lines = wrap("one two three", &font(), 10.0, 10.0);
        assert!(lines.len() >= 2);
        assert_eq!(lines.join(" "), "one two three");
    }

    #[test]
    fn explicit_newlines_survive_the_reflow() {
        let lines = wrap("first\nsecond", &font(), 10.0, 100.0);
        assert_eq!(lines, vec!["first".to_string(), "second".to_string()]);
    }

    #[test]
    fn a_subset_prefix_does_not_change_the_font_match() {
        assert_eq!(font_key("ABCDEF+SourceSans3"), font_key("SourceSans3"));
    }

    #[test]
    fn alignment_keeps_every_line_inside_the_block_width() {
        assert_eq!(align_shift(TextAlign::Left, 40.0, 100.0), 0.0);
        assert_eq!(align_shift(TextAlign::Center, 40.0, 100.0), 30.0);
        assert_eq!(align_shift(TextAlign::Right, 40.0, 100.0), 60.0);
        assert_eq!(align_shift(TextAlign::Right, 120.0, 100.0), 0.0);
        assert_eq!(align_shift(TextAlign::Center, 120.0, 100.0), 0.0);
        assert_eq!(TextAlign::default(), TextAlign::Left);
    }

    #[test]
    fn an_embedded_face_uses_its_widths_and_two_byte_codes() {
        let embedded = PreparedFont {
            resource: "FR94F0".to_string(),
            first_char: 0,
            widths: vec![0, 1000, 2000],
            missing_width: 0,
            codes: Some(BTreeMap::from([('A', 1u16), ('B', 2)])),
        };
        assert_eq!(measure("AB", &embedded, 10.0), 30.0);
        let mut builder = ContentBuilder::new();
        embedded.show(&mut builder, "AB");
        assert_eq!(builder.as_str(), "<00010002> Tj\n");
    }
}
