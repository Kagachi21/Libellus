//! FR-98: hand a page region to an external image editor and place it back.
//!
//! Export rasterises the page through the renderer seam, crops the region the
//! caller named, and pairs the PNG with a JSON sidecar recording the page, the
//! rectangle in page space, the DPI, the page's size and rotation at export
//! time, and the pixel size the rectangle produced. Placement refuses a
//! sidecar whose page has since changed size or rotation, and refuses an
//! edited file whose pixel size differs from the sidecar's: scaling it to fit
//! would change what the user edited without saying so.
//!
//! The rectangle is in page space, the same coordinates `/CropBox` uses. Export
//! maps it to display space through [`PageTransform`], the one implementation
//! of that mapping, because the renderer's raster is in display orientation.
//! Placement draws the image directly in page space with the rectangle's own
//! origin, so a page whose crop box has a non-zero origin still receives the
//! image where the sidecar says.

use lopdf::{Document, ObjectId};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::{PageTransform, PdfPoint, PdfRect, Rotation};
use crate::overlay::write::{free_resource_name, page_resources};
use crate::pdf::append::append_to_page;
use crate::pdf::content::ContentBuilder;
use crate::pdf::inherit;
use crate::pdf::objects::{dict_object, dictionary_mut, ref_of, set_object};
use crate::pdf::xobject::{jpeg_object, png_object, InputImage};
use crate::traits::RasterImage;

/// The sidecar format this build writes and reads.
pub const HANDOFF_SCHEMA_VERSION: u32 = 1;
pub const HANDOFF_MIN_DPI: u16 = 72;
pub const HANDOFF_MAX_DPI: u16 = 600;

/// The one honest statement about what a round trip changes.
pub const HANDOFF_LIMITATION: &str = "The region is rasterised at the stated DPI and placed back as one image over the rectangle. The page's own content underneath is not removed, and text in the edited image is pixels, not text. A sidecar whose page size, rotation, rectangle or pixel size no longer matches is refused rather than scaled.";

/// What the sidecar records. One copy of each fact the round trip depends on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffSidecar {
    pub schema_version: u32,
    /// 1-based page number.
    pub page: u32,
    /// `llx,lly,urx,ury` in page space, points.
    pub rect: [f64; 4],
    pub dpi: u16,
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    /// The page's rotation at export time, in degrees.
    pub rotation: u16,
    pub pixel_width: u32,
    pub pixel_height: u32,
}

/// The cropped raster and the sidecar that describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct HandoffExport {
    pub image: RasterImage,
    pub sidecar: HandoffSidecar,
}

/// An edited file and the sidecar it is placed back against.
#[derive(Debug, Clone, PartialEq)]
pub struct HandoffPlacement {
    pub sidecar: HandoffSidecar,
    pub image: InputImage,
}

/// What one placement did to the output page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffReport {
    pub page: u32,
    pub rect: [f64; 4],
    pub dpi: u16,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub image_object: u32,
    pub resource_name: String,
    pub format: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HandoffRefusal {
    InvalidDpi { dpi: u16 },
    InvalidRect,
    RectOutsidePage,
    InvalidSidecar { reason: String },
    UnsupportedSchema { version: u32 },
    PageNotFound { page: u32 },
    PageChanged { page: u32 },
    PixelMismatch { expected: (u32, u32), actual: (u32, u32) },
    RasterTooSmall,
    RasterInconsistent,
}

