//! Reading the annotations a page actually carries, without owning them.
//!
//! `inspect` and `annot --list` both need the same set: every entry in a page's
//! `/Annots`, ours or somebody else's, with the fields a reader can see. Two
//! scans would be two answers to "which annotations are on page 3", so this is
//! the one scan and both commands project from it.
//!
//! Ownership is a flag, not a filter. A foreign annotation is listed with
//! `editable: false`; it is never dropped from the list, because a report that
//! omitted a comment the reader can see would be lying about the page.

use lopdf::{Document, Object, ObjectId};

use crate::geom::PdfRect;
use crate::limits;
use crate::pdf::objects;

use super::import::{annotation_dict, name_value, page_annotations, resolved_of, text_of};
use super::parse_nm;

/// One `/Annots` entry as the file carries it.
#[derive(Debug, Clone, PartialEq)]
pub struct ScannedAnnotation {
    /// 1-based page number.
    pub page: u32,
    pub subtype: String,
    pub has_ap: bool,
    pub ap_keys: Vec<String>,
    pub rect: Option<PdfRect>,
    pub flags: Option<i64>,
    pub nm: Option<String>,
    pub author: String,
    pub contents: String,
    pub created: String,
    /// True when `/NM` is a Libellus serial this build may edit.
    pub editable: bool,
    /// True when the dictionary carries `/LibellusResolved true`.
    pub resolved: bool,
}

/// What one page's `/Annots` held, including entries past the cap.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageScan {
    pub items: Vec<ScannedAnnotation>,
    /// Every `/Annots` entry, including ones past the cap and ones that were
    /// not dictionaries.
    pub total: u32,
    pub truncated: bool,
}

/// Scans one page's `/Annots` array.
///
/// The cap is `limits::MAX_ANNOTS_PER_PAGE`, the same ceiling the plan enforces,
/// so a page that could be written can always be described in full.
pub fn page(doc: &Document, page_id: ObjectId, page_number: u32) -> PageScan {
    let Some(items) = page_annotations(doc, page_id) else {
        return PageScan::default();
    };

    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let mut out: Vec<ScannedAnnotation> = Vec::new();
    let mut truncated = false;

    for item in &items {
        if out.len() >= limits::MAX_ANNOTS_PER_PAGE {
            truncated = true;
            break;
        }
        let Some(dict) = annotation_dict(doc, item) else {
            continue;
        };

        let subtype = match objects::get_name(dict, b"Subtype") {
            Some(name) => name.to_string(),
            None => "Unknown".to_string(),
        };

        let ap_object = objects::dict_get(dict, b"AP");
        let has_ap = ap_object.is_some();
        let mut ap_keys: Vec<String> = Vec::new();
        if let Some(ap_object) = ap_object {
            if let Some(ap) = objects::dict_of(doc, ap_object) {
                for (key, _value) in objects::dict_entries(ap) {
                    ap_keys.push(String::from_utf8_lossy(key).to_string());
                }
            }
        }

        let rect = objects::get_array(dict, b"Rect")
            .and_then(|array| objects::rect_from_array(array));
        let nm = name_value(dict, b"NM");
        let editable = nm.as_deref().and_then(parse_nm).is_some();

        out.push(ScannedAnnotation {
            page: page_number,
            subtype,
            has_ap,
            ap_keys,
            rect,
            flags: objects::get_int(dict, b"F"),
            nm,
            author: text_of(dict, b"T"),
            contents: text_of(dict, b"Contents"),
            created: text_of(dict, b"CreationDate"),
            editable,
            resolved: resolved_of(dict),
        });
    }

    PageScan {
        items: out,
        total,
        truncated,
    }
}

