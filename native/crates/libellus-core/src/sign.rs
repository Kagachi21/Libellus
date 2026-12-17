//! Quick sign: a signature image and its caption, baked into page content.
//!
//! This is a stamp, not a certificate. It carries no `/Sig`, no `/ByteRange`
//! and no claim about who drew it; the name and date are pixels and text the
//! reader sees, exactly as a drawn signature on paper is. FR-105 owns the
//! cryptographic path, which is a separate subsystem.
//!
//! The image is decoded here when a PNG is supplied, because PDF has no
//! `/PNGDecode`: the IDAT is zlib-compressed and filtered, while a PDF image
//! wants raw samples. The RGB bytes and the alpha bytes are written as two
//! `/FlateDecode` streams, the second as the first's `/SMask`. JPEG is passed
//! through untouched through [`crate::pdf::xobject::jpeg_object`], so a
//! signature supplied as JPEG keeps its original bytes.
//!
//! The caption is one `Tj` with the signer's name and the caller's date. Core
//! never reads a clock: the caller supplies the date, which makes the stream
//! assertable and keeps this crate free of a value that changes while a test is
//! running.

// [VERIFY] The `png` 0.17 names this module uses live in `pdf/xobject.rs` now,
// where `decode_png` is the one PNG decoder for signatures and FR-97 replacement.
use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::{PageTransform, PdfRect, Rotation};
use crate::overlay::watermark::estimate_text_width;
use crate::overlay::write::{free_resource_name, page_resources};
use crate::overlay::{
    image_box_in_display, image_origin, page_angle, PageSelection, Placement, FONT_RESOURCE,
};
use crate::pdf::append::append_to_page;
use crate::pdf::content::ContentBuilder;
use crate::pdf::objects::{
    add_object, array_from_rect, array_object, dict_object, integer_object, make_stream,
    name_object, real_object, ref_of, set_object,
};
use crate::pdf::resources;
use crate::pdf::xobject::{jpeg_object, png_object};

/// The XObject name inside the signature's own form. The page never sees it,
/// so it cannot collide with a resource the source already declared.
const IMAGE_RESOURCE: &str = "SigIm0";
const CAPTION_SIZE: f64 = 9.0;
const CAPTION_GAP_PT: f64 = 4.0;

/// Quick sign's image type is the shared input-image type. The alias keeps the
/// public name while the codec lives once in `pdf/xobject.rs`.
pub use crate::pdf::xobject::{InputImage as SignatureImage, PngImage};

/// One quick signature and the pages it belongs on.
#[derive(Debug, Clone, PartialEq)]
pub struct QuickSign {
    pub name: String,
    pub date: String,
    pub image: SignatureImage,
    pub placement: Placement,
    pub width_pt: f64,
    pub height_pt: f64,
    pub pages: PageSelection,
}

impl QuickSign {
    pub fn new(
        name: impl Into<String>,
        date: impl Into<String>,
        image: SignatureImage,
        placement: Placement,
        width_pt: f64,
        height_pt: f64,
    ) -> Self {
        Self {
            name: name.into(),
            date: date.into(),
            image,
            placement,
            width_pt,
            height_pt,
            pages: PageSelection::All,
        }
    }

    /// The caption the writer puts in one `Tj`.
    pub fn caption(&self) -> String {
        format!("{} - {}", self.name, self.date)
    }
}

/// Attaches a quick signature to a grafted page.
#[derive(Debug, Default)]
pub struct SignWriter;

impl SignWriter {
    pub fn new() -> Self {
        Self
    }

    pub fn write_page(
        &self,
        doc: &mut Document,
        page_id: ObjectId,
        page_box: PdfRect,
        rotation: Rotation,
        sign: &QuickSign,
    ) -> CoreResult<()> {
        if !sign.width_pt.is_finite()
            || !sign.height_pt.is_finite()
            || sign.width_pt <= 0.0
            || sign.height_pt <= 0.0
        {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("A signature needs a positive width and height.")
                .with_detail(format!(
                    "width={} height={}",
                    sign.width_pt, sign.height_pt
                )));
        }

        let transform = PageTransform::new(rotation, page_box.width(), page_box.height());
        let image_at = image_origin(&transform, &sign.placement, sign.width_pt, sign.height_pt);
        let caption = sign.caption();
        let caption_width = estimate_text_width(&caption, CAPTION_SIZE);
        let (left, top) = image_box_in_display(
            &transform,
            &sign.placement,
            sign.width_pt,
            sign.height_pt,
        );
        let caption_left = match sign.placement.anchor.column() {
            0 => left,
            1 => left + (sign.width_pt - caption_width) / 2.0,
            _ => left + (sign.width_pt - caption_width).max(0.0),
        };
        let caption_at = transform.to_pdf(caption_left, top + sign.height_pt + CAPTION_GAP_PT);
        let angle = page_angle(&sign.placement, rotation).to_radians();
        let (sin, cos) = angle.sin_cos();

