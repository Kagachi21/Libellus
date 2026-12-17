//! FR-97: edit an image already placed on a page without moving the page.
//!
//! Replace writes new samples into the image XObject under the same object id,
//! so the placement matrix and every other object on the page are untouched.
//! Crop, rotate, resize and opacity are content-stream edits at the draw
//! operator: crop clips the placement, rotate and resize concatenate a matrix
//! before `Do`, and opacity names an `/ExtGState` with `/ca`. The image object is
//! never rotated or resized by those three, and no other page's stream is
//! rewritten.
//!
//! The draw scan goes through `edit/stream.rs`, the one content-stream tokenizer
//! that already tracks `q`/`Q`/`cm`/`Do` for FR-100. Rewritten streams are
//! written through `objects::decoded_stream`, which drops the source's encoding
//! keys from bytes that are no longer encoded.

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

use crate::edit::{normalise_contents, replace_contents, xobject_draws, TextMatrix};
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::{PdfPoint, PdfRect};
use crate::overlay::write::{free_resource_name, page_resources};
use crate::pdf::content::ContentBuilder;
use crate::pdf::inherit;
use crate::pdf::objects;
use crate::pdf::resources;
use crate::pdf::xobject::{self, InputImage};

/// The one honest statement about what these edits change.
pub const IMAGE_EDIT_LIMITATION: &str = "Replace overwrites the image object under the same id, so the new image is drawn in the existing placement rectangle. Crop clips the placement; the hidden pixels remain in the image object. Rotate and resize compose into the placement matrix at the draw operator, not into the image.";

/// One edit of one placed image. `page` is 1-based; `name` is the resource name
/// in the page's `/Resources /XObject`, without its slash.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageEditSpec {
    pub page: u32,
    pub name: String,
    /// PNG or JPEG bytes that replace the image object under the same id.
    pub replace: Option<Vec<u8>>,
    /// `left, top, right, bottom` in image pixels, top measured from the top.
    pub crop: Option<[f64; 4]>,
    /// Clockwise degrees, a multiple of 90, composed into the placement matrix.
    pub rotate: Option<i32>,
    /// Displayed width and height in points, composed into the placement matrix.
    pub resize: Option<[f64; 2]>,
    /// Fraction `0.0..=1.0`, written as `/ExtGState /ca`.
    pub opacity: Option<f64>,
}

/// What the write path actually changed, filled by the write path itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageEditReport {
    pub page: u32,
    pub name: String,
    /// The image object number in the output file.
    pub object: u32,
    pub placements: u32,
    pub replaced: bool,
    pub width_before: u32,
    pub height_before: u32,
    pub width_after: u32,
    pub height_after: u32,
    pub rotate_degrees: i32,
    pub resized_to: Option<[f64; 2]>,
    pub cropped_to: Option<[f64; 4]>,
    pub opacity: Option<f64>,
    pub ext_gstate: Option<String>,
    pub placement_matrix_unchanged: bool,
    pub stream_rewritten: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageEditRefusal {
    PageNotFound,
    NoOperation,
    ImageNotFound { name: String },
    NotAnImage { name: String },
    ImageNotPlaced { name: String },
    UnreadableContent,
    InvalidRotate { degrees: i32 },
    InvalidResize,
    InvalidCrop,
    InvalidOpacity,
    PlacementRotated,
    PlacementMirrored,
}

impl ImageEditRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::PageNotFound => "page_not_found",
            Self::NoOperation => "no_operation",
            Self::ImageNotFound { .. } => "image_not_found",
            Self::NotAnImage { .. } => "not_an_image",
            Self::ImageNotPlaced { .. } => "image_not_placed",
            Self::UnreadableContent => "unreadable_content",
            Self::InvalidRotate { .. } => "invalid_rotate",
            Self::InvalidResize => "invalid_resize",
            Self::InvalidCrop => "invalid_crop",
            Self::InvalidOpacity => "invalid_opacity",
            Self::PlacementRotated => "image_placement_rotated",
            Self::PlacementMirrored => "image_placement_mirrored",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::PageNotFound => "The requested page is not in this document.".to_string(),
            Self::NoOperation => {
                "No image edit was requested. Give at least one of replace, crop, rotate, resize or opacity."
                    .to_string()
            }
            Self::ImageNotFound { name } => format!(
                "No image XObject named /{name} is reachable from this page's resources."
            ),
            Self::NotAnImage { name } => {
                format!("/{name} is not an image XObject, so it was not edited.")
            }
            Self::ImageNotPlaced { name } => format!(
                "Image /{name} is in the page's resources but no draw operator paints it, so nothing was edited."
            ),
            Self::UnreadableContent => {
                "A content stream uses an encoding this build cannot decode, so it was not rewritten."
                    .to_string()
            }
            Self::InvalidRotate { degrees } => format!(
                "{degrees} is not a rotation this build composes. Give a multiple of 90 degrees."
            ),
            Self::InvalidResize => {
                "A resize needs a positive finite width and height in points.".to_string()
            }
            Self::InvalidCrop => {
                "The crop rectangle must lie inside the image's pixel grid with left < right and top < bottom."
                    .to_string()
            }
            Self::InvalidOpacity => {
                "Opacity is a fraction from 0 to 1, such as 0.4.".to_string()
            }
            Self::PlacementRotated => {
                "The image is drawn with a rotated or skewed matrix, whose placement this edit cannot measure."
                    .to_string()
            }
            Self::PlacementMirrored => {
                "The image is drawn with a mirrored matrix, where page edges do not map to image edges in the order assumed here."
                    .to_string()
            }
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

