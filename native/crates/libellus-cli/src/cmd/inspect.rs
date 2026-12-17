//! `inspect <file> [--json] [--media]` — what ended up in the file. The
//! acceptance instrument for every later batch.
//!
//! The invariant this module protects: **it reports the file, not the intent.**
//! Everything here is read back out of the object graph that was written: the
//! `/Rotate` the resolver finds, the `/CropBox` if any node declares one, the
//! `/Annots` array's subtypes and whether each carries `/AP`, and a histogram of
//! the operator tokens in the decoded content stream. That is why `T-17` through
//! `T-25` can be judged at all — "the file contains `/Subtype /Highlight` with an
//! `/AP` form XObject" stops being a claim about the code and becomes a line of
//! output.
//!
//! Four decisions worth stating, because each of them is a place a report can lie:
//!
//! - **`/Rotate` is reported raw and normalised, and "absent" is distinguished
//!   from "zero".** The resolver deliberately does not normalise (`pdf::mod`), and
//!   a page that declares nothing is not the same fact as a page that declares `0`
//!   — a writer that emits `/Rotate 0` where the source had no key has changed the
//!   document.
//! - **An absent `/CropBox` is reported as `null`, not as the media box.** The
//!   specification resolves it, and that resolution belongs to whoever builds a
//!   page box. Filling it in here would erase the difference the crop tool needs.
//! - **The operator histogram is a histogram of operators, not of tokens.** A
//!   `Tj` inside a string literal is text, not an operator; a `/Name` and a number
//!   are operands. The lexer below skips comments, literal strings with their
//!   escapes, hex strings, names, arrays and numbers, and skips an inline image's
//!   binary payload whole — otherwise every image on a page contributes hundreds of
//!   nonsense "operators" that are actually compressed pixels.
//! - **A stream that cannot be decoded is reported, not guessed at.** If any
//!   stream under `/Contents` fails to decompress, `decoded` is false and the
//!   histogram describes the bytes as stored. A silent histogram over
//!   `FlateDecode` output would be meaningless and would look authoritative.
//!
//! Nothing is pinned and nothing is written: `inspect` reads the bytes once and
//! parses them once.

use std::collections::BTreeMap;

use lopdf::Object;

use libellus_core::annot::scan as annot_scan;
use libellus_core::error::ErrorCode;
use libellus_core::geom::Rotation;
use libellus_core::media;
use libellus_core::pdf::objects;
use libellus_core::pdf::PdfCtx;

use crate::args::InspectArgs;
use crate::cmd::{at_page, parse as parse_pdf, read_bytes, sniff};
use crate::output::{
    emit_json, emit_text, AnnotReport, AttachmentItemReport, AttachmentsReport, ContentReport,
    ExtGStateReport, FieldsReport, ImageItemReport, ImagesReport, InspectContentReport,
    InspectPage, InspectReport, MediaItemReport, MediaReport, OutlineNodeReport, OutlineReport,
    PageContentText, PageResourcesReport, RectReport, ResourceImageReport, REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, CommandResult, EngineError};

/// How much of one page's decoded content is scanned.
///
/// A page whose content stream is larger than this is not a page, it is a bug or a
/// scan dumped as a content stream. The cap keeps a 300 MB file from turning a
/// diagnostic into a memory event, and `truncated` says so rather than the report
/// quietly describing a prefix as if it were the whole.
const MAX_CONTENT_BYTES: usize = 32 * 1024 * 1024;

