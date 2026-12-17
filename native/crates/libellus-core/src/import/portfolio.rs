//! Portfolio attachments (FR-63): add, list and extract `/Names /EmbeddedFiles`.
//!
//! An attachment is a file specification dictionary in the catalog's
//! `/EmbeddedFiles` name tree, with its bytes in one embedded-file stream. The
//! tree written here is flat (`/Names [ (name) filespec … ]`), sorted by name;
//! a source tree that uses `/Kids` is refused rather than rewritten, because
//! flattening a nested tree would drop entries the writer did not read.
//!
//! **Extraction is byte-identical or refused.** The stream is decoded through
//! `objects::stream_content`; a filter this build cannot decode is an error, not
//! a truncated file (T-43 acceptance 5).

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::pdf::objects;
use crate::textcodec;

/// The one sentence every attachment report carries.
pub const PORTFOLIO_LIMITATION: &str = "Attachments are stored in the catalog's /Names /EmbeddedFiles tree as file specification dictionaries with one embedded-file stream each. A nested /Kids name tree in the source is refused rather than flattened; extraction decodes the stream and refuses a filter it cannot reverse.";

/// One file to attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// One attachment as the file lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub name: String,
    pub size: u64,
    /// True when the stream exists and decoded. A false entry is listed with its
    /// name and refused at extraction rather than silently omitted.
    pub readable: bool,
}

/// Adds `attachments` to the catalog's embedded-files tree.
///
/// Returns the number of new files written. A name that already exists is
/// refused: replacing an attachment silently would change a file the user
/// attached without saying so.
pub fn add(doc: &mut Document, attachments: &[Attachment]) -> CoreResult<usize> {
    if attachments.is_empty() {
        return Ok(0);
    }
    let catalog_id = objects::catalog_id(doc).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("The document has no catalog, so an attachment cannot be added.")
            .with_detail("catalog_missing")
    })?;

    // Existing flat entries: (name, filespec object).
    let mut entries: Vec<(String, Object)> = Vec::new();
    if let Some(names_value) = catalog_names_value(doc, catalog_id) {
        let names_dict = objects::dict_of(doc, &names_value).ok_or_else(|| {
            CoreError::new(ErrorCode::Unsupported)
                .with_message("The catalog's /Names entry is not a dictionary, so attachments cannot be added.")
                .with_detail("names_not_dictionary")
        })?;
        if let Some(embedded_value) = objects::dict_get(names_dict, b"EmbeddedFiles") {
            let embedded = objects::dict_of(doc, embedded_value).ok_or_else(|| {
                CoreError::new(ErrorCode::Unsupported)
                    .with_message("The /EmbeddedFiles name tree is not a dictionary.")
                    .with_detail("embedded_files_not_dictionary")
            })?;
            if objects::dict_get(embedded, b"Kids").is_some() {
                return Err(CoreError::new(ErrorCode::Unsupported)
                    .with_message("The source stores attachments in a nested name tree (/Kids), which this build does not rewrite.")
                    .with_detail("nested_name_tree"));
            }
            if let Some(items) = objects::get_array(embedded, b"Names") {
                let mut index = 0usize;
                while index + 1 < items.len() {
                    let name = match &items[index] {
                        Object::String(bytes, _) => Some(textcodec::decode_pdf_text(bytes)),
                        other => match other.as_str() {
                            Ok(text) => Some(String::from_utf8_lossy(text).into_owned()),
                            Err(_) => None,
                        },
                    };
                    if let Some(name) = name {
                        entries.push((name, items[index + 1].clone()));
                    }
                    index += 2;
                }
            }
        }
    }

    let mut added = 0usize;
    for attachment in attachments {
        let name = attachment.name.trim();
        if name.is_empty() {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("An attachment needs a non-empty file name.")
                .with_detail("empty_attachment_name"));
        }
        if entries.iter().any(|(existing, _)| existing == name) {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "This document already has an attachment named `{name}`."
                ))
                .with_detail("attachment_exists"));
        }

        let stream_dict = {
            let mut dict = Dictionary::new();
            objects::set_object(&mut dict, b"Type", objects::name_object("EmbeddedFile"));
            let mut params = Dictionary::new();
            objects::set_object(
                &mut params,
                b"Size",
                objects::integer_object(attachment.bytes.len() as i64),
            );
            objects::set_object(&mut dict, b"Params", objects::dict_object(params));
            dict
        };
        let stream_id = objects::add_object(
            doc,
            Object::Stream(objects::make_stream(stream_dict, attachment.bytes.clone())),
        );

        let mut ef = Dictionary::new();
        objects::set_ref(&mut ef, b"F", stream_id);
        let mut filespec = Dictionary::new();
        objects::set_object(&mut filespec, b"Type", objects::name_object("Filespec"));
        objects::set_object(
            &mut filespec,
            b"F",
            objects::string_object(name.as_bytes().to_vec()),
        );
        objects::set_object(
            &mut filespec,
            b"UF",
            objects::string_object(textcodec::encode_utf16be(name)),
        );
        objects::set_object(&mut filespec, b"EF", objects::dict_object(ef));
        let filespec_id = objects::add_object(doc, objects::dict_object(filespec));
        entries.push((name.to_string(), objects::ref_of(filespec_id)));
        added = added.saturating_add(1);
    }

    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut pairs: Vec<Object> = Vec::with_capacity(entries.len() * 2);
    for (name, filespec) in entries {
        pairs.push(objects::string_object(textcodec::encode_utf16be(&name)));
        pairs.push(filespec);
    }

    let mut embedded = Dictionary::new();
    objects::set_object(&mut embedded, b"Names", objects::array_object(pairs));
    let embedded_id = objects::add_object(doc, objects::dict_object(embedded));

    // Merge into the catalog's /Names dictionary without dropping its other
    // trees (JavaScript, Dests, AP, ...).
    let mut names_dict = catalog_names_value(doc, catalog_id)
        .and_then(|value| objects::dict_of(doc, &value).cloned())
        .unwrap_or_default();
    objects::set_ref(&mut names_dict, b"EmbeddedFiles", embedded_id);

    let names_id = objects::add_object(doc, objects::dict_object(names_dict));
    if let Some(catalog) = objects::dictionary_mut(doc, catalog_id) {
        objects::set_ref(catalog, b"Names", names_id);
    }
    Ok(added)
}

