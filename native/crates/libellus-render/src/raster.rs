//! Page rasterisation and pixel-format conversion.
//!
//! The `PageRasterizer` implementation lives here so the adapter never has to
//! name a pdfium type. Pixels leave this module as RGBA8, row-major, y down —
//! the shape `libellus_core::traits::RasterImage` promises to every consumer.

use libellus_core::error::{CoreError, ErrorCode};
use libellus_core::geom::Rotation;
use libellus_core::source::SourceKey;
use libellus_core::traits::{PageBox, PageRasterizer, RasterImage};
use pdfium_render::prelude::*;

use crate::adapter::Renderer;
use crate::doc;
use crate::geometry;

impl PageRasterizer for Renderer {
    fn page_box(&self, key: &SourceKey, index: u32) -> Result<PageBox, CoreError> {
        let mut cache = self.documents().borrow_mut();
        let user_unit = cache.user_unit(key, index)?;
        let document = open_document(cache.get(key))?;
        let page = doc::page(document, index)?;
        geometry::page_box(
            page.width().value as f64,
            page.height().value as f64,
            doc::page_rotation_degrees(&page)?,
            user_unit,
        )
    }

    fn page_count(&self, key: &SourceKey) -> Result<u32, CoreError> {
        let mut cache = self.documents().borrow_mut();
        doc::page_count(open_document(cache.get(key))?)
    }

    fn rasterize(
        &self,
        key: &SourceKey,
        index: u32,
        dpi: u16,
        rotation: Rotation,
    ) -> Result<RasterImage, CoreError> {
        if dpi == 0 {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("A rendering resolution of zero was requested.")
                .with_detail("dpi=0"));
        }

        let mut cache = self.documents().borrow_mut();
        let document = open_document(cache.get(key))?;
        let page = doc::page(document, index)?;

        // The page's own /Rotate is folded first; the caller's rotation is
        // applied on top. Both fold through `Rotation`, never through local
        // arithmetic, so the result cannot disagree with the plan's.
        let page_rotation = Rotation::from_degrees(doc::page_rotation_degrees(&page)?);
        let drawn = page_rotation.add(rotation);
        // 0.8.37 has no `set_target_dpi`; a scale factor of dpi/72 is the same
        // points-to-pixels conversion. `do_rotate_constraints` only affects
        // maximum-size constraints, none of which are set here.
        let config = PdfRenderConfig::new()
            .scale_page_by_factor(dpi as f32 / 72.0)
            .rotate(pdf_rotation(drawn), false);
        let bitmap = page.render_with_config(&config).map_err(|err| {
            CoreError::new(ErrorCode::Internal)
                .with_message("pdfium could not draw this page.")
                .with_detail(err.to_string())
        })?;

        let width = bitmap.width() as u32;
        let height = bitmap.height() as u32;
        // The bitmap buffer is packed BGRA (four bytes per pixel, no padding).
        let stride = (width as usize).checked_mul(4).ok_or_else(too_large)?;
        let bytes = bitmap.as_raw_bytes();
        let image = to_rgba8(width, height, stride, &bytes)?;
        if !image.is_consistent() {
            return Err(CoreError::new(ErrorCode::Internal)
                .with_message("The rendered page did not fit its own dimensions.")
                .with_detail(format!(
                    "width={} height={} bytes={}",
                    image.width,
                    image.height,
                    image.pixels.len()
                )));
        }
        Ok(image)
    }
}

fn open_document<'a>(
    document: Option<&'a PdfDocument<'static>>,
) -> Result<&'a PdfDocument<'static>, CoreError> {
    document.ok_or_else(|| {
        CoreError::new(ErrorCode::SourceMissing)
            .with_message("This page cannot be drawn because its document is not open.")
            .with_detail("call Renderer::open_source with the pinned bytes first")
    })
}

/// The native rotation enum has no relationship to ours; map the four values
/// explicitly so no numeric conversion can invent a fifth.
fn pdf_rotation(rotation: Rotation) -> PdfPageRenderRotation {
    match rotation {
        Rotation::R0 => PdfPageRenderRotation::None,
        Rotation::R90 => PdfPageRenderRotation::Degrees90,
        Rotation::R180 => PdfPageRenderRotation::Degrees180,
        Rotation::R270 => PdfPageRenderRotation::Degrees270,
    }
}

/// BGRA to RGBA, in one place, honouring the row stride the bitmap reports.
///
/// A padded or short buffer is refused rather than uploaded as a skewed page:
/// the `is_consistent` check at the call site is the second half of that guard.
fn to_rgba8(
    width: u32,
    height: u32,
    stride: usize,
    source: &[u8],
) -> Result<RasterImage, CoreError> {
    let row_bytes = (width as usize).checked_mul(4).ok_or_else(|| too_large())?;
    if stride < row_bytes {
        return Err(CoreError::new(ErrorCode::Internal)
            .with_message("The rendered page reported a row shorter than its pixels.")
            .with_detail(format!("stride={stride} row_bytes={row_bytes}")));
    }
    let needed = stride.checked_mul(height as usize).ok_or_else(|| too_large())?;
    if source.len() < needed {
        return Err(CoreError::new(ErrorCode::Internal)
            .with_message("The rendered page was shorter than its own row stride.")
            .with_detail(format!("bytes={} needed={}", source.len(), needed)));
    }

    let expected = RasterImage::new(width, height, Vec::new()).expected_len();
    if expected == usize::MAX {
        return Err(too_large());
    }
    let mut pixels = Vec::with_capacity(expected);
    for row in 0..height as usize {
        let start = row * stride;
        for column in 0..width as usize {
            let at = start + column * 4;
            pixels.push(source[at + 2]);
            pixels.push(source[at + 1]);
            pixels.push(source[at]);
            pixels.push(source[at + 3]);
        }
    }
    Ok(RasterImage::new(width, height, pixels))
}

fn too_large() -> CoreError {
    CoreError::new(ErrorCode::TooLarge)
        .with_message("The rendered page is too large for Libellus to hold.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_rows_become_packed_rgba() {
        // Two pixels per row, four bytes of padding: a stride bug would shift
        // the second row and this assertion is what catches it.
        let source = [
            10, 20, 30, 40, 50, 60, 70, 80, 99, 99, 99, 99, //
            90, 100, 110, 120, 130, 140, 150, 160, 99, 99, 99, 99,
        ];
        let image = to_rgba8(2, 2, 12, &source).expect("the buffer matches the stride");
        assert!(image.is_consistent());
        assert_eq!(image.pixels, vec![
            30, 20, 10, 40, 70, 60, 50, 80, //
            110, 100, 90, 120, 150, 140, 130, 160,
        ]);
    }

    #[test]
    fn a_short_buffer_is_refused() {
        assert!(to_rgba8(2, 2, 8, &[0u8; 15]).is_err());
        assert!(to_rgba8(2, 2, 7, &[0u8; 16]).is_err());
    }
}
