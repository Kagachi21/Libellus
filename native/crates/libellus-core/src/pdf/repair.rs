//! Repair a damaged cross-reference table or page tree (FR-67).
//!
//! The invariant this module protects: **repair never invents content.** It
//! recovers the objects that are still parseable, rebuilds a fresh
//! cross-reference table by handing the result to the one serialiser, and
//! rebuilds the page tree from the `/Type /Page` objects when the original tree
//! no longer walks. A page whose content stream was lost comes back blank, and
//! the report says so rather than pretending the page was restored.
//!
//! Two paths, because most damaged files are only damaged in one place:
//!
//! - **`Document::load_mem` succeeds.** The object table parsed; only the page
//!   tree may be broken. That case rebuilds the tree in place and keeps every
//!   object, including those inside object streams that a raw scan cannot see.
//! - **`Document::load_mem` fails.** The cross-reference table is gone, so the
//!   raw bytes are scanned for `N G obj … endobj` sequences with a small
//!   tolerant parser written here. Objects stored in object streams are not
//!   recoverable by a raw scan — that limit is stated in the report.
//!
//! Encrypted input is refused: every string and stream would be ciphertext, so
//! a "repaired" file would be structurally valid and unreadable.

use std::collections::BTreeSet;

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::pdf::objects;

/// The one sentence every repair report carries.
pub const REPAIR_LIMITATION: &str = "Repair rebuilds the cross-reference table and the page tree and drops objects that cannot be parsed. It does not reconstruct content streams: a page whose content was lost comes back blank, objects stored in object streams cannot be recovered by a raw scan, and trailer metadata is not restored.";

/// What the repair pass reconstructed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairReport {
    /// Objects written into the repaired document from recovered data.
    pub objects_rebuilt: u32,
    /// `obj` markers whose body could not be parsed and were dropped.
    pub objects_dropped: u32,
    /// Pages the repaired page tree points at.
    pub pages_recovered: u32,
    /// True when a new `/Catalog` was created because none was recovered.
    pub catalog_rebuilt: bool,
    /// True when a new `/Pages` node was created from the `/Type /Page` objects.
    pub page_tree_rebuilt: bool,
    /// True when the cross-reference table came from a raw scan rather than the
    /// original table.
    pub xref_rebuilt: bool,
}

/// Repairs `bytes` and returns the rebuilt document and what was reconstructed.
///
/// The caller serialises the document through `pdf::save::serialise` and writes
/// the bytes through `pdf::atomic::write`; this function touches no file.
pub fn repair(bytes: &[u8]) -> CoreResult<(Document, RepairReport)> {
    if crate::pdf::load::trailer_has(bytes, b"/Encrypt") {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message(
                "Repair does not open encrypted files, because their strings and streams are ciphertext. Remove the password first, then repair.",
            )
            .with_detail("encrypted input"));
    }

    if let Ok(mut doc) = Document::load_mem(bytes) {
        let pages = page_tree_pages(&doc);
        if !pages.is_empty() {
            let report = RepairReport {
                pages_recovered: u32::try_from(pages.len()).unwrap_or(u32::MAX),
                ..RepairReport::default()
            };
            return Ok((doc, report));
        }
        // The object table parsed but the page tree does not walk. Rebuild it
        // from the Page objects the table still holds.
        let page_ids = page_objects(&doc);
        let (catalog_rebuilt, page_tree_rebuilt, pages_recovered) =
            rebuild_page_tree(&mut doc, &page_ids);
        let report = RepairReport {
            objects_rebuilt: 0,
            objects_dropped: 0,
            pages_recovered,
            catalog_rebuilt,
            page_tree_rebuilt,
            xref_rebuilt: false,
        };
        return Ok((doc, report));
    }

    let scanned = scan_objects(bytes);
    if scanned.objects.is_empty() {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("No PDF objects could be recovered from this file.")
            .with_detail(format!("dropped={}", scanned.dropped)));
    }

    let mut doc = Document::with_version("1.7");
    let mut max_number = 0u32;
    let mut objects_rebuilt = 0u32;
    for (id, object) in scanned.objects {
        max_number = max_number.max(id.0);
        let _replaced = doc.objects.insert(id, object);
        objects_rebuilt = objects_rebuilt.saturating_add(1);
    }
    doc.max_id = max_number;

    let page_ids = page_objects(&doc);
    let (catalog_rebuilt, page_tree_rebuilt, pages_recovered) =
        rebuild_page_tree(&mut doc, &page_ids);

    let report = RepairReport {
        objects_rebuilt,
        objects_dropped: scanned.dropped,
        pages_recovered,
        catalog_rebuilt,
        page_tree_rebuilt,
        xref_rebuilt: true,
    };
    Ok((doc, report))
}