pub fn run(args: &InspectArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let version = sniff(&bytes)?;
    let context = parse_pdf(&bytes)?;

    if args.images {
        let items = libellus_core::image_inventory(&context.doc, &context.pages)
            .into_iter()
            .map(ImageItemReport::of)
            .collect();
        let report = ImagesReport {
            schema_version: REPORT_SCHEMA_VERSION,
            path: args.input.to_string_lossy().to_string(),
            items,
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    if args.fields {
        let fields = libellus_core::inspect_fields(&context.doc, &context.pages);
        let report = FieldsReport {
            schema_version: REPORT_SCHEMA_VERSION,
            path: args.input.to_string_lossy().to_string(),
            fields,
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    if args.media {
        let items = media::inventory(&context.doc, &context.pages)
            .into_iter()
            .map(|item| MediaItemReport {
                page: item.page,
                subtype: item.kind.as_str().to_string(),
                rect: item.rect.map(RectReport::of),
                label: item.label,
            })
            .collect();
        let report = MediaReport {
            schema_version: REPORT_SCHEMA_VERSION,
            path: args.input.to_string_lossy().to_string(),
            items,
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    if args.outline {
        let entries = libellus_core::pdf::outline::read(&context.doc, &context.pages)
            .iter()
            .map(|node| OutlineNodeReport::of(node, 0))
            .collect();
        let report = OutlineReport {
            schema_version: REPORT_SCHEMA_VERSION,
            path: args.input.to_string_lossy().to_string(),
            entries,
            limitation: libellus_core::OUTLINE_LIMITATION.to_string(),
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    if args.attachments {
        let items = libellus_core::list_attachments(&context.doc)
            .iter()
            .map(AttachmentItemReport::of)
            .collect();
        let report = AttachmentsReport {
            schema_version: REPORT_SCHEMA_VERSION,
            path: args.input.to_string_lossy().to_string(),
            items,
            limitation: libellus_core::PORTFOLIO_LIMITATION.to_string(),
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    if args.content {
        let mut pages: Vec<PageContentText> = Vec::with_capacity(context.page_count());
        for index in 0..context.page_count() {
            let Some(dict) = context.page_dict(index) else {
                return Err(at_page(
                    EngineError::new(ErrorCode::Damaged).with_message(format!(
                        "Page {} is not in the file's page tree.",
                        one_based(index)
                    )),
                    index,
                ));
            };
            pages.push(page_content_text(&context, dict, one_based(index)));
        }
        let report = InspectContentReport {
            schema_version: REPORT_SCHEMA_VERSION,
            path: args.input.to_string_lossy().to_string(),
            pages,
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    let mut pages: Vec<InspectPage> = Vec::with_capacity(context.page_count());
    for index in 0..context.page_count() {
        // `at_page` adds the page reached to a damaged-input error, which is what
        // acceptance criterion 7 of `T-04` asks for: "damaged past page 37" tells a
        // user where to look on a 400-page proof, and "damaged" does not.
        let page = page_report(&context, index).map_err(|error| at_page(error, index))?;
        pages.push(page);
    }

    let report = InspectReport {
        schema_version: REPORT_SCHEMA_VERSION,
        path: args.input.to_string_lossy().to_string(),
        version: version.to_string(),
        // A `PdfCtx` cannot be encrypted — `load_bytes` refuses before it exists —
        // so the only value this field can hold on a parsed document is `false`.
        encrypted: false,
        page_count: count_as_u32(context.page_count()),
        pages,
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

// ---------------------------------------------------------------------------
// One page
// ---------------------------------------------------------------------------

fn page_report(context: &PdfCtx, index: usize) -> Result<InspectPage, EngineError> {
    let dict = match context.page_dict(index) {
        Some(dict) => dict,
        None => {
            return Err(EngineError::new(ErrorCode::Damaged).with_message(format!(
                "Page {} is not in the file's page tree.",
                one_based(index)
            )))
        }
    };

    // `page_dict` above already proved the page is in the tree, so `None` here is
    // unreachable. It is still an error rather than `Inherited::default()`: a
    // defaulted set would print `/Rotate 0` and `none` for a page whose attributes
    // were never read, which is a report that looks like a measurement. `probe`
    // answers the same case the same way.
    let inherited = match context.inherited(index) {
        Some(inherited) => inherited,
        None => {
            return Err(EngineError::new(ErrorCode::Damaged).with_message(format!(
                "Page {} is not in the file's page tree.",
                one_based(index)
            )))
        }
    };

    let (annots, annots_total, annots_truncated) = annot_reports(context, index, one_based(index));
    let resources = resources_report(context, inherited.resources.as_ref());

    Ok(InspectPage {
        index: one_based(index),
        rotate: inherited.rotate,
        rotate_normalised: Rotation::from_degrees(inherited.rotate).degrees(),
        rotate_declared: inherited.rotate_found,
        media_box: inherited.media_box.map(RectReport::of),
        crop_box: inherited.crop_box.map(RectReport::of),
        user_unit: inherited.user_unit,
        annots,
        annots_total,
        annots_truncated,
        content: content_report(context, dict),
        resources,
    })
}

// ---------------------------------------------------------------------------
// Annotations
// ---------------------------------------------------------------------------

/// The `/Annots` entries of one page, plus the total and whether the list was cut.
///
/// Projected from `annot::scan::page`, the same scan `annot --list` reads, so
/// the two commands cannot report different sets for the same page. The scan
/// already applies `limits::MAX_ANNOTS_PER_PAGE`, the same ceiling the plan
/// enforces, so a page that could be written can always be described in full.
fn annot_reports(
    context: &PdfCtx,
    index: usize,
    page_number: u32,
) -> (Vec<AnnotReport>, u32, bool) {
    let Some(page_id) = context.pages.get(index).copied() else {
        return (Vec::new(), 0, false);
    };
    let scan = annot_scan::page(&context.doc, page_id, page_number);
    let annots = scan
        .items
        .into_iter()
        .map(|item| AnnotReport {
            subtype: item.subtype,
            has_ap: item.has_ap,
            ap_keys: item.ap_keys,
            rect: item.rect.map(RectReport::of),
            flags: item.flags,
        })
        .collect();
    (annots, scan.total, scan.truncated)
}

// ---------------------------------------------------------------------------
// Resources
// ---------------------------------------------------------------------------

/// How deep a form-inside-form resource walk goes before it stops.
const MAX_RESOURCE_DEPTH: u8 = 4;

/// The image XObjects and alpha states a page's drawn marks name.
///
/// The walk starts at the page's (possibly inherited) `/Resources` and follows
/// each Form XObject's own `/Resources`, because an overlay — an image stamp, a
/// translucent watermark — is wrapped in a form whose resources carry the image
/// and the `/ExtGState`. Stopping at the page dictionary would report neither.
fn resources_report(
    context: &PdfCtx,
    inherited_resources: Option<&Object>,
) -> PageResourcesReport {
    let mut report = PageResourcesReport::default();
    if let Some(resources) = inherited_resources {
        walk_resources(&context.doc, resources, "page", 0, &mut report);
    }
    report
}

fn walk_resources(
    doc: &lopdf::Document,
    resources: &Object,
    source: &str,
    depth: u8,
    out: &mut PageResourcesReport,
) {
    if depth > MAX_RESOURCE_DEPTH {
        return;
    }
    let Some(dict) = objects::dict_of(doc, resources) else {
        return;
    };

    if let Some(entry) = objects::dict_get(dict, b"ExtGState") {
        if let Some(states) = objects::dict_of(doc, entry) {
            for (key, value) in objects::dict_entries(states) {
                let Some(state) = objects::dict_of(doc, value) else {
                    continue;
                };
                out.ext_g_state.push(ExtGStateReport {
                    name: String::from_utf8_lossy(key).into_owned(),
                    ca: objects::get_real(state, b"ca"),
                    ca_stroke: objects::get_real(state, b"CA"),
                    source: source.to_string(),
                });
            }
        }
    }

    if let Some(entry) = objects::dict_get(dict, b"XObject") {
        if let Some(xobjects) = objects::dict_of(doc, entry) {
            for (key, value) in objects::dict_entries(xobjects) {
                let name = String::from_utf8_lossy(key).into_owned();
                let Some(stream) = objects::as_stream(doc, value) else {
                    continue;
                };
                let subtype = objects::get_name(&stream.dict, b"Subtype").unwrap_or("");
                if subtype == "Image" {
                    out.images.push(ResourceImageReport {
                        name: name.clone(),
                        object: objects::object_id(value).map(|id| id.0).unwrap_or(0),
                        width: objects::get_int(&stream.dict, b"Width").unwrap_or(0).max(0) as u32,
                        height: objects::get_int(&stream.dict, b"Height").unwrap_or(0).max(0) as u32,
                        filter: objects::get_name(&stream.dict, b"Filter")
                            .unwrap_or("none")
                            .to_string(),
                        source: source.to_string(),
                    });
                } else if subtype == "Form" {
                    if let Some(nested) = objects::dict_get(&stream.dict, b"Resources") {
                        walk_resources(doc, nested, &name, depth.saturating_add(1), out);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Content as text
// ---------------------------------------------------------------------------

/// Decodes one page's `/Contents` into text for `inspect --content`.
fn page_content_text(
    context: &PdfCtx,
    dict: &lopdf::Dictionary,
    index: u32,
) -> PageContentText {
    let mut report = PageContentText {
        index,
        streams: 0,
        bytes: 0,
        decoded: true,
        truncated: false,
        text: String::new(),
    };
    let Some(entry) = objects::dict_get(dict, b"Contents") else {
        return report;
    };

    let mut collected: Vec<u8> = Vec::new();
    match objects::resolve(&context.doc, entry) {
        Some(Object::Array(items)) => {
            for item in items {
                if let Some(stream) = objects::as_stream(&context.doc, item) {
                    report.streams = report.streams.saturating_add(1);
                    let (bytes, was_decoded) = objects::stream_content(stream);
                    if !was_decoded {
                        report.decoded = false;
                    }
                    collected.extend_from_slice(&bytes);
                    collected.push(b'\n');
                }
            }
        }
        Some(other) => {
            if let Some(stream) = objects::as_stream(&context.doc, other) {
                report.streams = 1;
                let (bytes, was_decoded) = objects::stream_content(stream);
                if !was_decoded {
                    report.decoded = false;
                }
                collected.extend_from_slice(&bytes);
            }
        }
        None => return report,
    }

    if collected.len() > MAX_CONTENT_BYTES {
        report.truncated = true;
    }
    let scan = match collected.get(..MAX_CONTENT_BYTES) {
        Some(scan) => scan,
        None => collected.as_slice(),
    };
    report.bytes = scan.len() as u64;
    report.text = String::from_utf8_lossy(scan).into_owned();
    report
}

// ---------------------------------------------------------------------------
// Content stream
// ---------------------------------------------------------------------------

/// Decodes `/Contents` and counts the operators in it.
///
/// `/Contents` is either one stream or an array of streams; the specification says
/// an array is to be treated as one stream with the pieces concatenated, which is
/// what happens here (with a newline between them, so a token cannot be glued
/// across a boundary).
fn content_report(context: &PdfCtx, dict: &lopdf::Dictionary) -> ContentReport {
    let mut report = ContentReport {
        streams: 0,
        decoded: true,
        bytes: 0,
        truncated: false,
        operators: BTreeMap::new(),
        operator_total: 0,
    };

    let entry = match objects::dict_get(dict, b"Contents") {
        Some(entry) => entry,
        None => return report,
    };

    let mut collected: Vec<u8> = Vec::new();

    match objects::resolve(&context.doc, entry) {
        Some(Object::Array(items)) => {
            for item in items {
                if let Some(stream) = objects::as_stream(&context.doc, item) {
                    report.streams = report.streams.saturating_add(1);
                    append_stream(stream, &mut collected, &mut report.decoded);
                    collected.push(b'\n');
                }
            }
        }
        Some(other) => {
            if let Some(stream) = objects::as_stream(&context.doc, other) {
                report.streams = 1;
                append_stream(stream, &mut collected, &mut report.decoded);
            }
        }
        None => return report,
    }

    if collected.len() > MAX_CONTENT_BYTES {
        report.truncated = true;
    }
    let scan = match collected.get(..MAX_CONTENT_BYTES) {
        Some(scan) => scan,
        None => collected.as_slice(),
    };

    report.bytes = scan.len() as u64;
    scan_operators(scan, &mut report.operators);
    report.operator_total = report
        .operators
        .values()
        .copied()
        .fold(0u32, |sum, count| sum.saturating_add(count));

    report
}

/// Appends a stream's decoded bytes, recording whether decoding worked.
///
/// A stream with no `/Filter` decodes to itself, so the common case costs nothing.
/// A stream with a filter this build cannot handle keeps its stored bytes and
/// clears `decoded`, because a histogram over compressed bytes is noise presented
/// as a measurement.
///
/// The decoding itself is `pdf::objects::stream_content`, not a `lopdf` call
/// here: `libellus-core`'s rule is that every `lopdf` method lives in that one
/// file, so a signature change is a one-file fix. This function only decides
/// what a failure means to the report.
fn append_stream(stream: &lopdf::Stream, out: &mut Vec<u8>, decoded: &mut bool) {
    let (bytes, was_decoded) = objects::stream_content(stream);
    if !was_decoded {
        *decoded = false;
    }
    out.extend_from_slice(&bytes);
}

// ---------------------------------------------------------------------------
// The operator lexer
// ---------------------------------------------------------------------------

/// Counts every operator token in `content`.
///
/// A content stream is a sequence of operands followed by an operator. Distinguishing
/// them is the whole job: `1 0 0 1 72 720 Tm` has six numbers and one operator, and
/// `(Hello) Tj` has one string and one operator. So the lexer consumes the four
/// self-delimiting operand forms whole — literal strings, hex strings, names and
/// numbers — and counts only what is left.
fn scan_operators(content: &[u8], histogram: &mut BTreeMap<String, u32>) {
    let mut lexer = Lexer::new(content);

    loop {
        lexer.skip_space_and_comments();

        let byte = match lexer.peek() {
            Some(byte) => byte,
            None => return,
        };

        match byte {
            b'(' => skip_literal_string(&mut lexer),
            b'<' => {
                if lexer.peek_second() == Some(b'<') {
                    // A dictionary's angle brackets are delimiters, not an operand.
                    let _ = lexer.bump();
                    let _ = lexer.bump();
                } else {
                    skip_hex_string(&mut lexer);
                }
            }
            b'>' | b'[' | b']' | b'{' | b'}' => {
                let _ = lexer.bump();
            }
            b'/' => skip_name(&mut lexer),
            b')' => {
                // An unbalanced close paren in a user file. Step over it rather than
                // stopping: the rest of the stream is still worth reporting.
                let _ = lexer.bump();
            }
            _ => {
                let before = lexer.pos;
                let token = match read_regular(&mut lexer) {
                    Some(token) => token,
                    None => {
                        // `read_regular` has already stepped over the run, so
                        // stepping again here would skip the delimiter that ended
                        // it — and if that delimiter were `(`, the string after it
                        // would be read as operators. Step only when the run was
                        // empty, which is the one case that would otherwise spin.
                        if lexer.pos == before {
                            let _ = lexer.bump();
                        }
                        continue;
                    }
                };

                if is_operator_token(&token) {
                    let counter = histogram.entry(token.clone()).or_insert(0);
                    *counter = counter.saturating_add(1);

                    // An inline image's payload is binary and is not made of
                    // operators. `BI` opens it; the payload runs to the matching
                    // `EI` and is skipped whole.
                    if token == "BI" {
                        skip_inline_image(&mut lexer);
                    }
                }
            }
        }
    }
}

/// A cursor over content-stream bytes that never indexes past the end.
struct Lexer<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn peek(&self) -> Option<u8> {
        match self.bytes.get(self.pos) {
            Some(byte) => Some(*byte),
            None => None,
        }
    }

    fn peek_second(&self) -> Option<u8> {
        match self.bytes.get(self.pos.saturating_add(1)) {
            Some(byte) => Some(*byte),
            None => None,
        }
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos = self.pos.saturating_add(1);
        Some(byte)
    }

    /// Skips whitespace and `%` comments, repeatedly.
    fn skip_space_and_comments(&mut self) {
        loop {
            match self.peek() {
                Some(byte) if is_whitespace(byte) => {
                    self.pos = self.pos.saturating_add(1);
                }
                Some(b'%') => {
                    while let Some(byte) = self.bump() {
                        if byte == b'\n' || byte == b'\r' {
                            break;
                        }
                    }
                }
                _ => return,
            }
        }
    }
}

/// Consumes a `( … )` string, including nested parentheses and backslash escapes.
fn skip_literal_string(lexer: &mut Lexer<'_>) {
    let _open = lexer.bump();
    let mut depth: usize = 1;

    while let Some(byte) = lexer.bump() {
        match byte {
            // The escaped byte is consumed whatever it is, so `\)` does not close the
            // string and `\\` does not escape the next character twice.
            b'\\' => {
                let _escaped = lexer.bump();
            }
            b'(' => depth = depth.saturating_add(1),
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return;
                }
            }
            _ => {}
        }
    }
}

/// Consumes a `< … >` hex string.
fn skip_hex_string(lexer: &mut Lexer<'_>) {
    let _open = lexer.bump();
    while let Some(byte) = lexer.bump() {
        if byte == b'>' {
            return;
        }
    }
}

/// Consumes a `/Name`.
fn skip_name(lexer: &mut Lexer<'_>) {
    let _slash = lexer.bump();
    while let Some(byte) = lexer.peek() {
        if is_whitespace(byte) || is_delimiter(byte) {
            return;
        }
        lexer.pos = lexer.pos.saturating_add(1);
    }
}

/// Reads a run of regular characters as a UTF-8 string.
///
/// `None` for an empty run and for a run that is not valid UTF-8. Both cases mean
/// "this is not an operator I can name", and the caller steps over one byte and
/// carries on, so a stray high byte cannot stall the scan.
fn read_regular(lexer: &mut Lexer<'_>) -> Option<String> {
    let start = lexer.pos;
    while let Some(byte) = lexer.peek() {
        if is_whitespace(byte) || is_delimiter(byte) {
            break;
        }
        lexer.pos = lexer.pos.saturating_add(1);
    }

    if lexer.pos == start {
        return None;
    }

    let slice = lexer.bytes.get(start..lexer.pos)?;
    std::str::from_utf8(slice).ok().map(|text| text.to_string())
}

/// Skips an inline image's binary payload, from after `BI` to past `EI`.
///
/// The `EI` must be followed by whitespace or the end of the stream, which is the
/// only way to tell the operator from those two bytes occurring inside the pixel
/// data. If no such `EI` exists the rest of the stream is consumed: a truncated
/// inline image is not a reason to report a hundred nonsense operators.
fn skip_inline_image(lexer: &mut Lexer<'_>) {
    let bytes = lexer.bytes;
    let mut index = lexer.pos;

    while index < bytes.len() {
        let first = match bytes.get(index) {
            Some(byte) => *byte,
            None => break,
        };
        let second = match bytes.get(index.saturating_add(1)) {
            Some(byte) => *byte,
            None => break,
        };

        if first == b'E' && second == b'I' {
            let after = bytes.get(index.saturating_add(2));
            let terminates = match after {
                Some(byte) => is_whitespace(*byte),
                None => true,
            };
            if terminates {
                lexer.pos = index.saturating_add(2);
                return;
            }
        }

        index = index.saturating_add(1);
    }

    lexer.pos = bytes.len();
}

fn is_whitespace(byte: u8) -> bool {
    matches!(byte, 0x00 | 0x09 | 0x0a | 0x0c | 0x0d | 0x20)
}

fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// True when a regular token is an operator rather than an operand.
///
/// A number is an operand. `true`, `false` and `null` are keywords, not operators.
/// Everything else made of letters, digits, `*`, `'` and `"` is an operator: that is
/// exactly the character set the PDF specification gives operator names, which is
/// why `T*`, `f*`, `B*`, `b*`, `d0`, `d1`, `'` and `"` all fall out of the rule
/// rather than needing to be listed.
fn is_operator_token(token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    if matches!(token, "true" | "false" | "null") {
        return false;
    }
    if token.parse::<f64>().is_ok() {
        return false;
    }
    token
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'*' | b'\'' | b'"'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn histogram_of(content: &str) -> BTreeMap<String, u32> {
        let mut histogram: BTreeMap<String, u32> = BTreeMap::new();
        scan_operators(content.as_bytes(), &mut histogram);
        histogram
    }

    #[test]
    fn a_text_block_counts_its_operators_and_not_its_operands() {
        let content = "q BT /LBF1 48 Tf 0.55 0.55 0.55 rg 1 0 0 1 72 720 Tm (Hello) Tj ET Q";
        let histogram = histogram_of(content);

        assert_eq!(histogram.get("q"), Some(&1));
        assert_eq!(histogram.get("BT"), Some(&1));
        assert_eq!(histogram.get("Tf"), Some(&1));
        assert_eq!(histogram.get("rg"), Some(&1));
        assert_eq!(histogram.get("Tm"), Some(&1));
        assert_eq!(histogram.get("Tj"), Some(&1));
        assert_eq!(histogram.get("ET"), Some(&1));
        assert_eq!(histogram.get("Q"), Some(&1));
        // Operands must not appear as operators.
        assert_eq!(histogram.get("72"), None);
        assert_eq!(histogram.get("LBF1"), None);
        assert_eq!(histogram.get("0.55"), None);
    }

    #[test]
    fn an_operator_named_inside_a_string_is_not_counted() {
        let content = "(Tj Q ET) Tj";
        let histogram = histogram_of(content);
        assert_eq!(histogram.get("Tj"), Some(&1));
        assert_eq!(histogram.get("Q"), None);
        assert_eq!(histogram.get("ET"), None);
    }

    #[test]
    fn an_escaped_parenthesis_does_not_end_the_string() {
        let content = "(a \\) b Q) Tj";
        let histogram = histogram_of(content);
        assert_eq!(histogram.get("Tj"), Some(&1));
        assert_eq!(histogram.get("Q"), None);
    }

    #[test]
    fn a_comment_is_skipped_to_the_end_of_its_line() {
        let content = "% q Q Tj\nBT ET";
        let histogram = histogram_of(content);
        assert_eq!(histogram.get("BT"), Some(&1));
        assert_eq!(histogram.get("ET"), Some(&1));
        assert_eq!(histogram.get("q"), None);
    }

    #[test]
    fn a_hex_string_is_one_operand() {
        let content = "<48656C6C6F> Tj";
        let histogram = histogram_of(content);
        assert_eq!(histogram.get("Tj"), Some(&1));
        assert_eq!(histogram.len(), 1);
    }

    #[test]
    fn a_dictionary_in_a_marked_content_sequence_is_delimiters() {
        let content = "/Span << /ActualText (x) >> BDC EMC";
        let histogram = histogram_of(content);
        assert_eq!(histogram.get("BDC"), Some(&1));
        assert_eq!(histogram.get("EMC"), Some(&1));
    }

    #[test]
    fn an_inline_image_payload_is_skipped_whole() {
        // The payload between ID and EI contains bytes that would otherwise read as
        // operators.
        let content = "q BI /W 2 /H 2 /BPC 8 /CS /G ID \u{0}Q\u{0}Q EI Q";
        let histogram = histogram_of(content);
        assert_eq!(histogram.get("BI"), Some(&1));
        assert_eq!(histogram.get("q"), Some(&1));
        assert_eq!(histogram.get("Q"), Some(&1));
    }

    #[test]
    fn a_truncated_stream_stops_without_panicking() {
        for content in ["(", "(abc", "<abc", "/Name", "BI ID \u{1}\u{2}", "q Tj"] {
            let mut histogram: BTreeMap<String, u32> = BTreeMap::new();
            scan_operators(content.as_bytes(), &mut histogram);
        }
    }

    #[test]
    fn a_non_utf8_run_does_not_swallow_the_string_after_it() {
        // A stray high byte in a content stream is not valid UTF-8, so the run is
        // not an operator. The delimiter that ends the run must still be honoured:
        // if the scan stepped over the `(`, the text inside it would be counted.
        let mut content: Vec<u8> = vec![0xff, b'('];
        content.extend_from_slice(b"abc) Tj");
        let mut histogram: BTreeMap<String, u32> = BTreeMap::new();
        scan_operators(&content, &mut histogram);
        assert_eq!(histogram.get("Tj"), Some(&1));
        assert_eq!(histogram.get("abc"), None);
    }

    #[test]
    fn star_suffixed_and_quoted_operators_are_operators() {
        let histogram = histogram_of("T* f* B* b* d0 d1 ' \"");
        for operator in ["T*", "f*", "B*", "b*", "d0", "d1", "'", "\""] {
            assert_eq!(histogram.get(operator), Some(&1), "{operator} was not counted");
        }
    }

    #[test]
    fn a_negative_number_is_an_operand() {
        let histogram = histogram_of("-90 Td");
        assert_eq!(histogram.get("Td"), Some(&1));
        assert_eq!(histogram.get("-90"), None);
    }

    #[test]
    fn the_keywords_are_not_operators() {
        let histogram = histogram_of("true false null");
        assert!(histogram.is_empty());
    }
}
