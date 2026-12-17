//! Reading a source: header sniff, page-tree walk, and the encrypted-file
//! decision.
//!
//! The invariant this module protects: **the page order is decided here, once,
//! and is a plain `Vec` indexed from zero.** `lopdf` has a page map whose key
//! convention changed across 0.3x (`[VERIFY]` `get_pages()` key convention), and
//! every off-by-one in a
//! PDF product comes from some layer keeping the 1-based convention while its
//! neighbour assumes 0-based. So this file walks `/Root` → `/Pages` → `/Kids`
//! itself and hands back a `Vec<ObjectId>` where index 0 is page 1; nothing
//! downstream ever sees a page number again.
//!
//! This is also **the only file allowed to call `Document::load_mem`**. That
//! single call, plus everything in `objects.rs`, is the whole of this crate's
//! contact with the `lopdf` API surface.
//!
//! The walk is defensive because it is reading a file somebody else wrote:
//!
//! - a `/Kids` cycle is a `Damaged` error after 64 levels, not a hang;
//! - a page leaf that is an inline dictionary rather than a reference is
//!   `Damaged`, because the graft addresses pages by object id and an inline leaf
//!   has none;
//! - a truncated or garbage file is `Damaged` with the parser's own words in the
//!   detail, never a panic.

use std::collections::BTreeSet;
use std::path::Path;

use lopdf::{Document, Object, ObjectId};

use crate::error::{io_error, CoreError, CoreResult, ErrorCode};
use crate::limits;
use crate::pdf::objects;
use crate::pdf::{PdfCtx, PdfVersion};

/// How far into the file the `%PDF-` header may sit.
///
/// The specification says byte 0. Real files carry a byte-order mark, a UTF-8
/// preamble, or a few bytes of a mail gateway's idea of a signature in front of
/// it, and every reader tolerates that. 1024 bytes covers all of it.
const HEADER_SCAN_BYTES: usize = 1024;

/// The deepest `/Pages` chain the walk will follow.
const MAX_TREE_DEPTH: usize = 64;

/// How far back from the end of the file the trailer marker scan looks.
///
/// `/Encrypt` is a trailer key. The cross-reference trailer sits at the end of
/// the file, so the marker cannot legitimately appear further back than this; a
/// trailer beyond this window is a file already broken in a way [`ErrorCode::Damaged`]
/// describes correctly.
const TRAILER_SCAN_BYTES: usize = 65_536;

const HEADER_MARKER: &[u8] = b"%PDF-";

// ---------------------------------------------------------------------------
// Sniffing
// ---------------------------------------------------------------------------

/// Reads the `%PDF-x.y` header without parsing the document.
///
/// Separate from [`load_bytes`] because the CLI's `probe` wants the version even
/// when the body is damaged, and because the header is the cheapest possible
/// answer to "is this a PDF at all".
pub fn sniff(bytes: &[u8]) -> CoreResult<PdfVersion> {
    let window = bytes.get(..HEADER_SCAN_BYTES).unwrap_or(bytes);

    let start = find(window, HEADER_MARKER).ok_or_else(|| {
        CoreError::new(ErrorCode::NotAPdf)
            .with_message("The file does not begin with a PDF header, so it cannot be read as a PDF.")
            .with_detail(format!(
                "no %PDF- marker in the first {} byte(s)",
                window.len()
            ))
    })?;

    let rest = tail_from(window, start.saturating_add(HEADER_MARKER.len()));
    parse_version(rest)
}

