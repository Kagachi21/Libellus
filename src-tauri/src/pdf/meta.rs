//! Reading and writing the Info dictionary.
//!
//! Invariant this module protects: **absent is `null`, never an empty string.**
//! The inspector renders an em dash for `null` and a blank field for `''`, and
//! the two mean different things to the user. `/Producer` is preserved verbatim
//! from the source rather than replaced with a Libellus string, because the
//! producer is a library identifier the recipient may need (T-04.8).
//!
//! Strings are written as PDFDocEncoding when they are pure ASCII and as
//! UTF-16BE with a byte-order mark otherwise, which is the pair every reader
//! handles. `/Keywords` is accepted as either a string or an array on read, and
//! written as a comma-separated string, which is the widest-compatible form.

use std::path::Path;

use lopdf::{Dictionary, Document, Object, StringFormat};
use serde::Serialize;

use crate::error::AppError;
use crate::pdf::plan::MetadataDraft;

/// The Info dictionary, as the inspector and `probe_document` report it.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocMetadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Vec<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    /// The raw PDF date string. Not parsed: the format is unambiguous to a
    /// reader and parsing it here would only add a second date model.
    pub created: Option<String>,
    pub modified: Option<String>,
}

/// Reads the metadata of the file at `path`.
pub fn read(path: &Path) -> Result<DocMetadata, AppError> {
    let bytes = std::fs::read(path)
        .map_err(|error| AppError::from(error).named(&path.display().to_string()))?;
    crate::pdf::sniff_pdf_header(&bytes)?;
    let document = Document::load_mem(&bytes).map_err(|error| {
        AppError::damaged(
            "The file appears to be damaged and could not be read.",
            Some(format!("{}: {error}", path.display())),
        )
    })?;
    Ok(read_from_document(&document))
}

/// Reads the metadata of an already-parsed document.
pub fn read_from_document(document: &Document) -> DocMetadata {
    let dictionary = match info_dictionary(document) {
        Some(dictionary) => dictionary,
        None => return DocMetadata::default(),
    };

    DocMetadata {
        title: text(dictionary, b"Title"),
        author: text(dictionary, b"Author"),
        subject: text(dictionary, b"Subject"),
        keywords: keywords(dictionary),
        creator: text(dictionary, b"Creator"),
        producer: text(dictionary, b"Producer"),
        created: text(dictionary, b"CreationDate"),
        modified: text(dictionary, b"ModDate"),
    }
}

/// The `/Producer` of a document, if it has one.
pub fn producer_of(document: &Document) -> Option<String> {
    info_dictionary(document).and_then(|dictionary| text(dictionary, b"Producer"))
}

/// Writes the draft into the document's Info dictionary, preserving `producer`
/// when the source had one.
///
/// A field whose draft value is empty or whitespace is removed rather than
/// written as an empty string, so a cleared Title round-trips as absent.
pub fn apply_draft(document: &mut Document, draft: &MetadataDraft, producer: Option<&str>) {
    let mut dictionary = match info_dictionary(document) {
        Some(existing) => existing.clone(),
        None => Dictionary::new(),
    };

    set_or_remove(&mut dictionary, b"Title", draft.title.as_deref());
    set_or_remove(&mut dictionary, b"Author", draft.author.as_deref());
    set_or_remove(&mut dictionary, b"Subject", draft.subject.as_deref());
    set_or_remove(&mut dictionary, b"Creator", draft.creator.as_deref());

    let joined = draft
        .keywords
        .iter()
        .map(|keyword| keyword.trim())
        .filter(|keyword| !keyword.is_empty())
        .collect::<Vec<&str>>()
        .join(", ");
    if joined.is_empty() {
        dictionary.remove(b"Keywords");
    } else {
        dictionary.set("Keywords", encode(&joined));
    }

    if let Some(producer) = producer {
        if !producer.trim().is_empty() {
            dictionary.set("Producer", encode(producer));
        }
    }

    let info_id = document.add_object(Object::Dictionary(dictionary));
    document.trailer.set("Info", Object::Reference(info_id));
}

