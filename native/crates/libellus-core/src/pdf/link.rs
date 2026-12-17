//! Link annotations: an internal page destination or an external URI (FR-56,
//! FR-57).
//!
//! A link is a `/Subtype /Link` annotation on the page that carries it. The
//! annotation is appended to the page's existing `/Annots` array; nothing else
//! on the page is rewritten. The writer takes the output page ids in order so
//! the destination is a reference to the page object that will actually be
//! serialised, not a page number resolved later by a reader.
//!
//! **A dangling destination is refused.** A target page that is not in the
//! document is an error naming the page, not a link written with a reference to
//! nothing. A rectangle that is not normalised (`llx <= urx`, `lly <= ury`) is
//! refused for the same reason: a reader draws nothing for an inverted box.

use lopdf::{Dictionary, Document, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::pdf::objects;
use crate::textcodec;

/// The one sentence every link report carries.
pub const LINK_LIMITATION: &str = "A link is a /Subtype /Link annotation with an explicit page destination ([page_ref /Fit]) or a /URI action. A target page not in the document is refused rather than written as a dangling destination; a URI containing a character WinAnsi cannot encode is refused rather than transliterated.";

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// An internal destination, 1-based page number.
    Page(u32),
    /// An external URI.
    Uri(String),
}

/// One link to add.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkSpec {
    /// The page carrying the link annotation, 1-based.
    pub page: u32,
    /// The clickable rectangle in unrotated page space, points, y up.
    pub rect: PdfRect,
    pub target: LinkTarget,
}

/// Appends one annotation per spec and returns how many were written.
pub fn apply(doc: &mut Document, pages: &[ObjectId], specs: &[LinkSpec]) -> CoreResult<usize> {
    let mut written = 0usize;
    for spec in specs {
        let page_index = (spec.page as usize).saturating_sub(1);
        let page_id = *pages.get(page_index).ok_or_else(|| {
            CoreError::new(ErrorCode::PageIndexOutOfRange)
                .with_message(format!(
                    "Page {} is not in this document, so the link cannot be placed on it.",
                    spec.page
                ))
                .with_detail(format!("page={} page_count={}", spec.page, pages.len()))
        })?;

        if !spec.rect.is_normalized() {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("A link rectangle must have llx <= urx and lly <= ury.")
                .with_detail(format!(
                    "rect={},{},{},{}",
                    spec.rect.llx, spec.rect.lly, spec.rect.urx, spec.rect.ury
                )));
        }

        let mut annot = Dictionary::new();
        objects::set_object(&mut annot, b"Type", objects::name_object("Annot"));
        objects::set_object(&mut annot, b"Subtype", objects::name_object("Link"));
        objects::set_object(
            &mut annot,
            b"Rect",
            objects::array_object(objects::array_from_rect(spec.rect)),
        );
        objects::set_object(
            &mut annot,
            b"Border",
            objects::array_object(vec![
                objects::integer_object(0),
                objects::integer_object(0),
                objects::integer_object(0),
            ]),
        );

        match &spec.target {
            LinkTarget::Page(target_page) => {
                let position = (*target_page as usize).saturating_sub(1);
                let target_id = pages.get(position).ok_or_else(|| {
                    CoreError::new(ErrorCode::PageIndexOutOfRange)
                        .with_message(format!(
                            "The link target page {target_page} is not in this document."
                        ))
                        .with_detail(format!(
                            "target_page={target_page} page_count={}",
                            pages.len()
                        ))
                })?;
                objects::set_object(
                    &mut annot,
                    b"Dest",
                    objects::array_object(vec![
                        objects::ref_of(*target_id),
                        objects::name_object("Fit"),
                    ]),
                );
            }
            LinkTarget::Uri(uri) => {
                let bytes = uri_bytes(uri)?;
                let mut action = Dictionary::new();
                objects::set_object(&mut action, b"S", objects::name_object("URI"));
                objects::set_object(&mut action, b"URI", objects::string_object(bytes));
                objects::set_object(&mut annot, b"A", objects::dict_object(action));
            }
        }

        let annot_id = objects::add_object(doc, objects::dict_object(annot));
        append_annot(doc, page_id, annot_id)?;
        written = written.saturating_add(1);
    }
    Ok(written)
}

