//! FR-94: subset a user-supplied face and embed it with a `/ToUnicode` map.
//!
//! The face file is a TrueType (`glyf`/`loca`) font the user points at with
//! `--font-file`. Nothing is downloaded and nothing is guessed: a missing or
//! unreadable path is a refusal that names the expected path, an OpenType/CFF
//! face is refused, and a character with no cmap entry is refused with the
//! character that could not be mapped.
//!
//! **The subsetter lives in `libellus-text`.** That crate's `subset` module is
//! the one sfnt parser in the workspace, so the widths measured for shaping and
//! the widths written into a `/W` array cannot disagree. This module owns only
//! the PDF side: the embedded file, the CIDFontType2 descendant, the
//! `/ToUnicode` CMap and the page resource entry.
//!
//! This module writes no PDF of its own. It adds objects to the grafted
//! document the single write path already owns and registers the font on that
//! page's `/Resources`, so a refusal here leaves the user's file untouched.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::pdf::objects;

/// What the embedding promise does not cover.
///
/// The dialog and the CLI both print this. A user who sees "font embedded"
/// should not be left believing every writing system now works.
pub const FONT_SUBSET_LIMITATION: &str = "The face is subset to the characters in this edited block. TrueType outlines only; OpenType/CFF faces and characters the face does not map are refused rather than replaced with a blank glyph.";

/// The face the user asked for. `path` is printed verbatim when it is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFace {
    pub name: String,
    pub path: PathBuf,
}

/// A condition that makes embedding impossible, with a stable code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontRefusal {
    FaceNameEmpty,
    FontFileMissing { path: PathBuf },
    FontFileUnreadable { path: PathBuf },
    NotTrueType,
    TableMissing { table: &'static str },
    TableDamaged { table: &'static str },
    CmapMissing,
    GlyphMissing { ch: char },
    TextEmpty,
    TooManyGlyphs { count: usize },
    NoResources { page: u32 },
}

impl FontRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            FontRefusal::FaceNameEmpty => "font_name_empty",
            FontRefusal::FontFileMissing { .. } => "font_file_missing",
            FontRefusal::FontFileUnreadable { .. } => "font_file_unreadable",
            FontRefusal::NotTrueType => "not_truetype",
            FontRefusal::TableMissing { .. } => "font_table_missing",
            FontRefusal::TableDamaged { .. } => "font_table_damaged",
            FontRefusal::CmapMissing => "font_cmap_missing",
            FontRefusal::GlyphMissing { .. } => "glyph_missing",
            FontRefusal::TextEmpty => "text_empty",
            FontRefusal::TooManyGlyphs { .. } => "too_many_glyphs",
            FontRefusal::NoResources { .. } => "page_resources_unreadable",
        }
    }

    pub fn message(&self) -> String {
        match self {
            FontRefusal::FaceNameEmpty => {
                "--font needs a non-empty face name. It is written into /BaseFont.".to_string()
            }
            FontRefusal::FontFileMissing { path } => format!(
                "The face file {} does not exist. Supply a TrueType file with --font-file.",
                path.display()
            ),
            FontRefusal::FontFileUnreadable { path } => format!(
                "The face file {} could not be read, so no font was embedded.",
                path.display()
            ),
            FontRefusal::NotTrueType => {
                "The face file is not a TrueType sfnt: only glyf/loca outlines can be subset here."
                    .to_string()
            }
            FontRefusal::TableMissing { table } => {
                format!("The face has no {table} table, so it cannot be subset safely.")
            }
            FontRefusal::TableDamaged { table } => {
                format!("The face's {table} table is damaged, so it was not embedded.")
            }
            FontRefusal::CmapMissing => {
                "The face has no Unicode cmap, so its characters cannot be mapped to glyphs."
                    .to_string()
            }
            FontRefusal::GlyphMissing { ch } => format!(
                "The face has no glyph for U+{:04X} ({ch}), so the block was not changed.",
                *ch as u32
            ),
            FontRefusal::TextEmpty => {
                "There is no text to subset, so no font was embedded.".to_string()
            }
            FontRefusal::TooManyGlyphs { count } => format!(
                "The block needs {count} glyphs and a TrueType face can address at most 65535."
            ),
            FontRefusal::NoResources { page } => format!(
                "Page {page} has no writable /Resources dictionary, so the embedded face cannot be selected."
            ),
        }
    }

    pub fn error(&self) -> CoreError {
        let code = if matches!(self, FontRefusal::TableDamaged { .. }) {
            ErrorCode::Damaged
        } else {
            ErrorCode::Unsupported
        };
        CoreError::new(code)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

/// What the caller needs to draw the replacement with the embedded face.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedFont {
    /// Resource key added to the page's `/Resources /Font`.
    pub resource: String,
    /// `/BaseFont`, including the six-letter subset tag.
    pub base_font: String,
    /// One CID per character in the block.
    pub codes: BTreeMap<char, u16>,
    /// Thousandths of an em per CID, indexed by glyph id.
    pub widths: Vec<i64>,
    /// Glyphs in the subset, including `.notdef`.
    pub glyph_count: u32,
}

