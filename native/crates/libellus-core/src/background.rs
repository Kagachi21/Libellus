//! Page backgrounds, painted before every stream the page already has.
//!
//! A background is an instruction to the writer, not an edit to the page plan:
//! the same request can cover one page or a range, and saving twice with two
//! different backgrounds is two different copies rather than a second layer to
//! undo. The stream is inserted at the front of `/Contents` through
//! [`crate::pdf::append::prepend_to_page`], so the source's own streams keep their
//! object ids and their bytes.
//!
//! An opaque full-page rectangle in the source can still cover the background.
//! That is a property of the source content, not something this writer tries to
//! repair: rewriting the source's rectangles would change the document far
//! beyond the request. The surface states the limitation before applying it.
//!
//! A JPEG background is registered as a page `/XObject` with a name that skips
//! anything already taken. The image is stretched to the crop box in page space;
//! the viewer's `/Rotate` is applied after page space and needs no second copy of
//! the rotation formula here.

use lopdf::{Document, ObjectId};

use crate::color::Rgb;
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::overlay::write::{free_resource_name, page_resources};
use crate::overlay::PageSelection;
use crate::pdf::append::prepend_to_page;
use crate::pdf::content::ContentBuilder;
use crate::pdf::objects::{dict_object, dictionary_mut, ref_of, set_object};
use crate::pdf::xobject::{jpeg_object, JpegImage};

/// What the background paints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundFill {
    Colour(Rgb),
    Jpeg(JpegImage),
}

/// One background and the pages it belongs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundSpec {
    pub fill: BackgroundFill,
    pub pages: PageSelection,
}

impl BackgroundSpec {
    pub fn new(fill: BackgroundFill, pages: PageSelection) -> Self {
        Self { fill, pages }
    }
}

/// Writes a background stream at the front of a grafted page's content.
#[derive(Debug, Default)]
pub struct BackgroundWriter;

impl BackgroundWriter {
    pub fn new() -> Self {
        Self
    }

    pub fn write_page(
        &self,
        doc: &mut Document,
        page_id: ObjectId,
        page_box: PdfRect,
        spec: &BackgroundSpec,
    ) -> CoreResult<()> {
        match &spec.fill {
            BackgroundFill::Colour(colour) => self.write_colour(doc, page_id, page_box, *colour),
            BackgroundFill::Jpeg(image) => self.write_jpeg(doc, page_id, page_box, image),
        }
    }

    fn write_colour(
        &self,
        doc: &mut Document,
        page_id: ObjectId,
        page_box: PdfRect,
        colour: Rgb,
    ) -> CoreResult<()> {
        let (r, g, b) = colour.as_f64();
        let mut content = ContentBuilder::new();
        content.save_state();
        content.set_fill_colour(r, g, b);
        content.fill_rect(page_box);
        content.restore_state();
        prepend_to_page(doc, page_id, content.as_str().as_bytes())?;
        Ok(())
    }

    fn write_jpeg(
        &self,
        doc: &mut Document,
        page_id: ObjectId,
        page_box: PdfRect,
        image: &JpegImage,
    ) -> CoreResult<()> {
        let (mut resources, mut xobjects) = page_resources(doc, page_id)?;
        let name = free_resource_name(&xobjects, "LibellusBackground", 0);
        let image_id = jpeg_object(doc, image)?;

        xobjects.set(name.as_bytes(), ref_of(image_id));
        resources.set(b"XObject".as_slice(), dict_object(xobjects));
        let page = dictionary_mut(doc, page_id).ok_or_else(no_page)?;
        set_object(page, b"Resources".as_slice(), dict_object(resources));

        let mut content = ContentBuilder::new();
        content.save_state();
        content.translate(page_box.llx, page_box.lly);
        content.scale(page_box.width(), page_box.height());
        content.draw_xobject(&name);
        content.restore_state();
        prepend_to_page(doc, page_id, content.as_str().as_bytes())?;
        Ok(())
    }
}

