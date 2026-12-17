//! Appending a stream to a page without touching what is already there.
//!
//! Every feature that adds content to a page ends here: an annotation's
//! appearance, a watermark, a page number, the OCR text layer, a redaction
//! rectangle, a page background. They differ in what they draw and not at all in
//! how the bytes reach the page, so there is one function for the second half.
//!
//! **The invariant: a page's existing content is never rewritten.** `/Contents`
//! is either a stream or an array of streams, and appending means growing that
//! array or turning a lone stream into one. The old objects are untouched, which
//! is what makes per-page content-stream identity possible: a test can hash the
//! streams a page had before and find them unchanged afterwards.
//!
//! Three shapes are handled because real files contain all three:
//!
//! - no `/Contents` at all, which a blank page has;
//! - one reference, which is what most producers write;
//! - an array, which is what a producer writes after its own incremental edit.
//!
//! A fourth exists in the wild and is refused: `/Contents` holding something that
//! is not a stream, a reference or an array. Guessing there would mean writing a
//! file whose content nobody can read, so the page is left alone and the caller is
//! told which page it was.

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, ErrorCode};

use super::objects::{
    add_object, array_object, dict_get, dictionary_mut, dictionary_of, make_stream, object_at,
    ref_of, set_object, set_ref,
};

/// Appends `content` after everything the page already draws.
pub fn append_to_page(
    doc: &mut Document,
    page_id: ObjectId,
    content: &[u8],
) -> Result<Option<ObjectId>, CoreError> {
    add_stream(doc, page_id, content, false)
}

/// Prepends `content` so it is drawn *behind* everything the page already draws.
///
/// This is what a page background needs: a stream appended after the content
/// would paint over the text it is meant to sit behind.
pub fn prepend_to_page(
    doc: &mut Document,
    page_id: ObjectId,
    content: &[u8],
) -> Result<Option<ObjectId>, CoreError> {
    add_stream(doc, page_id, content, true)
}

fn add_stream(
    doc: &mut Document,
    page_id: ObjectId,
    content: &[u8],
    at_front: bool,
) -> Result<Option<ObjectId>, CoreError> {
    if content.is_empty() {
        return Ok(None);
    }

    // The existing value is cloned before anything is added, so the borrow of the
    // page dictionary ends before `add_object` needs the document mutably. An
    // array of references is small; a stream is moved out of the clone and into
    // its own object below.
    let existing = dictionary_of(doc, page_id).and_then(|page| dict_get(page, b"Contents").cloned());

    let new_id = add_object(doc, Object::Stream(make_stream(Dictionary::new(), content.to_vec())));

    let mut items: Vec<Object> = match existing {
        None => {
            let Some(page) = dictionary_mut(doc, page_id) else {
                return Err(no_page(page_id));
            };
            set_ref(page, b"Contents", new_id);
            return Ok(Some(new_id));
        }
        Some(Object::Reference(id)) => match object_at(doc, id) {
            // A reference to an array is legal in practice even though the
            // specification describes the array inline. Splicing its entries keeps
            // the array object itself untouched, which is the point of this module.
            Some(Object::Array(entries)) => entries.clone(),
            _ => vec![ref_of(id)],
        },
        Some(Object::Array(entries)) => entries,
        Some(Object::Stream(stream)) => {
            // A direct stream in `/Contents` is legal but unusual. Promoting it to
            // its own object is the only way to keep it while adding a second
            // stream, and promotion does not change what it draws.
            let promoted = add_object(doc, Object::Stream(stream));
            vec![ref_of(promoted)]
        }
        Some(_) => {
            return Err(CoreError::new(ErrorCode::Damaged)
                .with_message("This page's content is not a stream, so nothing can be added to it.")
                .with_detail(format!("page object {}", page_id.0)))
        }
    };

    let reference = ref_of(new_id);
    if at_front {
        items.insert(0, reference);
    } else {
        items.push(reference);
    }

    let Some(page) = dictionary_mut(doc, page_id) else {
        return Err(no_page(page_id));
    };
    set_object(page, b"Contents", array_object(items));
    Ok(Some(new_id))
}