/// The URI as WinAnsi bytes, refused when a character has no byte.
fn uri_bytes(uri: &str) -> CoreResult<Vec<u8>> {
    if uri.trim().is_empty() {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("A URI link needs a non-empty address.")
            .with_detail("empty_uri"));
    }
    let mut bytes = Vec::with_capacity(uri.len());
    for character in uri.chars() {
        match textcodec::winansi_byte(character) {
            Some(byte) => bytes.push(byte),
            None => {
                return Err(CoreError::new(ErrorCode::Unsupported)
                    .with_message(format!(
                        "The URI `{uri}` contains a character that cannot be written in a PDF URI string."
                    ))
                    .with_detail(format!("uri_unencodable={character:?}")));
            }
        }
    }
    Ok(bytes)
}

/// Appends `annot_id` to the page's `/Annots`, creating the array if absent.
fn append_annot(doc: &mut Document, page_id: ObjectId, annot_id: ObjectId) -> CoreResult<()> {
    let existing: Vec<lopdf::Object> = match objects::dictionary_of(doc, page_id) {
        Some(page) => match objects::dict_get(page, b"Annots") {
            Some(value) => match objects::resolve(doc, value) {
                Some(lopdf::Object::Array(items)) => items.clone(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        },
        None => {
            return Err(CoreError::new(ErrorCode::Damaged)
                .with_message("The page that should carry the link is not in the document.")
                .with_detail(format!("page={page_id:?}")))
        }
    };

    let mut items = existing;
    items.push(objects::ref_of(annot_id));
    let array_id = objects::add_object(doc, objects::array_object(items));
    let page = objects::dictionary_mut(doc, page_id).ok_or_else(|| {
        CoreError::new(ErrorCode::Internal)
            .with_message("The page dictionary could not be updated with the link.")
            .with_detail(format!("page={page_id:?}"))
    })?;
    objects::set_ref(page, b"Annots", array_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document_with_pages(count: usize) -> (Document, Vec<ObjectId>) {
        let mut doc = Document::with_version("1.7");
        let catalog_id = objects::reserve_id(&mut doc);
        let pages_id = objects::reserve_id(&mut doc);
        let mut kids = Vec::new();
        let mut page_ids = Vec::new();
        for _ in 0..count {
            let page_id = objects::reserve_id(&mut doc);
            let mut page = Dictionary::new();
            objects::set_object(&mut page, b"Type", objects::name_object("Page"));
            objects::set_ref(&mut page, b"Parent", pages_id);
            objects::set_object(
                &mut page,
                b"MediaBox",
                objects::array_object(vec![
                    objects::integer_object(0),
                    objects::integer_object(0),
                    objects::integer_object(595),
                    objects::integer_object(842),
                ]),
            );
            objects::set_object_at(&mut doc, page_id, objects::dict_object(page));
            kids.push(objects::ref_of(page_id));
            page_ids.push(page_id);
        }
        let mut pages = Dictionary::new();
        objects::set_object(&mut pages, b"Type", objects::name_object("Pages"));
        objects::set_ref(&mut pages, b"Parent", catalog_id);
        objects::set_object(&mut pages, b"Kids", objects::array_object(kids));
        objects::set_object(&mut pages, b"Count", objects::integer_object(count as i64));
        objects::set_object_at(&mut doc, pages_id, objects::dict_object(pages));

        let mut catalog = Dictionary::new();
        objects::set_object(&mut catalog, b"Type", objects::name_object("Catalog"));
        objects::set_ref(&mut catalog, b"Pages", pages_id);
        objects::set_object_at(&mut doc, catalog_id, objects::dict_object(catalog));
        objects::trailer_set(&mut doc, b"Root", objects::ref_of(catalog_id));
        (doc, page_ids)
    }

    #[test]
    fn an_internal_link_names_its_target_page() {
        let (mut doc, pages) = document_with_pages(5);
        let written = apply(
            &mut doc,
            &pages,
            &[LinkSpec {
                page: 1,
                rect: PdfRect::new(20.0, 30.0, 200.0, 50.0),
                target: LinkTarget::Page(5),
            }],
        )
        .expect("link");
        assert_eq!(written, 1);

        let page = objects::dictionary_of(&doc, pages[0]).expect("page");
        let annots = objects::resolve(&doc, objects::dict_get(page, b"Annots").expect("annots"))
            .expect("resolved");
        let items = match annots {
            lopdf::Object::Array(items) => items,
            _ => panic!("annots must be an array"),
        };
        assert_eq!(items.len(), 1);
        let annot = objects::dict_of(&doc, &items[0]).expect("annot dict");
        assert_eq!(objects::get_name(annot, b"Subtype"), Some("Link"));
        let dest = objects::resolve(&doc, objects::dict_get(annot, b"Dest").expect("dest"))
            .expect("dest array");
        match dest {
            lopdf::Object::Array(parts) => {
                assert_eq!(objects::object_id(&parts[0]), Some(pages[4]));
            }
            _ => panic!("dest must be an array"),
        }
    }

    #[test]
    fn an_external_link_carries_a_uri_action() {
        let (mut doc, pages) = document_with_pages(1);
        apply(
            &mut doc,
            &pages,
            &[LinkSpec {
                page: 1,
                rect: PdfRect::new(20.0, 30.0, 200.0, 50.0),
                target: LinkTarget::Uri("https://example.org/".to_string()),
            }],
        )
        .expect("link");

        let page = objects::dictionary_of(&doc, pages[0]).expect("page");
        let annots = objects::resolve(&doc, objects::dict_get(page, b"Annots").expect("annots"))
            .expect("resolved");
        let items = match annots {
            lopdf::Object::Array(items) => items,
            _ => panic!("annots must be an array"),
        };
        let annot = objects::dict_of(&doc, &items[0]).expect("annot dict");
        let action = objects::dict_of(&doc, objects::dict_get(annot, b"A").expect("action"))
            .expect("action dict");
        assert_eq!(objects::get_name(action, b"S"), Some("URI"));
        assert_eq!(
            objects::get_string_bytes(action, b"URI"),
            Some(&b"https://example.org/"[..])
        );
    }

    #[test]
    fn a_link_to_a_missing_page_is_refused() {
        let (mut doc, pages) = document_with_pages(2);
        let error = apply(
            &mut doc,
            &pages,
            &[LinkSpec {
                page: 1,
                rect: PdfRect::new(20.0, 30.0, 200.0, 50.0),
                target: LinkTarget::Page(9),
            }],
        )
        .expect_err("must refuse");
        assert_eq!(error.code, ErrorCode::PageIndexOutOfRange);
    }

    #[test]
    fn an_inverted_rectangle_is_refused() {
        let (mut doc, pages) = document_with_pages(2);
        let error = apply(
            &mut doc,
            &pages,
            &[LinkSpec {
                page: 1,
                rect: PdfRect::new(200.0, 50.0, 20.0, 30.0),
                target: LinkTarget::Page(2),
            }],
        )
        .expect_err("must refuse");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }

    #[test]
    fn an_empty_uri_is_refused() {
        let (mut doc, pages) = document_with_pages(1);
        let error = apply(
            &mut doc,
            &pages,
            &[LinkSpec {
                page: 1,
                rect: PdfRect::new(20.0, 30.0, 200.0, 50.0),
                target: LinkTarget::Uri(String::new()),
            }],
        )
        .expect_err("must refuse");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }
}