        let mut content = ContentBuilder::new();
        content.save_state();
        content.translate(image_at.x, image_at.y);
        content.scale(sign.width_pt, sign.height_pt);
        content.draw_xobject(IMAGE_RESOURCE);
        content.restore_state();
        content.begin_text();
        content.set_font(FONT_RESOURCE, CAPTION_SIZE);
        content.set_text_matrix(cos, sin, -sin, cos, caption_at.x, caption_at.y);
        content.show_text(&caption);
        content.end_text();

        let image_id = match &sign.image {
            SignatureImage::Png(image) => png_object(doc, image)?,
            SignatureImage::Jpeg(image) => jpeg_object(doc, image)?,
        };
        let mut xobjects = Dictionary::new();
        xobjects.set(IMAGE_RESOURCE.as_bytes(), ref_of(image_id));

        let mut form_resources = Dictionary::new();
        form_resources.set(b"XObject".as_slice(), dict_object(xobjects));
        let mut fonts = Dictionary::new();
        fonts.set(FONT_RESOURCE.as_bytes(), ref_of(resources::helvetica(doc)));
        form_resources.set(b"Font".as_slice(), dict_object(fonts));

        let mut form = Dictionary::new();
        form.set(b"Type".as_slice(), name_object("XObject"));
        form.set(b"Subtype".as_slice(), name_object("Form"));
        form.set(b"FormType".as_slice(), integer_object(1));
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
                    real_object(1.0),
                    real_object(0.0),
                    real_object(0.0),
                    real_object(1.0),
                    real_object(page_box.llx),
                    real_object(page_box.lly),
                ]),
            );
        }
        form.set(b"Resources".as_slice(), dict_object(form_resources));
        let form_id = add_object(doc, Object::Stream(make_stream(form, content.into_bytes())));

        let (mut resources, mut page_xobjects) = page_resources(doc, page_id)?;
        let name = free_resource_name(&page_xobjects, "LibellusSignature", 0);
        page_xobjects.set(name.as_bytes(), ref_of(form_id));
        resources.set(b"XObject".as_slice(), dict_object(page_xobjects));
        let page = crate::pdf::objects::dictionary_mut(doc, page_id).ok_or_else(no_page)?;
        set_object(page, b"Resources".as_slice(), dict_object(resources));

        let mut invocation = ContentBuilder::new();
        invocation.save_state();
        invocation.draw_xobject(&name);
        invocation.restore_state();
        append_to_page(doc, page_id, invocation.as_str().as_bytes())?;
        Ok(())
    }
}