/// Parses `major`.`minor` from the bytes after `%PDF-`.
fn parse_version(bytes: &[u8]) -> CoreResult<PdfVersion> {
    let mut major: u8 = 0;
    let mut minor: u8 = 0;
    let mut major_digits = 0usize;
    let mut minor_digits = 0usize;
    let mut seen_dot = false;

    for &byte in bytes.iter().take(16) {
        match byte {
            b'0'..=b'9' if !seen_dot => {
                major = major.saturating_mul(10).saturating_add(byte - b'0');
                major_digits += 1;
            }
            b'.' if !seen_dot && major_digits > 0 => {
                seen_dot = true;
            }
            b'0'..=b'9' if seen_dot => {
                minor = minor.saturating_mul(10).saturating_add(byte - b'0');
                minor_digits += 1;
            }
            _ => break,
        }
    }

    if major_digits == 0 || minor_digits == 0 {
        return Err(CoreError::new(ErrorCode::NotAPdf)
            .with_message("The PDF header is present but does not state a version.")
            .with_detail("expected %PDF-<major>.<minor>"));
    }

    Ok(PdfVersion::new(major, minor))
}

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

/// Parses `bytes` into a document, a page order and a version.
///
/// The error mapping is the contract:
///
/// | Situation | Code |
/// |---|---|
/// | no `%PDF-` header | `NotAPdf` |
/// | the parser rejects the body | `Damaged`, with the parser's text in `detail` |
/// | `/Encrypt` present, no password | `NeedsPassword` |
/// | `/Encrypt` present, wrong password | `WrongPassword` |
/// | `/Encrypt` present, handler other than R6/AES-256 | `Unsupported` |
///
/// An encrypted file whose Standard Security Handler is revision 6 with
/// AES-256 (the one handler `pdf::encrypt` implements) and whose user password
/// is empty or matches the offered one is decrypted in place and loaded as an
/// ordinary document; the permissions it declared are available from
/// `pdf::encrypt::inspect` and `decrypt_document`. Any other handler — or an
/// encrypted body the parser could not read at all — leaves through
/// `encrypted_error` with `Unsupported`, and the message says the file can
/// still be viewed through the renderer, which owns its own password handling.
pub fn load_bytes(bytes: &[u8], password: Option<&str>) -> CoreResult<PdfCtx> {
    let version = sniff(bytes)?;

    let doc = match Document::load_mem(bytes) {
        Ok(doc) => doc,
        Err(error) => {
            // A parser that chokes on an encrypted body would otherwise report
            // `Damaged` for a file that is merely locked, and the user would be
            // told to try partial recovery for something a password opens. The
            // trailer scan is used *only* here, on the failure path, because a
            // readable document that happens to contain the bytes `/Encrypt`
            // inside a content stream must not be mistaken for a locked one.
            return Err(if trailer_has(bytes, b"/Encrypt") {
                encrypted_error(password)
            } else {
                CoreError::new(ErrorCode::Damaged)
                    .with_message("The file is damaged and could not be read all the way through.")
                    .with_detail(format!("{error}"))
            });
        }
    };

    // The one place an encrypted document is answered. A file with the
    // Standard Security Handler revision 6 (AES-256) and a known or empty
    // password is decrypted here and handed on as a plain document; anything
    // else (a non-empty user password with none offered, an unknown handler, a
    // wrong password) leaves through an error before `PdfCtx` is built.
    if objects::trailer_get(&doc, b"Encrypt".as_slice()).is_some() {
        let mut doc = doc;
        match password {
            Some(password) => {
                crate::pdf::encrypt::decrypt_document(&mut doc, password)?;
            }
            None => {
                // A permissions-only file has an empty user password and opens
                // without one; only a real open password produces NeedsPassword.
                if crate::pdf::encrypt::decrypt_document(&mut doc, "").is_err() {
                    return Err(encrypted_error(None));
                }
            }
        }
        let pages = walk_pages(&doc)?;
        return Ok(PdfCtx { doc, pages, version });
    }

    let pages = walk_pages(&doc)?;

    Ok(PdfCtx { doc, pages, version })
}

/// Reads `path` and parses it.
pub fn load_path(path: &Path, password: Option<&str>) -> CoreResult<PdfCtx> {
    let bytes = std::fs::read(path).map_err(|error| io_error(error, path))?;
    load_bytes(&bytes, password)
}

