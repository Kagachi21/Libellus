//! Attaching annotations to a grafted page.
//!
//! The last step of the annotation feature, and the one that turns a model into
//! objects: an appearance stream, an annotation dictionary, and an entry in the
//! page's `/Annots`.
//!
//! **Foreign annotations are preserved.** The page arrives from the graft already
//! carrying whatever `/Annots` the source had, and this module appends to that
//! array rather than replacing it. A save that dropped twelve Acrobat comments
//! because it wrote its own list is the defect `native/docs/PRD-v1.1-native.md`
//! §3.1 calls release-blocking, and "append to what is there" is the whole fix.
//!
//! **Our own annotations are replaced, not appended twice.** A reopened file
//! already carries a copy of every `libellus:` mark, so the import step can adopt
//! it into the model without the writer adding a second copy on the next save.
//! The `/NM` serial is the identity used for that replacement.
//!
//! **One font object per writer, not per annotation.** Every free-text appearance
//! names `/F1`, and a page with forty text boxes would otherwise carry forty
//! identical Helvetica dictionaries. The writer holds the id and hands it to each
//! appearance that needs it.
//!
//! **The appearance is a Form XObject with a transparency group when it is
//! translucent.** Without `/Group`, the alpha of the form's own content is applied
//! to each drawing operation separately, so a highlight over two overlapping quads
//! is darker where they meet than anywhere else. The group composites the form
//! once, which is what a single translucent mark means.

use std::collections::BTreeSet;

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult};

use super::ap::{self, Appearance};
use super::model::{AnnotKind, Annotation};
use super::quad::PdfQuad;
use crate::pdf::content::{ALPHA_RESOURCE, FONT_RESOURCE};
use crate::pdf::resources;
use crate::pdf::objects::{
    add_object, array_object, dict_get, dict_object, dictionary_mut, dictionary_of, integer_object,
    make_stream, name_object, object_at, real_object, ref_of, set_object, set_ref, string_bytes,
    string_object,
};
use crate::textcodec::decode_pdf_text;

/// Holds the shared resources one document's annotations need.
#[derive(Debug, Default)]
pub struct AnnotationWriter {
    font: Option<ObjectId>,
}

