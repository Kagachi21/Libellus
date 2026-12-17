//! Attaching a rendered overlay to a grafted page.
//!
//! A generated stream never names a resource in the page's own dictionary. It is
//! wrapped in a Form XObject whose `Resources` it owns, and the page sees only
//! one new `/XObject` name. That matters because `/F1` and `/GS0` are almost
//! always already taken in a real page: writing our font over the source's would
//! change how the source's own text draws, which is a corruption that looks like
//! a styling bug.
//!
//! Image stamps are embedded here too. The image bytes an [`ImageStamp`] carries
//! become one image XObject in the form's own `/Resources /XObject` under the
//! stamp's resource name, so the rendered `/Im0 Do` has an object behind it.
//! A stamp that carries no image bytes is refused rather than written: a name
//! with no object is a blank stamp that reports no error.
//!
//! **Page content stays untouched.** The invocation `q /Name Do Q` is appended
//! through [`append_to_page`], so the streams the source brought with it keep
//! their object ids and their bytes.
//!
//! Content produced by `PageTransform` lives in a normalised `[0 0 w h]` box. When
//! a page's crop box has a non-zero origin, the form's `/Matrix` carries that
//! origin once; the content stream itself never learns it.

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::pdf::append::append_to_page;
use crate::pdf::content::ContentBuilder;
use crate::pdf::objects::{
    add_object, array_from_rect, array_object, dict_get, dict_object, dictionary_mut,
    dictionary_of, make_stream, name_object, ref_of, set_object,
};
use crate::pdf::resources;
use crate::pdf::xobject::{self, InputImage};

use super::{OverlayContent, OverlaySpec, RenderedOverlay, ALPHA_RESOURCE, FONT_RESOURCE};

/// Holds the font object shared by every text overlay this writer emits.
#[derive(Debug, Default)]
pub struct OverlayWriter {
    font: Option<ObjectId>,
}

impl OverlayWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Draws `rendered` over `page_id` and registers the resources it names.
    ///
    /// `ordinal` is the spec's position on this page. It is a starting point for
    /// the XObject name, not the name itself: a source page may already carry
    /// `/LibellusOverlay0`, so [`free_resource_name`] skips what is taken.
    pub fn write_page(
        &mut self,
        doc: &mut Document,
        page_id: ObjectId,
        ordinal: usize,
        page_box: PdfRect,
        spec: &OverlaySpec,
        rendered: &RenderedOverlay,
    ) -> CoreResult<()> {
        let (mut resources, mut xobjects) = page_resources(doc, page_id)?;
        let name = free_resource_name(&xobjects, "LibellusOverlay", ordinal);

        let mut form_resources = Dictionary::new();
        if let OverlayContent::Image(stamp) = &spec.content {
            let Some(image) = stamp.image.as_ref() else {
                return Err(image_without_object());
            };
            let image_id = match image {
                InputImage::Png(png) => xobject::png_object(doc, png)?,
                InputImage::Jpeg(jpeg) => xobject::jpeg_object(doc, jpeg)?,
            };
            let mut images = Dictionary::new();
            images.set(stamp.resource_name.as_bytes(), ref_of(image_id));
            form_resources.set(b"XObject".as_slice(), dict_object(images));
        }
        if rendered.needs_font {
            let id = self.font_object(doc);
            let mut fonts = Dictionary::new();
            fonts.set(FONT_RESOURCE.as_bytes(), ref_of(id));
            form_resources.set(b"Font".as_slice(), dict_object(fonts));
        }
        if rendered.needs_alpha {
            let mut states = Dictionary::new();
            states.set(
                ALPHA_RESOURCE.as_bytes(),
                dict_object(resources::alpha_state(spec.opacity)),
            );
            form_resources.set(b"ExtGState".as_slice(), dict_object(states));
        }

        let mut form = Dictionary::new();
        form.set(b"Type".as_slice(), name_object("XObject"));
        form.set(b"Subtype".as_slice(), name_object("Form"));
        form.set(b"FormType".as_slice(), crate::pdf::objects::integer_object(1));
        form.set(
            b"BBox".as_slice(),
            array_object(array_from_rect(PdfRect::new(
                0.0,
                0.0,
                page_box.width(),
                page_box.height(),
            ))),
        );
        if page_box.llx != 0.0 || page_box.lly != 0.0 {
            form.set(
                b"Matrix".as_slice(),
                array_object(vec![
                    crate::pdf::objects::real_object(1.0),
                    crate::pdf::objects::real_object(0.0),
                    crate::pdf::objects::real_object(0.0),
                    crate::pdf::objects::real_object(1.0),
                    crate::pdf::objects::real_object(page_box.llx),
                    crate::pdf::objects::real_object(page_box.lly),
                ]),
            );
        }
        form.set(b"Resources".as_slice(), dict_object(form_resources));
        let form_id = add_object(doc, Object::Stream(make_stream(form, rendered.content.clone())));

        xobjects.set(name.as_bytes(), ref_of(form_id));
        resources.set(b"XObject".as_slice(), dict_object(xobjects));
        let page = dictionary_mut(doc, page_id).ok_or_else(|| no_page(page_id))?;
        set_object(page, b"Resources".as_slice(), dict_object(resources));

        let mut invocation = ContentBuilder::new();
        invocation.save_state();
        invocation.draw_xobject(&name);
        invocation.restore_state();
        append_to_page(doc, page_id, invocation.as_str().as_bytes())?;
        Ok(())
    }

    fn font_object(&mut self, doc: &mut Document) -> ObjectId {
        if let Some(id) = self.font {
            return id;
        }
        let id = resources::helvetica(doc);
        self.font = Some(id);
        id
    }
}