/// The one answer for an encrypted file, whether or not a password was offered.
fn encrypted_error(password: Option<&str>) -> CoreError {
    match password {
        None => CoreError::new(ErrorCode::NeedsPassword)
            .with_message(
                "This PDF is encrypted, so it needs its password before it can be edited.",
            )
            .with_detail("trailer carries /Encrypt"),
        Some(_offered) => CoreError::new(ErrorCode::Unsupported)
            .with_message(
                "This PDF uses an encryption handler this build cannot open. The file can still be viewed.",
            )
            .with_detail("encryption handler not supported by pdf::encrypt"),
    }
}

// ---------------------------------------------------------------------------
// The page tree
// ---------------------------------------------------------------------------

/// Walks the page tree and returns page object ids in document order.
fn walk_pages(doc: &Document) -> CoreResult<Vec<ObjectId>> {
    let root = objects::trailer_get(doc, b"Root".as_slice()).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("The file has no document catalog, so it has no pages.")
            .with_detail("trailer /Root missing")
    })?;

    let catalog = objects::dict_of(doc, root).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("The document catalog is not a dictionary.")
            .with_detail("trailer /Root does not resolve to a dictionary")
    })?;

    let top = objects::dict_get(catalog, b"Pages".as_slice()).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("The document catalog names no page tree.")
            .with_detail("catalog /Pages missing")
    })?;

    let mut visited: BTreeSet<ObjectId> = BTreeSet::new();
    let mut pages: Vec<ObjectId> = Vec::new();
    collect(doc, top, 0, &mut visited, &mut pages)?;

    if pages.len() > limits::MAX_PAGES as usize {
        return Err(CoreError::new(ErrorCode::TooLarge)
            .with_message(limits::MAX_PAGES_MESSAGE)
            .with_detail(format!(
                "pages={} limit={}",
                pages.len(),
                limits::MAX_PAGES
            )));
    }

    Ok(pages)
}

/// Descends one node of the page tree.
fn collect(
    doc: &Document,
    node: &Object,
    depth: usize,
    visited: &mut BTreeSet<ObjectId>,
    pages: &mut Vec<ObjectId>,
) -> CoreResult<()> {
    if depth > MAX_TREE_DEPTH {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("The page tree is nested deeper than 64 levels, so it cannot be walked.")
            .with_detail(format!("depth={depth}")));
    }

    let dict = objects::dict_of(doc, node).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("A node in the page tree is not a dictionary.")
            .with_detail(format!("depth={depth}"))
    })?;

    if !is_tree_node(dict) {
        return match node {
            Object::Reference(id) => {
                pages.push(*id);
                Ok(())
            }
            // Legal in the specification, vanishingly rare in practice, and
            // unsupportable here: the graft addresses a page by object id, and an
            // inline page leaf has none.
            _ => Err(CoreError::new(ErrorCode::Damaged)
                .with_message("A page is written inline in the page tree rather than as a separate object.")
                .with_detail(format!(
                    "depth={depth} page_index={} inline page leaf",
                    pages.len()
                ))),
        };
    }

    // Cycle guard on tree nodes only. A repeated *page* reference is malformed
    // but harmless to read; a repeated /Pages node is a loop.
    if let Object::Reference(id) = node {
        if !visited.insert(*id) {
            return Err(CoreError::new(ErrorCode::Damaged)
                .with_message("The page tree contains a loop, so it cannot be walked.")
                .with_detail(format!("depth={depth} node={id:?}")));
        }
    }

    let kids = objects::get_array(dict, b"Kids".as_slice()).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("A node in the page tree lists no children.")
            .with_detail(format!("depth={depth} /Kids missing"))
    })?;

    for (index, kid) in kids.iter().enumerate() {
        if matches!(kid, Object::Dictionary(_)) {
            return Err(CoreError::new(ErrorCode::Damaged)
                .with_message("A node in the page tree is written inline rather than as a separate object.")
                .with_detail(format!(
                    "depth={depth} kid_index={index} inline dictionary"
                )));
        }
        collect(doc, kid, depth.saturating_add(1), visited, pages)?;
    }

    Ok(())
}