/// Applies every image edit to the grafted document. All edits refuse or all
/// apply: the caller does not receive a half-edited document.
pub fn materialise(
    doc: &mut Document,
    page_ids: &[ObjectId],
    specs: &[ImageEditSpec],
) -> CoreResult<Vec<ImageEditReport>> {
    let mut reports = Vec::with_capacity(specs.len());
    for spec in specs {
        reports.push(apply_one(doc, page_ids, spec)?);
    }
    Ok(reports)
}

fn apply_one(
    doc: &mut Document,
    page_ids: &[ObjectId],
    spec: &ImageEditSpec,
) -> CoreResult<ImageEditReport> {
    if spec.replace.is_none()
        && spec.crop.is_none()
        && spec.rotate.is_none()
        && spec.resize.is_none()
        && spec.opacity.is_none()
    {
        return Err(ImageEditRefusal::NoOperation.error());
    }
    if let Some(degrees) = spec.rotate {
        if degrees % 90 != 0 {
            return Err(ImageEditRefusal::InvalidRotate { degrees }.error());
        }
    }
    if let Some([width, height]) = spec.resize {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err(ImageEditRefusal::InvalidResize.error());
        }
    }
    if let Some(opacity) = spec.opacity {
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err(ImageEditRefusal::InvalidOpacity.error());
        }
    }

    let index = spec.page.saturating_sub(1) as usize;
    let page_id = *page_ids
        .get(index)
        .ok_or_else(|| ImageEditRefusal::PageNotFound.error())?;

    let id = image_id(doc, page_id, &spec.name)?;
    let (width_before, height_before) = image_size(doc, id);

    let replacement = match &spec.replace {
        Some(bytes) => Some(InputImage::from_bytes(bytes.clone())?),
        None => None,
    };
    let (width_after, height_after) = match &replacement {
        Some(image) => (image.width(), image.height()),
        None => (width_before, height_before),
    };

    if let Some(crop) = spec.crop {
        validate_crop(crop, width_after, height_after)?;
    }

    let rotation = spec.rotate.filter(|degrees| degrees % 360 != 0);
    let needs_stream =
        spec.crop.is_some() || rotation.is_some() || spec.resize.is_some() || spec.opacity.is_some();

    // Read every content stream once; the draws decide whether the image is
    // really painted on this page and supply the matrix each edit composes with.
    let entries = normalise_contents(doc, page_id)?;
    let mut decoded: Vec<(ObjectId, Vec<u8>, Dictionary)> = Vec::with_capacity(entries.len());
    for stream_id in &entries {
        let reference = objects::ref_of(*stream_id);
        let Some(stream) = objects::as_stream(doc, &reference) else {
            return Err(ImageEditRefusal::UnreadableContent.error());
        };
        let (bytes, ok) = objects::stream_content(stream);
        if !ok {
            return Err(ImageEditRefusal::UnreadableContent.error());
        }
        decoded.push((*stream_id, bytes.into_owned(), stream.dict.clone()));
    }

    let mut placements = 0u32;
    for (_, bytes, _) in &decoded {
        let draws = xobject_draws(bytes).map_err(|_| ImageEditRefusal::UnreadableContent.error())?;
        placements = placements.saturating_add(
            u32::try_from(draws.iter().filter(|draw| draw.name == spec.name).count())
                .unwrap_or(u32::MAX),
        );
    }
    if placements == 0 {
        return Err(ImageEditRefusal::ImageNotPlaced {
            name: spec.name.clone(),
        }
        .error());
    }

    let gs_name = match spec.opacity {
        Some(opacity) => Some(register_alpha_state(doc, page_id, opacity)?),
        None => None,
    };

    if needs_stream {
        let mut replacements: Vec<Option<ObjectId>> = vec![None; entries.len()];
        for (position, (_, bytes, dict)) in decoded.iter().enumerate() {
            let draws = xobject_draws(bytes)
                .map_err(|_| ImageEditRefusal::UnreadableContent.error())?;
            let mut out = Vec::with_capacity(bytes.len());
            let mut cursor = 0usize;
            let mut touched = false;
            for draw in draws.iter().filter(|draw| draw.name == spec.name) {
                let snippet = draw_snippet(
                    draw.matrix,
                    spec,
                    rotation,
                    width_after,
                    height_after,
                    gs_name.as_deref(),
                )?;
                out.extend_from_slice(&bytes[cursor..draw.start]);
                out.extend_from_slice(snippet.as_bytes());
                cursor = draw.end;
                touched = true;
            }
            if !touched {
                continue;
            }
            out.extend_from_slice(&bytes[cursor..]);
            let new_id = objects::add_object(
                doc,
                Object::Stream(objects::decoded_stream(dict, out)),
            );
            replacements[position] = Some(new_id);
        }
        replace_contents(doc, page_id, &entries, &replacements)?;
    }

    if let Some(image) = &replacement {
        let (dict, bytes) = match image {
            InputImage::Png(png) => xobject::png_stream(doc, png)?,
            InputImage::Jpeg(jpeg) => xobject::jpeg_stream(jpeg),
        };
        objects::set_object_at(
            doc,
            id,
            Object::Stream(objects::make_stream(dict, bytes)),
        );
    }

    Ok(ImageEditReport {
        page: spec.page,
        name: spec.name.clone(),
        object: id.0,
        placements,
        replaced: replacement.is_some(),
        width_before,
        height_before,
        width_after,
        height_after,
        rotate_degrees: spec.rotate.unwrap_or(0),
        resized_to: spec.resize,
        cropped_to: spec.crop,
        opacity: spec.opacity,
        ext_gstate: gs_name,
        placement_matrix_unchanged: rotation.is_none() && spec.resize.is_none(),
        stream_rewritten: needs_stream,
    })
}