/// Reads the face, builds the subset and adds its font objects to `doc`.
pub fn embed(
    doc: &mut Document,
    page_id: ObjectId,
    page: u32,
    face: &FontFace,
    text: &str,
) -> CoreResult<EmbeddedFont> {
    if face.name.trim().is_empty() {
        return Err(FontRefusal::FaceNameEmpty.error());
    }
    let bytes = std::fs::read(&face.path).map_err(|_| {
        if face.path.exists() {
            FontRefusal::FontFileUnreadable {
                path: face.path.clone(),
            }
            .error()
        } else {
            FontRefusal::FontFileMissing {
                path: face.path.clone(),
            }
            .error()
        }
    })?;

    let subset =
        libellus_text::subset(&bytes, text).map_err(|refusal| from_text_refusal(refusal).error())?;
    let base_font = base_font_name(&face.name);

    let mut file_dict = Dictionary::new();
    objects::set_object(
        &mut file_dict,
        b"Length1",
        objects::integer_object(subset.bytes.len() as i64),
    );
    let file_id = objects::add_object(
        doc,
        Object::Stream(objects::make_stream(file_dict, subset.bytes)),
    );

    let bbox: Vec<Object> = subset
        .bbox
        .iter()
        .map(|value| objects::real_object(*value as f64 * subset.em_scale))
        .collect();
    let mut descriptor = Dictionary::new();
    objects::set_object(&mut descriptor, b"Type", objects::name_object("FontDescriptor"));
    objects::set_object(
        &mut descriptor,
        b"FontName",
        objects::name_object(&base_font),
    );
    objects::set_object(&mut descriptor, b"Flags", objects::integer_object(32));
    objects::set_object(&mut descriptor, b"FontBBox", objects::array_object(bbox));
    objects::set_object(
        &mut descriptor,
        b"ItalicAngle",
        objects::integer_object(subset.italic_angle as i64),
    );
    objects::set_object(
        &mut descriptor,
        b"Ascent",
        objects::integer_object((subset.ascender as f64 * subset.em_scale).round() as i64),
    );
    objects::set_object(
        &mut descriptor,
        b"Descent",
        objects::integer_object((subset.descender as f64 * subset.em_scale).round() as i64),
    );
    objects::set_object(
        &mut descriptor,
        b"CapHeight",
        objects::integer_object((subset.cap_height as f64 * subset.em_scale).round() as i64),
    );
    objects::set_object(&mut descriptor, b"StemV", objects::integer_object(80));
    objects::set_ref(&mut descriptor, b"FontFile2", file_id);
    let descriptor_id = objects::add_object(doc, Object::Dictionary(descriptor));

    let mut system_info = Dictionary::new();
    objects::set_object(
        &mut system_info,
        b"Registry",
        objects::string_object(b"Adobe".to_vec()),
    );
    objects::set_object(
        &mut system_info,
        b"Ordering",
        objects::string_object(b"Identity".to_vec()),
    );
    objects::set_object(&mut system_info, b"Supplement", objects::integer_object(0));

    let mut by_code: Vec<(u16, i64)> = subset
        .codes
        .values()
        .map(|code| (*code, subset.widths[*code as usize]))
        .collect();
    by_code.sort();
    let widths: Vec<Object> = by_code
        .into_iter()
        .map(|(code, width)| {
            objects::array_object(vec![
                objects::integer_object(code as i64),
                objects::array_object(vec![objects::integer_object(width)]),
            ])
        })
        .collect();

    let mut descendant = Dictionary::new();
    objects::set_object(&mut descendant, b"Type", objects::name_object("Font"));
    objects::set_object(
        &mut descendant,
        b"Subtype",
        objects::name_object("CIDFontType2"),
    );
    objects::set_object(&mut descendant, b"BaseFont", objects::name_object(&base_font));
    objects::set_object(
        &mut descendant,
        b"CIDSystemInfo",
        Object::Dictionary(system_info),
    );
    objects::set_ref(&mut descendant, b"FontDescriptor", descriptor_id);
    objects::set_object(&mut descendant, b"DW", objects::integer_object(1000));
    objects::set_object(&mut descendant, b"W", objects::array_object(widths));
    objects::set_object(
        &mut descendant,
        b"CIDToGIDMap",
        objects::name_object("Identity"),
    );
    let descendant_id = objects::add_object(doc, Object::Dictionary(descendant));

    let cmap_id = objects::add_object(
        doc,
        Object::Stream(objects::make_stream(
            Dictionary::new(),
            to_unicode(&subset.codes),
        )),
    );

    let mut type0 = Dictionary::new();
    objects::set_object(&mut type0, b"Type", objects::name_object("Font"));
    objects::set_object(&mut type0, b"Subtype", objects::name_object("Type0"));
    objects::set_object(&mut type0, b"BaseFont", objects::name_object(&base_font));
    objects::set_object(
        &mut type0,
        b"Encoding",
        objects::name_object("Identity-H"),
    );
    objects::set_object(
        &mut type0,
        b"DescendantFonts",
        objects::array_object(vec![objects::ref_of(descendant_id)]),
    );
    objects::set_ref(&mut type0, b"ToUnicode", cmap_id);
    let type0_id = objects::add_object(doc, Object::Dictionary(type0));

    let resource = register(doc, page_id, page, type0_id)?;
    Ok(EmbeddedFont {
        resource,
        base_font,
        codes: subset.codes,
        widths: subset.widths,
        glyph_count: subset.glyph_count,
    })
}

