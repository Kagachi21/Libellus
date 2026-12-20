//! PDF/UA-1 structural tagging on the single write path.
//!
//! This writes the parts a PDF reader's screen-reader bridge can use: a
//! structure tree with a `/Document` root, one `/Sect` per tagged page, one `/P`
//! per text object that shows glyphs and one `/Figure` per image draw, marked
//! content on the page streams (`/MCID`), a parent tree, `/Lang`, `/MarkInfo
//! << /Marked true >>` and an optional document title.
//!
//! Reading order is content-stream order: the order the producer drew the
//! text, not a geometric reconstruction of columns. Alt text is supplied by
//! the caller in image-draw order; this module never invents a description of
//! a picture. Everything here is applied after all other materialisation and
//! before sanitising, so the marks cover the bytes that will be written.

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::pdf::objects;

/// The one honest statement about what these tags claim.
pub const UA_LIMITATION: &str = "Structure tags follow the order the producer drew the page: one /P per text object and one /Figure per image draw, with reading order taken from the content stream rather than reconstructed from columns. Alt text is written only from the strings the caller supplies, in image-draw order; an empty string is reported as missing and is not turned into a guess. This writes a structure tree, marked content, /Lang, /MarkInfo and an optional title; it does not run a PDF/UA-1 conformance checker, a screen-reader test or automatic image description, and it does not repair a source whose content stream is unreadable.";

/// What to tag, and the alt texts to write.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UaSpec {
    /// BCP-47 language written to the catalog's `/Lang`. Required.
    pub language: String,
    /// Document title written to `/Info /Title` when present.
    pub title: Option<String>,
    /// 1-based plan pages in reading order; empty means every page.
    pub pages: Vec<u32>,
    /// Alt texts in image-draw order across the tagged pages.
    pub alts: Vec<String>,
}

impl UaSpec {
    /// Alt text for the nth image draw, or an empty string when the caller did
    /// not supply one. The report counts those as missing rather than guessing.
    pub fn alt(&self, index: usize) -> String {
        self.alts
            .get(index)
            .map(|text| text.trim().to_string())
            .unwrap_or_default()
    }
}

/// What the write path actually tagged, filled by the write path itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UaReport {
    pub pages_tagged: u32,
    pub paragraphs: u32,
    pub images: u32,
    pub images_without_alt: u32,
    pub note: String,
}