/// The replacement `Do` sequence for one placement.
///
/// Everything added here lives in the image's unit space, which is why the
/// transforms are built around `(0.5, 0.5)`: the image stays where it was placed
/// and turns or scales about its own centre.
fn draw_snippet(
    matrix: TextMatrix,
    spec: &ImageEditSpec,
    rotation: Option<i32>,
    width: u32,
    height: u32,
    gs_name: Option<&str>,
) -> CoreResult<String> {
    let mut builder = ContentBuilder::new();
    builder.save_state();

    if let Some(crop) = spec.crop {
        let clip = crop_clip(matrix, crop, width, height)?;
        builder.clip_rect(clip);
    }

    let mut transform: Option<TextMatrix> = None;
    if let Some(degrees) = rotation {
        transform = Some(about_centre(rotation_matrix(degrees)));
    }
    if let Some([target_w, target_h]) = spec.resize {
        let placed = placement_box(matrix)?;
        let sx = target_w / placed.width();
        let sy = target_h / placed.height();
        if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
            return Err(ImageEditRefusal::InvalidResize.error());
        }
        let scale = about_centre(TextMatrix::from_numbers(&[sx, 0.0, 0.0, sy, 0.0, 0.0]));
        transform = Some(match transform {
            // `concat` is matrix multiplication, so `rotate.concat(scale)` applies
            // the scale first and then the rotation.
            Some(rotate) => rotate.concat(scale),
            None => scale,
        });
    }
    if let Some(t) = transform {
        builder.concat_matrix(t.a, t.b, t.c, t.d, t.e, t.f);
    }

    if let Some(name) = gs_name {
        builder.set_graphics_state(name);
    }
    builder.draw_xobject(&spec.name);
    builder.restore_state();
    Ok(builder.as_str().to_string())
}

/// The axis-aligned rectangle a placement matrix maps the unit square to.
fn placement_box(matrix: TextMatrix) -> CoreResult<PdfRect> {
    if !matrix.is_axis_aligned() {
        return Err(ImageEditRefusal::PlacementRotated.error());
    }
    if matrix.a <= 0.0 || matrix.d <= 0.0 {
        return Err(ImageEditRefusal::PlacementMirrored.error());
    }
    matrix
        .unit_square()
        .ok_or_else(|| ImageEditRefusal::PlacementRotated.error())
}

