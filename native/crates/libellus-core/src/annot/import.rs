//! Reading Libellus annotations back out of a PDF.
//!
//! The model is the authority while a session is open, but the PDF is the only
//! persistent store for marks. On open, this module adopts annotations whose
//! `/NM` has our prefix into the model's footprints and into an
//! [`AnnotationStore`]. Everything else is left exactly where the graft put it:
//! a foreign comment is data we do not own, and refusing to touch it is the only
//! safe behaviour.
//!
//! A mark that carries our prefix but cannot be parsed is **skipped, not
//! deleted**. The graft still copies the dictionary, so the user sees the mark
//! and can save the document without us silently rewriting it. The count of
//! skipped marks is returned so a caller that cares can say so.
//!
//! Identity is the serial in `/NM`, not the position in `/Annots`. Reordering a
//! file's annotation array must not change which mark a footprint refers to.

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::color::Rgb;
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::pdf::objects;
use crate::pdf::PdfCtx;
use crate::plan::{AnnotFootprint, DocumentModel, Uid};
use crate::source::SourceKey;
use crate::textcodec::decode_pdf_text;

use super::model::{AnnotKind, Annotation, AnnotationId, InkStroke, NoteIcon, Quadding};
use super::quad::PdfQuad;
use super::store::AnnotationStore;
use super::parse_nm;

/// What one source contributed to the model.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ImportReport {
    /// New marks placed in the store.
    pub adopted: usize,
    /// Marks with our prefix that could not be parsed and were left in the file.
    pub skipped: usize,
    /// The highest serial seen, including a broken mark that was skipped.
    ///
    /// A new mark must be above this even when the broken one was not adopted:
    /// reusing its serial would let the writer's `/NM` replacement delete a mark
    /// the import deliberately left alone.
    pub highest_serial: u64,
}

/// Adopts the Libellus annotations of one source into `model` and `store`.
///
/// Every plan entry naming this source and page index receives the footprint,
/// including duplicates: a duplicated page carries a duplicated mark, and both
/// copies resolve to the same full annotation in the store. The serial is global
/// to the document, so two different marks claiming the same serial cannot both
/// be adopted; the second is counted as skipped rather than silently merged.
pub fn import_source(
    key: &SourceKey,
    context: &PdfCtx,
    model: &mut DocumentModel,
    store: &mut AnnotationStore,
) -> CoreResult<ImportReport> {
    let mut report = ImportReport::default();

    for (page_index, page_id) in context.pages.iter().enumerate() {
        let index = u32::try_from(page_index).unwrap_or(u32::MAX);
        let uids: Vec<Uid> = model
            .pages
            .iter()
            .filter(|entry| entry.source_key == *key && entry.source_index == index)
            .map(|entry| entry.uid)
            .collect();
        if uids.is_empty() {
            continue;
        }

        let Some(items) = page_annotations(&context.doc, *page_id) else {
            continue;
        };

        for item in items {
            let Some(dict) = annotation_dict(&context.doc, &item) else {
                continue;
            };
            let Some(nm) = name_value(dict, b"NM") else {
                continue;
            };
            let Some(serial) = parse_nm(&nm) else {
                continue;
            };
            report.highest_serial = report.highest_serial.max(serial);
            let id = AnnotationId(serial);

            let annotation = match from_dict(&context.doc, dict, id) {
                Ok(annotation) => annotation,
                Err(_) => {
                    report.skipped = report.skipped.saturating_add(1);
                    continue;
                }
            };

            match store.get(id) {
                Some(existing) if existing == &annotation => {}
                Some(_) => {
                    report.skipped = report.skipped.saturating_add(1);
                    continue;
                }
                None => {
                    store.insert(annotation.clone());
                    report.adopted = report.adopted.saturating_add(1);
                }
            }

            let footprint = AnnotFootprint {
                id: nm.clone(),
                rect: annotation.rect,
            };
            for &uid in &uids {
                let footprints = model.annots.entry(uid).or_default();
                if !footprints.iter().any(|known| known.id == nm) {
                    footprints.push(footprint.clone());
                }
            }
        }
    }

    Ok(report)
}

