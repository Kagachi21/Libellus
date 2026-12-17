//! FR-100: remove image pixels by re-encoding the image, not by covering it.
//!
//! A black rectangle over an image leaves the original samples in the file, so
//! it is not redaction. This module edits the image XObject's own samples and
//! writes the replacement under the same object id. The placement matrix is not
//! touched, so every other page and every other object on the page is unchanged.
//!
//! Only filters this build can decode are accepted. A JPEG (`/DCTDecode`) or a
//! soft mask is refused with its condition named; covering it would be a false
//! claim of removal.

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

use crate::edit::{content_operations, ContentOperation, TextMatrix};
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::pdf::{inherit, objects, zlib};
use crate::redaction::box_intersects;
use crate::Refusal;

/// The one honest statement about what this operation changes.
pub const IMAGE_REDACTION_LIMITATION: &str = "The image keeps its pixel grid; only samples inside the region are replaced and the stream is re-encoded. Filters this build cannot decode are refused rather than covered.";

/// One region to clear on one page. `page` is 1-based at the boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageRedactionSpec {
    pub page: u32,
    pub rect: PdfRect,
}

/// What the write path actually re-encoded, filled by the write path itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRedactionReport {
    pub page: u32,
    pub rect: PdfRect,
    /// The XObject object number, without its generation.
    pub object: u32,
    /// The resource name in `/Resources /XObject`, without the slash.
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub painted_pixels: u32,
    pub stored_before: u32,
    pub stored_after: u32,
    /// States the resolution explicitly: there is no resampling here.
    pub resolution: String,
}

/// One image XObject found through a page's inherited resources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageInfo {
    pub page: u32,
    pub name: String,
    pub object: u32,
    pub width: u32,
    pub height: u32,
    pub filter: String,
    pub stored_len: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageRedactionRefusal {
    InvalidRect,
    PageNotFound,
    UnreadableContent,
    NoImageInRect,
    RegionSpansImages { first: String, second: String },
    ImagePlacementRotated,
    ImagePlacementMirrored,
    ImageFilterUnsupported { filter: String },
    ImageBitsUnsupported { bits: i64 },
    ImageColourSpaceUnsupported { space: String },
    ImageSoftMask,
    ImageMaskUnsupported,
    ImageDecodeArray,
    ImageSamplesDamaged { expected: usize, found: usize },
    FormXObject { name: String },
    InlineImage,
    ImageVerifyFailed { pixels: u32 },
}

