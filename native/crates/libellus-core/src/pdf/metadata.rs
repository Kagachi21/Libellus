//! The document information dictionary: read it, and write the parts the user
//! asked to change.
//!
//! Two rules, both of them acceptance criteria rather than preferences.
//!
//! **1. `/Producer` is never written.** Not cleared, not replaced, not touched.
//! The source's Producer survives verbatim into the output, because a tool that
//! stamps its own name into somebody else's document is lying about who produced
//! it, and because "was this file modified" is a question a user answers by
//! looking there. `MetadataDraft` has no Producer field, and `apply` never
//! constructs the key — that is how the rule is enforced, not a comment asking
//! nicely.
//!
//! **2. Absent means "leave it alone", never "clear it".** `None` means the dialog
//! did not touch that field, so the source value stays. Clearing is a deliberate
//! act the UI expresses by sending an empty string, which is a different value from
//! `None` and is written as such.
//!
//! `/Keywords` is where that distinction stops being decorative. It is the only
//! field whose value is a list, so it is the only one where "the user has none" and
//! "the user said nothing" used to be the same value — an empty `Vec` — and the
//! writer read it as the second. `MetadataDraft::keywords` is therefore
//! `Option<Vec<String>>`: `None` preserves, `Some(vec![])` clears, `Some(list)`
//! writes.
//!
//! Reading is deliberately tolerant. Text values may be `Literal` (WinAnsi) or
//! `String` (UTF-16BE with a byte-order mark), and `/Keywords` may be a single
//! comma-separated string or an array of strings — both shapes appear in real
//! files. Decoding goes through [`crate::textcodec`], which already owns every
//! byte-to-character decision in this crate, so there is exactly one table to be
//! wrong.

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::pdf::objects;
use crate::plan::MetadataDraft;
use crate::textcodec;

const KEY_TITLE: &[u8] = b"Title";
const KEY_AUTHOR: &[u8] = b"Author";
const KEY_SUBJECT: &[u8] = b"Subject";
const KEY_KEYWORDS: &[u8] = b"Keywords";
const KEY_CREATOR: &[u8] = b"Creator";
const KEY_PRODUCER: &[u8] = b"Producer";

/// The information dictionary, decoded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InfoRead {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    /// `/Keywords`, whether it arrived as one string or as an array.
    pub keywords: Vec<String>,
    pub creator: Option<String>,
    /// Read-only in the product: shown in the metadata dialog, never editable,
    /// never written. See the module rule.
    pub producer: Option<String>,
}

impl InfoRead {
    /// True when the document declared nothing at all.
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.author.is_none()
            && self.subject.is_none()
            && self.keywords.is_empty()
            && self.creator.is_none()
            && self.producer.is_none()
    }
}

/// Reads the information dictionary.
///
/// A missing `/Info`, a `/Info` that is not a dictionary, and a field of an
/// unexpected type all read as absent rather than as an error: metadata is
/// decoration, and refusing to open a document because its Producer is an
/// integer would be a poor trade.
pub fn read(doc: &Document) -> InfoRead {
    let dict = match info_dictionary(doc) {
        Some(dict) => dict,
        None => return InfoRead::default(),
    };

    InfoRead {
        title: text_field(doc, dict, KEY_TITLE),
        author: text_field(doc, dict, KEY_AUTHOR),
        subject: text_field(doc, dict, KEY_SUBJECT),
        keywords: keyword_field(doc, dict),
        creator: text_field(doc, dict, KEY_CREATOR),
        producer: text_field(doc, dict, KEY_PRODUCER),
    }
}

