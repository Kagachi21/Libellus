//! The single wrapper over every `lopdf` call in this crate.
//!
//! The invariant this module protects: **every `lopdf` call in `libellus-core`
//! lives in this file, or in `load::load_bytes`, and nowhere else.** Nothing
//! outside this module names a `lopdf` method that reads or writes an object, a
//! dictionary, a stream or the trailer. That is what makes a `lopdf` signature
//! change a one-file fix instead of a sweep: when `Document::add_object` returns
//! `()` in one release and `ObjectId` in the next (`[VERIFY]` `add_object`
//! return type), or when `Stream::new` decides to write `/Length` itself
//! (`[VERIFY]` `Stream::new` shapes), exactly one file changes and no caller
//! learns about it.
//!
//! Three consequences worth stating because they look like style and are not:
//!
//! - **`add_object` computes its own id.** It reads `doc.max_id`, increments it,
//!   inserts into `doc.objects`, and returns the id it used. Whatever
//!   `Document::add_object` returns is ignored, because the plan cannot depend on
//!   a return type that changed shape across 0.3x.
//! - **`make_stream` writes `/Length` after construction, not during.** The
//!   dictionary is built by hand and `/Length` is set from `content.len()` once
//!   the stream exists, so the value is true whatever `Stream::new` did.
//! - **`rect_from_array` never indexes.** A `/MediaBox` in a user file can have
//!   three entries, or zero; `get` plus `?` turns that into `None` rather than a
//!   panic in the one code path every page passes through.

use std::borrow::Cow;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};

use crate::geom::PdfRect;

// ---------------------------------------------------------------------------
// Reading a dictionary
// ---------------------------------------------------------------------------

/// The raw value stored under `key`, without following a reference.
///
/// "Raw" matters: `/Resources` on a page may legitimately be
/// `Object::Reference(id)` and `inherit::materialise` must copy that reference,
/// not its target, so callers that want the target ask [`resolve`] explicitly.
pub fn dict_get<'a>(dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    dict.get(key).ok()
}

/// The value under `key` when it is a name, as a string.
pub fn get_name<'a>(dict: &'a Dictionary, key: &[u8]) -> Option<&'a str> {
    match dict_get(dict, key)? {
        Object::Name(name) => std::str::from_utf8(name).ok(),
        _ => None,
    }
}

/// The value under `key` when it is an integer.
pub fn get_int(dict: &Dictionary, key: &[u8]) -> Option<i64> {
    match dict_get(dict, key)? {
        Object::Integer(value) => Some(*value),
        _ => None,
    }
}

/// The value under `key` as a real, accepting either an integer or a real.
///
/// PDF has no single number type: a `/UserUnit` of `1` and a `/MediaBox` entry of
/// `595.276` are both legal, and a producer that writes an integer where a real
/// was expected is common enough that refusing it would reject real documents.
pub fn get_real(dict: &Dictionary, key: &[u8]) -> Option<f64> {
    match dict_get(dict, key)? {
        Object::Integer(value) => Some(*value as f64),
        Object::Real(value) => Some(*value as f64),
        _ => None,
    }
}

/// The value under `key` when it is an array.
pub fn get_array<'a>(dict: &'a Dictionary, key: &[u8]) -> Option<&'a Vec<Object>> {
    match dict_get(dict, key)? {
        Object::Array(items) => Some(items),
        _ => None,
    }
}

/// The bytes of the value under `key` when it is a PDF string, either format.
pub fn get_string_bytes<'a>(dict: &'a Dictionary, key: &[u8]) -> Option<&'a [u8]> {
    string_bytes(dict_get(dict, key)?)
}