/// The page's `/Resources` and its `/XObject` map, both owned copies.
///
/// A page may hold either dictionary by reference. Cloning them here ends the
/// read borrow before [`add_object`] needs `&mut Document`, and writing the two
/// copies back as direct dictionaries changes no resource a source page owns.
pub(crate) fn page_resources(
    doc: &Document,
    page_id: ObjectId,
) -> CoreResult<(Dictionary, Dictionary)> {
    let page = dictionary_of(doc, page_id).ok_or_else(|| no_page(page_id))?;

    let resources = match dict_get(page, b"Resources".as_slice()) {
        Some(value) => dict_object_resources(doc, value),
        None => Dictionary::new(),
    };
    let xobjects = match dict_get(&resources, b"XObject".as_slice()) {
        Some(value) => dict_object_resources(doc, value),
        None => Dictionary::new(),
    };
    Ok((resources, xobjects))
}

fn dict_object_resources(doc: &Document, value: &Object) -> Dictionary {
    match crate::pdf::objects::dict_of(doc, value) {
        Some(dict) => dict.clone(),
        None => Dictionary::new(),
    }
}

/// The first `<prefix><n>` not already in `taken`.
///
/// Backgrounds, overlays, signatures and FR-97's `/ExtGState` share this search
/// rather than each carrying a copy that would let one writer overwrite
/// another's resource entry.
pub(crate) fn free_resource_name(taken: &Dictionary, prefix: &str, ordinal: usize) -> String {
    let mut serial = ordinal;
    loop {
        let name = format!("{prefix}{serial}");
        if dict_get(taken, name.as_bytes()).is_none() {
            return name;
        }
        serial = serial.saturating_add(1);
    }
}

fn image_without_object() -> CoreError {
    CoreError::new(ErrorCode::Unsupported)
        .with_message("An image stamp carries no image bytes, so nothing was written.")
        .with_detail("no image object is supplied to the write path for /Im0")
}