fn no_page() -> CoreError {
    CoreError::new(ErrorCode::Internal)
        .with_message("A page that was about to receive a signature is no longer in the document.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::Anchor;
    use crate::pdf::append::append_to_page;
    use crate::pdf::objects::{dict_get, dictionary_of, get_name, object_at, stream_content};
    use crate::pdf::xobject::JpegImage;

    fn jpeg_bytes() -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x09, 8, 0, 8, 0, 8, 3, 1];
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        bytes
    }

    fn png_bytes() -> Vec<u8> {
        // One opaque red pixel, zlib-wrapped with a single stored block. A real
        // PNG encoder would emit the same frame for this image.
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let ihdr = {
            let mut data = Vec::new();
            data.extend_from_slice(&1u32.to_be_bytes());
            data.extend_from_slice(&1u32.to_be_bytes());
            data.extend_from_slice(&[8, 6, 0, 0, 0]);
            data
        };
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(ihdr.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"IHDR");
        chunk.extend_from_slice(&ihdr);
        chunk.extend_from_slice(&crc32(b"IHDR", &ihdr).to_be_bytes());
        bytes.extend_from_slice(&chunk);

        let mut idat_data = crate::pdf::zlib::stored(&[255, 0, 0, 255]);
        let mut idat = Vec::new();
        idat.extend_from_slice(&(idat_data.len() as u32).to_be_bytes());
        idat.extend_from_slice(b"IDAT");
        idat.append(&mut idat_data);
        idat.extend_from_slice(&crc32(b"IDAT", &crate::pdf::zlib::stored(&[255, 0, 0, 255])).to_be_bytes());
        bytes.extend_from_slice(&idat);

        let mut iend = Vec::new();
        iend.extend_from_slice(&0u32.to_be_bytes());
        iend.extend_from_slice(b"IEND");
        iend.extend_from_slice(&crc32(b"IEND", &[]).to_be_bytes());
        bytes.extend_from_slice(&iend);
        bytes
    }

    fn crc32(kind: &[u8], data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for byte in kind.iter().chain(data.iter()) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn quick_sign(image: SignatureImage) -> QuickSign {
        QuickSign::new(
            "A. Rahman",
            "14 December 2026",
            image,
            Placement::new(Anchor::BottomRight),
            45.0,
            15.0,
        )
    }

    #[test]
    fn the_caption_keeps_the_name_and_the_callers_date_in_one_line() {
        let image = SignatureImage::Jpeg(JpegImage::from_bytes(jpeg_bytes()).expect("jpeg"));
        assert_eq!(
            quick_sign(image).caption(),
            "A. Rahman - 14 December 2026"
        );
    }

    #[test]
    fn a_jpeg_signature_writes_one_image_and_one_caption() {
        let mut doc = Document::new();
        let page = add_object(&mut doc, Object::Dictionary(Dictionary::new()));
        append_to_page(&mut doc, page, b"original\n").expect("appended");
        let image = SignatureImage::Jpeg(JpegImage::from_bytes(jpeg_bytes()).expect("jpeg"));
        SignWriter::new()
            .write_page(
                &mut doc,
                page,
                PdfRect::new(0.0, 0.0, 595.0, 842.0),
                Rotation::R0,
                &quick_sign(image),
            )
            .expect("written");

        let page_dict = dictionary_of(&doc, page).expect("page");
        let resources = match dict_get(page_dict, b"Resources".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected resources, got {other:?}"),
        };
        let xobjects = match dict_get(resources, b"XObject".as_slice()) {
            Some(Object::Dictionary(dict)) => dict,
            other => panic!("expected xobjects, got {other:?}"),
        };
        let form_id = match dict_get(xobjects, b"LibellusSignature0".as_slice()) {
            Some(Object::Reference(id)) => *id,
            other => panic!("expected a form, got {other:?}"),
        };
        let form = match object_at(&doc, form_id) {
            Some(Object::Stream(stream)) => stream,
            other => panic!("expected a form stream, got {other:?}"),
        };
        assert_eq!(get_name(&form.dict, b"Subtype".as_slice()), Some("Form"));
        let (content, _) = stream_content(form);
        let text = String::from_utf8(content.into_owned()).expect("utf-8");
        assert!(text.contains("/F1 9 Tf"), "{text}");
        assert!(text.contains("(A. Rahman - 14 December 2026) Tj"), "{text}");
        assert!(text.contains("/SigIm0 Do"), "{text}");
    }

    #[test]
    fn a_png_signature_carries_an_alpha_mask() {
        let mut doc = Document::new();
        let page = add_object(&mut doc, Object::Dictionary(Dictionary::new()));
        let image = SignatureImage::from_bytes(png_bytes()).expect("png");
        assert_eq!(image.format(), "png");
        SignWriter::new()
            .write_page(
                &mut doc,
                page,
                PdfRect::new(0.0, 0.0, 595.0, 842.0),
                Rotation::R0,
                &quick_sign(image),
            )
            .expect("written");

        let mut found_mask = false;
        for (_, object) in doc.objects.iter() {
            if let Object::Stream(stream) = object {
                if get_name(&stream.dict, b"Subtype".as_slice()) == Some("Image") {
                    if dict_get(&stream.dict, b"SMask".as_slice()).is_some() {
                        found_mask = true;
                        assert_eq!(
                            get_name(&stream.dict, b"ColorSpace".as_slice()),
                            Some("DeviceRGB")
                        );
                    }
                }
            }
        }
        assert!(found_mask, "the RGB image must carry its alpha as /SMask");
    }

    #[test]
    fn a_zero_sized_signature_is_refused() {
        let mut doc = Document::new();
        let page = add_object(&mut doc, Object::Dictionary(Dictionary::new()));
        let image = SignatureImage::Jpeg(JpegImage::from_bytes(jpeg_bytes()).expect("jpeg"));
        let mut sign = quick_sign(image);
        sign.width_pt = 0.0;
        assert!(SignWriter::new()
            .write_page(
                &mut doc,
                page,
                PdfRect::new(0.0, 0.0, 595.0, 842.0),
                Rotation::R0,
                &sign,
            )
            .is_err());
    }
}