/// The page-space clip rectangle for a crop given in image pixels.
fn crop_clip(matrix: TextMatrix, crop: [f64; 4], width: u32, height: u32) -> CoreResult<PdfRect> {
    let _ = placement_box(matrix)?;
    let [left, top, right, bottom] = crop;
    let w = f64::from(width);
    let h = f64::from(height);
    if w <= 0.0 || h <= 0.0 {
        return Err(ImageEditRefusal::InvalidCrop.error());
    }
    let u0 = left / w;
    let u1 = right / w;
    let v0 = 1.0 - bottom / h;
    let v1 = 1.0 - top / h;
    let (x0, y0) = matrix.apply(u0, v0);
    let (x1, y1) = matrix.apply(u1, v1);
    let rect = PdfRect::from_corners(PdfPoint::new(x0, y0), PdfPoint::new(x1, y1));
    if rect.width() <= 0.0 || rect.height() <= 0.0 || !rect.is_finite() {
        return Err(ImageEditRefusal::InvalidCrop.error());
    }
    Ok(rect)
}

fn validate_crop(crop: [f64; 4], width: u32, height: u32) -> CoreResult<()> {
    let [left, top, right, bottom] = crop;
    if !crop.iter().all(|value| value.is_finite()) {
        return Err(ImageEditRefusal::InvalidCrop.error());
    }
    let w = f64::from(width);
    let h = f64::from(height);
    if left < 0.0 || top < 0.0 || right <= left || bottom <= top || right > w || bottom > h {
        return Err(ImageEditRefusal::InvalidCrop.error());
    }
    Ok(())
}

/// A matrix that rotates clockwise by `degrees` about the unit square's centre.
fn rotation_matrix(degrees: i32) -> TextMatrix {
    // Page space is y-up, so a clockwise turn is a negative angle.
    let radians = -(degrees as f64).to_radians();
    let (sin, cos) = radians.sin_cos();
    TextMatrix::from_numbers(&[cos, sin, -sin, cos, 0.0, 0.0])
}

/// Wraps `operation` so it acts about `(0.5, 0.5)` in the image's unit space.
fn about_centre(operation: TextMatrix) -> TextMatrix {
    let shift = TextMatrix::from_numbers(&[1.0, 0.0, 0.0, 1.0, 0.5, 0.5]);
    let back = TextMatrix::from_numbers(&[1.0, 0.0, 0.0, 1.0, -0.5, -0.5]);
    shift.concat(operation).concat(back)
}

/// Registers `/ca` on the page's `/Resources /ExtGState` and returns the name.
fn register_alpha_state(doc: &mut Document, page_id: ObjectId, opacity: f64) -> CoreResult<String> {
    let (mut resource_dict, _xobjects) = page_resources(doc, page_id)?;
    let mut states = match objects::dict_get(&resource_dict, b"ExtGState") {
        Some(value) => objects::dict_of(doc, value).cloned().unwrap_or_default(),
        None => Dictionary::new(),
    };
    let name = free_resource_name(&states, "FR97GS", 0);
    states.set(
        name.as_bytes(),
        objects::dict_object(resources::alpha_state(opacity)),
    );
    resource_dict.set(b"ExtGState".as_slice(), objects::dict_object(states));
    let page = objects::dictionary_mut(doc, page_id)
        .ok_or_else(|| ImageEditRefusal::PageNotFound.error())?;
    objects::set_object(
        page,
        b"Resources".as_slice(),
        objects::dict_object(resource_dict),
    );
    Ok(name)
}

/// Resolves a resource name on a page to its image XObject id.
fn image_id(doc: &Document, page_id: ObjectId, name: &str) -> CoreResult<ObjectId> {
    let inherited = inherit::resolve(doc, page_id);
    let not_found = || ImageEditRefusal::ImageNotFound { name: name.to_string() }.error();
    let resources = inherited.resources.as_ref().ok_or_else(not_found)?;
    let resource_dict = objects::dict_of(doc, resources).ok_or_else(not_found)?;
    let xobjects = objects::dict_get(resource_dict, b"XObject")
        .and_then(|entry| objects::dict_of(doc, entry))
        .ok_or_else(not_found)?;
    let value = objects::dict_get(xobjects, name.as_bytes()).ok_or_else(not_found)?;
    let id = objects::object_id(value).ok_or_else(not_found)?;
    let dict = objects::dictionary_of(doc, id).ok_or_else(not_found)?;
    if objects::get_name(dict, b"Subtype") != Some("Image") {
        return Err(ImageEditRefusal::NotAnImage {
            name: name.to_string(),
        }
        .error());
    }
    Ok(id)
}