/// Writes the fields the draft actually sets.
///
/// A no-op when the draft is empty, so a save that changed nothing about the
/// metadata writes nothing about the metadata. `/Producer` is never written under
/// any circumstance — see the module rule.
pub fn apply(doc: &mut Document, draft: &MetadataDraft) -> CoreResult<()> {
    if draft.is_empty() {
        return Ok(());
    }

    let info_id = ensure_info(doc)?;
    let dict = objects::dictionary_mut(doc, info_id).ok_or_else(|| {
        CoreError::new(ErrorCode::Internal)
            .with_message("The information dictionary could not be written.")
            .with_detail(format!("info={info_id:?} is not a dictionary"))
    })?;

    if let Some(title) = draft.title.as_deref() {
        write_text(dict, KEY_TITLE, title);
    }
    if let Some(author) = draft.author.as_deref() {
        write_text(dict, KEY_AUTHOR, author);
    }
    if let Some(subject) = draft.subject.as_deref() {
        write_text(dict, KEY_SUBJECT, subject);
    }
    // `/Keywords` is the one field whose "absent" and "empty" are different
    // instructions. `None` writes nothing, so the source's keywords survive;
    // `Some(vec![])` writes the empty string, which is how the user says "none".
    // Writing the empty value rather than removing the key is deliberate: absent and
    // `()` read the same to a PDF reader, and keeping the key keeps the dictionary
    // the shape the source had.
    if draft.keywords.is_some() {
        // One comma-separated string, which is the shape every reader splits.
        write_text(dict, KEY_KEYWORDS, &draft.keywords_joined());
    }
    if let Some(creator) = draft.creator.as_deref() {
        write_text(dict, KEY_CREATOR, creator);
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

fn info_dictionary(doc: &Document) -> Option<&Dictionary> {
    let info = objects::trailer_get(doc, b"Info".as_slice())?;
    objects::dict_of(doc, info)
}

fn text_field(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<String> {
    let object = objects::dict_get(dict, key)?;
    let resolved = objects::resolve(doc, object)?;
    let bytes = objects::string_bytes(resolved)?;
    let text = textcodec::decode_pdf_text(bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn keyword_field(doc: &Document, dict: &Dictionary) -> Vec<String> {
    let object = match objects::dict_get(dict, KEY_KEYWORDS) {
        Some(object) => object,
        None => return Vec::new(),
    };
    let resolved = match objects::resolve(doc, object) {
        Some(resolved) => resolved,
        None => return Vec::new(),
    };

    match resolved {
        Object::String(bytes, _format) => split_keywords(&textcodec::decode_pdf_text(bytes)),
        Object::Array(items) => {
            let mut out: Vec<String> = Vec::new();
            for item in items {
                if let Some(inner) = objects::resolve(doc, item) {
                    if let Some(bytes) = objects::string_bytes(inner) {
                        out.extend(split_keywords(&textcodec::decode_pdf_text(bytes)));
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

fn split_keywords(text: &str) -> Vec<String> {
    text.split(',')
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .map(|part| part.to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Finds the Info object, creating one and pointing the trailer at it when the
/// document has none.
///
/// The borrow of the trailer ends before the mutation begins: the existing
/// dictionary is cloned out, so `add_object` is called with no live borrow.
fn ensure_info(doc: &mut Document) -> CoreResult<ObjectId> {
    let existing: Option<(Option<ObjectId>, Option<Dictionary>)> = {
        match objects::trailer_get(doc, b"Info".as_slice()) {
            Some(object) => {
                let id = objects::object_id(object);
                let inline = if id.is_none() {
                    objects::dict_of(doc, object).cloned()
                } else {
                    None
                };
                Some((id, inline))
            }
            None => None,
        }
    };

    match existing {
        Some((Some(id), _)) => Ok(id),
        Some((None, Some(dict))) => {
            let id = objects::add_object(doc, objects::dict_object(dict));
            objects::trailer_set(doc, b"Info".as_slice(), objects::ref_of(id));
            Ok(id)
        }
        _ => {
            let id = objects::add_object(doc, objects::dict_object(Dictionary::new()));
            objects::trailer_set(doc, b"Info".as_slice(), objects::ref_of(id));
            Ok(id)
        }
    }
}

/// Writes a text value as UTF-16BE with a byte-order mark.
///
/// Every text value, `/Keywords` included. WinAnsi transliteration is right for
/// overlay text, where the font cannot do better and a missing glyph is worse than a
/// substitute; it is wrong here, because a title is the one field a user types in
/// their own language and `中文` written as `??` is a title the save destroyed
/// silently. The reader in [`textcodec`] already decodes this form, so what this
/// writes is what a PDF reader and this crate both read back unchanged.
fn write_text(dict: &mut Dictionary, key: &[u8], text: &str) {
    objects::set_object(
        dict,
        key,
        objects::string_object(textcodec::encode_utf16be(text)),
    );
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::StringFormat;

    /// Encodes `text` the way a *source* file usually encodes it: WinAnsi, with a
    /// `?` for anything it cannot represent.
    ///
    /// This crate's writer emits UTF-16BE (see `write_text`), so a helper that
    /// used the crate's own encoder would make every reading test a round trip
    /// through one table. Writing the source as WinAnsi keeps the two directions
    /// independent: if `decode_pdf_text` and `encode_utf16be` were both wrong in
    /// the same way, `a_source_dictionary_is_read_back_field_by_field` would still
    /// fail.
    fn winansi_bytes(text: &str) -> Vec<u8> {
        text.chars()
            .map(|character| textcodec::winansi_byte(character).unwrap_or(b'?'))
            .collect()
    }

    fn doc_with_info(entries: &[(&[u8], &str)]) -> Document {
        let mut doc = Document::with_version("1.7");
        let mut info = Dictionary::new();
        for (key, value) in entries.iter().copied() {
            objects::set_object(&mut info, key, objects::string_object(winansi_bytes(value)));
        }
        let id = objects::add_object(&mut doc, objects::dict_object(info));
        objects::trailer_set(&mut doc, b"Info".as_slice(), objects::ref_of(id));
        doc
    }

    fn raw_field<'a>(doc: &'a Document, key: &[u8]) -> Option<&'a Object> {
        let info = objects::trailer_get(doc, b"Info".as_slice())?;
        let dict = objects::dict_of(doc, info)?;
        objects::dict_get(dict, key)
    }

    #[test]
    fn a_source_dictionary_is_read_back_field_by_field() {
        let doc = doc_with_info(&[
            (KEY_TITLE, "Annual report"),
            (KEY_AUTHOR, "Ada Lovelace"),
            (KEY_SUBJECT, "Numbers"),
            (KEY_KEYWORDS, "finance, annual , 2024"),
            (KEY_CREATOR, "Writer"),
            (KEY_PRODUCER, "Source Producer 1.2"),
        ]);

        let info = read(&doc);
        assert_eq!(info.title.as_deref(), Some("Annual report"));
        assert_eq!(info.author.as_deref(), Some("Ada Lovelace"));
        assert_eq!(info.subject.as_deref(), Some("Numbers"));
        assert_eq!(info.keywords, vec!["finance", "annual", "2024"]);
        assert_eq!(info.creator.as_deref(), Some("Writer"));
        assert_eq!(info.producer.as_deref(), Some("Source Producer 1.2"));
        assert!(!info.is_empty());
    }

    #[test]
    fn a_document_without_an_info_dictionary_reads_as_empty() {
        let doc = Document::with_version("1.7");
        let info = read(&doc);
        assert!(info.is_empty());
        assert_eq!(info.keywords.len(), 0);
    }

    #[test]
    fn a_draft_is_written_and_reads_back() {
        let mut doc = doc_with_info(&[(KEY_TITLE, "Old title")]);
        let draft = MetadataDraft {
            title: Some("New title".to_string()),
            author: Some("Ada".to_string()),
            subject: None,
            keywords: Some(vec!["one".to_string(), "two".to_string()]),
            creator: Some("Libellus".to_string()),
        };

        apply(&mut doc, &draft).expect("apply");
        let info = read(&doc);

        assert_eq!(info.title.as_deref(), Some("New title"));
        assert_eq!(info.author.as_deref(), Some("Ada"));
        assert_eq!(info.keywords, vec!["one", "two"]);
        assert_eq!(info.creator.as_deref(), Some("Libellus"));
        assert_eq!(info.subject, None, "a field the draft left alone stays absent");
    }

    #[test]
    fn the_source_producer_survives_verbatim() {
        let mut doc = doc_with_info(&[
            (KEY_TITLE, "Old title"),
            (KEY_PRODUCER, "Source Producer 1.2"),
        ]);
        let before = raw_field(&doc, KEY_PRODUCER).cloned().expect("/Producer");

        let draft = MetadataDraft {
            title: Some("New title".to_string()),
            author: Some("Ada".to_string()),
            subject: Some("Numbers".to_string()),
            keywords: Some(vec!["k".to_string()]),
            creator: Some("Libellus".to_string()),
        };
        apply(&mut doc, &draft).expect("apply");

        let after = raw_field(&doc, KEY_PRODUCER).cloned().expect("/Producer");
        assert_eq!(after, before, "/Producer must not be rewritten");
        assert_eq!(read(&doc).producer.as_deref(), Some("Source Producer 1.2"));
    }

    #[test]
    fn a_keywords_only_draft_leaves_the_title_alone() {
        let mut doc = doc_with_info(&[(KEY_TITLE, "Keep me"), (KEY_AUTHOR, "Keep me too")]);

        let draft = MetadataDraft {
            keywords: Some(vec!["alpha".to_string(), "beta".to_string()]),
            ..MetadataDraft::default()
        };
        apply(&mut doc, &draft).expect("apply");

        let info = read(&doc);
        assert_eq!(info.title.as_deref(), Some("Keep me"));
        assert_eq!(info.author.as_deref(), Some("Keep me too"));
        assert_eq!(info.keywords, vec!["alpha", "beta"]);
    }

    #[test]
    fn an_empty_draft_writes_nothing_and_creates_no_dictionary() {
        let mut doc = Document::with_version("1.7");
        apply(&mut doc, &MetadataDraft::default()).expect("apply");

        assert!(
            objects::trailer_get(&doc, b"Info".as_slice()).is_none(),
            "an empty draft must not add an /Info entry"
        );
    }

    #[test]
    fn applying_to_a_document_with_no_info_dictionary_creates_one() {
        let mut doc = Document::with_version("1.7");
        let draft = MetadataDraft {
            title: Some("Fresh".to_string()),
            ..MetadataDraft::default()
        };

        apply(&mut doc, &draft).expect("apply");

        assert!(objects::trailer_get(&doc, b"Info".as_slice()).is_some());
        assert_eq!(read(&doc).title.as_deref(), Some("Fresh"));
    }

    #[test]
    fn an_inline_info_dictionary_is_given_an_object_of_its_own() {
        let mut doc = Document::with_version("1.7");
        let mut inline = Dictionary::new();
        objects::set_object(
            &mut inline,
            KEY_PRODUCER,
            objects::string_object(b"Source Producer".to_vec()),
        );
        objects::trailer_set(&mut doc, b"Info".as_slice(), objects::dict_object(inline));

        let draft = MetadataDraft {
            title: Some("Written".to_string()),
            ..MetadataDraft::default()
        };
        apply(&mut doc, &draft).expect("apply");

        let info = read(&doc);
        assert_eq!(info.title.as_deref(), Some("Written"));
        assert_eq!(
            info.producer.as_deref(),
            Some("Source Producer"),
            "re-homing the dictionary must not lose its contents"
        );
        assert!(objects::object_id(
            objects::trailer_get(&doc, b"Info".as_slice()).expect("/Info")
        )
        .is_some());
    }

    #[test]
    fn keywords_written_as_an_array_are_flattened() {
        let mut doc = Document::with_version("1.7");
        let mut info = Dictionary::new();
        objects::set_object(
            &mut info,
            KEY_KEYWORDS,
            objects::array_object(vec![
                objects::string_object(b"alpha".to_vec()),
                objects::string_object(b"beta, gamma".to_vec()),
            ]),
        );
        let id = objects::add_object(&mut doc, objects::dict_object(info));
        objects::trailer_set(&mut doc, b"Info".as_slice(), objects::ref_of(id));

        assert_eq!(read(&doc).keywords, vec!["alpha", "beta", "gamma"]);
    }

    #[test]
    fn a_utf16be_value_is_decoded() {
        let mut doc = Document::with_version("1.7");
        let mut info = Dictionary::new();
        // BOM, then "AB" as UTF-16BE code units.
        objects::set_object(
            &mut info,
            KEY_TITLE,
            Object::String(vec![0xFE, 0xFF, 0x00, 0x41, 0x00, 0x42], StringFormat::Literal),
        );
        let id = objects::add_object(&mut doc, objects::dict_object(info));
        objects::trailer_set(&mut doc, b"Info".as_slice(), objects::ref_of(id));

        assert_eq!(read(&doc).title.as_deref(), Some("AB"));
    }

    #[test]
    fn a_field_of_the_wrong_type_reads_as_absent_rather_than_failing() {
        let mut doc = Document::with_version("1.7");
        let mut info = Dictionary::new();
        objects::set_object(&mut info, KEY_TITLE, objects::integer_object(42));
        let id = objects::add_object(&mut doc, objects::dict_object(info));
        objects::trailer_set(&mut doc, b"Info".as_slice(), objects::ref_of(id));

        let info = read(&doc);
        assert_eq!(info.title, None);
        assert!(info.is_empty());
    }

    #[test]
    fn a_clearing_draft_empties_keywords_that_were_present() {
        // The register's case: the source has three keywords, the user deleted all
        // three in the dialog. `Some(vec![])` must mean "none left", not "I said
        // nothing", and the difference is the user's data.
        let mut doc = doc_with_info(&[
            (KEY_TITLE, "Report"),
            (KEY_KEYWORDS, "alpha, beta, gamma"),
        ]);
        assert_eq!(
            read(&doc).keywords,
            vec!["alpha", "beta", "gamma"],
            "the fixture must actually start with three keywords"
        );

        let draft = MetadataDraft {
            keywords: Some(Vec::new()),
            ..MetadataDraft::default()
        };
        apply(&mut doc, &draft).expect("apply");

        let info = read(&doc);
        assert!(info.keywords.is_empty(), "cleared means cleared");
        assert_eq!(
            info.title.as_deref(),
            Some("Report"),
            "clearing the keywords must not disturb the other fields"
        );
        assert!(
            raw_field(&doc, KEY_KEYWORDS).is_some(),
            "the key is rewritten empty rather than removed, so the dictionary keeps its shape"
        );
    }

    #[test]
    fn a_draft_that_does_not_mention_keywords_leaves_them_alone() {
        // The other half of the three-way distinction, and the reason the field is
        // an `Option`: a dialog that never opened the keywords field sends `None`,
        // and a save must not delete what it was not asked about.
        let mut doc = doc_with_info(&[
            (KEY_TITLE, "Report"),
            (KEY_KEYWORDS, "alpha, beta, gamma"),
        ]);

        let draft = MetadataDraft {
            title: Some("New title".to_string()),
            ..MetadataDraft::default()
        };
        apply(&mut doc, &draft).expect("apply");

        let info = read(&doc);
        assert_eq!(info.title.as_deref(), Some("New title"));
        assert_eq!(info.keywords, vec!["alpha", "beta", "gamma"]);
    }

    #[test]
    fn a_title_in_chinese_survives_a_write_and_a_read() {
        // The reason `write_text` uses UTF-16BE. Through WinAnsi this title would
        // be `?? — ??`, which is not a degraded title but a destroyed one, and the
        // user would have no way to tell until they reopened the file.
        let mut doc = Document::with_version("1.7");
        let draft = MetadataDraft {
            title: Some("\u{4E2D}\u{6587} \u{2014} \u{6D4B}\u{8BD5}".to_string()),
            ..MetadataDraft::default()
        };
        apply(&mut doc, &draft).expect("apply");

        // Read back through the decoder, not by comparing against the encoder's
        // own output: `decode_pdf_text` already handles UTF-16BE, so this is a
        // genuine round trip through two independent directions.
        assert_eq!(
            read(&doc).title.as_deref(),
            Some("\u{4E2D}\u{6587} \u{2014} \u{6D4B}\u{8BD5}")
        );
    }

    #[test]
    fn a_joined_keyword_list_in_chinese_survives_a_write_and_a_read() {
        // `/Keywords` goes through the same writer, so it gets the same guarantee
        // even though the value is assembled by joining a list.
        let mut doc = Document::with_version("1.7");
        let draft = MetadataDraft {
            keywords: Some(vec!["\u{4E2D}\u{6587}".to_string(), "\u{6D4B}\u{8BD5}".to_string()]),
            ..MetadataDraft::default()
        };
        apply(&mut doc, &draft).expect("apply");

        assert_eq!(read(&doc).keywords, vec!["\u{4E2D}\u{6587}", "\u{6D4B}\u{8BD5}"]);
    }
}