fn no_page(page_id: ObjectId) -> CoreError {
    CoreError::new(ErrorCode::Internal)
        .with_message("A page that was about to receive content is no longer in the document.")
        .with_detail(format!("page object {}", page_id.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::objects::{dict_object, name_object};

    fn document_with_page(contents: Option<Object>) -> (Document, ObjectId) {
        let mut doc = Document::new();
        let mut page = Dictionary::new();
        page.set(b"Type".as_slice(), name_object("Page"));
        if let Some(contents) = contents {
            page.set(b"Contents".as_slice(), contents);
        }
        let page_id = add_object(&mut doc, dict_object(page));
        (doc, page_id)
    }

    fn contents_of(doc: &Document, page_id: ObjectId) -> Object {
        let page = dictionary_of(doc, page_id).expect("a page");
        dict_get(page, b"Contents").cloned().expect("/Contents")
    }

    #[test]
    fn a_page_with_no_content_gets_a_lone_reference() {
        let (mut doc, page_id) = document_with_page(None);
        let id = append_to_page(&mut doc, page_id, b"q Q").expect("appended").expect("an id");
        match contents_of(&doc, page_id) {
            Object::Reference(stored) => assert_eq!(stored, id),
            other => panic!("expected a reference, got {other:?}"),
        }
    }

    #[test]
    fn a_single_stream_becomes_a_two_entry_array_in_order() {
        let (mut doc, page_id) = document_with_page(None);
        let first = append_to_page(&mut doc, page_id, b"original").expect("appended").expect("id");
        let second = append_to_page(&mut doc, page_id, b"added").expect("appended").expect("id");

        match contents_of(&doc, page_id) {
            Object::Array(items) => {
                assert_eq!(items, vec![ref_of(first), ref_of(second)]);
            }
            other => panic!("expected an array, got {other:?}"),
        }
    }

    #[test]
    fn prepending_puts_the_new_stream_first_so_it_draws_behind() {
        let (mut doc, page_id) = document_with_page(None);
        let original = append_to_page(&mut doc, page_id, b"original").expect("appended").expect("id");
        let background = prepend_to_page(&mut doc, page_id, b"background").expect("prepended").expect("id");

        match contents_of(&doc, page_id) {
            Object::Array(items) => assert_eq!(items, vec![ref_of(background), ref_of(original)]),
            other => panic!("expected an array, got {other:?}"),
        }
    }

    #[test]
    fn an_existing_array_is_grown_rather_than_replaced() {
        let (mut doc, page_id) = document_with_page(None);
        let a = add_object(&mut doc, Object::Stream(make_stream(Dictionary::new(), b"a".to_vec())));
        let b = add_object(&mut doc, Object::Stream(make_stream(Dictionary::new(), b"b".to_vec())));
        {
            let page = dictionary_mut(&mut doc, page_id).expect("a page");
            set_object(page, b"Contents", array_object(vec![ref_of(a), ref_of(b)]));
        }

        let added = append_to_page(&mut doc, page_id, b"c").expect("appended").expect("id");
        match contents_of(&doc, page_id) {
            Object::Array(items) => {
                assert_eq!(items, vec![ref_of(a), ref_of(b), ref_of(added)]);
            }
            other => panic!("expected an array, got {other:?}"),
        }
    }

    #[test]
    fn a_reference_to_an_array_is_spliced_and_the_array_object_survives() {
        let (mut doc, page_id) = document_with_page(None);
        let inner = add_object(&mut doc, Object::Stream(make_stream(Dictionary::new(), b"a".to_vec())));
        let array_id = add_object(&mut doc, array_object(vec![ref_of(inner)]));
        {
            let page = dictionary_mut(&mut doc, page_id).expect("a page");
            set_ref(page, b"Contents", array_id);
        }

        let added = append_to_page(&mut doc, page_id, b"b").expect("appended").expect("id");
        assert!(object_at(&doc, array_id).is_some(), "the array object is untouched");
        match contents_of(&doc, page_id) {
            Object::Array(items) => assert_eq!(items, vec![ref_of(inner), ref_of(added)]),
            other => panic!("expected an array, got {other:?}"),
        }
    }

    #[test]
    fn empty_content_adds_no_object_at_all() {
        let (mut doc, page_id) = document_with_page(None);
        let before = doc.objects.len();
        assert!(append_to_page(&mut doc, page_id, b"").expect("no-op").is_none());
        assert_eq!(doc.objects.len(), before, "an empty stream is still an object");
        assert!(dict_get(dictionary_of(&doc, page_id).expect("page"), b"Contents").is_none());
    }

    #[test]
    fn a_contents_entry_that_is_not_a_stream_is_refused() {
        let (mut doc, page_id) = document_with_page(Some(Object::Integer(7)));
        let error = append_to_page(&mut doc, page_id, b"q Q").err().expect("refused");
        assert_eq!(error.code, ErrorCode::Damaged);
    }
}
