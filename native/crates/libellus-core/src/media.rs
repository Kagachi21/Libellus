//! Multimedia and 3D objects that this build cannot render.
//!
//! The requirement is preservation, not playback. A screen annotation, a movie,
//! a sound, a RichMedia annotation or a 3D stream can arrive in a document and
//! be copied by the plan without anyone noticing what it was. This module gives
//! those objects a name and a page so a report can prove they survived a save.
//!
//! Nothing here decodes a codec or builds a 3D camera. The label produced for a
//! surface always says the object is not rendered here, because a box that says
//! only "Movie" invites the reader to expect playback.

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::geom::PdfRect;
use crate::pdf::objects;

/// The object kinds FR-88 names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MediaKind {
    RichMedia,
    Movie,
    Sound,
    Screen,
    ThreeD,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::RichMedia => "RichMedia",
            MediaKind::Movie => "Movie",
            MediaKind::Sound => "Sound",
            MediaKind::Screen => "Screen",
            MediaKind::ThreeD => "3D",
        }
    }

    /// The label a viewer paints in place of the object.
    pub fn placeholder(self) -> String {
        format!("{} (not rendered here)", self.as_str())
    }

    fn from_subtype(name: &str) -> Option<Self> {
        match name {
            "RichMedia" => Some(Self::RichMedia),
            "Movie" => Some(Self::Movie),
            "Sound" => Some(Self::Sound),
            "Screen" => Some(Self::Screen),
            "3D" => Some(Self::ThreeD),
            _ => None,
        }
    }
}

/// One inventoried object on one output page.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaItem {
    /// 1-based page number in the document that was inventoried.
    pub page: u32,
    pub kind: MediaKind,
    pub rect: Option<PdfRect>,
    /// The exact string a viewer may paint.
    pub label: String,
}

/// Lists every supported multimedia annotation in page order.
///
/// A 3D stream is reached through a `3D` annotation's `/3DD` key rather than by
/// scanning the whole file: a stream nobody reaches is not something a page
/// draws, and reporting it on an invented page would be a guess.
pub fn inventory(doc: &Document, pages: &[ObjectId]) -> Vec<MediaItem> {
    let mut out = Vec::new();

    for (position, page_id) in pages.iter().enumerate() {
        let page = match objects::dictionary_of(doc, *page_id) {
            Some(page) => page,
            None => continue,
        };
        let annots = match objects::dict_get(page, b"Annots")
            .and_then(|entry| objects::resolve(doc, entry))
        {
            Some(Object::Array(items)) => items,
            _ => continue,
        };

        for item in annots {
            let annot = match objects::dict_of(doc, item) {
                Some(annot) => annot,
                None => continue,
            };
            let subtype = match objects::get_name(annot, b"Subtype") {
                Some(subtype) => subtype,
                None => continue,
            };
            let Some(kind) = MediaKind::from_subtype(subtype) else {
                continue;
            };
            if kind == MediaKind::ThreeD && !has_three_d_stream(doc, annot) {
                continue;
            }

            out.push(MediaItem {
                page: u32::try_from(position).unwrap_or(u32::MAX).saturating_add(1),
                kind,
                rect: objects::get_array(annot, b"Rect")
                    .and_then(|array| objects::rect_from_array(array)),
                label: kind.placeholder(),
            });
        }
    }

    out
}