/// The text a spell checker can read from one annotation body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationBody {
    pub page: u32,
    /// `/NM` when the annotation has one. A generated ordinal keeps a foreign
    /// mark with no name distinguishable in a report.
    pub name: String,
    pub subtype: String,
    pub text: String,
}

/// Lists every annotation body with text, including foreign annotations.
///
/// This is deliberately broader than [`import_source`]. Ownership decides which
/// marks Libellus may write, not which comments a spell checker may read.
pub fn all_contents(doc: &Document, pages: &[ObjectId]) -> Vec<AnnotationBody> {
    let mut out = Vec::new();

    for (position, page_id) in pages.iter().enumerate() {
        let page = u32::try_from(position)
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        let Some(items) = page_annotations(doc, *page_id) else {
            continue;
        };

        for (index, item) in items.iter().enumerate() {
            let Some(dict) = annotation_dict(doc, item) else {
                continue;
            };
            let text = text_of(dict, b"Contents");
            if text.is_empty() {
                continue;
            }
            out.push(AnnotationBody {
                page,
                name: name_value(dict, b"NM")
                    .unwrap_or_else(|| format!("annot-{}", index.saturating_add(1))),
                subtype: objects::get_name(dict, b"Subtype".as_slice())
                    .unwrap_or("Annot")
                    .to_string(),
                text,
            });
        }
    }

    out
}