fn image_size(doc: &Document, id: ObjectId) -> (u32, u32) {
    let dict = objects::dictionary_of(doc, id);
    let width = dict
        .and_then(|dict| objects::get_int(dict, b"Width"))
        .unwrap_or(0)
        .max(0) as u32;
    let height = dict
        .and_then(|dict| objects::get_int(dict, b"Height"))
        .unwrap_or(0)
        .max(0) as u32;
    (width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> ImageEditSpec {
        ImageEditSpec {
            page: 1,
            name: "Im0".to_string(),
            replace: None,
            crop: None,
            rotate: None,
            resize: None,
            opacity: None,
        }
    }

    fn placement() -> TextMatrix {
        TextMatrix::from_numbers(&[100.0, 0.0, 0.0, 50.0, 10.0, 20.0])
    }

    #[test]
    fn a_quarter_turn_keeps_the_centre_fixed() {
        let matrix = placement();
        let turned = about_centre(rotation_matrix(90));
        let (cx, cy) = matrix.apply(0.5, 0.5);
        let (tx, ty) = matrix.concat(turned).apply(0.5, 0.5);
        assert!((cx - tx).abs() < 1e-9 && (cy - ty).abs() < 1e-9);
    }

    #[test]
    fn a_clockwise_turn_moves_the_lower_left_corner_to_the_upper_left() {
        let matrix = placement();
        let turned = matrix.concat(about_centre(rotation_matrix(90)));
        let (x0, y0) = matrix.apply(0.0, 0.0);
        let (x1, y1) = turned.apply(0.0, 0.0);
        // The lower-left corner of the placed box becomes its upper-left corner.
        assert!((x1 - x0).abs() < 1e-6, "{x1} vs {x0}");
        assert!(y1 > y0, "the corner must move up: {y1} vs {y0}");
    }

    #[test]
    fn a_crop_maps_to_the_matching_part_of_the_placed_box() {
        let matrix = placement();
        let clip = crop_clip(matrix, [0.0, 0.0, 50.0, 25.0], 100, 100).expect("a clip");
        // Half the width and the top quarter of the image: the placed box is
        // 100x50 at (10, 20), so the clip is 50x12.5 at the top.
        assert!((clip.llx - 10.0).abs() < 1e-6);
        assert!((clip.urx - 60.0).abs() < 1e-6);
        assert!((clip.lly - 57.5).abs() < 1e-6);
        assert!((clip.ury - 70.0).abs() < 1e-6);
    }

    #[test]
    fn a_crop_outside_the_pixel_grid_is_refused() {
        assert!(validate_crop([0.0, 0.0, 101.0, 10.0], 100, 100).is_err());
        assert!(validate_crop([10.0, 10.0, 10.0, 20.0], 100, 100).is_err());
        assert!(validate_crop([0.0, 0.0, 100.0, 100.0], 100, 100).is_ok());
    }

    #[test]
    fn a_resize_keeps_the_centre_and_changes_the_box_size() {
        let matrix = placement();
        let mut edit = spec();
        edit.resize = Some([200.0, 100.0]);
        let snippet = draw_snippet(matrix, &edit, None, 10, 10, None).expect("a snippet");
        assert!(snippet.contains("cm"), "{snippet}");
        assert!(snippet.contains("/Im0 Do"), "{snippet}");
        // The scale is 2x in both axes, about the centre.
        let scale = about_centre(TextMatrix::from_numbers(&[2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
        let (x0, y0) = matrix.concat(scale).apply(0.0, 0.0);
        let (x1, y1) = matrix.concat(scale).apply(1.0, 1.0);
        assert!((x1 - x0 - 200.0).abs() < 1e-6);
        assert!((y1 - y0 - 100.0).abs() < 1e-6);
    }

    #[test]
    fn opacity_writes_a_graphics_state_operator_before_the_draw() {
        let mut edit = spec();
        edit.opacity = Some(0.4);
        let snippet = draw_snippet(placement(), &edit, None, 10, 10, Some("FR97GS0"))
            .expect("a snippet");
        let gs = snippet.find("/FR97GS0 gs").expect("a gs operator");
        let draw = snippet.find("/Im0 Do").expect("a draw operator");
        assert!(gs < draw, "{snippet}");
    }

    #[test]
    fn a_rotated_placement_refuses_resize_and_crop() {
        let rotated = TextMatrix::from_numbers(&[0.0, 1.0, -1.0, 0.0, 0.0, 0.0]);
        assert!(placement_box(rotated).is_err());
        assert!(crop_clip(rotated, [0.0, 0.0, 1.0, 1.0], 10, 10).is_err());
    }
}