fn no_page() -> CoreError {
    CoreError::new(ErrorCode::Internal)
        .with_message("A page that was about to receive a background is no longer in the document.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::append::append_to_page;
    use crate::pdf::objects::{add_object, dict_get, dictionary_of, get_name, object_at, stream_content};
    use lopdf::{Dictionary, Object};

    fn page_with_content() -> (Document, ObjectId, ObjectId, PdfRect) {
        let mut doc = Document::new();
        let page_id = add_object(&mut doc, Object::Dictionary(Dictionary::new()));
        let original = append_to_page(&mut doc, page_id, b"original\n")
            .expect("appended")
            .expect("an id");
        (doc, page_id, original, PdfRect::new(10.0, 20.0, 210.0, 120.0))
    }

    fn first_stream(doc: &Document, page_id: ObjectId) -> Vec<u8> {
        let page = dictionary_of(doc, page_id).expect("page");
        let contents = match dict_get(page, b"Contents".as_slice()) {
            Some(Object::Array(items)) => items.first().expect("one entry"),
            other => panic!("expected an array, got {other:?}"),
        };
        let id = match contents {
            Object::Reference(id) => *id,
            other => panic!("expected a reference, got {other:?}"),
        };
        match object_at(doc, id) {
            Some(Object::Stream(stream)) => {
                let (bytes, decoded) = stream_content(stream);
                assert!(decoded);
                bytes.into_owned()
            }
            other => panic!("expected a stream, got {other:?}"),
        }
    }

    #[test]
    fn a_colour_is_written_as_the_first_content_stream() {
        let (mut doc, page_id, original, box_) = page_with_content();
        let spec = BackgroundSpec::new(
            BackgroundFill::Colour(Rgb::new(255, 248, 225)),
            PageSelection::All,
        );
        BackgroundWriter::new()
            .write_page(&mut doc, page_id, box_, &spec)
            .expect("written");

        let text = String::from_utf8(first_stream(&doc, page_id)).expect("utf-8");
        assert!(text.contains("1 0.9686 0.8824 rg"), "{text}");
        assert!(text.contains("10 20 200 100 re"), "{text}");
        assert!(text.ends_with("Q\n"));

        let page = dictionary_of(&doc, page_id).expect("page");
        match dict_get(page, b"Contents".as_slice()) {
            Some(Object::Array(items)) => assert_ne!(items[0], Object::Reference(original)),
            other => panic!("expected an array, got {other:?}"),
        }
    }

    #[test]
    fn a_jpeg_registers_an_image_xobject_named_for_the_background() {
        let mut image_bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x09, 8, 0, 8, 0, 8, 3, 1];
        image_bytes.extend_from_slice(&[0xFF, 0xD9]);
        let image = JpegImage::from_bytes(image_bytes).expect("accepted");
        let (mut doc, page_id, _, box_) = page_with_content();
        let spec = BackgroundSpec::new(BackgroundFill::Jpeg(image), PageSelection::All);
        BackgroundWriter::new()
            .write_page(&mut doc, page_id, box_, &spec)
            .expect("written");

        let text = String::from_utf8(first_stream(&doc, page_id)).expect("utf-8");
        assert!(text.contains("/LibellusBackground0 Do"), "{text}");
        assert!(text.contains("10 20 200 100 cm"), "{text}");

        let page = dictionary_of(&doc, page_id).expect("page");
        let resources = dict_get(page, b"Resources".as_slice()).expect("resources");
        let resources = match resources {
            Object::Dictionary(dict) => dict,
            other => panic!("expected resources, got {other:?}"),
        };
        let xobjects = match dict_get(resources, b"XObject".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected xobjects, got {other:?}"),
        };
        let id = match dict_get(xobjects, b"LibellusBackground0".as_slice()) {
            Some(Object::Reference(id)) => *id,
            other => panic!("expected an image reference, got {other:?}"),
        };
        let stream = match object_at(&doc, id) {
            Some(Object::Stream(stream)) => stream,
            other => panic!("expected an image stream, got {other:?}"),
        };
        assert_eq!(get_name(&stream.dict, b"Subtype".as_slice()), Some("Image"));
    }

    #[test]
    fn an_occupied_background_name_is_skipped() {
        let mut doc = Document::new();
        let dummy = add_object(&mut doc, Object::Null);
        let mut xobjects = Dictionary::new();
        xobjects.set(b"LibellusBackground0".as_slice(), ref_of(dummy));
        let mut resources = Dictionary::new();
        resources.set(b"XObject".as_slice(), dict_object(xobjects));
        let mut page = Dictionary::new();
        page.set(b"Resources".as_slice(), dict_object(resources));
        let page_id = add_object(&mut doc, Object::Dictionary(page));
        append_to_page(&mut doc, page_id, b"original\n").expect("appended");

        let mut image_bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x09, 8, 0, 8, 0, 8, 3, 1];
        image_bytes.extend_from_slice(&[0xFF, 0xD9]);
        let image = JpegImage::from_bytes(image_bytes).expect("accepted");
        let spec = BackgroundSpec::new(BackgroundFill::Jpeg(image), PageSelection::All);
        BackgroundWriter::new()
            .write_page(&mut doc, page_id, PdfRect::new(0.0, 0.0, 10.0, 10.0), &spec)
            .expect("written");

        let text = String::from_utf8(first_stream(&doc, page_id)).expect("utf-8");
        assert!(text.contains("/LibellusBackground1 Do"), "{text}");
    }

    #[test]
    fn a_spec_keeps_its_own_page_selection() {
        let spec = BackgroundSpec::new(
            BackgroundFill::Colour(Rgb::WHITE),
            PageSelection::Indices([2u32].into_iter().collect()),
        );
        assert!(!spec.pages.selects(0));
        assert!(spec.pages.selects(2));
    }
}