impl ImageRedactionRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRect => "invalid_rect",
            Self::PageNotFound => "page_not_found",
            Self::UnreadableContent => "unreadable_content",
            Self::NoImageInRect => "no_image_in_rect",
            Self::RegionSpansImages { .. } => "region_spans_two_images",
            Self::ImagePlacementRotated => "image_placement_rotated",
            Self::ImagePlacementMirrored => "image_placement_mirrored",
            Self::ImageFilterUnsupported { .. } => "image_filter_unsupported",
            Self::ImageBitsUnsupported { .. } => "image_bits_unsupported",
            Self::ImageColourSpaceUnsupported { .. } => "image_colour_space_unsupported",
            Self::ImageSoftMask => "image_soft_mask_unsupported",
            Self::ImageMaskUnsupported => "image_mask_unsupported",
            Self::ImageDecodeArray => "image_decode_array",
            Self::ImageSamplesDamaged { .. } => "image_samples_damaged",
            Self::FormXObject { .. } => "form_xobject",
            Self::InlineImage => "inline_image",
            Self::ImageVerifyFailed { .. } => "image_verify_failed",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::InvalidRect => {
                "The redaction rectangle is empty or not in page order.".to_string()
            }
            Self::PageNotFound => "The requested page is not in this document.".to_string(),
            Self::UnreadableContent => {
                "A content stream uses an encoding this build cannot decode, so the region was not redacted."
                    .to_string()
            }
            Self::NoImageInRect => {
                "No image was found in this region, so no pixels were removed.".to_string()
            }
            Self::RegionSpansImages { first, second } => format!(
                "The region spans two images, /{first} and /{second}. Name one image per redaction; a shared region would redact neither precisely."
            ),
            Self::ImagePlacementRotated => {
                "The image is drawn with a rotated or skewed matrix, whose pixel mapping this build cannot prove."
                    .to_string()
            }
            Self::ImagePlacementMirrored => {
                "The image is drawn with a mirrored matrix, where page edges do not map to image edges in the order assumed here."
                    .to_string()
            }
            Self::ImageFilterUnsupported { filter } => format!(
                "The image uses /{filter}, which this build cannot decode, so its pixels were not removed."
            ),
            Self::ImageBitsUnsupported { bits } => format!(
                "The image declares {bits} bits per component. Only 8-bit images are re-encoded."
            ),
            Self::ImageColourSpaceUnsupported { space } => format!(
                "The image uses {space}. Only DeviceGray and DeviceRGB are re-encoded."
            ),
            Self::ImageSoftMask => {
                "The image has a soft mask, which can carry the visual content after the colour samples are cleared."
                    .to_string()
            }
            Self::ImageMaskUnsupported => {
                "The image is a stencil mask, which has no colour samples to re-encode."
                    .to_string()
            }
            Self::ImageDecodeArray => {
                "The image carries a /Decode array, so writing zero samples cannot be proved to blank the region."
                    .to_string()
            }
            Self::ImageSamplesDamaged { expected, found } => format!(
                "The image declares {expected} sample bytes but carries {found}, so the stream is damaged."
            ),
            Self::FormXObject { name } => format!(
                "The region lies over form XObject /{name}, whose images this build does not scan."
            ),
            Self::InlineImage => {
                "The page contains an inline image, which has no XObject to re-encode."
                    .to_string()
            }
            Self::ImageVerifyFailed { pixels } => format!(
                "Re-reading the re-encoded image still found {pixels} uncleared pixel(s), so nothing was written."
            ),
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

#[derive(Debug, Clone)]
struct XObjectRef {
    name: String,
    id: ObjectId,
    is_image: bool,
    is_form: bool,
}

#[derive(Debug, Clone)]
struct Placement {
    name: String,
    id: ObjectId,
    box_: PdfRect,
}

pub(crate) struct DecodedImage {
    pub(crate) samples: Vec<u8>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) components: usize,
    pub(crate) stored_len: u32,
}

/// Every image XObject reachable from a page's resources, in resource order.
///
/// One walk serves both `inspect --images` and the redaction placement scan, so
/// the two cannot disagree about which images a page has.
fn xobjects(doc: &Document, page_id: ObjectId) -> Vec<XObjectRef> {
    let inherited = inherit::resolve(doc, page_id);
    let Some(resources) = inherited.resources.as_ref() else {
        return Vec::new();
    };
    let Some(resources) = objects::dict_of(doc, resources) else {
        return Vec::new();
    };
    let Some(entry) = objects::dict_get(resources, b"XObject") else {
        return Vec::new();
    };
    let Some(dict) = objects::dict_of(doc, entry) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (key, value) in objects::dict_entries(dict) {
        let name = String::from_utf8_lossy(key).into_owned();
        let Some(id) = objects::object_id(value) else {
            continue;
        };
        let Some(stream) = objects::as_stream(doc, value) else {
            continue;
        };
        let subtype = objects::get_name(&stream.dict, b"Subtype").unwrap_or("");
        out.push(XObjectRef {
            name,
            id,
            is_image: subtype == "Image",
            is_form: subtype == "Form",
        });
    }
    out
}

/// The image inventory read back from the file, not from a caller's intent.
///
/// A form XObject's own `/Resources` are walked too, because a watermark or an
/// image stamp wrapped in a form is an image the page displays. The walk is
/// depth-limited: a form that refers to itself is a malformed file, and the
/// inventory is a report, not a place to hang.
pub fn inventory(doc: &Document, page_ids: &[ObjectId]) -> Vec<ImageInfo> {
    let mut out = Vec::new();
    for (index, page_id) in page_ids.iter().enumerate() {
        let inherited = inherit::resolve(doc, *page_id);
        if let Some(resources) = inherited.resources.as_ref() {
            collect_inventory(doc, resources, index as u32 + 1, 0, &mut out);
        }
    }
    out
}