fn has_three_d_stream(doc: &Document, annot: &Dictionary) -> bool {
    for key in [b"3DD".as_slice(), b"3D".as_slice()] {
        let Some(entry) = objects::dict_get(annot, key) else {
            continue;
        };
        let Some(object) = objects::resolve(doc, entry) else {
            continue;
        };
        let dict = match object {
            Object::Dictionary(dict) => Some(dict),
            Object::Stream(stream) => Some(&stream.dict),
            _ => None,
        };
        if let Some(dict) = dict {
            let declared = objects::get_name(dict, b"Type").or_else(|| objects::get_name(dict, b"Subtype"));
            if declared == Some("3D") {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::objects::{add_object, dict_object, name_object, ref_of, set_object, string_object};
    use lopdf::Dictionary;

    fn annotation(doc: &mut Document, subtype: &str, rect: PdfRect) -> ObjectId {
        let mut dict = Dictionary::new();
        set_object(&mut dict, b"Subtype", name_object(subtype));
        set_object(
            &mut dict,
            b"Rect",
            objects::array_object(objects::array_from_rect(rect)),
        );
        add_object(doc, dict_object(dict))
    }

    fn page_with(doc: &mut Document, annots: Vec<ObjectId>) -> ObjectId {
        let mut page = Dictionary::new();
        set_object(
            &mut page,
            b"Annots",
            objects::array_object(annots.into_iter().map(ref_of).collect()),
        );
        add_object(doc, dict_object(page))
    }

    #[test]
    fn a_screen_annotation_is_inventoried_with_its_page_and_rect() {
        let mut doc = Document::new();
        let annot = annotation(
            &mut doc,
            "Screen",
            PdfRect::new(10.0, 20.0, 60.0, 70.0),
        );
        let page = page_with(&mut doc, vec![annot]);
        let items = inventory(&doc, &[page]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].page, 1);
        assert_eq!(items[0].kind, MediaKind::Screen);
        assert_eq!(items[0].label, "Screen (not rendered here)");
        assert_eq!(items[0].rect, Some(PdfRect::new(10.0, 20.0, 60.0, 70.0)));
    }

    #[test]
    fn an_ordinary_annotation_is_not_multimedia() {
        let mut doc = Document::new();
        let annot = annotation(&mut doc, "Highlight", PdfRect::new(0.0, 0.0, 10.0, 10.0));
        let page = page_with(&mut doc, vec![annot]);
        assert!(inventory(&doc, &[page]).is_empty());
    }

    #[test]
    fn a_three_d_annotation_without_a_stream_is_not_claimed() {
        let mut doc = Document::new();
        let annot = annotation(&mut doc, "3D", PdfRect::new(0.0, 0.0, 10.0, 10.0));
        let page = page_with(&mut doc, vec![annot]);
        assert!(inventory(&doc, &[page]).is_empty());
    }

    #[test]
    fn a_three_d_stream_makes_the_annotation_inventoriable() {
        let mut doc = Document::new();
        let mut stream_dict = Dictionary::new();
        set_object(&mut stream_dict, b"Type", name_object("3D"));
        let stream = add_object(
            &mut doc,
            Object::Stream(objects::make_stream(stream_dict, b"3D data".to_vec())),
        );
        let mut annot_dict = Dictionary::new();
        set_object(&mut annot_dict, b"Subtype", name_object("3D"));
        set_object(&mut annot_dict, b"3DD", ref_of(stream));
        let annot = add_object(&mut doc, dict_object(annot_dict));
        let page = page_with(&mut doc, vec![annot]);

        let items = inventory(&doc, &[page]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, MediaKind::ThreeD);
    }

    #[test]
    fn every_kind_has_a_placeholder_that_says_it_is_not_rendered() {
        for kind in [
            MediaKind::RichMedia,
            MediaKind::Movie,
            MediaKind::Sound,
            MediaKind::Screen,
            MediaKind::ThreeD,
        ] {
            assert!(kind.placeholder().contains("not rendered here"));
            assert!(kind.placeholder().starts_with(kind.as_str()));
        }
    }

    #[test]
    fn a_rich_media_dictionary_survives_a_graft_unchanged() {
        let mut doc = Document::with_version("1.7");
        let mut content = Dictionary::new();
        set_object(&mut content, b"Custom", string_object(b"keep me".to_vec()));
        let content_id = add_object(&mut doc, dict_object(content));
        let mut annot = Dictionary::new();
        set_object(&mut annot, b"Subtype", name_object("RichMedia"));
        set_object(&mut annot, b"RichMediaContent", ref_of(content_id));
        let annot_id = add_object(&mut doc, dict_object(annot));
        let page = page_with(&mut doc, vec![annot_id]);

        let before = format!("{:?}", objects::dictionary_of(&doc, content_id).expect("content"));

        use crate::pdf::graft::{graft, SourceSet};
        use crate::pdf::PdfCtx;
        use crate::plan::identity;
        use crate::source::{SourceKey, SourceRef};
        use std::path::PathBuf;

        let path = PathBuf::from("media.pdf");
        let source = SourceRef::new(SourceKey::of_path(&path), path, 1);
        let model = identity(&[source]);
        let mut sources = SourceSet::new();
        sources.insert(
            SourceKey::of_path(&PathBuf::from("media.pdf")),
            PdfCtx {
                doc,
                pages: vec![page],
                version: crate::pdf::PdfVersion::new(1, 7),
            },
        );

        let output = graft(&model, &sources).expect("grafted");
        let items = inventory(&output.doc, &output.pages);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, MediaKind::RichMedia);
        let copied = output
            .doc
            .objects
            .values()
            .filter_map(|object| match object {
                Object::Dictionary(dict) => Some(dict),
                Object::Stream(stream) => Some(&stream.dict),
                _ => None,
            })
            .find(|dict| objects::get_string_bytes(dict, b"Custom") == Some(b"keep me".as_slice()))
            .expect("the content dictionary was copied");
        assert_eq!(format!("{copied:?}"), before);
    }
}