impl HandoffRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidDpi { .. } => "invalid_dpi",
            Self::InvalidRect => "invalid_rect",
            Self::RectOutsidePage => "rect_outside_page",
            Self::InvalidSidecar { .. } => "invalid_sidecar",
            Self::UnsupportedSchema { .. } => "unsupported_schema",
            Self::PageNotFound { .. } => "page_not_found",
            Self::PageChanged { .. } => "page_changed",
            Self::PixelMismatch { .. } => "pixel_mismatch",
            Self::RasterTooSmall => "raster_too_small",
            Self::RasterInconsistent => "raster_inconsistent",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::InvalidDpi { dpi } => format!(
                "DPI {dpi} is outside the range this handoff writes, {HANDOFF_MIN_DPI} to {HANDOFF_MAX_DPI}."
            ),
            Self::InvalidRect => {
                "The handoff rectangle must be finite, normalised and have positive width and height."
                    .to_string()
            }
            Self::RectOutsidePage => {
                "The handoff rectangle is not inside the page's box.".to_string()
            }
            Self::InvalidSidecar { reason } => {
                format!("The handoff sidecar is not valid: {reason}")
            }
            Self::UnsupportedSchema { version } => format!(
                "The sidecar declares schema {version}, and this build reads schema {HANDOFF_SCHEMA_VERSION}."
            ),
            Self::PageNotFound { page } => {
                format!("The sidecar names page {page}, which is not in this document.")
            }
            Self::PageChanged { page } => format!(
                "Page {page} has changed size or rotation since the sidecar was written, so the rectangle no longer matches the page."
            ),
            Self::PixelMismatch { expected, actual } => format!(
                "The image is {}x{} pixel(s) and the sidecar expects {}x{}. It is refused rather than scaled.",
                actual.0, actual.1, expected.0, expected.1
            ),
            Self::RasterTooSmall => {
                "The rendered page is smaller than the handoff region in pixels.".to_string()
            }
            Self::RasterInconsistent => {
                "The rendered page's pixel buffer does not match its dimensions.".to_string()
            }
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

/// The region's size in display space, points. A quarter turn swaps the axes.
pub fn display_extent(rect: PdfRect, rotation: Rotation) -> (f64, f64) {
    if rotation.swaps_axes() {
        (rect.height(), rect.width())
    } else {
        (rect.width(), rect.height())
    }
}

/// The pixel size a rectangle produces at `dpi`. This is the one formula:
/// export crops to it and placement checks the returned file against it.
pub fn expected_pixels(rect: PdfRect, rotation: Rotation, dpi: u16) -> CoreResult<(u32, u32)> {
    let (width_pt, height_pt) = display_extent(rect, rotation);
    let scale = f64::from(dpi) / 72.0;
    let width = (width_pt * scale).round();
    let height = (height_pt * scale).round();
    if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        return Err(HandoffRefusal::InvalidRect.error());
    }
    if width > f64::from(u32::MAX) || height > f64::from(u32::MAX) {
        return Err(CoreError::new(ErrorCode::TooLarge)
            .with_message("The handoff region is too large in pixels.")
            .with_detail(format!("width={width} height={height}")));
    }
    Ok((width as u32, height as u32))
}

