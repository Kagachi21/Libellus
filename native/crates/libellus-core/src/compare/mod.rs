//! Document comparison (FR-68).
//!
//! Two questions are answered separately and never merged into one score:
//!
//! - **Text diff** — the lines the renderer extracted from each page, compared
//!   line by line with a longest-common-subsequence pass, so a moved line is a
//!   removal and an addition rather than a whole-page rewrite.
//! - **Visual diff** — the two pages rasterised at [`COMPARE_DPI`] and compared
//!   pixel by pixel. The ratio is the fraction of pixels whose RGBA bytes
//!   differ; it is not perceptual and not layout-aware, and the report names the
//!   DPI so the number can be read for what it is.
//!
//! Nothing here touches a renderer directly: the CLI passes `RasterImage` and
//! `TextLine` values in through the same traits the viewer uses, so this module
//! compiles and is tested without pdfium.

pub mod pixels;
pub mod text;

use serde::{Deserialize, Serialize};

use crate::error::CoreResult;
use crate::geom::Rotation;
use crate::source::SourceKey;
use crate::traits::{PageRasterizer, TextProvider};

/// The DPI both versions are rendered at for the pixel difference (FR-68).
pub const COMPARE_DPI: u16 = 150;

/// The one sentence every comparison report carries.
pub const COMPARE_LIMITATION: &str = "Comparison renders both files at 150 DPI and compares RGBA bytes pixel by pixel; the ratio is not perceptual and not layout-aware. Text comparison uses the lines the renderer extracts, so a page with no text layer (a scan) can differ visually while its text diff is empty, and two files with the same text can differ visually.";

/// The line-level text difference for one page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDiff {
    pub changed: bool,
    /// Lines present in the first file and absent from the second.
    pub removed: Vec<String>,
    /// Lines present in the second file and absent from the first.
    pub added: Vec<String>,
}

/// The rendered-pixel difference for one page.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PixelDiff {
    pub width: u32,
    pub height: u32,
    pub differing_pixels: u64,
    pub total_pixels: u64,
    /// `differing_pixels / total_pixels`; `1.0` when the two renders have
    /// different sizes, because every pixel of one is outside the other.
    pub ratio: f64,
    /// True when the two pages rendered at different pixel dimensions.
    pub size_mismatch: bool,
}

/// The per-page result of one comparison, in output page order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageReport {
    /// 1-based page number, the same number both surfaces show the user.
    pub page: u32,
    pub changed: bool,
    pub text_changed: bool,
    pub removed: Vec<String>,
    pub added: Vec<String>,
    /// `None` when the page exists in only one file and cannot be rendered
    /// against anything.
    pub pixel_ratio: Option<f64>,
    pub pixel_differing: u64,
    pub pixel_total: u64,
    pub size_mismatch: bool,
}

/// One domain result, shared by the CLI report and the GUI dialog.
///
/// This is not the CLI's serialisable report: that one adds a schema version,
/// the two paths and a human rendering. This type is the answer to "what
/// changed", and both callers build their own presentation from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub first_count: u32,
    pub second_count: u32,
    pub pages: Vec<PageReport>,
    pub limitation: &'static str,
}

/// Compares two already-opened sources through the caller's renderer seam.
///
/// Neither file is read or written here: the caller opened the pinned bytes and
/// owns the one renderer, and this function only asks the two traits for lines
/// and pixels. The CLI and the app's render worker therefore answer the same
/// question with the same rules.
pub fn compare(
    provider: &dyn TextProvider,
    raster: &dyn PageRasterizer,
    first: &SourceKey,
    second: &SourceKey,
    first_count: u32,
    second_count: u32,
) -> CoreResult<Report> {
    let total = first_count.max(second_count);
    let mut pages = Vec::with_capacity(total as usize);

    for index in 0..total {
        let index_u32 = index;
        let in_first = index < first_count;
        let in_second = index < second_count;
        let old_lines = if in_first {
            text::lines(&provider.extract(first, index_u32)?)
        } else {
            Vec::new()
        };
        let new_lines = if in_second {
            text::lines(&provider.extract(second, index_u32)?)
        } else {
            Vec::new()
        };
        let diff = text::diff(&old_lines, &new_lines);

        let pixel = if in_first && in_second {
            let a = raster.rasterize(first, index_u32, COMPARE_DPI, Rotation::R0)?;
            let b = raster.rasterize(second, index_u32, COMPARE_DPI, Rotation::R0)?;
            Some(pixels::diff(&a, &b)?)
        } else {
            None
        };
        let pixel_changed = match &pixel {
            Some(diff) => diff.size_mismatch || diff.differing_pixels > 0,
            None => true,
        };

        pages.push(PageReport {
            page: index + 1,
            changed: diff.changed || pixel_changed,
            text_changed: diff.changed,
            removed: diff.removed,
            added: diff.added,
            pixel_ratio: pixel.as_ref().map(|diff| diff.ratio),
            pixel_differing: pixel.as_ref().map(|diff| diff.differing_pixels).unwrap_or(0),
            pixel_total: pixel.as_ref().map(|diff| diff.total_pixels).unwrap_or(0),
            size_mismatch: pixel.as_ref().map(|diff| diff.size_mismatch).unwrap_or(false),
        });
    }

    Ok(Report {
        first_count,
        second_count,
        pages,
        limitation: COMPARE_LIMITATION,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_text_is_not_a_change() {
        let lines = vec!["alpha".to_string(), "beta".to_string()];
        let diff = text::diff(&lines, &lines);
        assert!(!diff.changed);
        assert!(diff.removed.is_empty());
        assert!(diff.added.is_empty());
    }

    #[test]
    fn a_replaced_line_is_one_removal_and_one_addition() {
        let old = vec!["alpha".to_string(), "beta".to_string()];
        let new = vec!["alpha".to_string(), "gamma".to_string()];
        let diff = text::diff(&old, &new);
        assert!(diff.changed);
        assert_eq!(diff.removed, vec!["beta".to_string()]);
        assert_eq!(diff.added, vec!["gamma".to_string()]);
    }

    #[test]
    fn identical_rasters_have_a_zero_ratio() {
        let a = crate::traits::RasterImage::new(2, 2, vec![255u8; 16]);
        let b = a.clone();
        let diff = pixels::diff(&a, &b).expect("consistent buffers");
        assert_eq!(diff.differing_pixels, 0);
        assert_eq!(diff.total_pixels, 4);
        assert_eq!(diff.ratio, 0.0);
        assert!(!diff.size_mismatch);
    }

    #[test]
    fn one_changed_pixel_is_one_over_the_pixel_count() {
        let a = crate::traits::RasterImage::new(2, 2, vec![255u8; 16]);
        let mut pixels = vec![255u8; 16];
        pixels[0] = 0;
        let b = crate::traits::RasterImage::new(2, 2, pixels);
        let diff = pixels::diff(&a, &b).expect("consistent buffers");
        assert_eq!(diff.differing_pixels, 1);
        assert_eq!(diff.ratio, 0.25);
    }

    #[test]
    fn different_render_sizes_report_a_full_ratio_and_the_mismatch() {
        let a = crate::traits::RasterImage::new(2, 2, vec![255u8; 16]);
        let b = crate::traits::RasterImage::new(3, 2, vec![255u8; 24]);
        let diff = pixels::diff(&a, &b).expect("consistent buffers");
        assert!(diff.size_mismatch);
        assert_eq!(diff.ratio, 1.0);
    }
}