fn catalog_names_value(doc: &Document, catalog_id: ObjectId) -> Option<Object> {
    objects::dictionary_of(doc, catalog_id)
        .and_then(|catalog| objects::dict_get(catalog, b"Names"))
        .cloned()
}

/// Lists the attachments in the file, in name order.
pub fn list(doc: &Document) -> Vec<AttachmentInfo> {
    let mut out: Vec<AttachmentInfo> = Vec::new();
    for (name, filespec_value) in raw_entries(doc) {
        let size = embedded_stream(doc, &filespec_value)
            .map(|(_, size, readable)| (size, readable))
            .unwrap_or((0, false));
        out.push(AttachmentInfo {
            name,
            size: size.0,
            readable: size.1,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Extracts one attachment's bytes by name.
pub fn extract(doc: &Document, name: &str) -> CoreResult<Vec<u8>> {
    for (entry_name, filespec_value) in raw_entries(doc) {
        if entry_name != name {
            continue;
        }
        let (stream, _size, readable) = embedded_stream(doc, &filespec_value).ok_or_else(|| {
            CoreError::new(ErrorCode::Damaged)
                .with_message(format!(
                    "The attachment `{name}` has no embedded file stream to extract."
                ))
                .with_detail("embedded_stream_missing")
        })?;
        if !readable {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "The attachment `{name}` uses a stream filter this build cannot decode, so it was not extracted."
                ))
                .with_detail("embedded_stream_filter_unsupported"));
        }
        let stream = objects::object_at(doc, stream).and_then(|object| match object {
            Object::Stream(stream) => Some(stream),
            _ => None,
        });
        let stream = match stream {
            Some(stream) => stream,
            None => {
                return Err(CoreError::new(ErrorCode::Damaged)
                    .with_message(format!(
                        "The attachment `{name}` names a stream that is not in the file."
                    ))
                    .with_detail("embedded_stream_not_found"))
            }
        };
        let (bytes, decoded) = objects::stream_content(stream);
        if !decoded {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "The attachment `{name}` uses a stream filter this build cannot decode, so it was not extracted."
                ))
                .with_detail("embedded_stream_filter_unsupported"));
        }
        return Ok(bytes.into_owned());
    }
    Err(CoreError::new(ErrorCode::SourceMissing)
        .with_message(format!("No attachment named `{name}` is in this document."))
        .with_detail("attachment_not_found"))
}