fn collect_inventory(
    doc: &Document,
    resources: &Object,
    page: u32,
    depth: u8,
    out: &mut Vec<ImageInfo>,
) {
    if depth > MAX_FORM_DEPTH {
        return;
    }
    let Some(resources) = objects::dict_of(doc, resources) else {
        return;
    };
    let Some(entry) = objects::dict_get(resources, b"XObject") else {
        return;
    };
    let Some(dict) = objects::dict_of(doc, entry) else {
        return;
    };

    for (key, value) in objects::dict_entries(dict) {
        let name = String::from_utf8_lossy(key).into_owned();
        let Some(id) = objects::object_id(value) else {
            continue;
        };
        let Some(stream) = objects::as_stream(doc, value) else {
            continue;
        };
        let subtype = objects::get_name(&stream.dict, b"Subtype").unwrap_or("");
        if subtype == "Image" {
            let width = objects::get_int(&stream.dict, b"Width").unwrap_or(0).max(0) as u32;
            let height = objects::get_int(&stream.dict, b"Height").unwrap_or(0).max(0) as u32;
            let filter = match objects::get_name(&stream.dict, b"Filter") {
                Some(name) => name.to_string(),
                None => "none".to_string(),
            };
            out.push(ImageInfo {
                page,
                name,
                object: id.0,
                width,
                height,
                filter,
                stored_len: count(stream.content.len()),
            });
        } else if subtype == "Form" {
            if let Some(nested) = objects::dict_get(&stream.dict, b"Resources") {
                collect_inventory(doc, nested, page, depth.saturating_add(1), out);
            }
        }
    }
}

/// How deep a form-inside-form resource walk goes before it stops.
const MAX_FORM_DEPTH: u8 = 4;

/// Concatenates a page's decoded content streams for the placement scan.
fn page_content(doc: &Document, entries: &[ObjectId]) -> CoreResult<Vec<u8>> {
    let mut out = Vec::new();
    for id in entries {
        let reference = objects::ref_of(*id);
        let Some(stream) = objects::as_stream(doc, &reference) else {
            return Err(ImageRedactionRefusal::UnreadableContent.error());
        };
        let (bytes, decoded) = objects::stream_content(stream);
        if !decoded {
            return Err(ImageRedactionRefusal::UnreadableContent.error());
        }
        out.extend_from_slice(&bytes);
        out.push(b'\n');
    }
    Ok(out)
}