/// Crops the rendered page to `rect` and builds its sidecar.
///
/// `page_box` is the page's box in page space (crop box, or media box when no
/// crop box is declared). `raster` is the whole page as the renderer drew it,
/// display-oriented with the page's rotation already folded in.
pub fn export(
    page: u32,
    rect: PdfRect,
    dpi: u16,
    page_box: PdfRect,
    rotation: Rotation,
    raster: &RasterImage,
) -> CoreResult<HandoffExport> {
    if dpi < HANDOFF_MIN_DPI || dpi > HANDOFF_MAX_DPI {
        return Err(HandoffRefusal::InvalidDpi { dpi }.error());
    }
    if !rect.is_finite()
        || !rect.is_normalized()
        || rect.width() <= 0.0
        || rect.height() <= 0.0
    {
        return Err(HandoffRefusal::InvalidRect.error());
    }
    if page <= 0 || !page_box.is_finite() || page_box.width() <= 0.0 || page_box.height() <= 0.0 {
        return Err(HandoffRefusal::InvalidRect.error());
    }
    if !page_box.contains_rect(&rect) {
        return Err(HandoffRefusal::RectOutsidePage.error());
    }
    if !raster.is_consistent() || raster.width == 0 || raster.height == 0 {
        return Err(HandoffRefusal::RasterInconsistent.error());
    }

    let (pixel_width, pixel_height) = expected_pixels(rect, rotation, dpi)?;
    let transform = PageTransform::new(rotation, page_box.width(), page_box.height());
    let local = PdfPoint::new(rect.llx - page_box.llx, rect.lly - page_box.lly);
    let far = PdfPoint::new(rect.urx - page_box.llx, rect.ury - page_box.lly);
    let (u_a, v_a) = transform.to_display(local);
    let (u_b, v_b) = transform.to_display(far);
    let (u0, u1) = (u_a.min(u_b), u_a.max(u_b));
    let (v0, v1) = (v_a.min(v_b), v_a.max(v_b));

    let scale = f64::from(dpi) / 72.0;
    let mut x0 = (u0 * scale).floor().max(0.0) as i64;
    let mut y0 = (v0 * scale).floor().max(0.0) as i64;
    let _ = (u1, v1);
    if x0 + i64::from(pixel_width) > i64::from(raster.width) {
        x0 = i64::from(raster.width) - i64::from(pixel_width);
    }
    if y0 + i64::from(pixel_height) > i64::from(raster.height) {
        y0 = i64::from(raster.height) - i64::from(pixel_height);
    }
    if x0 < 0 || y0 < 0 {
        return Err(HandoffRefusal::RasterTooSmall.error());
    }

    let (x0, y0) = (x0 as u32, y0 as u32);
    let row_bytes = (pixel_width as usize).saturating_mul(4);
    let mut pixels = Vec::with_capacity(row_bytes.saturating_mul(pixel_height as usize));
    for row in 0..pixel_height {
        let start = ((y0 + row) as usize)
            .saturating_mul(raster.width as usize)
            .saturating_add(x0 as usize)
            .saturating_mul(4);
        let end = start.saturating_add(row_bytes);
        match raster.pixels.get(start..end) {
            Some(slice) => pixels.extend_from_slice(slice),
            None => return Err(HandoffRefusal::RasterTooSmall.error()),
        }
    }

    let sidecar = HandoffSidecar {
        schema_version: HANDOFF_SCHEMA_VERSION,
        page,
        rect: [rect.llx, rect.lly, rect.urx, rect.ury],
        dpi,
        page_width_pt: page_box.width(),
        page_height_pt: page_box.height(),
        rotation: rotation.degrees(),
        pixel_width,
        pixel_height,
    };

    Ok(HandoffExport {
        image: RasterImage::new(pixel_width, pixel_height, pixels),
        sidecar,
    })
}

/// Serialises a sidecar as pretty JSON, the bytes written beside the PNG.
pub fn sidecar_json(sidecar: &HandoffSidecar) -> CoreResult<String> {
    serde_json::to_string_pretty(sidecar).map_err(|error| {
        CoreError::new(ErrorCode::Internal)
            .with_message("The handoff sidecar could not be serialised.")
            .with_detail(error.to_string())
    })
}

/// Reads a sidecar and checks the parts that do not need the page.
pub fn parse_sidecar(text: &str) -> CoreResult<HandoffSidecar> {
    let sidecar: HandoffSidecar = serde_json::from_str(text).map_err(|error| {
        HandoffRefusal::InvalidSidecar {
            reason: error.to_string(),
        }
        .error()
    })?;
    validate_sidecar(&sidecar)?;
    Ok(sidecar)
}

fn validate_sidecar(sidecar: &HandoffSidecar) -> CoreResult<()> {
    if sidecar.schema_version != HANDOFF_SCHEMA_VERSION {
        return Err(HandoffRefusal::UnsupportedSchema {
            version: sidecar.schema_version,
        }
        .error());
    }
    if sidecar.dpi < HANDOFF_MIN_DPI || sidecar.dpi > HANDOFF_MAX_DPI {
        return Err(HandoffRefusal::InvalidDpi { dpi: sidecar.dpi }.error());
    }
    let rect = sidecar_rect(sidecar);
    if !rect.is_finite() || !rect.is_normalized() || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return Err(HandoffRefusal::InvalidRect.error());
    }
    if !sidecar.page_width_pt.is_finite()
        || !sidecar.page_height_pt.is_finite()
        || sidecar.page_width_pt <= 0.0
        || sidecar.page_height_pt <= 0.0
    {
        return Err(HandoffRefusal::InvalidSidecar {
            reason: "the page size is not positive and finite".to_string(),
        }
        .error());
    }
    if sidecar.pixel_width == 0 || sidecar.pixel_height == 0 {
        return Err(HandoffRefusal::InvalidSidecar {
            reason: "the pixel size is zero".to_string(),
        }
        .error());
    }
    Ok(())
}