/// The bytes of a PDF string object, for `Object::String` in either format.
pub fn string_bytes(object: &Object) -> Option<&[u8]> {
    match object {
        Object::String(bytes, _format) => Some(bytes.as_slice()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Following a reference
// ---------------------------------------------------------------------------

/// Follows one `Object::Reference`, leaving anything else unchanged.
///
/// One level, deliberately. A reference to a reference is malformed, and a loop
/// of references would hang a recursive resolver; a caller that meets one sees
/// the inner `Reference` and can decide.
pub fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    match object {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

/// The dictionary an object denotes, after following a reference.
pub fn dict_of<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Dictionary> {
    match resolve(doc, object)? {
        Object::Dictionary(dict) => Some(dict),
        _ => None,
    }
}

/// The stream an object denotes, after following a reference.
pub fn as_stream<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Stream> {
    match resolve(doc, object)? {
        Object::Stream(stream) => Some(stream),
        _ => None,
    }
}

/// A stream's content bytes, and whether the filters were actually reversed.
///
/// The second value is the point. A caller that reports "these are the
/// operators in this stream" is telling the user something about decoded bytes,
/// and when decoding fails it is telling them something false: the bytes are
/// then the compressed payload and every token in it is noise. Returning the
/// flag alongside the bytes makes the two impossible to separate, so the caller
/// cannot print a histogram without also knowing whether it means anything.
///
/// The fallback is `stream.content` rather than an error because a stream with
/// an unknown filter is still a stream the user's file contains, and `inspect`
/// should describe it as undecoded rather than refuse the page.
///
/// This lives here rather than at the call site for the reason rule 1 of this
/// module gives: `decompressed_content` is a `lopdf` method, and a `lopdf`
/// signature change must cost one file. `Cow` so the decoded case does not copy
/// a second time on its way into the caller's buffer.
pub fn stream_content(stream: &Stream) -> (Cow<'_, [u8]>, bool) {
    // lopdf's `decompressed_content` starts from an empty output and only
    // fills it inside the filter loop, so an unfiltered stream comes back
    // empty rather than unchanged. Read `/Filter` first: no filter means the
    // content bytes are already the decoded bytes.
    let unfiltered = match stream.dict.get(b"Filter") {
        Err(_) => true,
        Ok(Object::Null) => true,
        Ok(Object::Array(items)) => items.is_empty(),
        Ok(_) => false,
    };
    if unfiltered {
        return (Cow::Borrowed(stream.content.as_slice()), true);
    }
    match stream.decompressed_content() {
        Ok(bytes) => (Cow::Owned(bytes), true),
        Err(_) => (Cow::Borrowed(stream.content.as_slice()), false),
    }
}

/// The object id an object denotes, when it is a reference.
pub fn object_id(object: &Object) -> Option<ObjectId> {
    match object {
        Object::Reference(id) => Some(*id),
        _ => None,
    }
}

/// The dictionary stored at `id`.
pub fn dictionary_of<'a>(doc: &'a Document, id: ObjectId) -> Option<&'a Dictionary> {
    doc.get_dictionary(id).ok()
}

/// The dictionary stored at `id`, for writing.
pub fn dictionary_mut<'a>(doc: &'a mut Document, id: ObjectId) -> Option<&'a mut Dictionary> {
    doc.get_dictionary_mut(id).ok()
}

// ---------------------------------------------------------------------------
// The trailer
// ---------------------------------------------------------------------------

/// A raw value from the trailer dictionary.
///
/// `trailer` is a public field on `Document` and `catalog()` exists as a
/// convenience; both are unconfirmed for the resolved version (`[VERIFY]`
/// `catalog()` / `trailer` field names), so the field is read here and nowhere
/// else and the catalog is walked from `/Root` by hand in `load`.
pub fn trailer_get<'a>(doc: &'a Document, key: &[u8]) -> Option<&'a Object> {
    doc.trailer.get(key).ok()
}

/// The object id the trailer names as `/Root`.
pub fn catalog_id(doc: &Document) -> Option<ObjectId> {
    match trailer_get(doc, b"Root")? {
        Object::Reference(id) => Some(*id),
        _ => None,
    }
}