impl AnnotationWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Writes every annotation onto `page_id` and returns how many were added.
    ///
    /// Each annotation that fails validation refuses the whole page rather than
    /// being skipped: a page with nine marks and a tenth silently missing is a
    /// document the user cannot trust, and the error names the annotation.
    pub fn write_page(
        &mut self,
        doc: &mut Document,
        page_id: ObjectId,
        annotations: &[Annotation],
    ) -> CoreResult<usize> {
        if annotations.is_empty() {
            return Ok(0);
        }

        let mut added: Vec<Object> = Vec::with_capacity(annotations.len());
        for annotation in annotations {
            let appearance = ap::build(annotation)?;
            let reference = self.write_one(doc, page_id, annotation, &appearance)?;
            added.push(reference);
        }

        let written: BTreeSet<String> = annotations.iter().map(|mark| mark.id.nm()).collect();
        let mut items = existing_annots(doc, page_id);
        items.retain(|item| !has_any_nm(doc, item, &written));
        items.extend(added);
        set_page_annots(doc, page_id, items)?;
        Ok(annotations.len())
    }

    /// Removes existing `/Annots` entries carrying any of `nms`.
    ///
    /// Deletion is a write-path operation, not a mutation of the source: the
    /// page arrives from the graft with its old Libellus marks, so simply
    /// omitting a mark from the model would leave it in the output file. Only
    /// our own `/NM` values are matched; a foreign annotation is never removed
    /// by a Libellus delete.
    pub fn remove_nms(
        &mut self,
        doc: &mut Document,
        page_id: ObjectId,
        nms: &BTreeSet<String>,
    ) -> CoreResult<()> {
        if nms.is_empty() {
            return Ok(());
        }
        let mut items = existing_annots(doc, page_id);
        let before = items.len();
        items.retain(|item| !has_any_nm(doc, item, nms));
        if items.len() == before {
            return Ok(());
        }
        set_page_annots(doc, page_id, items)
    }

    fn write_one(
        &mut self,
        doc: &mut Document,
        page_id: ObjectId,
        annotation: &Annotation,
        appearance: &Appearance,
    ) -> CoreResult<Object> {
        // The stream is built before `add_object` borrows the document: passing
        // `add_object(doc, self.appearance_stream(doc, ..))` would need the same
        // `&mut` twice.
        let stream = self.appearance_stream(doc, appearance);
        let ap_id = add_object(doc, Object::Stream(stream));
        let dict = self.annotation_dict(annotation, page_id, ap_id);
        let annot_id = add_object(doc, dict_object(dict));
        Ok(ref_of(annot_id))
    }

    /// The Form XObject holding the drawn mark.
    fn appearance_stream(&mut self, doc: &mut Document, appearance: &Appearance) -> lopdf::Stream {
        let mut dict = Dictionary::new();
        dict.set(b"Type".as_slice(), name_object("XObject"));
        dict.set(b"Subtype".as_slice(), name_object("Form"));
        dict.set(b"FormType".as_slice(), integer_object(1));
        dict.set(
            b"BBox".as_slice(),
            array_object(vec![
                real_object(0.0),
                real_object(0.0),
                real_object(appearance.width),
                real_object(appearance.height),
            ]),
        );
        dict.set(b"Resources".as_slice(), dict_object(self.appearance_resources(doc, appearance)));
        if appearance.needs_alpha {
            // One composite for the whole form, so overlapping parts of a single
            // translucent mark do not darken where they meet.
            let mut group = Dictionary::new();
            group.set(b"S".as_slice(), name_object("Transparency"));
            group.set(b"CS".as_slice(), name_object("DeviceRGB"));
            dict.set(b"Group".as_slice(), dict_object(group));
        }
        make_stream(dict, appearance.content.clone())
    }

    fn appearance_resources(&mut self, doc: &mut Document, appearance: &Appearance) -> Dictionary {
        let mut resources = Dictionary::new();
        if appearance.needs_font {
            let font_id = self.font_object(doc);
            let mut fonts = Dictionary::new();
            fonts.set(FONT_RESOURCE.as_bytes(), ref_of(font_id));
            resources.set(b"Font".as_slice(), dict_object(fonts));
        }
        if appearance.needs_alpha {
            let mut states = Dictionary::new();
            states.set(
                ALPHA_RESOURCE.as_bytes(),
                dict_object(resources::alpha_state(appearance.opacity)),
            );
            resources.set(b"ExtGState".as_slice(), dict_object(states));
        }
        resources
    }

    /// The single Helvetica object every free-text appearance shares.
    fn font_object(&mut self, doc: &mut Document) -> ObjectId {
        if let Some(id) = self.font {
            return id;
        }
        let id = resources::helvetica(doc);
        self.font = Some(id);
        id
    }

    fn annotation_dict(
        &self,
        annotation: &Annotation,
        page_id: ObjectId,
        ap_id: ObjectId,
    ) -> Dictionary {
        let mut dict = Dictionary::new();
        dict.set(b"Type".as_slice(), name_object("Annot"));
        dict.set(b"Subtype".as_slice(), name_object(annotation.subtype()));
        dict.set(b"Rect".as_slice(), rect_array(annotation.rect));
        dict.set(b"P".as_slice(), ref_of(page_id));
        // Printable and not hidden: the two bits that make a mark show up on paper
        // and on screen. A reader that sees neither draws the annotation only in
        // its own comments panel.
        dict.set(b"F".as_slice(), integer_object(4));

        let (r, g, b) = annotation.colour.as_f64();
        dict.set(
            b"C".as_slice(),
            array_object(vec![real_object(r), real_object(g), real_object(b)]),
        );
        if !annotation.author.is_empty() {
            dict.set(b"T".as_slice(), literal(&annotation.author));
        }
        if !annotation.contents.is_empty() {
            dict.set(b"Contents".as_slice(), literal(&annotation.contents));
        }
        if !annotation.created.is_empty() {
            dict.set(b"CreationDate".as_slice(), literal(&annotation.created));
        }
        dict.set(b"NM".as_slice(), literal(&annotation.id.nm()));
        if annotation.resolved {
            // Our own key: PDF has no standard resolved flag for comments, and
            // a foreign reader ignoring an unknown key is the safe behaviour.
            dict.set(b"LibellusResolved".as_slice(), Object::Boolean(true));
        }

        let mut appearance = Dictionary::new();
        appearance.set(b"N".as_slice(), ref_of(ap_id));
        dict.set(b"AP".as_slice(), dict_object(appearance));

        match &annotation.kind {
            AnnotKind::Highlight { quads }
            | AnnotKind::StrikeOut { quads }
            | AnnotKind::Underline { quads } => {
                dict.set(b"QuadPoints".as_slice(), quad_array(quads));
            }
            AnnotKind::TextNote { icon } => {
                dict.set(b"Name".as_slice(), name_object(icon.as_pdf_name()));
            }
            AnnotKind::FreeText {
                font_size,
                quadding,
            } => {
                dict.set(
                    b"DA".as_slice(),
                    string_object(format!("/{FONT_RESOURCE} {font_size} Tf 0 g").into_bytes()),
                );
                dict.set(b"Q".as_slice(), integer_object(quadding.as_i64()));
            }
            AnnotKind::Ink { strokes } => {
                let lists = strokes
                    .iter()
                    .map(|stroke| {
                        array_object(
                            stroke
                                .points
                                .iter()
                                .flat_map(|point| [real_object(point.x), real_object(point.y)])
                                .collect(),
                        )
                    })
                    .collect();
                dict.set(b"InkList".as_slice(), array_object(lists));
                if let Some(stroke) = strokes.first() {
                    let mut border = Dictionary::new();
                    border.set(b"W".as_slice(), real_object(stroke.width));
                    dict.set(b"BS".as_slice(), dict_object(border));
                }
            }
        }
        dict
    }
}