/// (name, filespec object) pairs from the flat embedded-files tree.
fn raw_entries(doc: &Document) -> Vec<(String, Object)> {
    let mut out = Vec::new();
    let catalog = match objects::catalog_id(doc).and_then(|id| objects::dictionary_of(doc, id)) {
        Some(catalog) => catalog,
        None => return out,
    };
    let names_value = match objects::dict_get(catalog, b"Names") {
        Some(value) => value,
        None => return out,
    };
    let names_dict = match objects::dict_of(doc, names_value) {
        Some(dict) => dict,
        None => return out,
    };
    let embedded_value = match objects::dict_get(names_dict, b"EmbeddedFiles") {
        Some(value) => value,
        None => return out,
    };
    let embedded = match objects::dict_of(doc, embedded_value) {
        Some(dict) => dict,
        None => return out,
    };
    let items = match objects::get_array(embedded, b"Names") {
        Some(items) => items,
        None => return out,
    };
    let mut index = 0usize;
    while index + 1 < items.len() {
        let name = match &items[index] {
            Object::String(bytes, _) => textcodec::decode_pdf_text(bytes),
            other => match other.as_str() {
                Ok(text) => String::from_utf8_lossy(text).into_owned(),
                Err(_) => String::new(),
            },
        };
        if !name.is_empty() {
            out.push((name, items[index + 1].clone()));
        }
        index += 2;
    }
    out
}

/// (stream object id, declared size, readable) for one filespec.
fn embedded_stream(doc: &Document, filespec: &Object) -> Option<(ObjectId, u64, bool)> {
    let spec = objects::dict_of(doc, filespec)?;
    let ef = objects::dict_of(doc, objects::dict_get(spec, b"EF")?)?;
    let stream_value = objects::dict_get(ef, b"F")?;
    let stream_id = objects::object_id(stream_value)?;
    let stream = objects::as_stream(doc, stream_value)?;
    let declared = objects::dict_of(doc, objects::dict_get(&stream.dict, b"Params")?)
        .and_then(|params| objects::get_int(params, b"Size"))
        .map(|value| value.max(0) as u64)
        .unwrap_or(0);
    let (_bytes, readable) = objects::stream_content(stream);
    Some((stream_id, declared, readable))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = objects::reserve_id(&mut doc);
        let mut pages = Dictionary::new();
        objects::set_object(&mut pages, b"Type", objects::name_object("Pages"));
        objects::set_object(&mut pages, b"Kids", objects::array_object(Vec::new()));
        objects::set_object(&mut pages, b"Count", objects::integer_object(0));
        objects::set_object_at(&mut doc, pages_id, objects::dict_object(pages));
        let mut catalog = Dictionary::new();
        objects::set_object(&mut catalog, b"Type", objects::name_object("Catalog"));
        objects::set_ref(&mut catalog, b"Pages", pages_id);
        let catalog_id = objects::add_object(&mut doc, objects::dict_object(catalog));
        objects::trailer_set(&mut doc, b"Root", objects::ref_of(catalog_id));
        doc
    }

    #[test]
    fn an_added_attachment_lists_with_its_size_and_extracts_identically() {
        let mut doc = document();
        let bytes = b"notes for the file".to_vec();
        let added = add(
            &mut doc,
            &[Attachment {
                name: "notes.txt".to_string(),
                bytes: bytes.clone(),
            }],
        )
        .expect("add");
        assert_eq!(added, 1);

        let listed = list(&doc);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "notes.txt");
        assert_eq!(listed[0].size, bytes.len() as u64);
        assert!(listed[0].readable);

        assert_eq!(extract(&doc, "notes.txt").expect("extract"), bytes);
    }

    #[test]
    fn a_second_add_keeps_the_first_and_refuses_a_duplicate_name() {
        let mut doc = document();
        add(
            &mut doc,
            &[Attachment {
                name: "a.txt".to_string(),
                bytes: b"a".to_vec(),
            }],
        )
        .expect("first");
        add(
            &mut doc,
            &[Attachment {
                name: "b.txt".to_string(),
                bytes: b"bb".to_vec(),
            }],
        )
        .expect("second");
        let names: Vec<String> = list(&doc).into_iter().map(|item| item.name).collect();
        assert_eq!(names, vec!["a.txt", "b.txt"]);

        let error = add(
            &mut doc,
            &[Attachment {
                name: "a.txt".to_string(),
                bytes: b"replacement".to_vec(),
            }],
        )
        .expect_err("duplicate must refuse");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }

    #[test]
    fn extracting_a_missing_name_is_refused() {
        let doc = document();
        let error = extract(&doc, "absent.txt").expect_err("must refuse");
        assert_eq!(error.code, ErrorCode::SourceMissing);
    }
}