/// Writes a value into the trailer dictionary.
pub fn trailer_set(doc: &mut Document, key: &[u8], value: Object) {
    doc.trailer.set(key, value);
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Sets a value on a dictionary.
///
/// The one setter. `Dictionary::set` accepts anything convertible into a key and
/// a value in the versions this crate targets; passing `&[u8]` for the key works
/// under both the generic and the slice signature, which is why the signature
/// here takes a slice and never a `Vec`.
pub fn set_object(dict: &mut Dictionary, key: &[u8], value: Object) {
    dict.set(key, value);
}

/// Sets a value on a dictionary to a reference to `id`.
pub fn set_ref(dict: &mut Dictionary, key: &[u8], id: ObjectId) {
    set_object(dict, key, ref_of(id));
}

/// Removes a key from a dictionary, reporting whether it was present.
///
/// The counterpart of [`set_object`]: a sanitiser that "removed" a script by
/// writing `null` would leave the key in the dictionary and the report would be
/// false. `Dictionary::remove` is the lopdf method this wraps; if a pinned
/// version names it differently, the fallback is to rebuild the dictionary
/// without that key in this one function.
pub fn dict_remove(dict: &mut Dictionary, key: &[u8]) -> bool {
    dict.remove(key).is_some()
}

/// Builds a stream whose `/Length` is the true length of `content`.
///
/// The dictionary is supplied by the caller and is completed here: `/Length` is
/// written after the stream exists, from `content.len()`, so it is correct no
/// matter what `Stream::new` decided to do (`[VERIFY]` `Stream::new` shapes).
/// `/Filter` is never
/// added: compression is a deliberate step in `pdf::compress`, not a side effect
/// of construction.
pub fn make_stream(dict: Dictionary, content: Vec<u8>) -> Stream {
    let mut stream = Stream::new(dict, content);
    let length = stream.content.len() as i64;
    stream.dict.set(b"Length".as_slice(), Object::Integer(length));
    stream
}

/// A stream whose bytes were rewritten after decoding, so the source's encoding
/// keys no longer describe them.
///
/// Keeping `/Filter` on decoded bytes is the defect this exists to prevent: a
/// reader would try to inflate plain operators and the rewritten page would
/// vanish. `make_stream` sets the new `/Length`; `/Filter`, `/DecodeParms` and
/// the old length are dropped here.
pub fn decoded_stream(dict: &Dictionary, content: Vec<u8>) -> Stream {
    let mut clean = Dictionary::new();
    for (key, value) in dict_entries(dict) {
        if key == b"Filter".as_slice() || key == b"DecodeParms".as_slice() || key == b"Length".as_slice() {
            continue;
        }
        clean.set(key, value.clone());
    }
    make_stream(clean, content)
}

/// Adds an object and returns the id it was stored under.
///
/// The id is computed here from `doc.max_id`, not taken from
/// `Document::add_object`'s return value, which is `()` in some 0.3x releases
/// (`[VERIFY]` `add_object` return type). Generation 0 is used throughout:
/// Libellus never reuses an object number, so a nonzero generation would be
/// noise.
pub fn add_object(doc: &mut Document, object: Object) -> ObjectId {
    let id = reserve_id(doc);
    set_object_at(doc, id, object);
    id
}

/// Reserves an object id without deciding what goes in it.
///
/// The graft needs the id *before* the body, in two places: a page dictionary's
/// `/Parent` points at a `/Pages` node that does not exist yet, and an outline
/// item's `/First` points at children that are built after it. A remap also has
/// to hold the new id before it recurses, or a cycle (`page → /Annots → /P →
/// page`) never terminates.
///
/// The slot is filled with `Object::Null` rather than left absent, so a document
/// that is abandoned half-built is still structurally readable instead of
/// carrying a reference to nothing.
pub fn reserve_id(doc: &mut Document) -> ObjectId {
    let id: ObjectId = (doc.max_id.saturating_add(1), 0);
    doc.max_id = id.0;
    let _replaced = doc.objects.insert(id, Object::Null);
    id
}

/// Stores `object` under an id obtained from [`reserve_id`].
pub fn set_object_at(doc: &mut Document, id: ObjectId, object: Object) {
    let _replaced = doc.objects.insert(id, object);
}

/// The object stored at `id`, without following anything.
///
/// The by-id counterpart of [`resolve`]: the graft walks a source document it
/// does not own, so it has ids in hand rather than references into a dictionary.
pub fn object_at<'a>(doc: &'a Document, id: ObjectId) -> Option<&'a Object> {
    doc.get_object(id).ok()
}

/// Every key and value of a dictionary, as byte-slice keys.
///
/// The graft copies a page dictionary without knowing which keys it has, because
/// "anything else present" is the requirement: a `/BleedBox`, a `/Tabs`, a
/// `/StructParents` all have to survive a reorder or the output is not the
/// document the user had.
pub fn dict_entries<'a>(dict: &'a Dictionary) -> impl Iterator<Item = (&'a [u8], &'a Object)> + 'a {
    dict.iter().map(|(key, value)| (key.as_slice(), value))
}

/// The object form of an object id.
pub fn ref_of(id: ObjectId) -> Object {
    Object::Reference(id)
}

/// An integer object.
pub fn integer_object(value: i64) -> Object {
    Object::Integer(value)
}

/// A real object.
pub fn real_object(value: f64) -> Object {
    Object::Real(value as f32)
}

/// A name object.
pub fn name_object(name: &str) -> Object {
    Object::Name(name.as_bytes().to_vec())
}

/// A literal string object from already-encoded WinAnsi bytes.
pub fn string_object(bytes: Vec<u8>) -> Object {
    Object::String(bytes, StringFormat::Literal)
}

/// An array object.
pub fn array_object(items: Vec<Object>) -> Object {
    Object::Array(items)
}

/// A dictionary object.
pub fn dict_object(dict: Dictionary) -> Object {
    Object::Dictionary(dict)
}