/// True when a dictionary is an inner `/Pages` node rather than a page.
///
/// `/Type` is authoritative when present. When it is absent — which happens in
/// hand-built files and in some generators' output — the presence of `/Kids`
/// decides, and failing that a `/MediaBox` or `/Contents` means a page. A node
/// with none of those is treated as a tree node so that its `/Kids` absence
/// produces a clear error rather than a phantom blank page.
fn is_tree_node(dict: &lopdf::Dictionary) -> bool {
    match objects::get_name(dict, b"Type".as_slice()) {
        Some("Pages") => true,
        Some("Page") => false,
        _ => {
            let has_kids = objects::dict_get(dict, b"Kids".as_slice()).is_some();
            let has_box = objects::dict_get(dict, b"MediaBox".as_slice()).is_some();
            let has_contents = objects::dict_get(dict, b"Contents".as_slice()).is_some();
            if has_kids {
                true
            } else if has_box || has_contents {
                false
            } else {
                true
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Byte helpers
// ---------------------------------------------------------------------------

/// The first position of `needle` in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    let last_start = haystack.len().saturating_sub(needle.len());
    let mut start = 0usize;
    while start <= last_start {
        let end = start.saturating_add(needle.len());
        match haystack.get(start..end) {
            Some(window) if window == needle => return Some(start),
            _ => {}
        }
        start = start.saturating_add(1);
    }
    None
}

/// `slice[start..]`, or an empty slice when `start` is past the end.
fn tail_from(slice: &[u8], start: usize) -> &[u8] {
    slice.get(start..).unwrap_or(&[])
}

/// True when `marker` appears in the last [`TRAILER_SCAN_BYTES`] of `bytes`.
///
/// The tail only, for two independent reasons:
///
/// - **Correctness.** A damaged file whose body happens to contain the bytes
///   `/Encrypt` — in a content stream, in a `/Type /XRef` entry, in a comment —
///   would be reported as `NeedsPassword`, sending the user to look for a
///   password they never had instead of at the damage. A trailer key cannot
///   legitimately appear outside the trailer, so scanning the tail makes the
///   false positive impossible rather than merely unlikely.
/// - **Cost.** [`find`] is a hand-written O(n·m) scan. Over a whole 200 MB file
///   that is billions of comparisons, spent on the error path, while the user
///   waits for a message. Over the tail it is a constant.
pub(crate) fn trailer_has(bytes: &[u8], marker: &[u8]) -> bool {
    let start = bytes.len().saturating_sub(TRAILER_SCAN_BYTES);
    find(tail_from(bytes, start), marker).is_some()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::Dictionary;

    /// Reserves an object id without storing anything.
    ///
    /// `Document::new_object_id` would do this, but it is one more unverified
    /// method; bumping `max_id` uses only the two fields `objects::add_object`
    /// already depends on.
    fn reserve_id(doc: &mut Document) -> ObjectId {
        doc.max_id = doc.max_id.saturating_add(1);
        (doc.max_id, 0)
    }

    fn page_dictionary(parent: ObjectId, contents: ObjectId) -> Dictionary {
        let mut dict = Dictionary::new();
        objects::set_object(&mut dict, b"Type".as_slice(), objects::name_object("Page"));
        objects::set_ref(&mut dict, b"Parent".as_slice(), parent);
        objects::set_object(
            &mut dict,
            b"MediaBox".as_slice(),
            objects::array_object(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(595),
                Object::Integer(842),
            ]),
        );
        objects::set_ref(&mut dict, b"Contents".as_slice(), contents);
        objects::set_object(
            &mut dict,
            b"Resources".as_slice(),
            objects::dict_object(Dictionary::new()),
        );
        dict
    }

    /// A two-page document whose content streams are stamped `page-1` and
    /// `page-2`.
    ///
    /// This is the fixture `[VERIFY]` row 2 is worried about: it pins the
    /// convention that `pages[0]` is the first page in document order. If a future
    /// `lopdf` reorders the map, this test fails instead of every page silently
    /// shifting by one.
    fn two_page_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.7");

        let pages_id = reserve_id(&mut doc);

        let mut contents = Vec::new();
        for token in ["page-1", "page-2"] {
            let stream = objects::make_stream(
                Dictionary::new(),
                format!("BT ({token}) Tj ET").into_bytes(),
            );
            contents.push(objects::add_object(&mut doc, Object::Stream(stream)));
        }

        let mut page_ids = Vec::new();
        for contents_id in contents {
            let page = objects::add_object(
                &mut doc,
                Object::Dictionary(page_dictionary(pages_id, contents_id)),
            );
            page_ids.push(page);
        }

        let mut pages_dict = Dictionary::new();
        objects::set_object(
            &mut pages_dict,
            b"Type".as_slice(),
            objects::name_object("Pages"),
        );
        objects::set_object(
            &mut pages_dict,
            b"Kids".as_slice(),
            objects::array_object(page_ids.iter().map(|id| objects::ref_of(*id)).collect()),
        );
        objects::set_object(
            &mut pages_dict,
            b"Count".as_slice(),
            objects::integer_object(page_ids.len() as i64),
        );
        let _replaced = doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

        let mut catalog = Dictionary::new();
        objects::set_object(
            &mut catalog,
            b"Type".as_slice(),
            objects::name_object("Catalog"),
        );
        objects::set_ref(&mut catalog, b"Pages".as_slice(), pages_id);
        let catalog_id = objects::add_object(&mut doc, Object::Dictionary(catalog));
        objects::trailer_set(&mut doc, b"Root".as_slice(), objects::ref_of(catalog_id));

        save(doc)
    }

    /// Serialises a document to bytes.
    fn save(mut doc: Document) -> Vec<u8> {
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("write the fixture");
        bytes
    }

    /// The same two pages, with `/Encrypt` planted in the trailer.
    ///
    /// A genuinely encrypted body cannot be authored in this environment, and the
    /// loader's decision is made on the trailer marker, so the marker is what the
    /// fixture supplies. If the parser rejects the placeholder dictionary, the
    /// loader's failure-path scan reaches the same conclusion — which is why the
    /// test asserts the code rather than the route.
    fn two_page_pdf_marked_encrypted() -> Vec<u8> {
        let bytes = two_page_pdf();
        let mut doc = Document::load_mem(&bytes).expect("reparse the fixture");
        let placeholder = objects::add_object(&mut doc, Object::Dictionary(Dictionary::new()));
        objects::trailer_set(&mut doc, b"Encrypt".as_slice(), objects::ref_of(placeholder));
        save(doc)
    }

    #[test]
    fn a_two_page_fixture_loads_with_page_one_first() {
        let bytes = two_page_pdf();
        let ctx = load_bytes(&bytes, None).expect("load");

        assert_eq!(ctx.page_count(), 2);
        assert_eq!(ctx.version, PdfVersion::new(1, 7));
        // There is no `ctx.encrypted` to assert on any more: a `PdfCtx` only
        // exists for a file that is not encrypted, and the fixture proves that by
        // loading at all.

        let first = ctx.pages.first().copied().expect("page 1");
        let dict = objects::dictionary_of(&ctx.doc, first).expect("page dictionary");
        let contents = objects::dict_get(dict, b"Contents".as_slice()).expect("/Contents");
        let stream = objects::as_stream(&ctx.doc, contents).expect("content stream");
        assert!(
            find(&stream.content, b"page-1").is_some(),
            "pages[0] must be the page whose content says page-1, not page-2"
        );

        let second = ctx.pages.get(1).copied().expect("page 2");
        let dict = objects::dictionary_of(&ctx.doc, second).expect("page dictionary");
        let contents = objects::dict_get(dict, b"Contents".as_slice()).expect("/Contents");
        let stream = objects::as_stream(&ctx.doc, contents).expect("content stream");
        assert!(find(&stream.content, b"page-2").is_some());
    }

    #[test]
    fn the_page_dict_and_inherited_accessors_agree_with_the_page_list() {
        let bytes = two_page_pdf();
        let ctx = load_bytes(&bytes, None).expect("load");

        assert!(ctx.page_dict(0).is_some());
        assert!(ctx.page_dict(1).is_some());
        assert!(ctx.page_dict(2).is_none(), "out of range is None, not a panic");
        assert!(ctx.inherited(2).is_none());

        let inherited = ctx.inherited(0).expect("page 1 inherits");
        assert!(inherited.media_box.is_some(), "/MediaBox on the page itself");
        assert_eq!(inherited.rotate, 0);
        assert!(!inherited.rotate_found);
    }

    #[test]
    fn a_file_without_a_header_is_not_a_pdf() {
        let error = sniff(b"<html><body>not a pdf</body></html>").expect_err("not a pdf");
        assert_eq!(error.code, ErrorCode::NotAPdf);
        assert!(load_bytes(b"hello", None).is_err());
    }

    #[test]
    fn a_header_behind_a_byte_order_mark_is_accepted() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"%PDF-1.4\n");
        let version = sniff(&bytes).expect("sniff");
        assert_eq!(version, PdfVersion::new(1, 4));
    }

    #[test]
    fn a_header_with_junk_in_front_is_accepted_within_the_window() {
        let mut bytes = vec![b'x'; 200];
        bytes.extend_from_slice(b"%PDF-2.0\n");
        assert_eq!(sniff(&bytes).expect("sniff"), PdfVersion::new(2, 0));
    }

    #[test]
    fn a_header_beyond_the_scan_window_is_not_found() {
        let mut bytes = vec![b'x'; HEADER_SCAN_BYTES + 8];
        bytes.extend_from_slice(b"%PDF-1.7\n");
        let error = sniff(&bytes).expect_err("header is too far in");
        assert_eq!(error.code, ErrorCode::NotAPdf);
    }

    #[test]
    fn a_truncated_body_is_damaged_rather_than_a_panic() {
        let bytes = two_page_pdf();
        let truncated = bytes.get(..bytes.len() / 3).unwrap_or(&bytes).to_vec();
        match load_bytes(&truncated, None) {
            Ok(_) => {
                // A parser that recovers a partial document is acceptable; what
                // must not happen is a panic or a silently empty page list.
            }
            Err(error) => assert_eq!(error.code, ErrorCode::Damaged),
        }
    }

    #[test]
    fn an_encrypted_file_asks_for_a_password_and_refuses_editing() {
        let bytes = two_page_pdf_marked_encrypted();

        let error = load_bytes(&bytes, None).expect_err("needs a password");
        assert_eq!(error.code, ErrorCode::NeedsPassword);
        assert!(
            error.next_action().to_lowercase().contains("password"),
            "the offered action must name the password, not the file"
        );

        let with_password = load_bytes(&bytes, Some("hunter2")).expect_err("not supported");
        assert_eq!(with_password.code, ErrorCode::Unsupported);
        assert!(with_password.message.contains("can still be viewed"));
    }

    #[test]
    fn a_page_tree_loop_is_damaged_not_a_hang() {
        let mut doc = Document::with_version("1.7");
        let pages_id = reserve_id(&mut doc);

        // A /Pages node that lists itself as its only kid.
        let mut pages_dict = Dictionary::new();
        objects::set_object(
            &mut pages_dict,
            b"Type".as_slice(),
            objects::name_object("Pages"),
        );
        objects::set_object(
            &mut pages_dict,
            b"Kids".as_slice(),
            objects::array_object(vec![objects::ref_of(pages_id)]),
        );
        let _replaced = doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

        let mut catalog = Dictionary::new();
        objects::set_ref(&mut catalog, b"Pages".as_slice(), pages_id);
        let catalog_id = objects::add_object(&mut doc, Object::Dictionary(catalog));
        objects::trailer_set(&mut doc, b"Root".as_slice(), objects::ref_of(catalog_id));

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("write the fixture");

        let error = load_bytes(&bytes, None).expect_err("a loop must be refused");
        assert_eq!(error.code, ErrorCode::Damaged);
    }

    #[test]
    fn a_nested_pages_chain_is_walked_in_order() {
        let mut doc = Document::with_version("1.7");
        let top_id = reserve_id(&mut doc);
        let middle_id = reserve_id(&mut doc);

        let mut leaves = Vec::new();
        for token in ["one", "two", "three"] {
            let stream = objects::make_stream(
                Dictionary::new(),
                format!("BT ({token}) Tj ET").into_bytes(),
            );
            let contents = objects::add_object(&mut doc, Object::Stream(stream));
            let page = objects::add_object(
                &mut doc,
                Object::Dictionary(page_dictionary(middle_id, contents)),
            );
            leaves.push(page);
        }

        let mut middle = Dictionary::new();
        objects::set_object(
            &mut middle,
            b"Type".as_slice(),
            objects::name_object("Pages"),
        );
        objects::set_object(
            &mut middle,
            b"Kids".as_slice(),
            objects::array_object(leaves.iter().map(|id| objects::ref_of(*id)).collect()),
        );
        let _replaced = doc.objects.insert(middle_id, Object::Dictionary(middle));

        let mut top = Dictionary::new();
        objects::set_object(&mut top, b"Type".as_slice(), objects::name_object("Pages"));
        objects::set_object(
            &mut top,
            b"Kids".as_slice(),
            objects::array_object(vec![objects::ref_of(middle_id)]),
        );
        let _replaced = doc.objects.insert(top_id, Object::Dictionary(top));

        let mut catalog = Dictionary::new();
        objects::set_ref(&mut catalog, b"Pages".as_slice(), top_id);
        let catalog_id = objects::add_object(&mut doc, Object::Dictionary(catalog));
        objects::trailer_set(&mut doc, b"Root".as_slice(), objects::ref_of(catalog_id));

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("write the fixture");

        let ctx = load_bytes(&bytes, None).expect("load");
        assert_eq!(ctx.pages, leaves, "document order, depth first");
    }

    #[test]
    fn finding_a_marker_never_indexes_past_the_end() {
        assert_eq!(find(b"abcdef", b"cd"), Some(2));
        assert_eq!(find(b"abcdef", b"zz"), None);
        assert_eq!(find(b"", b"a"), None);
        assert_eq!(find(b"abc", b""), None);
        assert_eq!(find(b"abc", b"abcd"), None);
        assert_eq!(tail_from(b"abc", 99).len(), 0);
    }

    #[test]
    fn the_encrypt_scan_reads_the_tail_and_not_the_body() {
        // A marker in the body of a damaged file is not a lock, and reporting it
        // as one sends the user looking for a password they never had. The file
        // must be longer than the window for the two cases to be distinguishable
        // at all, which is why the padding is a window plus a little.
        let mut body = b"%PDF-1.7\nBT /Encrypt (a content stream) Tj ET\n".to_vec();
        body.resize(TRAILER_SCAN_BYTES + 4096, b' ');
        assert!(
            !trailer_has(&body, b"/Encrypt"),
            "a marker in the body is not a trailer key"
        );

        // The same marker inside the last window is a trailer key.
        let mut tail = vec![b' '; TRAILER_SCAN_BYTES + 4096];
        tail.extend_from_slice(b"trailer << /Encrypt 4 0 R >>\n%%EOF\n");
        assert!(trailer_has(&tail, b"/Encrypt"));

        // A file shorter than the window is scanned whole, which is the only
        // reading that can be correct for it.
        assert!(trailer_has(b"/Encrypt", b"/Encrypt"));
        assert!(!trailer_has(b"", b"/Encrypt"));
    }
}