fn info_dictionary(document: &Document) -> Option<&Dictionary> {
    match document.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => match document.get_object(*id) {
            Ok(Object::Dictionary(dictionary)) => Some(dictionary),
            _ => None,
        },
        Ok(Object::Dictionary(dictionary)) => Some(dictionary),
        _ => None,
    }
}

fn set_or_remove(dictionary: &mut Dictionary, key: &[u8], value: Option<&str>) {
    match value {
        Some(value) if !value.trim().is_empty() => {
            dictionary.set(key.to_vec(), encode(value));
        }
        _ => {
            dictionary.remove(key);
        }
    }
}

fn text(dictionary: &Dictionary, key: &[u8]) -> Option<String> {
    let decoded = match dictionary.get(key) {
        Ok(Object::String(bytes, _)) => decode(bytes),
        Ok(Object::Name(bytes)) => decode(bytes),
        _ => return None,
    };
    if decoded.trim().is_empty() {
        None
    } else {
        Some(decoded)
    }
}

fn keywords(dictionary: &Dictionary) -> Vec<String> {
    match dictionary.get(b"Keywords") {
        Ok(Object::String(bytes, _)) => split_keywords(&decode(bytes)),
        Ok(Object::Array(items)) => {
            let mut collected = Vec::new();
            for item in items {
                if let Object::String(bytes, _) = item {
                    collected.extend(split_keywords(&decode(bytes)));
                }
            }
            collected
        }
        _ => Vec::new(),
    }
}

fn split_keywords(raw: &str) -> Vec<String> {
    raw.split(|character: char| character == ',' || character == ';')
        .map(|keyword| keyword.trim())
        .filter(|keyword| !keyword.is_empty())
        .map(String::from)
        .collect()
}

/// Decodes a PDF text string: UTF-16BE when it starts with the byte-order mark,
/// PDFDocEncoding (approximated by Latin-1) otherwise.
fn decode(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks(2)
            .map(|pair| match pair {
                [high, low] => (u16::from(*high) << 8) | u16::from(*low),
                [high] => u16::from(*high) << 8,
                _ => 0,
            })
            .collect();
        return String::from_utf16_lossy(&units);
    }
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

fn encode(value: &str) -> Object {
    if value.is_ascii() {
        return Object::String(value.as_bytes().to_vec(), StringFormat::Literal);
    }
    let mut bytes = Vec::with_capacity(2 + value.len() * 2);
    bytes.push(0xFE);
    bytes.push(0xFF);
    for unit in value.encode_utf16() {
        bytes.push((unit >> 8) as u8);
        bytes.push((unit & 0xFF) as u8);
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_round_trips_through_a_literal_string() {
        let encoded = encode("Quarterly report");
        match encoded {
            Object::String(bytes, format) => {
                assert_eq!(decode(&bytes), "Quarterly report");
                assert!(matches!(format, StringFormat::Literal));
            }
            _ => panic!("expected a string object"),
        }
    }

    #[test]
    fn non_ascii_round_trips_through_utf16() {
        let encoded = encode("Grüße");
        match encoded {
            Object::String(bytes, format) => {
                assert_eq!(bytes[0], 0xFE);
                assert_eq!(bytes[1], 0xFF);
                assert_eq!(decode(&bytes), "Grüße");
                assert!(matches!(format, StringFormat::Hexadecimal));
            }
            _ => panic!("expected a string object"),
        }
    }

    #[test]
    fn keywords_split_on_both_separators() {
        assert_eq!(
            split_keywords("audit, 2024; final"),
            vec![String::from("audit"), String::from("2024"), String::from("final")]
        );
    }

    #[test]
    fn a_missing_info_dictionary_reads_as_all_nulls() {
        let document = Document::with_version("1.7");
        let metadata = read_from_document(&document);
        assert!(metadata.title.is_none());
        assert!(metadata.producer.is_none());
        assert!(metadata.keywords.is_empty());
    }
}