/// Repairs `bytes` and serialises the rebuilt document through the one
/// serialiser. The caller writes the returned bytes; this touches no file.
pub fn repair_bytes(bytes: &[u8]) -> CoreResult<(Vec<u8>, RepairReport)> {
    let (mut doc, report) = repair(bytes)?;
    let repaired = crate::pdf::save::serialise(&mut doc)?;
    Ok((repaired, report))
}

// ---------------------------------------------------------------------------
// Page tree
// ---------------------------------------------------------------------------

/// The catalog id: the trailer's `/Root` when it names a Catalog, otherwise the
/// first Catalog object in the table (the scanned path has no trailer yet).
fn find_catalog(doc: &Document) -> Option<ObjectId> {
    if let Some(id) = objects::catalog_id(doc) {
        if let Some(dict) = objects::dictionary_of(doc, id) {
            if objects::get_name(dict, b"Type") == Some("Catalog") {
                return Some(id);
            }
        }
    }
    doc.objects.iter().find_map(|(id, object)| match object {
        Object::Dictionary(dict) if objects::get_name(dict, b"Type") == Some("Catalog") => {
            Some(*id)
        }
        _ => None,
    })
}

/// The pages the existing tree walks to, or an empty vector when it is broken.
fn page_tree_pages(doc: &Document) -> Vec<ObjectId> {
    let Some(catalog_id) = find_catalog(doc) else {
        return Vec::new();
    };
    let Some(catalog) = objects::dictionary_of(doc, catalog_id) else {
        return Vec::new();
    };
    let Some(pages_id) = objects::dict_get(catalog, b"Pages".as_slice())
        .and_then(objects::object_id)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut visited = BTreeSet::new();
    if walk_pages_node(doc, pages_id, &mut out, &mut visited, 0) {
        out
    } else {
        Vec::new()
    }
}

fn walk_pages_node(
    doc: &Document,
    id: ObjectId,
    out: &mut Vec<ObjectId>,
    visited: &mut BTreeSet<ObjectId>,
    depth: u32,
) -> bool {
    if depth > 64 || !visited.insert(id) {
        return false;
    }
    let Some(dict) = objects::dictionary_of(doc, id) else {
        return false;
    };
    match objects::get_name(dict, b"Type") {
        Some("Pages") => {
            let Some(kids) = objects::get_array(dict, b"Kids".as_slice()) else {
                return false;
            };
            for kid in kids {
                let Some(kid_id) = objects::object_id(kid) else {
                    return false;
                };
                if !walk_pages_node(doc, kid_id, out, visited, depth + 1) {
                    return false;
                }
            }
            true
        }
        Some("Page") => {
            out.push(id);
            true
        }
        _ => false,
    }
}

/// Every object whose dictionary says `/Type /Page`, in object-number order.
fn page_objects(doc: &Document) -> Vec<ObjectId> {
    let mut ids: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter_map(|(id, object)| match object {
            Object::Dictionary(dict) if objects::get_name(dict, b"Type") == Some("Page") => {
                Some(*id)
            }
            _ => None,
        })
        .collect();
    ids.sort();
    ids
}