fn sidecar_rect(sidecar: &HandoffSidecar) -> PdfRect {
    PdfRect::new(
        sidecar.rect[0],
        sidecar.rect[1],
        sidecar.rect[2],
        sidecar.rect[3],
    )
}

/// Places every edited region back on its page, in list order.
///
/// Refuses the whole batch if any placement's sidecar or image disagrees with
/// the page or with the sidecar's own pixel size; nothing half-placed is
/// returned.
pub fn materialise(
    doc: &mut Document,
    page_ids: &[ObjectId],
    placements: &[HandoffPlacement],
) -> CoreResult<Vec<HandoffReport>> {
    let mut reports = Vec::with_capacity(placements.len());
    for placement in placements {
        reports.push(apply_one(doc, page_ids, placement)?);
    }
    Ok(reports)
}

fn apply_one(
    doc: &mut Document,
    page_ids: &[ObjectId],
    placement: &HandoffPlacement,
) -> CoreResult<HandoffReport> {
    let sidecar = &placement.sidecar;
    validate_sidecar(sidecar)?;
    let rect = sidecar_rect(sidecar);
    let rotation = Rotation::from_degrees(i32::from(sidecar.rotation));

    let index = sidecar.page.checked_sub(1).ok_or_else(|| {
        HandoffRefusal::PageNotFound { page: sidecar.page }.error()
    })? as usize;
    let page_id = *page_ids
        .get(index)
        .ok_or_else(|| HandoffRefusal::PageNotFound { page: sidecar.page }.error())?;

    let inherited = inherit::resolve(doc, page_id);
    let page_box = inherited.crop_box.or(inherited.media_box).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("A page has no box, so a handoff image could not be placed.")
            .with_detail(format!("page {}", sidecar.page))
    })?;
    let rotation_now = Rotation::from_degrees(inherited.rotate);
    if (page_box.width() - sidecar.page_width_pt).abs() > 0.01
        || (page_box.height() - sidecar.page_height_pt).abs() > 0.01
        || rotation_now.degrees() != sidecar.rotation
    {
        return Err(HandoffRefusal::PageChanged { page: sidecar.page }.error());
    }
    if !page_box.contains_rect(&rect) {
        return Err(HandoffRefusal::RectOutsidePage.error());
    }

    let expected = expected_pixels(rect, rotation, sidecar.dpi)?;
    if (sidecar.pixel_width, sidecar.pixel_height) != expected {
        return Err(HandoffRefusal::PixelMismatch {
            expected,
            actual: (sidecar.pixel_width, sidecar.pixel_height),
        }
        .error());
    }
    let actual = (placement.image.width(), placement.image.height());
    if actual != expected {
        return Err(HandoffRefusal::PixelMismatch { expected, actual }.error());
    }

    let image_id = match &placement.image {
        InputImage::Png(image) => png_object(doc, image)?,
        InputImage::Jpeg(image) => jpeg_object(doc, image)?,
    };

    let (mut resources, mut page_xobjects) = page_resources(doc, page_id)?;
    let name = free_resource_name(&page_xobjects, "LibellusHandoff", 0);
    page_xobjects.set(name.as_bytes(), ref_of(image_id));
    resources.set(b"XObject".as_slice(), dict_object(page_xobjects));
    let page = dictionary_mut(doc, page_id).ok_or_else(no_page)?;
    set_object(page, b"Resources".as_slice(), dict_object(resources));

    let mut content = ContentBuilder::new();
    content.save_state();
    content.translate(rect.llx, rect.lly);
    content.scale(rect.width(), rect.height());
    content.draw_xobject(&name);
    content.restore_state();
    append_to_page(doc, page_id, content.as_str().as_bytes())?;

    Ok(HandoffReport {
        page: sidecar.page,
        rect: sidecar.rect,
        dpi: sidecar.dpi,
        pixel_width: sidecar.pixel_width,
        pixel_height: sidecar.pixel_height,
        image_object: image_id.0,
        resource_name: name,
        format: placement.image.format().to_string(),
    })
}