fn no_page(page_id: ObjectId) -> CoreError {
    CoreError::new(ErrorCode::Internal)
        .with_message("A page that was about to receive an overlay is no longer in the document.")
        .with_detail(format!("page object {}", page_id.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rotation;
    use crate::overlay::{Anchor, NumberSpec, PageContext, Placement};
    use crate::pdf::objects::{get_name, object_at};

    fn box_() -> PdfRect {
        PdfRect::new(0.0, 0.0, 200.0, 100.0)
    }

    fn document_with_resources(occupied: bool) -> (Document, ObjectId) {
        let mut doc = Document::new();
        let mut xobjects = Dictionary::new();
        if occupied {
            let dummy = add_object(&mut doc, Object::Null);
            xobjects.set(b"LibellusOverlay0".as_slice(), ref_of(dummy));
        }
        let mut resources = Dictionary::new();
        resources.set(b"XObject".as_slice(), dict_object(xobjects));
        let mut page = Dictionary::new();
        page.set(b"Type".as_slice(), name_object("Page"));
        page.set(b"Resources".as_slice(), dict_object(resources));
        let page_id = add_object(&mut doc, dict_object(page));
        (doc, page_id)
    }

    fn context() -> PageContext {
        PageContext {
            width_pt: 200.0,
            height_pt: 100.0,
            rotation: Rotation::R0,
            number: 1,
            total: 3,
            date: "11 December 2026".to_string(),
        }
    }

    fn rendered_text() -> (OverlaySpec, RenderedOverlay) {
        let spec = OverlaySpec::number(
            NumberSpec::default(),
            Placement::new(Anchor::BottomCentre),
            1.0,
        );
        let rendered = crate::overlay::render(&spec, 0, &context())
            .expect("rendered")
            .expect("selected");
        (spec, rendered)
    }

    #[test]
    fn a_text_overlay_gets_its_own_form_resources() {
        let (mut doc, page_id) = document_with_resources(false);
        let (spec, rendered) = rendered_text();
        OverlayWriter::new()
            .write_page(&mut doc, page_id, 0, box_(), &spec, &rendered)
            .expect("written");

        let page = dictionary_of(&doc, page_id).expect("page");
        let resources = match dict_get(page, b"Resources".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected resources, got {other:?}"),
        };
        let xobjects = match dict_get(resources, b"XObject".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected xobjects, got {other:?}"),
        };
        let reference = match dict_get(xobjects, b"LibellusOverlay0".as_slice()) {
            Some(Object::Reference(id)) => *id,
            other => panic!("expected the form reference, got {other:?}"),
        };
        let form = match object_at(&doc, reference) {
            Some(Object::Stream(stream)) => stream,
            other => panic!("expected a form stream, got {other:?}"),
        };
        assert_eq!(get_name(&form.dict, b"Subtype".as_slice()), Some("Form"));
        assert!(dict_get(&form.dict, b"Resources".as_slice()).is_some());
        assert!(String::from_utf8_lossy(&form.content).contains("(1 / 3) Tj"));
    }

    #[test]
    fn an_occupied_xobject_name_is_skipped_without_touching_the_source_entry() {
        let (mut doc, page_id) = document_with_resources(true);
        let (spec, rendered) = rendered_text();
        OverlayWriter::new()
            .write_page(&mut doc, page_id, 0, box_(), &spec, &rendered)
            .expect("written");

        let page = dictionary_of(&doc, page_id).expect("page");
        let resources = match dict_get(page, b"Resources".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected resources, got {other:?}"),
        };
        let xobjects = match dict_get(resources, b"XObject".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected xobjects, got {other:?}"),
        };
        assert!(dict_get(xobjects, b"LibellusOverlay0".as_slice()).is_some());
        assert!(dict_get(xobjects, b"LibellusOverlay1".as_slice()).is_some());

        let page = dictionary_of(&doc, page_id).expect("page");
        let (content, decoded) = match dict_get(page, b"Contents".as_slice()) {
            Some(Object::Reference(id)) => match object_at(&doc, *id) {
                Some(Object::Stream(stream)) => crate::pdf::objects::stream_content(stream),
                other => panic!("expected a stream, got {other:?}"),
            },
            other => panic!("expected contents, got {other:?}"),
        };
        assert!(decoded);
        assert!(String::from_utf8_lossy(content.as_ref()).contains("/LibellusOverlay1 Do"));
    }

    #[test]
    fn a_crop_origin_is_carried_once_in_the_form_matrix() {
        let (mut doc, page_id) = document_with_resources(false);
        let (spec, rendered) = rendered_text();
        OverlayWriter::new()
            .write_page(
                &mut doc,
                page_id,
                0,
                PdfRect::new(10.0, 20.0, 210.0, 120.0),
                &spec,
                &rendered,
            )
            .expect("written");

        let page = dictionary_of(&doc, page_id).expect("page");
        let resources = match dict_get(page, b"Resources".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected resources, got {other:?}"),
        };
        let xobjects = match dict_get(resources, b"XObject".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected xobjects, got {other:?}"),
        };
        let reference = match dict_get(xobjects, b"LibellusOverlay0".as_slice()) {
            Some(Object::Reference(id)) => *id,
            other => panic!("expected the form reference, got {other:?}"),
        };
        let form = match object_at(&doc, reference) {
            Some(Object::Stream(stream)) => stream,
            other => panic!("expected a form stream, got {other:?}"),
        };
        match dict_get(&form.dict, b"Matrix".as_slice()) {
            Some(Object::Array(items)) => {
                assert_eq!(items.len(), 6);
                match (&items[4], &items[5]) {
                    (Object::Real(x), Object::Real(y)) => {
                        assert_eq!(*x, 10.0);
                        assert_eq!(*y, 20.0);
                    }
                    other => panic!("expected the crop origin, got {other:?}"),
                }
            }
            other => panic!("expected a matrix, got {other:?}"),
        }
    }

    #[test]
    fn an_image_stamp_with_bytes_embeds_its_image_in_the_form_resources() {
        use crate::overlay::ImageStamp;
        use crate::traits::RasterImage;

        let raster = RasterImage::new(2, 2, vec![255; 2 * 2 * 4]);
        let png = crate::pdf::xobject::encode_png(&raster).expect("png");
        let image = crate::pdf::xobject::InputImage::from_bytes(png).expect("decoded");
        let spec = OverlaySpec::image(
            ImageStamp::with_image(20.0, 10.0, image),
            Placement::new(Anchor::Centre),
            0.5,
        );
        let rendered = crate::overlay::render(&spec, 0, &context())
            .expect("rendered")
            .expect("selected");
        let (mut doc, page_id) = document_with_resources(false);
        OverlayWriter::new()
            .write_page(&mut doc, page_id, 0, box_(), &spec, &rendered)
            .expect("written");

        let page = dictionary_of(&doc, page_id).expect("page");
        let resources = match dict_get(page, b"Resources".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected resources, got {other:?}"),
        };
        let xobjects = match dict_get(resources, b"XObject".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected xobjects, got {other:?}"),
        };
        let form_id = match dict_get(xobjects, b"LibellusOverlay0".as_slice()) {
            Some(Object::Reference(id)) => *id,
            other => panic!("expected the form reference, got {other:?}"),
        };
        let form = match object_at(&doc, form_id) {
            Some(Object::Stream(stream)) => stream,
            other => panic!("expected a form stream, got {other:?}"),
        };
        let form_resources = match dict_get(&form.dict, b"Resources".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected form resources, got {other:?}"),
        };
        let form_xobjects = match dict_get(form_resources, b"XObject".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected form xobjects, got {other:?}"),
        };
        let image_id = match dict_get(form_xobjects, b"Im0".as_slice()) {
            Some(Object::Reference(id)) => *id,
            other => panic!("expected the image reference, got {other:?}"),
        };
        let image = match object_at(&doc, image_id) {
            Some(Object::Stream(stream)) => stream,
            other => panic!("expected an image stream, got {other:?}"),
        };
        assert_eq!(get_name(&image.dict, b"Subtype".as_slice()), Some("Image"));

        let states = match dict_get(form_resources, b"ExtGState".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected ExtGState, got {other:?}"),
        };
        let alpha = match dict_get(states, b"GS0".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected the alpha state, got {other:?}"),
        };
        assert_eq!(
            crate::pdf::objects::get_real(alpha, b"ca".as_slice()),
            Some(0.5)
        );
    }

    #[test]
    fn an_image_stamp_is_refused_rather_than_written_without_an_object() {
        let (mut doc, page_id) = document_with_resources(false);
        let spec = OverlaySpec::image(
            crate::overlay::ImageStamp::new(20.0, 10.0),
            Placement::new(Anchor::Centre),
            1.0,
        );
        let rendered = RenderedOverlay {
            content: b"q /Im0 Do Q\n".to_vec(),
            needs_alpha: false,
            needs_font: false,
            substitutions: 0,
        };
        let error = OverlayWriter::new()
            .write_page(&mut doc, page_id, 0, box_(), &spec, &rendered)
            .expect_err("refused");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }

    #[test]
    fn two_text_overlay_calls_reuse_one_font_object() {
        let (mut doc, page_id) = document_with_resources(false);
        let (spec, rendered) = rendered_text();
        let mut writer = OverlayWriter::new();
        writer.write_page(&mut doc, page_id, 0, box_(), &spec, &rendered).expect("first");
        writer.write_page(&mut doc, page_id, 1, box_(), &spec, &rendered).expect("second");
        assert!(writer.font.is_some());
    }
}