/// Replaces the page tree with one `/Pages` node over `page_ids`.
///
/// Returns `(catalog_rebuilt, page_tree_rebuilt, pages_recovered)`. The catalog
/// is reused when one exists, and its `/Pages` entry is repointed; a missing
/// catalog is created and set as the trailer's `/Root`.
fn rebuild_page_tree(doc: &mut Document, page_ids: &[ObjectId]) -> (bool, bool, u32) {
    let pages_id = objects::reserve_id(doc);
    let mut pages = Dictionary::new();
    objects::set_object(
        &mut pages,
        b"Type".as_slice(),
        objects::name_object("Pages"),
    );
    let kids: Vec<Object> = page_ids.iter().map(|id| objects::ref_of(*id)).collect();
    objects::set_object(&mut pages, b"Kids".as_slice(), objects::array_object(kids));
    objects::set_object(
        &mut pages,
        b"Count".as_slice(),
        objects::integer_object(i64::try_from(page_ids.len()).unwrap_or(i64::MAX)),
    );
    objects::set_object_at(doc, pages_id, objects::dict_object(pages));

    for page_id in page_ids {
        if let Some(dict) = objects::dictionary_mut(doc, *page_id) {
            objects::set_ref(dict, b"Parent".as_slice(), pages_id);
        }
    }

    let (catalog_id, catalog_rebuilt) = match find_catalog(doc) {
        Some(id) => match objects::dictionary_mut(doc, id) {
            Some(dict) => {
                objects::set_ref(dict, b"Pages".as_slice(), pages_id);
                (id, false)
            }
            None => (new_catalog(doc, pages_id), true),
        },
        None => (new_catalog(doc, pages_id), true),
    };
    objects::trailer_set(doc, b"Root".as_slice(), objects::ref_of(catalog_id));

    let pages_recovered = u32::try_from(page_ids.len()).unwrap_or(u32::MAX);
    (catalog_rebuilt, true, pages_recovered)
}

fn new_catalog(doc: &mut Document, pages_id: ObjectId) -> ObjectId {
    let mut catalog = Dictionary::new();
    objects::set_object(
        &mut catalog,
        b"Type".as_slice(),
        objects::name_object("Catalog"),
    );
    objects::set_ref(&mut catalog, b"Pages".as_slice(), pages_id);
    objects::add_object(doc, objects::dict_object(catalog))
}

// ---------------------------------------------------------------------------
// Raw object scan
// ---------------------------------------------------------------------------

const MAX_DEPTH: u32 = 64;
const MAX_ENTRIES: usize = 100_000;