// ---------------------------------------------------------------------------
// Rectangles
// ---------------------------------------------------------------------------

/// A `/MediaBox`-shaped array as a rectangle.
///
/// Accepts more than four entries and uses the first four, which is what readers
/// do; fewer than four is `None` rather than a partially filled rectangle.
pub fn rect_from_array(array: &[Object]) -> Option<PdfRect> {
    let llx = number(array.first()?)?;
    let lly = number(array.get(1)?)?;
    let urx = number(array.get(2)?)?;
    let ury = number(array.get(3)?)?;
    Some(PdfRect::new(llx, lly, urx, ury))
}

/// The array form of a rectangle, as four reals.
pub fn array_from_rect(rect: PdfRect) -> Vec<Object> {
    vec![
        real_object(rect.llx),
        real_object(rect.lly),
        real_object(rect.urx),
        real_object(rect.ury),
    ]
}

/// A number object as a real, accepting either representation.
fn number(object: &Object) -> Option<f64> {
    match object {
        Object::Integer(value) => Some(*value as f64),
        Object::Real(value) => Some(*value as f64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number_array() -> Vec<Object> {
        vec![
            Object::Integer(0),
            Object::Real(10.5),
            Object::Integer(595),
            Object::Real(842.25),
        ]
    }

    #[test]
    fn a_rect_is_read_from_integers_and_reals_alike() {
        let rect = rect_from_array(&number_array()).expect("four numbers");
        assert_eq!(rect.llx, 0.0);
        assert_eq!(rect.lly, 10.5);
        assert_eq!(rect.urx, 595.0);
        assert_eq!(rect.ury, 842.25);
    }

    #[test]
    fn a_short_rect_is_none_rather_than_a_partial_rectangle() {
        let short = vec![Object::Integer(0), Object::Integer(0), Object::Integer(1)];
        assert!(rect_from_array(&short).is_none());
        assert!(rect_from_array(&[]).is_none());
        let wrong_type = vec![
            Object::Integer(0),
            Object::Name(b"x".to_vec()),
            Object::Integer(1),
            Object::Integer(1),
        ];
        assert!(rect_from_array(&wrong_type).is_none());
    }

    #[test]
    fn a_rect_survives_a_round_trip_through_the_array_form() {
        let original = PdfRect::new(1.0, 2.0, 3.0, 4.0);
        let array = array_from_rect(original);
        let back = rect_from_array(&array).expect("round trip");
        assert_eq!(back, original);
    }

    #[test]
    fn a_made_stream_carries_the_true_length() {
        let dict = Dictionary::new();
        let stream = make_stream(dict, b"BT ET".to_vec());
        assert_eq!(stream.content.len(), 5);
        assert_eq!(stream.dict.get(b"Length".as_slice()).ok(), Some(&Object::Integer(5)));
        // No /Filter: compression is a separate, deliberate step.
        assert!(stream.dict.get(b"Filter".as_slice()).is_err());
    }

    #[test]
    fn an_added_object_gets_the_next_id_and_is_findable() {
        let mut doc = Document::with_version("1.7");
        let before = doc.max_id;
        let id = add_object(&mut doc, Object::Integer(7));
        assert_eq!(id.0, before.saturating_add(1));
        assert_eq!(id.1, 0);
        assert_eq!(doc.max_id, id.0);
        assert_eq!(doc.get_object(id).ok(), Some(&Object::Integer(7)));

        // A second add takes the next number, never the same one.
        let second = add_object(&mut doc, Object::Integer(8));
        assert!(second.0 > id.0);
    }

    #[test]
    fn names_and_strings_round_trip() {
        let mut dict = Dictionary::new();
        set_object(&mut dict, b"Type".as_slice(), name_object("Page"));
        assert_eq!(get_name(&dict, b"Type".as_slice()), Some("Page"));

        set_object(&mut dict, b"Title".as_slice(), string_object(b"Report".to_vec()));
        assert_eq!(get_string_bytes(&dict, b"Title".as_slice()), Some(&b"Report"[..]));
    }

    #[test]
    fn a_reference_is_resolved_and_a_direct_object_is_not_disturbed() {
        let mut doc = Document::with_version("1.7");
        let id = add_object(&mut doc, Object::Integer(42));
        let reference = ref_of(id);

        assert_eq!(resolve(&doc, &reference), Some(&Object::Integer(42)));
        assert_eq!(resolve(&doc, &Object::Integer(9)), Some(&Object::Integer(9)));
        assert!(dict_of(&doc, &reference).is_none(), "an integer is not a dictionary");
    }
}