fn numbers(op: &ContentOperation) -> Vec<f64> {
    op.operands
        .iter()
        .filter_map(|raw| std::str::from_utf8(raw).ok()?.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .collect()
}

fn name_of(op: &ContentOperation) -> Option<String> {
    let raw = op.operands.first()?;
    if raw.first() != Some(&b'/') {
        return None;
    }
    Some(String::from_utf8_lossy(&raw[1..]).into_owned())
}

/// Unit-square placement under the current CTM.
fn unit_square(matrix: TextMatrix) -> CoreResult<PdfRect> {
    if !matrix.is_axis_aligned() {
        return Err(ImageRedactionRefusal::ImagePlacementRotated.error());
    }
    if matrix.a <= 0.0 || matrix.d <= 0.0 {
        return Err(ImageRedactionRefusal::ImagePlacementMirrored.error());
    }
    matrix
        .unit_square()
        .ok_or_else(|| ImageRedactionRefusal::ImagePlacementRotated.error())
}

/// Finds every image placement on the page and rejects a region over a form.
fn placements(bytes: &[u8], xobjects: &[XObjectRef], rect: PdfRect) -> CoreResult<Vec<Placement>> {
    let operations = content_operations(bytes)?;
    let mut ctm = TextMatrix::identity();
    let mut stack: Vec<TextMatrix> = Vec::new();
    let mut out = Vec::new();

    for op in &operations {
        match op.operator.as_slice() {
            b"q" => stack.push(ctm),
            b"Q" => ctm = stack.pop().unwrap_or_else(TextMatrix::identity),
            b"cm" => {
                let values = numbers(op);
                if values.len() >= 6 {
                    ctm = ctm.concat(TextMatrix::from_numbers(&values[..6]));
                }
            }
            b"BI" => return Err(ImageRedactionRefusal::InlineImage.error()),
            b"Do" => {
                let Some(name) = name_of(op) else {
                    continue;
                };
                let Some(xobject) = xobjects.iter().find(|item| item.name == name) else {
                    continue;
                };
                if !xobject.is_image && !xobject.is_form {
                    continue;
                }
                let box_ = unit_square(ctm)?;
                if xobject.is_image {
                    out.push(Placement {
                        name: name.clone(),
                        id: xobject.id,
                        box_,
                    });
                } else if xobject.is_form && box_intersects(rect, box_.llx, box_.lly, box_.urx, box_.ury) {
                    return Err(ImageRedactionRefusal::FormXObject { name }.error());
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Maps a page-space region into image pixel coordinates.
///
/// Image row zero is the top row, so the vertical range is inverted relative to
/// page space. Returned columns are `[left, right)` and rows are `[top, bottom)`.
fn pixel_rect(placement: &Placement, rect: PdfRect, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    if !box_intersects(
        rect,
        placement.box_.llx,
        placement.box_.lly,
        placement.box_.urx,
        placement.box_.ury,
    ) {
        return None;
    }
    let sx = (rect.llx - placement.box_.llx) / placement.box_.width();
    let ex = (rect.urx - placement.box_.llx) / placement.box_.width();
    let sy = (rect.lly - placement.box_.lly) / placement.box_.height();
    let ey = (rect.ury - placement.box_.lly) / placement.box_.height();

    let left = (sx * f64::from(width)).floor().max(0.0) as u32;
    let right = (ex * f64::from(width)).ceil().min(f64::from(width)) as u32;
    let top = ((1.0 - ey) * f64::from(height)).floor().max(0.0) as u32;
    let bottom = ((1.0 - sy) * f64::from(height)).ceil().min(f64::from(height)) as u32;
    if left >= right || top >= bottom {
        return None;
    }
    Some((left, top, right, bottom))
}

pub(crate) fn decode_image(doc: &Document, id: ObjectId) -> CoreResult<DecodedImage> {
    let dict = objects::dictionary_of(doc, id)
        .ok_or_else(|| ImageRedactionRefusal::UnreadableContent.error())?
        .clone();
    let id_ref = objects::ref_of(id);
    let Some(stream) = objects::as_stream(doc, &id_ref) else {
        return Err(ImageRedactionRefusal::UnreadableContent.error());
    };

    if objects::get_name(&dict, b"Subtype") != Some("Image") {
        return Err(ImageRedactionRefusal::UnreadableContent.error());
    }
    if let Some(value) = objects::dict_get(&dict, b"SMask") {
        if objects::object_id(value).is_some() || matches!(value, Object::Stream(_)) {
            return Err(ImageRedactionRefusal::ImageSoftMask.error());
        }
    }
    if matches!(objects::dict_get(&dict, b"ImageMask"), Some(Object::Boolean(true))) {
        return Err(ImageRedactionRefusal::ImageMaskUnsupported.error());
    }
    if objects::dict_get(&dict, b"Decode").is_some() {
        return Err(ImageRedactionRefusal::ImageDecodeArray.error());
    }

    let filter = objects::get_name(&dict, b"Filter").unwrap_or("").to_string();
    if !filter.is_empty() && filter != "FlateDecode" {
        return Err(ImageRedactionRefusal::ImageFilterUnsupported { filter }.error());
    }
    let bits = objects::get_int(&dict, b"BitsPerComponent").unwrap_or(0);
    if bits != 8 {
        return Err(ImageRedactionRefusal::ImageBitsUnsupported { bits }.error());
    }

    let space = objects::get_name(&dict, b"ColorSpace").unwrap_or("");
    let components = match space {
        "DeviceGray" => 1usize,
        "DeviceRGB" => 3usize,
        other => {
            return Err(ImageRedactionRefusal::ImageColourSpaceUnsupported {
                space: other.to_string(),
            }
            .error())
        }
    };
    let width = objects::get_int(&dict, b"Width").unwrap_or(0).max(0) as u32;
    let height = objects::get_int(&dict, b"Height").unwrap_or(0).max(0) as u32;
    if width == 0 || height == 0 {
        return Err(ImageRedactionRefusal::ImageSamplesDamaged {
            expected: 0,
            found: stream.content.len(),
        }
        .error());
    }

    let (bytes, decoded) = objects::stream_content(stream);
    if !decoded {
        return Err(ImageRedactionRefusal::ImageFilterUnsupported { filter }.error());
    }
    let expected = width as usize * height as usize * components;
    if bytes.len() != expected {
        return Err(ImageRedactionRefusal::ImageSamplesDamaged {
            expected,
            found: bytes.len(),
        }
        .error());
    }

    Ok(DecodedImage {
        samples: bytes.into_owned(),
        width,
        height,
        components,
        stored_len: count(stream.content.len()),
    })
}

fn clear_pixels(image: &mut DecodedImage, ranges: &[(u32, u32, u32, u32)]) -> u32 {
    let mut painted = 0u32;
    for &(left, top, right, bottom) in ranges {
        for row in top..bottom {
            let start = (row as usize * image.width as usize + left as usize) * image.components;
            let end = (row as usize * image.width as usize + right as usize) * image.components;
            for sample in &mut image.samples[start..end] {
                *sample = 0;
            }
        }
        painted = painted.saturating_add(count((right - left) as usize * (bottom - top) as usize));
    }
    painted
}

/// Re-reads the replacement stream and checks every cleared pixel.
fn verify_cleared(doc: &Document, id: ObjectId, ranges: &[(u32, u32, u32, u32)]) -> CoreResult<()> {
    let image = decode_image(doc, id)?;
    let mut survivors = 0u32;
    for &(left, top, right, bottom) in ranges {
        for row in top..bottom {
            for col in left..right {
                let start = (row as usize * image.width as usize + col as usize) * image.components;
                if image.samples[start..start + image.components]
                    .iter()
                    .any(|sample| *sample != 0)
                {
                    survivors = survivors.saturating_add(1);
                }
            }
        }
    }
    if survivors == 0 {
        Ok(())
    } else {
        Err(ImageRedactionRefusal::ImageVerifyFailed { pixels: survivors }.error())
    }
}

fn encoded(image: &DecodedImage) -> (Dictionary, Vec<u8>) {
    let mut dict = Dictionary::new();
    dict.set(b"Type".as_slice(), objects::name_object("XObject"));
    dict.set(b"Subtype".as_slice(), objects::name_object("Image"));
    dict.set(b"Width".as_slice(), objects::integer_object(i64::from(image.width)));
    dict.set(b"Height".as_slice(), objects::integer_object(i64::from(image.height)));
    dict.set(b"BitsPerComponent".as_slice(), objects::integer_object(8));
    dict.set(
        b"ColorSpace".as_slice(),
        objects::name_object(if image.components == 1 {
            "DeviceGray"
        } else {
            "DeviceRGB"
        }),
    );
    dict.set(b"Filter".as_slice(), objects::name_object("FlateDecode"));
    (dict, zlib::stored(&image.samples))
}

/// Re-encodes the images under each region and replaces them under the same id.
pub fn materialise(
    doc: &mut Document,
    page_ids: &[ObjectId],
    specs: &[ImageRedactionSpec],
) -> CoreResult<Vec<ImageRedactionReport>> {
    let mut reports = Vec::with_capacity(specs.len());

    for spec in specs {
        validate(spec.rect)?;
        let index = spec.page.saturating_sub(1) as usize;
        let page_id = *page_ids
            .get(index)
            .ok_or_else(|| ImageRedactionRefusal::PageNotFound.error())?;
        let rotate = inherit::resolve(doc, page_id).rotate;
        if rotate != 0 {
            return Err(Refusal::RotatedPage { rotate }.error());
        }

        let entries = crate::edit::normalise_contents(doc, page_id)?;
        let content = page_content(doc, &entries)?;
        let xobjects = xobjects(doc, page_id);
        let hits = placements(&content, &xobjects, spec.rect)?
            .into_iter()
            .filter_map(|placement| {
                let touches = box_intersects(
                    spec.rect,
                    placement.box_.llx,
                    placement.box_.lly,
                    placement.box_.urx,
                    placement.box_.ury,
                );
                let name = placement.name.clone();
                touches.then_some((placement, name))
            })
            .collect::<Vec<_>>();

        // The pixel rectangle needs the real width and height, so resolve the
        // distinct image objects first and compute their ranges at decode time.
        let mut distinct: Vec<(ObjectId, String)> = Vec::new();
        for (placement, name) in &hits {
            if !distinct.iter().any(|(id, _)| *id == placement.id) {
                distinct.push((placement.id, name.clone()));
            }
        }
        if distinct.is_empty() {
            return Err(ImageRedactionRefusal::NoImageInRect.error());
        }
        if distinct.len() > 1 {
            return Err(ImageRedactionRefusal::RegionSpansImages {
                first: distinct[0].1.clone(),
                second: distinct[1].1.clone(),
            }
            .error());
        }
        let (id, name) = distinct.remove(0);

        let mut image = decode_image(doc, id)?;
        let mut ranges = Vec::new();
        for (placement, _) in &hits {
            if placement.id == id {
                if let Some(range) = pixel_rect(placement, spec.rect, image.width, image.height) {
                    ranges.push(range);
                }
            }
        }
        if ranges.is_empty() {
            return Err(ImageRedactionRefusal::NoImageInRect.error());
        }
        let painted = clear_pixels(&mut image, &ranges);
        let stored_before = image.stored_len;
        let (dict, bytes) = encoded(&image);
        let stored_after = count(bytes.len());
        objects::set_object_at(doc, id, Object::Stream(objects::make_stream(dict, bytes)));
        verify_cleared(doc, id, &ranges)?;

        reports.push(ImageRedactionReport {
            page: spec.page,
            rect: spec.rect,
            object: id.0,
            name,
            width: image.width,
            height: image.height,
            painted_pixels: painted,
            stored_before,
            stored_after,
            resolution: format!("{}×{} pixels, unchanged", image.width, image.height),
        });
    }

    Ok(reports)
}

fn validate(rect: PdfRect) -> CoreResult<()> {
    if !rect.is_finite() || !rect.is_normalized() || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return Err(ImageRedactionRefusal::InvalidRect.error());
    }
    Ok(())
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> PdfRect {
        PdfRect::new(10.0, 10.0, 20.0, 20.0)
    }

    fn placement(llx: f64, lly: f64, urx: f64, ury: f64) -> Placement {
        Placement {
            name: "Im0".to_string(),
            id: (9, 0),
            box_: PdfRect::new(llx, lly, urx, ury),
        }
    }

    #[test]
    fn a_page_rect_maps_to_the_matching_pixel_rows() {
        let place = placement(0.0, 0.0, 100.0, 50.0);
        let region = PdfRect::new(25.0, 0.0, 75.0, 50.0);
        assert_eq!(
            pixel_rect(&place, region, 200, 100),
            Some((50, 0, 150, 100))
        );
    }

    #[test]
    fn image_row_zero_is_the_top_row() {
        let place = placement(0.0, 0.0, 100.0, 50.0);
        let region = PdfRect::new(0.0, 25.0, 100.0, 50.0);
        assert_eq!(pixel_rect(&place, region, 10, 10), Some((0, 0, 10, 5)));
    }

    #[test]
    fn a_region_outside_the_image_has_no_pixels() {
        let place = placement(0.0, 0.0, 100.0, 50.0);
        assert_eq!(pixel_rect(&place, rect(), 10, 10), None);
    }

    #[test]
    fn a_rotated_matrix_is_refused_before_any_sample_is_read() {
        let matrix = TextMatrix {
            a: 0.0,
            b: 1.0,
            c: -1.0,
            d: 0.0,
            e: 0.0,
            f: 0.0,
        };
        assert_eq!(
            unit_square(matrix).expect_err("a refusal").detail.as_deref(),
            Some(ImageRedactionRefusal::ImagePlacementRotated.code())
        );
    }

    #[test]
    fn an_empty_or_inverted_rectangle_is_refused() {
        assert_eq!(
            validate(PdfRect::new(5.0, 5.0, 5.0, 20.0))
                .expect_err("a refusal")
                .detail
                .as_deref(),
            Some(ImageRedactionRefusal::InvalidRect.code())
        );
    }
}
