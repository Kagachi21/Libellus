//! Rendered-pixel comparison for FR-68.
//!
//! The comparison is byte-for-byte on the RGBA8 buffers the renderer produces.
//! There is no perceptual weighting, no tolerance and no anti-aliasing allowance:
//! a pixel differs when any of its four bytes differs. The report names the DPI
//! so the reader knows what was rendered, and a size mismatch is reported as
//! such instead of being scaled into a ratio that would mean nothing.

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::traits::RasterImage;

use super::PixelDiff;

/// Compares two rendered pages.
///
/// Refuses a buffer whose length does not match its dimensions: that is a
/// row-stride bug in the renderer, and comparing a strided buffer would produce
/// a ratio that looks like a document difference.
pub fn diff(first: &RasterImage, second: &RasterImage) -> CoreResult<PixelDiff> {
    if !first.is_consistent() || !second.is_consistent() {
        return Err(CoreError::new(ErrorCode::Internal).with_message(
            "A rendered page had a buffer whose length did not match its dimensions, so the comparison was refused.",
        ));
    }
    if first.width != second.width || first.height != second.height {
        return Ok(PixelDiff {
            width: first.width,
            height: first.height,
            differing_pixels: 0,
            total_pixels: 0,
            ratio: 1.0,
            size_mismatch: true,
        });
    }

    let total = u64::from(first.width) * u64::from(first.height);
    let mut differing = 0u64;
    for (left, right) in first
        .pixels
        .chunks_exact(4)
        .zip(second.pixels.chunks_exact(4))
    {
        if left != right {
            differing = differing.saturating_add(1);
        }
    }
    let ratio = if total == 0 {
        0.0
    } else {
        differing as f64 / total as f64
    };
    Ok(PixelDiff {
        width: first.width,
        height: first.height,
        differing_pixels: differing,
        total_pixels: total,
        ratio,
        size_mismatch: false,
    })
}