/// Writes one page's `/Annots` array through the one dictionary accessor.
fn set_page_annots(doc: &mut Document, page_id: ObjectId, items: Vec<Object>) -> CoreResult<()> {
    let page = dictionary_mut(doc, page_id).ok_or_else(|| no_page(page_id))?;
    set_object(page, b"Annots", array_object(items));
    Ok(())
}

/// The page's `/Annots` as a list of objects, empty when it has none.
fn existing_annots(doc: &Document, page_id: ObjectId) -> Vec<Object> {
    let Some(page) = dictionary_of(doc, page_id) else {
        return Vec::new();
    };
    match dict_get(page, b"Annots") {
        Some(Object::Array(items)) => items.clone(),
        Some(Object::Reference(id)) => match object_at(doc, *id) {
            Some(Object::Array(items)) => items.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// True when an existing `/Annots` entry carries one of the serials being written.
///
/// Such an entry is removed before the new one is appended: a mark that was
/// reopened and edited would otherwise appear twice, once with the old appearance
/// and once with the new. A foreign annotation with no `/NM`, or with a name that
/// is not one of ours, is never removed.
fn has_any_nm(doc: &Document, item: &Object, written: &BTreeSet<String>) -> bool {
    let dict = match item {
        Object::Reference(id) => match object_at(doc, *id) {
            Some(Object::Dictionary(dict)) => dict,
            _ => return false,
        },
        Object::Dictionary(dict) => dict,
        _ => return false,
    };
    match dict_get(dict, b"NM").and_then(string_bytes) {
        Some(bytes) => written.contains(&decode_pdf_text(bytes)),
        None => false,
    }
}

fn rect_array(rect: crate::geom::PdfRect) -> Object {
    array_object(vec![
        real_object(rect.llx),
        real_object(rect.lly),
        real_object(rect.urx),
        real_object(rect.ury),
    ])
}

fn quad_array(quads: &[PdfQuad]) -> Object {
    let mut values = Vec::with_capacity(quads.len() * 8);
    for quad in quads {
        for value in quad.to_array() {
            values.push(real_object(value));
        }
    }
    array_object(values)
}

fn literal(text: &str) -> Object {
    let (encoded, _substituted) = crate::textcodec::escape_pdf_string(text);
    // `escape_pdf_string` returns the parenthesised literal; the dictionary wants
    // the bytes inside it, so the parentheses are stripped once, here.
    let inner = encoded
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(&encoded);
    string_object(inner.as_bytes().to_vec())
}

fn no_page(page_id: ObjectId) -> CoreError {
    CoreError::new(crate::error::ErrorCode::Internal)
        .with_message("A page that was about to receive annotations is no longer in the document.")
        .with_detail(format!("page object {}", page_id.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::model::{AnnotationId, NoteIcon};
    use crate::geom::PdfRect;
    use crate::pdf::objects::dictionary_of;

    fn document_with_page() -> (Document, ObjectId) {
        let mut doc = Document::new();
        let mut page = Dictionary::new();
        page.set(b"Type".as_slice(), name_object("Page"));
        let page_id = add_object(&mut doc, dict_object(page));
        (doc, page_id)
    }

    fn annots_of(doc: &Document, page_id: ObjectId) -> Vec<Object> {
        let page = dictionary_of(doc, page_id).expect("a page");
        match dict_get(page, b"Annots") {
            Some(Object::Array(items)) => items.clone(),
            _ => Vec::new(),
        }
    }

    fn dict_of_annot(doc: &Document, reference: &Object) -> Dictionary {
        let id = match reference {
            Object::Reference(id) => *id,
            other => panic!("expected a reference, got {other:?}"),
        };
        match object_at(doc, id) {
            Some(Object::Dictionary(dict)) => dict.clone(),
            other => panic!("expected a dictionary, got {other:?}"),
        }
    }

    #[test]
    fn a_highlight_becomes_an_annotation_with_quads_and_an_appearance() {
        let (mut doc, page_id) = document_with_page();
        let annotation = Annotation::highlight(
            AnnotationId(1),
            &[PdfRect::new(10.0, 100.0, 60.0, 112.0)],
        )
        .expect("one line");

        let mut writer = AnnotationWriter::new();
        assert_eq!(writer.write_page(&mut doc, page_id, &[annotation]).expect("written"), 1);

        let annots = annots_of(&doc, page_id);
        assert_eq!(annots.len(), 1);
        let dict = dict_of_annot(&doc, &annots[0]);
        assert_eq!(
            dict.get(b"Subtype".as_slice()).ok(),
            Some(&name_object("Highlight"))
        );
        assert!(dict.get(b"AP".as_slice()).is_ok());
        match dict.get(b"QuadPoints".as_slice()) {
            Ok(Object::Array(values)) => assert_eq!(values.len(), 8),
            other => panic!("expected eight quad numbers, got {other:?}"),
        }
    }

    #[test]
    fn foreign_annotations_are_kept_and_ours_are_appended() {
        let (mut doc, page_id) = document_with_page();
        let foreign = add_object(&mut doc, dict_object(Dictionary::new()));
        {
            let page = dictionary_mut(&mut doc, page_id).expect("a page");
            set_object(page, b"Annots", array_object(vec![ref_of(foreign)]));
        }

        let annotation =
            Annotation::note(AnnotationId(2), PdfRect::new(0.0, 0.0, 20.0, 20.0), NoteIcon::Comment);
        let mut writer = AnnotationWriter::new();
        writer.write_page(&mut doc, page_id, &[annotation]).expect("written");

        let annots = annots_of(&doc, page_id);
        assert_eq!(annots.len(), 2, "the foreign annotation must survive");
        assert_eq!(annots[0], ref_of(foreign));
    }

    #[test]
    fn an_existing_libellus_mark_is_replaced_not_duplicated() {
        let (mut doc, page_id) = document_with_page();
        let old = add_object(&mut doc, dict_object({
            let mut dict = Dictionary::new();
            dict.set(b"NM".as_slice(), string_object(b"libellus:2".to_vec()));
            dict
        }));
        {
            let page = dictionary_mut(&mut doc, page_id).expect("a page");
            set_object(page, b"Annots", array_object(vec![ref_of(old)]));
        }

        let annotation =
            Annotation::note(AnnotationId(2), PdfRect::new(0.0, 0.0, 20.0, 20.0), NoteIcon::Note);
        let mut writer = AnnotationWriter::new();
        writer.write_page(&mut doc, page_id, &[annotation]).expect("written");

        let annots = annots_of(&doc, page_id);
        assert_eq!(annots.len(), 1, "the reopened mark must not appear twice");
        assert_ne!(annots[0], ref_of(old), "the old appearance must be replaced");
    }

    #[test]
    fn removal_deletes_only_the_named_libellus_mark() {
        let (mut doc, page_id) = document_with_page();
        let ours = add_object(&mut doc, dict_object({
            let mut dict = Dictionary::new();
            dict.set(b"NM".as_slice(), string_object(b"libellus:1".to_vec()));
            dict
        }));
        let keep = add_object(&mut doc, dict_object({
            let mut dict = Dictionary::new();
            dict.set(b"NM".as_slice(), string_object(b"libellus:2".to_vec()));
            dict
        }));
        let foreign = add_object(&mut doc, dict_object({
            let mut dict = Dictionary::new();
            dict.set(b"Subtype".as_slice(), name_object("Widget"));
            dict
        }));
        {
            let page = dictionary_mut(&mut doc, page_id).expect("a page");
            set_object(
                page,
                b"Annots",
                array_object(vec![ref_of(ours), ref_of(keep), ref_of(foreign)]),
            );
        }

        let remove = BTreeSet::from(["libellus:1".to_string()]);
        let mut writer = AnnotationWriter::new();
        writer.remove_nms(&mut doc, page_id, &remove).expect("removed");

        let annots = annots_of(&doc, page_id);
        assert_eq!(annots.len(), 2);
        assert!(!has_any_nm(&doc, &annots[0], &remove));
        assert_eq!(annots[1], ref_of(foreign));
    }

    #[test]
    fn a_note_carries_its_icon_name() {
        let (mut doc, page_id) = document_with_page();
        let annotation = Annotation::note(
            AnnotationId(3),
            PdfRect::new(0.0, 0.0, 20.0, 20.0),
            NoteIcon::NewParagraph,
        );
        let mut writer = AnnotationWriter::new();
        writer.write_page(&mut doc, page_id, &[annotation]).expect("written");

        let dict = dict_of_annot(&doc, &annots_of(&doc, page_id)[0]);
        assert_eq!(
            dict.get(b"Name".as_slice()).ok(),
            Some(&name_object("NewParagraph"))
        );
    }

    #[test]
    fn two_free_text_boxes_share_one_font_object() {
        let (mut doc, page_id) = document_with_page();
        let first = Annotation::free_text(AnnotationId(4), PdfRect::new(0.0, 0.0, 100.0, 20.0), 10.0);
        let second = Annotation::free_text(AnnotationId(5), PdfRect::new(0.0, 30.0, 100.0, 50.0), 10.0);
        let mut writer = AnnotationWriter::new();
        writer.write_page(&mut doc, page_id, &[first, second]).expect("written");
        assert!(writer.font.is_some());
        assert_eq!(annots_of(&doc, page_id).len(), 2);
    }

    #[test]
    fn an_empty_list_writes_nothing_at_all() {
        let (mut doc, page_id) = document_with_page();
        let mut writer = AnnotationWriter::new();
        assert_eq!(writer.write_page(&mut doc, page_id, &[]).expect("no-op"), 0);
        assert!(annots_of(&doc, page_id).is_empty());
    }

    #[test]
    fn an_invalid_annotation_refuses_the_page_rather_than_being_skipped() {
        let (mut doc, page_id) = document_with_page();
        let mut annotation =
            Annotation::note(AnnotationId(6), PdfRect::new(0.0, 0.0, 20.0, 20.0), NoteIcon::Comment);
        annotation.opacity = 2.0;
        let mut writer = AnnotationWriter::new();
        assert!(writer.write_page(&mut doc, page_id, &[annotation]).is_err());
        assert!(annots_of(&doc, page_id).is_empty(), "a refused page writes no annotations");
    }
}