/// Applies [`UaSpec`] to the grafted document.
///
/// `page_ids` are the output page objects in plan order. An empty page list in
/// the spec tags all of them; a named page outside the plan is refused rather
/// than silently skipped.
pub fn materialise(
    doc: &mut Document,
    page_ids: &[ObjectId],
    spec: &UaSpec,
) -> CoreResult<UaReport> {
    if spec.language.trim().is_empty() {
        return Err(CoreError::new(ErrorCode::InvalidPlan).with_message(
            "An accessibility language is required, such as en or id, so /Lang can be written.",
        ));
    }
    if spec
        .pages
        .iter()
        .any(|page| *page == 0 || *page as usize > page_ids.len())
    {
        return Err(
            CoreError::new(ErrorCode::PageIndexOutOfRange).with_message(format!(
                "The accessibility page list names a page outside this document of {} page(s).",
                page_ids.len()
            )),
        );
    }

    let selected: Vec<usize> = if spec.pages.is_empty() {
        (0..page_ids.len()).collect()
    } else {
        let mut pages = spec.pages.clone();
        pages.sort_unstable();
        pages.dedup();
        pages.into_iter().map(|page| page as usize - 1).collect()
    };

    // Both ids are reserved up front: the document element names the root as
    // its parent, and the root names the document element as its only kid.
    let root_id = objects::reserve_id(doc);
    let document_elem_id = objects::reserve_id(doc);
    let mut document_kids: Vec<Object> = Vec::new();
    let mut parent_entries: Vec<(i64, Vec<Object>)> = Vec::new();
    let mut report = UaReport {
        pages_tagged: 0,
        paragraphs: 0,
        images: 0,
        images_without_alt: 0,
        note: UA_LIMITATION.to_string(),
    };

    for (tag_index, page_index) in selected.iter().copied().enumerate() {
        let page_id = page_ids[page_index];
        let image_names = image_names(doc, page_id);
        let entries = crate::edit::normalise_contents(doc, page_id)?;
        let mut replacements: Vec<Option<ObjectId>> = vec![None; entries.len()];
        let mut children: Vec<Object> = Vec::new();
        let mut by_mcid: Vec<Object> = Vec::new();

        for (position, stream_id) in entries.iter().enumerate() {
            let (bytes, dict) = {
                let reference = objects::ref_of(*stream_id);
                let Some(stream) = objects::as_stream(doc, &reference) else {
                    return Err(CoreError::new(ErrorCode::Damaged).with_message(
                        "A page content stream could not be decoded, so it was not tagged.",
                    ));
                };
                let (content, decoded) = objects::stream_content(stream);
                if !decoded {
                    return Err(CoreError::new(ErrorCode::Damaged).with_message(
                        "A page content stream could not be decoded, so it was not tagged.",
                    ));
                }
                (content.into_owned(), stream.dict.clone())
            };
            let edit = crate::edit::mark_content(&bytes, &image_names)?;
            if edit.marks.is_empty() {
                continue;
            }
            let new_id = objects::add_object(
                doc,
                Object::Stream(objects::decoded_stream(&dict, edit.bytes)),
            );
            replacements[position] = Some(new_id);

            for mark in edit.marks {
                let alt = if mark.kind == crate::edit::MarkKind::Figure {
                    let text = spec.alt(report.images as usize);
                    report.images += 1;
                    if text.is_empty() {
                        report.images_without_alt += 1;
                    }
                    Some(text)
                } else {
                    report.paragraphs += 1;
                    None
                };
                let mut elem = Dictionary::new();
                objects::set_object(&mut elem, b"Type", objects::name_object("StructElem"));
                objects::set_object(
                    &mut elem,
                    b"S",
                    objects::name_object(match mark.kind {
                        crate::edit::MarkKind::Paragraph => "P",
                        crate::edit::MarkKind::Figure => "Figure",
                    }),
                );
                objects::set_ref(&mut elem, b"P", document_elem_id);
                objects::set_ref(&mut elem, b"Pg", page_id);
                objects::set_object(
                    &mut elem,
                    b"K",
                    objects::integer_object(i64::from(mark.mcid)),
                );
                if let Some(text) = alt {
                    objects::set_object(&mut elem, b"Alt", objects::string_object(text.into_bytes()));
                }
                let elem_id = objects::add_object(doc, Object::Dictionary(elem));
                children.push(objects::ref_of(elem_id));
                while by_mcid.len() <= mark.mcid as usize {
                    by_mcid.push(Object::Null);
                }
                by_mcid[mark.mcid as usize] = objects::ref_of(elem_id);
            }
        }
        crate::edit::replace_contents(doc, page_id, &entries, &replacements)?;

        let mut section = Dictionary::new();
        objects::set_object(&mut section, b"Type", objects::name_object("StructElem"));
        objects::set_object(&mut section, b"S", objects::name_object("Sect"));
        objects::set_ref(&mut section, b"P", document_elem_id);
        objects::set_ref(&mut section, b"Pg", page_id);
        objects::set_object(&mut section, b"K", objects::array_object(children));
        let section_id = objects::add_object(doc, Object::Dictionary(section));
        document_kids.push(objects::ref_of(section_id));

        let page = objects::dictionary_mut(doc, page_id).ok_or_else(|| {
            CoreError::new(ErrorCode::Damaged)
                .with_message("A tagged page could not be described, so nothing was written.")
        })?;
        objects::set_object(
            page,
            b"StructParents",
            objects::integer_object(tag_index as i64),
        );
        parent_entries.push((tag_index as i64, by_mcid));
        report.pages_tagged += 1;
    }

    let mut document_elem = Dictionary::new();
    objects::set_object(
        &mut document_elem,
        b"Type",
        objects::name_object("StructElem"),
    );
    objects::set_object(&mut document_elem, b"S", objects::name_object("Document"));
    objects::set_ref(&mut document_elem, b"P", root_id);
    objects::set_object(
        &mut document_elem,
        b"K",
        objects::array_object(document_kids),
    );
    objects::set_object_at(doc, document_elem_id, Object::Dictionary(document_elem));

    // The parent tree is a number tree: one entry per page, indexed by that
    // page's `/StructParents`, with an array indexed by MCID.
    let mut nums: Vec<Object> = Vec::new();
    for (number, entries) in parent_entries {
        nums.push(objects::integer_object(number));
        nums.push(objects::array_object(entries));
    }
    let mut parent_tree = Dictionary::new();
    objects::set_object(&mut parent_tree, b"Nums", objects::array_object(nums));
    let parent_tree_id = objects::add_object(doc, Object::Dictionary(parent_tree));

    let mut root = Dictionary::new();
    objects::set_object(&mut root, b"Type", objects::name_object("StructTreeRoot"));
    objects::set_object(
        &mut root,
        b"K",
        objects::array_object(vec![objects::ref_of(document_elem_id)]),
    );
    objects::set_ref(&mut root, b"ParentTree", parent_tree_id);
    objects::set_object(
        &mut root,
        b"ParentTreeNextKey",
        objects::integer_object(selected.len() as i64),
    );
    objects::set_object_at(doc, root_id, Object::Dictionary(root));

    let catalog_id = objects::catalog_id(doc).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("The document has no catalog, so accessibility tags were not written.")
    })?;
    let catalog = objects::dictionary_mut(doc, catalog_id).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("The document catalog could not be described, so no tags were written.")
    })?;
    objects::set_ref(catalog, b"StructTreeRoot", root_id);
    let mut mark_info = Dictionary::new();
    objects::set_object(&mut mark_info, b"Marked", Object::Boolean(true));
    objects::set_object(catalog, b"MarkInfo", Object::Dictionary(mark_info));
    objects::set_object(
        catalog,
        b"Lang",
        objects::string_object(spec.language.trim().as_bytes().to_vec()),
    );
    if let Some(title) = spec.title.as_ref().filter(|title| !title.trim().is_empty()) {
        let info_id = match objects::trailer_get(doc, b"Info").and_then(objects::object_id) {
            Some(id) => id,
            None => {
                let id = objects::add_object(doc, Object::Dictionary(Dictionary::new()));
                objects::trailer_set(doc, b"Info", objects::ref_of(id));
                id
            }
        };
        if let Some(info) = objects::dictionary_mut(doc, info_id) {
            objects::set_object(
                info,
                b"Title",
                objects::string_object(title.trim().as_bytes().to_vec()),
            );
        }
    }

    Ok(report)
}