struct Scanned {
    objects: Vec<(ObjectId, Object)>,
    dropped: u32,
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: u32,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8], pos: usize) -> Self {
        Self {
            bytes,
            pos,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        loop {
            while let Some(byte) = self.peek() {
                if matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.peek() == Some(b'%') {
                while let Some(byte) = self.peek() {
                    if byte == b'\n' || byte == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn starts_with(&self, text: &[u8]) -> bool {
        self.bytes[self.pos..].starts_with(text)
    }

    fn consume_keyword(&mut self, keyword: &[u8]) -> bool {
        if !self.starts_with(keyword) {
            return false;
        }
        let after = self.bytes.get(self.pos + keyword.len()).copied();
        if !is_delimiter_or_ws(after) {
            return false;
        }
        self.pos += keyword.len();
        true
    }
}

fn is_delimiter_or_ws(byte: Option<u8>) -> bool {
    match byte {
        None => true,
        Some(byte) => matches!(
            byte,
            b' ' | b'\t'
                | b'\r'
                | b'\n'
                | 0x0c
                | 0
                | b'/'
                | b'['
                | b']'
                | b'<'
                | b'>'
                | b'('
                | b')'
                | b'%'
                | b'{'
                | b'}'
        ),
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Finds every `N G obj` header and parses the object after it.
fn scan_objects(bytes: &[u8]) -> Scanned {
    let mut objects: Vec<(ObjectId, Object)> = Vec::new();
    let mut dropped = 0u32;
    let mut cursor = Cursor::new(bytes, 0);

    while let Some((number, generation, body_start)) = next_object_header(&mut cursor) {
        let mut parser = Cursor::new(bytes, body_start);
        match parse_indirect_object(&mut parser) {
            Some(object) if keep_recovered(&object) => {
                objects.push(((number, generation as u16), object));
                cursor.pos = parser.pos;
            }
            Some(_) => {
                // A cross-reference stream or object stream is structural: the
                // rebuilt table replaces it, so it is neither kept nor a loss.
                cursor.pos = parser.pos;
            }
            None => {
                dropped = dropped.saturating_add(1);
                cursor.pos = body_start;
            }
        }
    }

    Scanned { objects, dropped }
}

fn keep_recovered(object: &Object) -> bool {
    match object {
        Object::Dictionary(dict) => !is_structural_dict(dict),
        Object::Stream(stream) => !is_structural_dict(&stream.dict),
        _ => true,
    }
}

fn is_structural_dict(dict: &Dictionary) -> bool {
    matches!(
        objects::get_name(dict, b"Type"),
        Some("XRef") | Some("ObjStm")
    )
}

/// Reads the digits before `obj` at `obj_pos`: `N G obj`.
fn header_numbers(bytes: &[u8], obj_pos: usize) -> Option<(u32, u32)> {
    let mut index = obj_pos;
    // Generation.
    index = skip_back_ws(bytes, index);
    let gen_end = index;
    while index > 0 && bytes[index - 1].is_ascii_digit() {
        index -= 1;
    }
    if index == gen_end {
        return None;
    }
    let generation: u32 = std::str::from_utf8(&bytes[index..gen_end]).ok()?.parse().ok()?;
    if generation > u32::from(u16::MAX) {
        return None;
    }
    // Whitespace between the two numbers.
    let after_ws = skip_back_ws(bytes, index);
    if after_ws == index {
        return None;
    }
    index = after_ws;
    // Object number.
    let num_end = index;
    while index > 0 && bytes[index - 1].is_ascii_digit() {
        index -= 1;
    }
    if index == num_end {
        return None;
    }
    let number: u32 = std::str::from_utf8(&bytes[index..num_end]).ok()?.parse().ok()?;
    if number == 0 {
        return None;
    }
    Some((number, generation))
}

fn skip_back_ws(bytes: &[u8], mut index: usize) -> usize {
    while index > 0 && matches!(bytes[index - 1], b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0) {
        index -= 1;
    }
    index
}

/// Advances `cursor` past the next `N G obj` header and returns it.
fn next_object_header(cursor: &mut Cursor) -> Option<(u32, u32, usize)> {
    let bytes = cursor.bytes;
    let mut index = cursor.pos;
    while index + 3 <= bytes.len() {
        if &bytes[index..index + 3] == b"obj"
            && is_delimiter_or_ws(bytes.get(index + 3).copied())
            && (index == 0 || is_delimiter_or_ws(Some(bytes[index - 1])))
        {
            if let Some((number, generation)) = header_numbers(bytes, index) {
                cursor.pos = index + 3;
                return Some((number, generation, index + 3));
            }
        }
        index += 1;
    }
    cursor.pos = bytes.len();
    None
}

fn parse_indirect_object(cursor: &mut Cursor) -> Option<Object> {
    cursor.skip_ws();
    let object = parse_object(cursor)?;
    cursor.skip_ws();
    if cursor.consume_keyword(b"stream") {
        let stream = parse_stream_body(cursor, object)?;
        cursor.skip_ws();
        let _ = cursor.consume_keyword(b"endobj");
        return Some(stream);
    }
    let _ = cursor.consume_keyword(b"endobj");
    Some(object)
}

fn parse_stream_body(cursor: &mut Cursor, object: Object) -> Option<Object> {
    let Object::Dictionary(dict) = object else {
        return None;
    };
    // The `stream` keyword is followed by CRLF or LF (a lone CR is tolerated).
    match cursor.peek() {
        Some(b'\r') => {
            cursor.pos += 1;
            if cursor.peek() == Some(b'\n') {
                cursor.pos += 1;
            }
        }
        Some(b'\n') => cursor.pos += 1,
        _ => return None,
    }
    let start = cursor.pos;
    let declared = match objects::dict_get(&dict, b"Length".as_slice()) {
        Some(Object::Integer(length)) if *length >= 0 => Some(*length as usize),
        _ => None,
    };

    let (content_end, after_stream) = match declared {
        Some(length) if start.saturating_add(length) <= cursor.bytes.len() => {
            let end = start + length;
            let mut after = end;
            if cursor.bytes.get(after) == Some(&b'\r') {
                after += 1;
                if cursor.bytes.get(after) == Some(&b'\n') {
                    after += 1;
                }
            } else if cursor.bytes.get(after) == Some(&b'\n') {
                after += 1;
            }
            if cursor.bytes[after..].starts_with(b"endstream") {
                (end, after + b"endstream".len())
            } else {
                find_endstream(cursor.bytes, start)?
            }
        }
        _ => find_endstream(cursor.bytes, start)?,
    };

    cursor.pos = after_stream;
    let content = cursor.bytes[start..content_end].to_vec();
    Some(Object::Stream(objects::make_stream(dict, content)))
}

/// Searches for `endstream`, trimming one EOL before it as the specification says.
fn find_endstream(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    let marker = b"endstream";
    let relative = bytes
        .get(start..)?
        .windows(marker.len())
        .position(|window| window == marker)?;
    let mut end = start + relative;
    if end > start && bytes[end - 1] == b'\n' {
        end -= 1;
        if end > start && bytes[end - 1] == b'\r' {
            end -= 1;
        }
    } else if end > start && bytes[end - 1] == b'\r' {
        end -= 1;
    }
    Some((end, start + relative + marker.len()))
}

fn parse_object(cursor: &mut Cursor) -> Option<Object> {
    if cursor.depth >= MAX_DEPTH {
        return None;
    }
    cursor.depth += 1;
    let result = parse_object_inner(cursor);
    cursor.depth -= 1;
    result
}

fn parse_object_inner(cursor: &mut Cursor) -> Option<Object> {
    cursor.skip_ws();
    let byte = cursor.peek()?;
    match byte {
        b'<' if cursor.starts_with(b"<<") => {
            cursor.pos += 2;
            parse_dictionary(cursor).map(Object::Dictionary)
        }
        b'<' => parse_hex_string(cursor),
        b'[' => parse_array(cursor),
        b'(' => parse_literal_string(cursor),
        b'/' => parse_name_bytes(cursor).map(Object::Name),
        b't' if cursor.consume_keyword(b"true") => Some(Object::Boolean(true)),
        b'f' if cursor.consume_keyword(b"false") => Some(Object::Boolean(false)),
        b'n' if cursor.consume_keyword(b"null") => Some(Object::Null),
        b'+' | b'-' | b'.' | b'0'..=b'9' => parse_number(cursor),
        _ => None,
    }
}

fn parse_dictionary(cursor: &mut Cursor) -> Option<Dictionary> {
    let mut dict = Dictionary::new();
    let mut entries = 0usize;
    loop {
        cursor.skip_ws();
        if cursor.starts_with(b">>") {
            cursor.pos += 2;
            return Some(dict);
        }
        if cursor.peek().is_none() || entries >= MAX_ENTRIES {
            return None;
        }
        let key = parse_name_bytes(cursor)?;
        let value = parse_object(cursor)?;
        dict.set(key, value);
        entries += 1;
    }
}

fn parse_name_bytes(cursor: &mut Cursor) -> Option<Vec<u8>> {
    if cursor.peek() != Some(b'/') {
        return None;
    }
    cursor.pos += 1;
    let mut out = Vec::new();
    while let Some(byte) = cursor.peek() {
        if is_delimiter_or_ws(Some(byte)) {
            break;
        }
        if byte == b'#' {
            let high = cursor
                .bytes
                .get(cursor.pos + 1)
                .copied()
                .and_then(hex_value);
            let low = cursor
                .bytes
                .get(cursor.pos + 2)
                .copied()
                .and_then(hex_value);
            match (high, low) {
                (Some(high), Some(low)) => {
                    out.push(high * 16 + low);
                    cursor.pos += 3;
                    continue;
                }
                _ => return None,
            }
        }
        out.push(byte);
        cursor.pos += 1;
    }
    Some(out)
}

fn parse_number(cursor: &mut Cursor) -> Option<Object> {
    let start = cursor.pos;
    while let Some(byte) = cursor.peek() {
        if byte.is_ascii_digit() || byte == b'+' || byte == b'-' || byte == b'.' {
            cursor.pos += 1;
        } else {
            break;
        }
    }
    let token = std::str::from_utf8(&cursor.bytes[start..cursor.pos]).ok()?;
    if token.is_empty() {
        return None;
    }
    if !token.contains('.') {
        let value: i64 = token.parse().ok()?;
        // `N G R` is a reference; anything else after the integer means the
        // integer stands alone.
        let save = cursor.pos;
        cursor.skip_ws();
        let gen_start = cursor.pos;
        while let Some(byte) = cursor.peek() {
            if byte.is_ascii_digit() {
                cursor.pos += 1;
            } else {
                break;
            }
        }
        if cursor.pos > gen_start {
            if let Ok(generation) =
                std::str::from_utf8(&cursor.bytes[gen_start..cursor.pos]).unwrap_or("").parse::<u32>()
            {
                cursor.skip_ws();
                if cursor.peek() == Some(b'R')
                    && is_delimiter_or_ws(cursor.bytes.get(cursor.pos + 1).copied())
                {
                    if value > 0 && value <= i64::from(u32::MAX) && generation <= u32::from(u16::MAX)
                    {
                        cursor.pos += 1;
                        return Some(Object::Reference((value as u32, generation as u16)));
                    }
                }
            }
        }
        cursor.pos = save;
        return Some(Object::Integer(value));
    }
    let value: f32 = token.parse().ok()?;
    Some(Object::Real(value))
}

fn parse_literal_string(cursor: &mut Cursor) -> Option<Object> {
    if cursor.peek() != Some(b'(') {
        return None;
    }
    cursor.pos += 1;
    let mut out = Vec::new();
    let mut depth = 1u32;
    while let Some(byte) = cursor.peek() {
        cursor.pos += 1;
        match byte {
            b'\\' => {
                let next = cursor.peek()?;
                cursor.pos += 1;
                match next {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'(' => out.push(b'('),
                    b')' => out.push(b')'),
                    b'\\' => out.push(b'\\'),
                    b'\r' => {
                        if cursor.peek() == Some(b'\n') {
                            cursor.pos += 1;
                        }
                    }
                    b'\n' => {}
                    b'0'..=b'7' => {
                        let mut value = u32::from(next - b'0');
                        for _ in 0..2 {
                            match cursor.peek() {
                                Some(digit @ b'0'..=b'7') => {
                                    value = value * 8 + u32::from(digit - b'0');
                                    cursor.pos += 1;
                                }
                                _ => break,
                            }
                        }
                        out.push((value & 0xFF) as u8);
                    }
                    other => out.push(other),
                }
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(Object::String(out, StringFormat::Literal));
                }
                out.push(b')');
            }
            other => out.push(other),
        }
    }
    None
}

fn parse_hex_string(cursor: &mut Cursor) -> Option<Object> {
    if cursor.peek() != Some(b'<') {
        return None;
    }
    cursor.pos += 1;
    let mut digits: Vec<u8> = Vec::new();
    while let Some(byte) = cursor.peek() {
        cursor.pos += 1;
        if byte == b'>' {
            if digits.len() % 2 == 1 {
                digits.push(0);
            }
            let mut out = Vec::with_capacity(digits.len() / 2);
            for pair in digits.chunks(2) {
                out.push(pair[0] * 16 + pair[1]);
            }
            return Some(Object::String(out, StringFormat::Hexadecimal));
        }
        if byte.is_ascii_whitespace() {
            continue;
        }
        digits.push(hex_value(byte)?);
    }
    None
}

fn parse_array(cursor: &mut Cursor) -> Option<Object> {
    if cursor.peek() != Some(b'[') {
        return None;
    }
    cursor.pos += 1;
    let mut items: Vec<Object> = Vec::new();
    loop {
        cursor.skip_ws();
        if cursor.peek() == Some(b']') {
            cursor.pos += 1;
            return Some(Object::Array(items));
        }
        if cursor.peek().is_none() || items.len() >= MAX_ENTRIES {
            return None;
        }
        items.push(parse_object(cursor)?);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::load;

    fn two_page_document() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = objects::reserve_id(&mut doc);
        let mut page_ids = Vec::new();
        for index in 0..2 {
            let content_id = objects::add_object(
                &mut doc,
                Object::Stream(objects::make_stream(
                    Dictionary::new(),
                    format!("BT (page-{}) Tj ET", index + 1).into_bytes(),
                )),
            );
            let mut page = Dictionary::new();
            objects::set_object(&mut page, b"Type".as_slice(), objects::name_object("Page"));
            objects::set_ref(&mut page, b"Parent".as_slice(), pages_id);
            objects::set_object(
                &mut page,
                b"MediaBox".as_slice(),
                objects::array_object(vec![
                    objects::integer_object(0),
                    objects::integer_object(0),
                    objects::integer_object(612),
                    objects::integer_object(792),
                ]),
            );
            objects::set_ref(&mut page, b"Contents".as_slice(), content_id);
            let page_id = objects::add_object(&mut doc, objects::dict_object(page));
            page_ids.push(objects::ref_of(page_id));
        }
        let mut pages = Dictionary::new();
        objects::set_object(&mut pages, b"Type".as_slice(), objects::name_object("Pages"));
        objects::set_object(&mut pages, b"Kids".as_slice(), objects::array_object(page_ids));
        objects::set_object(&mut pages, b"Count".as_slice(), objects::integer_object(2));
        objects::set_object_at(&mut doc, pages_id, objects::dict_object(pages));
        let mut catalog = Dictionary::new();
        objects::set_object(
            &mut catalog,
            b"Type".as_slice(),
            objects::name_object("Catalog"),
        );
        objects::set_ref(&mut catalog, b"Pages".as_slice(), pages_id);
        let catalog_id = objects::add_object(&mut doc, objects::dict_object(catalog));
        objects::trailer_set(&mut doc, b"Root".as_slice(), objects::ref_of(catalog_id));
        doc
    }

    /// Points `startxref` at a bogus offset so the parser must scan.
    fn break_startxref(bytes: &mut [u8]) {
        let marker = b"startxref";
        let position = bytes
            .windows(marker.len())
            .rposition(|window| window == marker)
            .expect("fixture has a startxref");
        for byte in bytes.iter_mut().skip(position + marker.len()) {
            if byte.is_ascii_digit() {
                *byte = b'9';
            }
        }
    }

    #[test]
    fn an_intact_file_reports_nothing_rebuilt() {
        let mut doc = two_page_document();
        let bytes = crate::pdf::save::serialise(&mut doc).expect("serialise");
        let (_, report) = repair(&bytes).expect("repair an intact file");
        assert_eq!(report.objects_rebuilt, 0);
        assert_eq!(report.pages_recovered, 2);
        assert!(!report.xref_rebuilt);
        assert!(!report.page_tree_rebuilt);
    }

    #[test]
    fn a_broken_xref_is_rebuilt_from_the_raw_objects() {
        let mut doc = two_page_document();
        let mut bytes = crate::pdf::save::serialise(&mut doc).expect("serialise");
        break_startxref(&mut bytes);

        let (mut repaired, report) = repair(&bytes).expect("repair a broken xref");
        assert!(report.xref_rebuilt);
        assert!(report.objects_rebuilt > 0);
        assert_eq!(report.pages_recovered, 2);

        let repaired_bytes = crate::pdf::save::serialise(&mut repaired).expect("serialise");
        let ctx = load::load_bytes(&repaired_bytes, None).expect("the repaired file loads");
        assert_eq!(ctx.page_count(), 2);
    }

    #[test]
    fn a_broken_page_tree_is_rebuilt_from_the_page_objects() {
        let mut doc = two_page_document();
        // Empty the Pages node's /Kids so the tree walks to zero pages while the
        // two Page objects stay in the table.
        let pages_id = doc
            .objects
            .iter()
            .find_map(|(id, object)| match object {
                Object::Dictionary(dict)
                    if objects::get_name(dict, b"Type") == Some("Pages") =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .expect("pages node");
        if let Some(dict) = objects::dictionary_mut(&mut doc, pages_id) {
            objects::set_object(
                dict,
                b"Kids".as_slice(),
                objects::array_object(Vec::new()),
            );
            objects::set_object(dict, b"Count".as_slice(), objects::integer_object(0));
        }
        let bytes = crate::pdf::save::serialise(&mut doc).expect("serialise");

        let (mut repaired, report) = repair(&bytes).expect("repair a broken page tree");
        assert!(report.page_tree_rebuilt);
        assert!(!report.xref_rebuilt);
        assert_eq!(report.pages_recovered, 2);

        let repaired_bytes = crate::pdf::save::serialise(&mut repaired).expect("serialise");
        let ctx = load::load_bytes(&repaired_bytes, None).expect("the repaired file loads");
        assert_eq!(ctx.page_count(), 2);
    }

    #[test]
    fn the_scanner_reads_strings_names_and_references() {
        let source = b"1 0 obj\n<< /Type /Catalog /Name /A#20B /Lit (a \\(nested\\) \\101 string) /Hex <48656C6C6F> /Ref 2 0 R /Nums [1 2.5 -3 true false null] >>\nendobj\n";
        let scanned = scan_objects(source);
        assert_eq!(scanned.dropped, 0);
        assert_eq!(scanned.objects.len(), 1);
        let ((number, generation), object) = &scanned.objects[0];
        assert_eq!((*number, *generation), (1, 0));
        let Object::Dictionary(dict) = object else {
            panic!("expected a dictionary");
        };
        assert_eq!(objects::get_name(dict, b"Type"), Some("Catalog"));
        assert_eq!(
            objects::get_name(dict, b"Name"),
            Some("A B"),
            "a #20 escape decodes to a space"
        );
        assert_eq!(
            objects::get_string_bytes(dict, b"Lit"),
            Some(&b"a (nested) A string"[..]),
            "the literal string unescapes parentheses and the octal escape"
        );
        assert_eq!(
            objects::get_string_bytes(dict, b"Hex"),
            Some(&b"Hello"[..])
        );
        match objects::dict_get(dict, b"Ref".as_slice()) {
            Some(Object::Reference(id)) => assert_eq!(*id, (2, 0)),
            other => panic!("expected a reference, got {other:?}"),
        }
        let Some(Object::Array(items)) = objects::dict_get(dict, b"Nums".as_slice()) else {
            panic!("expected an array");
        };
        assert_eq!(items.len(), 6);
        assert_eq!(items[0], Object::Integer(1));
        assert_eq!(items[1], Object::Real(2.5));
        assert_eq!(items[2], Object::Integer(-3));
        assert_eq!(items[3], Object::Boolean(true));
        assert_eq!(items[4], Object::Boolean(false));
        assert_eq!(items[5], Object::Null);
    }

    #[test]
    fn a_stream_with_a_wrong_length_falls_back_to_endstream() {
        let source = b"4 0 obj\n<< /Length 9999 >>\nstream\nhello world\nendstream\nendobj\n";
        let scanned = scan_objects(source);
        assert_eq!(scanned.objects.len(), 1);
        let ((number, _), object) = &scanned.objects[0];
        assert_eq!(*number, 4);
        match object {
            Object::Stream(stream) => {
                assert_eq!(stream.content, b"hello world");
            }
            other => panic!("expected a stream, got {other:?}"),
        }
    }
}
