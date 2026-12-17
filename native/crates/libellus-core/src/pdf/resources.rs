//! Shared resources for streams this product generates.
//!
//! An appearance stream that names `/F1` is only correct when the object owning
//! that stream declares `/F1`. Annotations and overlays both name the same two
//! resource ids, so the dictionaries they point at are built here once rather
//! than in each writer. The writers still own the ids they cache: one
//! `AnnotationWriter` and one `OverlayWriter` each reuse a single font object.

use lopdf::{Dictionary, Document};

use super::objects::{add_object, dict_object, name_object, real_object};

/// Adds one Helvetica font and returns its id.
///
/// `WinAnsiEncoding` is the encoding the content builder's `show_text` escapes
/// into, so a stream that uses a different encoding would show the wrong bytes
/// for the same string.
pub fn helvetica(doc: &mut Document) -> lopdf::ObjectId {
    let mut font = Dictionary::new();
    font.set(b"Type".as_slice(), name_object("Font"));
    font.set(b"Subtype".as_slice(), name_object("Type1"));
    font.set(b"BaseFont".as_slice(), name_object("Helvetica"));
    font.set(b"Encoding".as_slice(), name_object("WinAnsiEncoding"));
    add_object(doc, dict_object(font))
}

/// The `/ExtGState` dictionary for one opacity value.
///
/// Both `ca` and `CA` are set because a generated mark may fill and stroke in the
/// same stream. Leaving one out makes a translucent outline behave differently
/// from a translucent fill in the same mark.
pub fn alpha_state(opacity: f64) -> Dictionary {
    let mut state = Dictionary::new();
    state.set(b"ca".as_slice(), real_object(opacity));
    state.set(b"CA".as_slice(), real_object(opacity));
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::objects::{dictionary_of, get_name, get_real};

    #[test]
    fn the_shared_font_uses_the_encoding_the_escaper_writes() {
        let mut doc = Document::new();
        let id = helvetica(&mut doc);
        let font = dictionary_of(&doc, id).expect("font");
        assert_eq!(get_name(font, b"BaseFont".as_slice()), Some("Helvetica"));
        assert_eq!(get_name(font, b"Encoding".as_slice()), Some("WinAnsiEncoding"));
    }

    #[test]
    fn the_alpha_state_sets_both_fill_and_stroke() {
        let state = alpha_state(0.25);
        assert_eq!(get_real(&state, b"ca".as_slice()), Some(0.25));
        assert_eq!(get_real(&state, b"CA".as_slice()), Some(0.25));
    }
}