pub(crate) fn from_text_refusal(refusal: libellus_text::TextRefusal) -> FontRefusal {
    use libellus_text::TextRefusal;
    match refusal {
        TextRefusal::NotTrueType => FontRefusal::NotTrueType,
        TextRefusal::TableMissing(table) => FontRefusal::TableMissing { table },
        TextRefusal::TableDamaged(table) => FontRefusal::TableDamaged { table },
        TextRefusal::CmapMissing => FontRefusal::CmapMissing,
        TextRefusal::GlyphMissing(ch) => FontRefusal::GlyphMissing { ch },
        TextRefusal::TextEmpty => FontRefusal::TextEmpty,
        TextRefusal::TooManyGlyphs(count) => FontRefusal::TooManyGlyphs { count },
    }
}

// ---------------------------------------------------------------------------
// PDF plumbing
// ---------------------------------------------------------------------------

fn base_font_name(face: &str) -> String {
    let safe: String = face
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '_'))
        .collect();
    let safe = if safe.is_empty() {
        "EmbeddedFont".to_string()
    } else {
        safe
    };
    let mut tag = String::new();
    for ch in safe.chars().filter(|ch| ch.is_ascii_alphanumeric()) {
        if tag.len() == 6 {
            break;
        }
        tag.push(ch.to_ascii_uppercase());
    }
    while tag.len() < 6 {
        tag.push('X');
    }
    format!("{tag}+{safe}")
}