pub(crate) fn page_annotations(doc: &Document, page_id: ObjectId) -> Option<Vec<Object>> {
    let page = objects::dictionary_of(doc, page_id)?;
    match objects::dict_get(page, b"Annots".as_slice())? {
        Object::Array(items) => Some(items.clone()),
        Object::Reference(id) => match objects::object_at(doc, *id) {
            Some(Object::Array(items)) => Some(items.clone()),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn annotation_dict<'a>(doc: &'a Document, item: &'a Object) -> Option<&'a Dictionary> {
    match item {
        Object::Dictionary(dict) => Some(dict),
        Object::Reference(id) => objects::dictionary_of(doc, *id),
        _ => None,
    }
}

fn from_dict(doc: &Document, dict: &Dictionary, id: AnnotationId) -> CoreResult<Annotation> {
    let rect = objects::get_array(dict, b"Rect".as_slice())
        .and_then(|items| objects::rect_from_array(items))
        .ok_or_else(|| refusal("no readable /Rect"))?;
    let colour = colour_of(dict);
    let opacity = objects::get_real(dict, b"ca".as_slice())
        .or_else(|| objects::get_real(dict, b"CA".as_slice()))
        .unwrap_or(1.0);

    let kind = match objects::get_name(dict, b"Subtype".as_slice()) {
        Some("Highlight") => AnnotKind::Highlight {
            quads: quads_of(dict)?,
        },
        Some("StrikeOut") => AnnotKind::StrikeOut {
            quads: quads_of(dict)?,
        },
        Some("Underline") => AnnotKind::Underline {
            quads: quads_of(dict)?,
        },
        Some("Text") => AnnotKind::TextNote {
            icon: icon_of(dict),
        },
        Some("FreeText") => AnnotKind::FreeText {
            font_size: font_size_of(dict).unwrap_or(10.0),
            quadding: quadding_of(dict),
        },
        Some("Ink") => AnnotKind::Ink {
            strokes: strokes_of(doc, dict)?,
        },
        _ => return Err(refusal("an unknown /Subtype")),
    };

    let annotation = Annotation {
        id,
        kind,
        rect,
        colour,
        opacity,
        author: text_of(dict, b"T"),
        contents: text_of(dict, b"Contents"),
        created: text_of(dict, b"CreationDate"),
        resolved: resolved_of(dict),
    };
    annotation.validate()?;
    Ok(annotation)
}

fn quads_of(dict: &Dictionary) -> CoreResult<Vec<PdfQuad>> {
    let items = objects::get_array(dict, b"QuadPoints".as_slice())
        .ok_or_else(|| refusal("no /QuadPoints"))?;
    let numbers: Option<Vec<f64>> = items.iter().map(number).collect();
    let numbers = numbers.ok_or_else(|| refusal("a non-numeric /QuadPoints"))?;
    if numbers.is_empty() || numbers.len() % 8 != 0 {
        return Err(refusal("/QuadPoints is not a whole number of quads"));
    }
    let quads: Option<Vec<PdfQuad>> = numbers.chunks_exact(8).map(PdfQuad::from_array).collect();
    quads.ok_or_else(|| refusal("a degenerate quad"))
}

fn strokes_of(doc: &Document, dict: &Dictionary) -> CoreResult<Vec<InkStroke>> {
    let lists = objects::get_array(dict, b"InkList".as_slice())
        .ok_or_else(|| refusal("no /InkList"))?;
    let width = objects::dict_get(dict, b"BS".as_slice())
        .and_then(|value| objects::dict_of(doc, value))
        .and_then(|border| objects::get_real(border, b"W".as_slice()))
        .unwrap_or(1.0);
    let mut strokes = Vec::with_capacity(lists.len());
    for list in lists {
        let points = match list {
            Object::Array(items) => {
                let values: Option<Vec<f64>> = items.iter().map(number).collect();
                let values = values.ok_or_else(|| refusal("a non-numeric /InkList"))?;
                if values.len() % 2 != 0 {
                    return Err(refusal("an odd number of ink coordinates"));
                }
                values
                    .chunks_exact(2)
                    .map(|pair| crate::geom::PdfPoint::new(pair[0], pair[1]))
                    .collect()
            }
            _ => return Err(refusal("an /InkList entry that is not an array")),
        };
        strokes.push(InkStroke::new(points, width));
    }
    Ok(strokes)
}

fn colour_of(dict: &Dictionary) -> Rgb {
    let components: Option<Vec<f64>> = objects::get_array(dict, b"C".as_slice())
        .map(|items| items.iter().map(number).collect())
        .unwrap_or(None);
    match components.as_deref() {
        Some([r, g, b]) => Rgb::new(channel(*r), channel(*g), channel(*b)),
        _ => Rgb::BLACK,
    }
}

fn channel(value: f64) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub(crate) fn text_of(dict: &Dictionary, key: &[u8]) -> String {
    objects::get_string_bytes(dict, key)
        .map(decode_pdf_text)
        .unwrap_or_default()
}

pub(crate) fn name_value<'a>(dict: &'a Dictionary, key: &[u8]) -> Option<String> {
    objects::get_string_bytes(dict, key).map(decode_pdf_text)
}

/// True when the dictionary carries `/LibellusResolved true`.
pub(crate) fn resolved_of(dict: &Dictionary) -> bool {
    matches!(
        objects::dict_get(dict, b"LibellusResolved"),
        Some(Object::Boolean(true))
    )
}

fn icon_of(dict: &Dictionary) -> NoteIcon {
    match objects::get_name(dict, b"Name".as_slice()) {
        Some("Note") => NoteIcon::Note,
        Some("Help") => NoteIcon::Help,
        Some("NewParagraph") => NoteIcon::NewParagraph,
        Some("Paragraph") => NoteIcon::Paragraph,
        Some("Insert") => NoteIcon::Insert,
        _ => NoteIcon::Comment,
    }
}

fn quadding_of(dict: &Dictionary) -> Quadding {
    match objects::get_int(dict, b"Q".as_slice()).unwrap_or(0) {
        1 => Quadding::Centre,
        2 => Quadding::Right,
        _ => Quadding::Left,
    }
}

fn font_size_of(dict: &Dictionary) -> Option<f64> {
    let bytes = objects::get_string_bytes(dict, b"DA".as_slice())?;
    let da = decode_pdf_text(bytes);
    let parts: Vec<&str> = da.split_whitespace().collect();
    for pair in parts.windows(2) {
        if pair[1] == "Tf" {
            return pair[0].parse().ok();
        }
    }
    None
}

fn number(object: &Object) -> Option<f64> {
    match object {
        Object::Integer(value) => Some(*value as f64),
        Object::Real(value) => Some(*value as f64),
        _ => None,
    }
}

fn refusal(reason: &str) -> CoreError {
    CoreError::new(ErrorCode::InvalidPlan)
        .with_message("A Libellus annotation in this file could not be read.")
        .with_detail(reason.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::identity;
    use crate::source::{SourceKey, SourceRef};
    use std::path::PathBuf;

    fn source(key_text: &str) -> (SourceKey, SourceRef) {
        let key = SourceKey::of_path(&PathBuf::from(key_text));
        let source = SourceRef::new(key.clone(), PathBuf::from(key_text), 1);
        (key, source)
    }

    fn context_with(annotations: Vec<Object>) -> PdfCtx {
        let mut doc = Document::with_version("1.7");
        let annots = objects::add_object(&mut doc, objects::array_object(annotations));
        let mut page = Dictionary::new();
        objects::set_object(
            &mut page,
            b"MediaBox".as_slice(),
            objects::array_object(objects::array_from_rect(PdfRect::new(
                0.0, 0.0, 200.0, 100.0,
            ))),
        );
        objects::set_ref(&mut page, b"Annots".as_slice(), annots);
        let page_id = objects::add_object(&mut doc, objects::dict_object(page));
        PdfCtx {
            doc,
            pages: vec![page_id],
            version: crate::pdf::PdfVersion::new(1, 7),
        }
    }

    fn libellus_note(id: u64, contents: &str) -> Object {
        let mut dict = Dictionary::new();
        dict.set(b"Type".as_slice(), objects::name_object("Annot"));
        dict.set(b"Subtype".as_slice(), objects::name_object("Text"));
        dict.set(b"NM".as_slice(), objects::string_object(format!("libellus:{id}").into_bytes()));
        dict.set(
            b"Rect".as_slice(),
            objects::array_object(objects::array_from_rect(PdfRect::new(
                10.0, 10.0, 30.0, 30.0,
            ))),
        );
        dict.set(b"Contents".as_slice(), objects::string_object(contents.as_bytes().to_vec()));
        objects::dict_object(dict)
    }

    #[test]
    fn a_libellus_note_is_adopted_into_the_plan_and_the_store() {
        let (key, source) = source("a.pdf");
        let context = context_with(vec![libellus_note(7, "check this")]);
        let mut model = identity(&[source]);
        let uid = model.pages[0].uid;
        let mut store = AnnotationStore::new();

        let report = import_source(&key, &context, &mut model, &mut store).expect("import");
        assert_eq!(report.adopted, 1);
        assert_eq!(report.skipped, 0);
        assert_eq!(model.annots[&uid][0].id, "libellus:7");
        assert_eq!(
            store.get(AnnotationId(7)).map(|mark| mark.contents.as_str()),
            Some("check this")
        );
    }

    #[test]
    fn reimporting_the_same_file_does_not_add_a_second_footprint() {
        let (key, source) = source("a.pdf");
        let context = context_with(vec![libellus_note(7, "check this")]);
        let mut model = identity(&[source]);
        let uid = model.pages[0].uid;
        let mut store = AnnotationStore::new();

        import_source(&key, &context, &mut model, &mut store).expect("first");
        let report = import_source(&key, &context, &mut model, &mut store).expect("second");
        assert_eq!(report.adopted, 0);
        assert_eq!(model.annots[&uid].len(), 1);
    }

    #[test]
    fn a_foreign_annotation_is_not_adopted() {
        let (key, source) = source("a.pdf");
        let mut foreign = libellus_note(7, "somebody else's note");
        if let Object::Dictionary(dict) = &mut foreign {
            dict.set(b"NM".as_slice(), objects::string_object(b"Acrobat-1".to_vec()));
        }
        let context = context_with(vec![foreign]);
        let mut model = identity(&[source]);
        let mut store = AnnotationStore::new();

        let report = import_source(&key, &context, &mut model, &mut store).expect("import");
        assert_eq!(report.adopted, 0);
        assert!(model.annots.is_empty());
        assert!(store.is_empty());
    }

    #[test]
    fn a_broken_libellus_mark_is_counted_as_skipped_not_silently_adopted() {
        let (key, source) = source("a.pdf");
        let mut broken = libellus_note(7, "no rectangle below");
        if let Object::Dictionary(dict) = &mut broken {
            dict.set(b"Rect".as_slice(), Object::Null);
        }
        let context = context_with(vec![broken]);
        let mut model = identity(&[source]);
        let mut store = AnnotationStore::new();

        let report = import_source(&key, &context, &mut model, &mut store).expect("import");
        assert_eq!(report.skipped, 1);
        assert!(model.annots.is_empty());
        assert!(store.is_empty());
    }
}