/// Names of the XObjects on a page that are images, in resource order.
fn image_names(doc: &Document, page_id: ObjectId) -> Vec<String> {
    let Some(resources) = crate::pdf::inherit::resolve(doc, page_id).resources else {
        return Vec::new();
    };
    let Some(resources) = objects::dict_of(doc, &resources) else {
        return Vec::new();
    };
    let Some(xobjects) = objects::dict_get(resources, b"XObject").and_then(|o| objects::dict_of(doc, o)) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for (name, object) in xobjects.iter() {
        let subtype = objects::resolve(doc, object).and_then(|resolved| match resolved {
            Object::Stream(stream) => Some(&stream.dict),
            Object::Dictionary(dict) => Some(dict),
            _ => None,
        });
        if subtype.and_then(|dict| objects::get_name(dict, b"Subtype")) == Some("Image") {
            names.push(String::from_utf8_lossy(name).into_owned());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(content: &str) -> (Document, ObjectId, ObjectId) {
        let mut doc = Document::with_version("1.7");
        let catalog_id = objects::reserve_id(&mut doc);
        let pages_id = objects::reserve_id(&mut doc);
        let page_id = objects::reserve_id(&mut doc);
        let content_id = objects::add_object(
            &mut doc,
            Object::Stream(lopdf::Stream::new(Dictionary::new(), content.as_bytes().to_vec())),
        );
        let mut xobject = Dictionary::new();
        objects::set_object(&mut xobject, b"Type", objects::name_object("XObject"));
        objects::set_object(&mut xobject, b"Subtype", objects::name_object("Image"));
        objects::set_object(&mut xobject, b"Width", objects::integer_object(1));
        objects::set_object(&mut xobject, b"Height", objects::integer_object(1));
        let image_id = objects::add_object(&mut doc, Object::Stream(lopdf::Stream::new(xobject, vec![0])));
        let mut xobjects = Dictionary::new();
        objects::set_ref(&mut xobjects, b"Im0", image_id);
        let mut resources = Dictionary::new();
        objects::set_object(&mut resources, b"XObject", Object::Dictionary(xobjects));
        let mut page = Dictionary::new();
        objects::set_object(&mut page, b"Type", objects::name_object("Page"));
        objects::set_ref(&mut page, b"Parent", pages_id);
        objects::set_object(
            &mut page,
            b"MediaBox",
            objects::array_object(vec![
                objects::integer_object(0),
                objects::integer_object(0),
                objects::integer_object(612),
                objects::integer_object(792),
            ]),
        );
        objects::set_ref(&mut page, b"Contents", content_id);
        objects::set_object(&mut page, b"Resources", Object::Dictionary(resources));
        objects::set_object_at(&mut doc, page_id, Object::Dictionary(page));
        let mut pages = Dictionary::new();
        objects::set_object(&mut pages, b"Type", objects::name_object("Pages"));
        objects::set_ref(&mut pages, b"Parent", catalog_id);
        objects::set_object(&mut pages, b"Kids", objects::array_object(vec![objects::ref_of(page_id)]));
        objects::set_object(&mut pages, b"Count", objects::integer_object(1));
        objects::set_object_at(&mut doc, pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        objects::set_object(&mut catalog, b"Type", objects::name_object("Catalog"));
        objects::set_ref(&mut catalog, b"Pages", pages_id);
        objects::set_object_at(&mut doc, catalog_id, Object::Dictionary(catalog));
        objects::trailer_set(&mut doc, b"Root", objects::ref_of(catalog_id));
        (doc, catalog_id, page_id)
    }

    fn spec() -> UaSpec {
        UaSpec {
            language: "en".to_string(),
            title: Some("An accessible copy".to_string()),
            pages: Vec::new(),
            alts: vec!["A blue square".to_string()],
        }
    }

    #[test]
    fn a_page_is_marked_and_its_structure_tree_names_language_and_alt() {
        let (mut doc, catalog_id, page_id) = document(
            "BT /F1 12 Tf 20 700 Td (Hello) Tj ET\nq 1 0 0 1 20 20 cm /Im0 Do Q\n",
        );
        let report = materialise(&mut doc, &[page_id], &spec()).expect("materialise");
        assert_eq!(report.pages_tagged, 1);
        assert_eq!(report.paragraphs, 1);
        assert_eq!(report.images, 1);
        assert_eq!(report.images_without_alt, 0);

        let catalog = objects::dictionary_of(&doc, catalog_id).expect("catalog");
        assert_eq!(
            objects::get_string_bytes(catalog, b"Lang").expect("Lang"),
            b"en"
        );
        let mark_info = objects::dict_of(&doc, objects::dict_get(catalog, b"MarkInfo").unwrap())
            .expect("MarkInfo");
        assert_eq!(objects::dict_get(mark_info, b"Marked"), Some(&Object::Boolean(true)));
        let root_id = objects::object_id(objects::dict_get(catalog, b"StructTreeRoot").unwrap())
            .expect("root reference");
        let root = objects::dictionary_of(&doc, root_id).expect("root");
        assert_eq!(objects::get_name(root, b"Type"), Some("StructTreeRoot"));
        assert_eq!(objects::get_int(root, b"ParentTreeNextKey"), Some(1));

        let kids = objects::get_array(root, b"K").expect("root kids");
        let document_id = objects::object_id(&kids[0]).expect("document element");
        let elem = objects::dictionary_of(&doc, document_id).expect("document element dict");
        assert_eq!(objects::get_name(elem, b"S"), Some("Document"));
        let sections = objects::get_array(elem, b"K").expect("sections");
        let section_id = objects::object_id(&sections[0]).expect("section");
        let section = objects::dictionary_of(&doc, section_id).expect("section dict");
        assert_eq!(objects::get_name(section, b"S"), Some("Sect"));
        let children = objects::get_array(section, b"K").expect("children");
        assert_eq!(children.len(), 2);
        let paragraph = objects::dictionary_of(
            &doc,
            objects::object_id(&children[0]).expect("paragraph reference"),
        )
        .expect("paragraph");
        assert_eq!(objects::get_name(paragraph, b"S"), Some("P"));
        assert_eq!(objects::get_int(paragraph, b"K"), Some(0));
        let figure = objects::dictionary_of(
            &doc,
            objects::object_id(&children[1]).expect("figure reference"),
        )
        .expect("figure");
        assert_eq!(objects::get_name(figure, b"S"), Some("Figure"));
        assert_eq!(objects::get_int(figure, b"K"), Some(1));
        assert_eq!(
            objects::get_string_bytes(figure, b"Alt").expect("Alt"),
            b"A blue square"
        );

        let page = objects::dictionary_of(&doc, page_id).expect("page");
        assert_eq!(objects::get_int(page, b"StructParents"), Some(0));
        let tree_id = objects::object_id(objects::dict_get(root, b"ParentTree").unwrap())
            .expect("parent tree");
        let tree = objects::dictionary_of(&doc, tree_id).expect("parent tree dict");
        let nums = objects::get_array(tree, b"Nums").expect("Nums");
        assert_eq!(
            match &nums[0] {
                Object::Integer(number) => *number,
                other => panic!("expected a page number, got {other:?}"),
            },
            0
        );
        let by_mcid = match &nums[1] {
            Object::Array(items) => items,
            other => panic!("expected an MCID array, got {other:?}"),
        };
        assert_eq!(by_mcid.len(), 2);

        let (content, _) = {
            let reference = objects::ref_of(
                objects::object_id(objects::dict_get(page, b"Contents").unwrap()).unwrap(),
            );
            let stream = objects::as_stream(&doc, &reference).expect("stream");
            (objects::stream_content(stream).0.into_owned(), true)
        };
        let text = String::from_utf8(content).expect("UTF-8 operators");
        assert!(text.contains("/P << /MCID 0 >> BDC"), "{text}");
        assert!(text.contains("/Figure << /MCID 1 >> BDC"), "{text}");
        assert!(text.contains("EMC"), "{text}");

        let info_id = objects::object_id(objects::trailer_get(&doc, b"Info").unwrap()).unwrap();
        let info = objects::dictionary_of(&doc, info_id).unwrap();
        assert_eq!(
            objects::get_string_bytes(info, b"Title").expect("Title"),
            b"An accessible copy"
        );
    }

    #[test]
    fn a_missing_alt_is_reported_and_written_as_empty() {
        let (mut doc, _, page_id) = document("/Im0 Do\n");
        let mut request = spec();
        request.alts = vec![String::new()];
        let report = materialise(&mut doc, &[page_id], &request).expect("materialise");
        assert_eq!(report.images, 1);
        assert_eq!(report.images_without_alt, 1);
        assert!(report.note.contains("does not run a PDF/UA-1 conformance checker"));
    }

    #[test]
    fn an_empty_language_and_an_out_of_range_page_are_refused() {
        let (mut doc, _, page_id) = document("BT (Hello) Tj ET\n");
        let mut request = spec();
        request.language = String::new();
        assert_eq!(
            materialise(&mut doc, &[page_id], &request)
                .err()
                .expect("refused")
                .code,
            ErrorCode::InvalidPlan
        );
        let mut request = spec();
        request.pages = vec![2];
        assert_eq!(
            materialise(&mut doc, &[page_id], &request)
                .err()
                .expect("refused")
                .code,
            ErrorCode::PageIndexOutOfRange
        );
    }
}