fn no_page() -> CoreError {
    CoreError::new(ErrorCode::Internal)
        .with_message("A page that was about to receive a handoff image is no longer in the document.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::objects::{dict_get, dictionary_of, get_name, object_at, stream_content};
    use crate::pdf::xobject::JpegImage;

    fn page_box() -> PdfRect {
        PdfRect::new(0.0, 0.0, 200.0, 100.0)
    }

    fn raster(width: u32, height: u32) -> RasterImage {
        RasterImage::new(width, height, vec![128; (width * height * 4) as usize])
    }

    fn jpeg_pixels(width: u16, height: u16) -> InputImage {
        // Minimal JPEG header naming the dimensions the placement checks.
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 8];
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&[3, 1]);
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        InputImage::Jpeg(JpegImage::from_bytes(bytes).expect("jpeg"))
    }

    fn page_document(box_: PdfRect) -> (Document, ObjectId) {
        let mut doc = Document::new();
        let mut page = lopdf::Dictionary::new();
        page.set(
            b"MediaBox".as_slice(),
            crate::pdf::objects::array_object(vec![
                crate::pdf::objects::real_object(box_.llx),
                crate::pdf::objects::real_object(box_.lly),
                crate::pdf::objects::real_object(box_.urx),
                crate::pdf::objects::real_object(box_.ury),
            ]),
        );
        let id = crate::pdf::objects::add_object(&mut doc, lopdf::Object::Dictionary(page));
        (doc, id)
    }

    fn sidecar_for(rect: [f64; 4], pixels: (u32, u32)) -> HandoffSidecar {
        HandoffSidecar {
            schema_version: HANDOFF_SCHEMA_VERSION,
            page: 1,
            rect,
            dpi: 72,
            page_width_pt: 200.0,
            page_height_pt: 100.0,
            rotation: 0,
            pixel_width: pixels.0,
            pixel_height: pixels.1,
        }
    }

    #[test]
    fn export_crops_the_rect_at_the_stated_dpi_and_names_it_in_the_sidecar() {
        let rect = PdfRect::new(10.0, 20.0, 60.0, 70.0);
        let out = export(2, rect, 144, page_box(), Rotation::R0, &raster(400, 200))
            .expect("exported");
        assert_eq!(out.sidecar.page, 2);
        assert_eq!(out.sidecar.rect, [10.0, 20.0, 60.0, 70.0]);
        assert_eq!(out.sidecar.dpi, 144);
        assert_eq!(out.sidecar.pixel_width, 100);
        assert_eq!(out.sidecar.pixel_height, 100);
        assert_eq!(out.image.width, 100);
        assert_eq!(out.image.height, 100);
        assert!(out.image.is_consistent());
    }

    #[test]
    fn export_refuses_a_rect_outside_the_page_and_a_dpi_outside_the_range() {
        let outside = PdfRect::new(150.0, 20.0, 250.0, 70.0);
        assert!(export(1, outside, 144, page_box(), Rotation::R0, &raster(400, 200)).is_err());
        let rect = PdfRect::new(10.0, 20.0, 60.0, 70.0);
        assert!(export(1, rect, 10, page_box(), Rotation::R0, &raster(400, 200)).is_err());
        assert!(export(1, rect, 1200, page_box(), Rotation::R0, &raster(400, 200)).is_err());
    }

    #[test]
    fn a_quarter_turn_swaps_the_pixel_size() {
        let rect = PdfRect::new(10.0, 20.0, 110.0, 70.0);
        assert_eq!(expected_pixels(rect, Rotation::R0, 72).ok(), Some((100, 50)));
        assert_eq!(expected_pixels(rect, Rotation::R90, 72).ok(), Some((50, 100)));
    }

    #[test]
    fn a_sidecar_round_trips_through_json() {
        let sidecar = sidecar_for([10.0, 20.0, 60.0, 70.0], (50, 50));
        let text = sidecar_json(&sidecar).expect("json");
        assert_eq!(parse_sidecar(&text).ok(), Some(sidecar));
    }

    #[test]
    fn a_sidecar_from_another_schema_is_refused() {
        let mut sidecar = sidecar_for([10.0, 20.0, 60.0, 70.0], (50, 50));
        sidecar.schema_version = 99;
        let text = sidecar_json(&sidecar).expect("json");
        let error = parse_sidecar(&text).expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("unsupported_schema"));
    }

    #[test]
    fn placing_writes_the_image_at_the_sidecar_rect() {
        let (mut doc, page_id) = page_document(page_box());
        let placement = HandoffPlacement {
            sidecar: sidecar_for([10.0, 20.0, 60.0, 70.0], (50, 50)),
            image: jpeg_pixels(50, 50),
        };
        let reports = materialise(&mut doc, &[page_id], &[placement]).expect("placed");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].resource_name, "LibellusHandoff0");
        assert_eq!(reports[0].rect, [10.0, 20.0, 60.0, 70.0]);

        let page = dictionary_of(&doc, page_id).expect("page");
        let resources = match dict_get(page, b"Resources".as_slice()) {
            Some(lopdf::Object::Dictionary(dict)) => dict,
            other => panic!("expected resources, got {other:?}"),
        };
        let xobjects = match dict_get(resources, b"XObject".as_slice()) {
            Some(lopdf::Object::Dictionary(dict)) => dict,
            other => panic!("expected xobjects, got {other:?}"),
        };
        let image_id = match dict_get(xobjects, b"LibellusHandoff0".as_slice()) {
            Some(lopdf::Object::Reference(id)) => *id,
            other => panic!("expected an image reference, got {other:?}"),
        };
        let image = match object_at(&doc, image_id) {
            Some(lopdf::Object::Stream(stream)) => stream,
            other => panic!("expected an image stream, got {other:?}"),
        };
        assert_eq!(get_name(&image.dict, b"Subtype".as_slice()), Some("Image"));

        let (content, _) = match dict_get(page, b"Contents".as_slice()) {
            Some(lopdf::Object::Reference(id)) => match object_at(&doc, *id) {
                Some(lopdf::Object::Stream(stream)) => stream_content(stream),
                other => panic!("expected contents stream, got {other:?}"),
            },
            other => panic!("expected contents, got {other:?}"),
        };
        let text = String::from_utf8_lossy(content.as_ref()).into_owned();
        assert!(text.contains("10 20 cm"), "{text}");
        assert!(text.contains("50 0 0 50 0 0 cm"), "{text}");
        assert!(text.contains("/LibellusHandoff0 Do"), "{text}");
    }

    #[test]
    fn an_edited_file_of_another_size_is_refused_rather_than_scaled() {
        let (mut doc, page_id) = page_document(page_box());
        let placement = HandoffPlacement {
            sidecar: sidecar_for([10.0, 20.0, 60.0, 70.0], (50, 50)),
            image: jpeg_pixels(51, 50),
        };
        let error = materialise(&mut doc, &[page_id], &[placement]).expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("pixel_mismatch"));
    }

    #[test]
    fn a_page_that_changed_size_since_export_is_refused() {
        let (mut doc, page_id) = page_document(PdfRect::new(0.0, 0.0, 210.0, 100.0));
        let placement = HandoffPlacement {
            sidecar: sidecar_for([10.0, 20.0, 60.0, 70.0], (50, 50)),
            image: jpeg_pixels(50, 50),
        };
        let error = materialise(&mut doc, &[page_id], &[placement]).expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("page_changed"));
    }

    #[test]
    fn a_sidecar_whose_pixel_size_disagrees_with_its_rect_is_refused() {
        let (mut doc, page_id) = page_document(page_box());
        let placement = HandoffPlacement {
            sidecar: sidecar_for([10.0, 20.0, 60.0, 70.0], (40, 50)),
            image: jpeg_pixels(40, 50),
        };
        let error = materialise(&mut doc, &[page_id], &[placement]).expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("pixel_mismatch"));
    }

    #[test]
    fn a_page_beyond_the_document_is_refused() {
        let (mut doc, page_id) = page_document(page_box());
        let mut sidecar = sidecar_for([10.0, 20.0, 60.0, 70.0], (50, 50));
        sidecar.page = 2;
        let placement = HandoffPlacement {
            sidecar,
            image: jpeg_pixels(50, 50),
        };
        let error = materialise(&mut doc, &[page_id], &[placement]).expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("page_not_found"));
    }
}