fn to_unicode(codes: &BTreeMap<char, u16>) -> Vec<u8> {
    let mut pairs: Vec<(u16, char)> = codes.iter().map(|(ch, gid)| (*gid, *ch)).collect();
    pairs.sort_unstable();
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for chunk in pairs.chunks(100) {
        let _ = writeln!(out, "{} beginbfchar", chunk.len());
        for (code, ch) in chunk {
            let mut units = [0u16; 2];
            let hex: String = ch
                .encode_utf16(&mut units)
                .iter()
                .map(|unit| format!("{unit:04X}"))
                .collect();
            let _ = writeln!(out, "<{:04X}> <{hex}>", *code);
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out.into_bytes()
}

fn register(
    doc: &mut Document,
    page_id: ObjectId,
    page: u32,
    font_id: ObjectId,
) -> CoreResult<String> {
    let missing = FontRefusal::NoResources { page };
    let mut used = BTreeSet::new();
    if let Some(resources) = crate::pdf::inherit::resolve(doc, page_id).resources.as_ref() {
        if let Some(dict) = objects::dict_of(doc, resources) {
            if let Some(fonts) = objects::dict_get(dict, b"Font")
                .and_then(|value| objects::dict_of(doc, value))
            {
                for (key, _) in objects::dict_entries(fonts) {
                    used.insert(String::from_utf8_lossy(key).into_owned());
                }
            }
        }
    }
    let mut index = 0u32;
    let resource = loop {
        let candidate = format!("FR94F{index}");
        if !used.contains(&candidate) {
            break candidate;
        }
        index += 1;
    };

    let existing_resources = {
        let page_dict = objects::dictionary_of(doc, page_id).ok_or_else(|| missing.error())?;
        match objects::dict_get(page_dict, b"Resources") {
            Some(Object::Reference(id)) if objects::dictionary_of(doc, *id).is_some() => {
                Some(Object::Reference(*id))
            }
            other => other.cloned(),
        }
    };
    let resources_id = match existing_resources {
        Some(Object::Reference(id)) => id,
        other => {
            let dict = other
                .as_ref()
                .and_then(|value| objects::dict_of(doc, value))
                .cloned()
                .unwrap_or_else(Dictionary::new);
            let id = objects::add_object(doc, Object::Dictionary(dict));
            let page_dict = objects::dictionary_mut(doc, page_id).ok_or_else(|| missing.error())?;
            objects::set_ref(page_dict, b"Resources", id);
            id
        }
    };

    let existing_fonts = {
        let resources = objects::dictionary_of(doc, resources_id).ok_or_else(|| missing.error())?;
        match objects::dict_get(resources, b"Font") {
            Some(Object::Reference(id)) if objects::dictionary_of(doc, *id).is_some() => {
                Some(Object::Reference(*id))
            }
            other => other.cloned(),
        }
    };
    let fonts_id = match existing_fonts {
        Some(Object::Reference(id)) => id,
        other => {
            let dict = other
                .as_ref()
                .and_then(|value| objects::dict_of(doc, value))
                .cloned()
                .unwrap_or_else(Dictionary::new);
            let id = objects::add_object(doc, Object::Dictionary(dict));
            let resources =
                objects::dictionary_mut(doc, resources_id).ok_or_else(|| missing.error())?;
            objects::set_ref(resources, b"Font", id);
            id
        }
    };
    let fonts = objects::dictionary_mut(doc, fonts_id).ok_or_else(|| missing.error())?;
    objects::set_object(fonts, resource.as_bytes(), objects::ref_of(font_id));
    Ok(resource)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_to_unicode_map_uses_utf16_for_supplementary_characters() {
        let codes = BTreeMap::from([('\u{1F600}', 1u16)]);
        let text = String::from_utf8(to_unicode(&codes)).expect("cmap text");
        assert!(text.contains("<0001> <D83DDE00>"), "{text}");
    }

    #[test]
    fn a_subset_tag_is_six_uppercase_letters() {
        assert_eq!(base_font_name("Source Sans 3"), "SOURCE+SourceSans3");
        assert_eq!(base_font_name("A"), "AAAAAA+A");
    }

    #[test]
    fn a_missing_file_reports_the_expected_path() {
        let path = PathBuf::from("C:\\fonts\\missing.ttf");
        let refusal = if path.exists() {
            FontRefusal::FontFileUnreadable { path: path.clone() }
        } else {
            FontRefusal::FontFileMissing { path: path.clone() }
        };
        assert!(refusal.message().contains("C:\\fonts\\missing.ttf"));
    }

    #[test]
    fn a_text_refusal_maps_to_the_same_code() {
        let refusal = from_text_refusal(libellus_text::TextRefusal::GlyphMissing('م'));
        assert_eq!(refusal.code(), "glyph_missing");
        assert!(refusal.message().contains("U+0645"));
        let not_font = from_text_refusal(libellus_text::TextRefusal::NotTrueType);
        assert_eq!(not_font.code(), "not_truetype");
    }
}