/// Scans every page of a document, in page order.
pub fn document(doc: &Document, pages: &[ObjectId]) -> Vec<ScannedAnnotation> {
    let mut out = Vec::new();
    for (position, page_id) in pages.iter().enumerate() {
        let number = u32::try_from(position).unwrap_or(u32::MAX).saturating_add(1);
        out.extend(page(doc, *page_id, number).items);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::objects::{add_object, array_from_rect, array_object, dict_object, name_object, string_object};
    use crate::pdf::PdfCtx;

    fn page_with(annots: Vec<Object>) -> (Document, Vec<ObjectId>) {
        let mut doc = Document::with_version("1.7");
        let annots = add_object(&mut doc, array_object(annots));
        let mut page = lopdf::Dictionary::new();
        objects::set_object(
            &mut page,
            b"MediaBox".as_slice(),
            array_object(array_from_rect(PdfRect::new(0.0, 0.0, 200.0, 100.0))),
        );
        objects::set_ref(&mut page, b"Annots".as_slice(), annots);
        let page_id = add_object(&mut doc, dict_object(page));
        (doc, vec![page_id])
    }

    fn annot(nm: Option<&str>, contents: &str) -> Object {
        let mut dict = lopdf::Dictionary::new();
        dict.set(b"Type".as_slice(), name_object("Annot"));
        dict.set(b"Subtype".as_slice(), name_object("Text"));
        if let Some(nm) = nm {
            dict.set(b"NM".as_slice(), string_object(nm.as_bytes().to_vec()));
        }
        dict.set(b"Contents".as_slice(), string_object(contents.as_bytes().to_vec()));
        dict.set(b"T".as_slice(), string_object(b"A. Rahman".to_vec()));
        dict.set(
            b"Rect".as_slice(),
            array_object(array_from_rect(PdfRect::new(10.0, 10.0, 30.0, 30.0))),
        );
        dict_object(dict)
    }

    #[test]
    fn a_foreign_annotation_is_listed_and_marked_not_editable() {
        let (doc, pages) = page_with(vec![annot(Some("Acrobat-1"), "their note")]);
        let scan = page(&doc, pages[0], 1);
        assert_eq!(scan.total, 1);
        assert_eq!(scan.items.len(), 1);
        let item = &scan.items[0];
        assert_eq!(item.subtype, "Text");
        assert_eq!(item.author, "A. Rahman");
        assert_eq!(item.contents, "their note");
        assert!(!item.editable);
        assert!(!item.resolved);
    }

    #[test]
    fn a_libellus_mark_is_editable_and_carries_its_resolved_flag() {
        let mut mark = annot(Some("libellus:7"), "our note");
        if let Object::Dictionary(dict) = &mut mark {
            dict.set(b"LibellusResolved".as_slice(), Object::Boolean(true));
        }
        let (doc, pages) = page_with(vec![mark]);
        let scan = page(&doc, pages[0], 2);
        let item = &scan.items[0];
        assert_eq!(item.page, 2);
        assert!(item.editable);
        assert!(item.resolved);
        assert_eq!(item.nm.as_deref(), Some("libellus:7"));
    }

    #[test]
    fn a_document_scan_walks_every_page_in_order() {
        let (mut doc, pages) = page_with(vec![annot(Some("libellus:1"), "one")]);
        // Add a second page carrying nothing; the scan should still be one item.
        let mut page = lopdf::Dictionary::new();
        objects::set_object(
            &mut page,
            b"MediaBox".as_slice(),
            array_object(array_from_rect(PdfRect::new(0.0, 0.0, 200.0, 100.0))),
        );
        let second = add_object(&mut doc, dict_object(page));
        let mut pages = pages;
        pages.push(second);
        let context = PdfCtx {
            doc,
            pages,
            version: crate::pdf::PdfVersion::new(1, 7),
        };
        let items = document(&context.doc, &context.pages);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].page, 1);
    }

    #[test]
    fn an_annotation_without_a_name_is_still_listed() {
        let (doc, pages) = page_with(vec![annot(None, "anonymous")]);
        let scan = page(&doc, pages[0], 1);
        assert_eq!(scan.items.len(), 1);
        assert!(!scan.items[0].editable);
        assert_eq!(scan.items[0].nm, None);
    }

    #[test]
    fn an_entry_that_is_not_a_dictionary_counts_towards_the_total_but_is_not_listed() {
        let (doc, pages) = page_with(vec![Object::Null]);
        let scan = page(&doc, pages[0], 1);
        assert_eq!(scan.total, 1);
        assert!(scan.items.is_empty());
    }
}
