//! The two traits the engine needs from a renderer.
//!
//! This module is the seam that keeps a native library out of `libellus-core`.
//! The engine needs exactly two things it cannot compute itself — pixels for a
//! page, and the text of a page with per-character boxes — so it asks for those
//! two things and never learns what answers.
//!
//! Consequences that matter:
//!
//! - `libellus-core` compiles and its tests run on a machine with no native
//!   library present. That is the property the whole plan rests on.
//! - The implementation lives in `libellus-render` and is `Send` only in the
//!   sense that it is moved to one dedicated thread; these traits carry no
//!   `Send`/`Sync` bound, because requiring one would forbid an implementation
//!   that owns a non-`Send` handle.
//! - Every method returns `Result<_, CoreError>`: a renderer failure is an
//!   ordinary error code, never a panic and never a silent empty result.

use crate::error::CoreError;
use crate::geom::Rotation;
use crate::source::SourceKey;

/// A page's geometry as the renderer sees it: the crop box size in points, the
/// page's own `/Rotate`, and its `/UserUnit`.
///
/// These are the *authoritative* values. The plan is validated against them, and
/// a `/UserUnit` other than 1 is refused as `Unsupported` rather than silently
/// misplacing every annotation on the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBox {
    pub width_pt: f64,
    pub height_pt: f64,
    pub rotation: Rotation,
    pub user_unit: f64,
}

impl PageBox {
    pub fn new(width_pt: f64, height_pt: f64, rotation: Rotation, user_unit: f64) -> Self {
        Self {
            width_pt,
            height_pt,
            rotation,
            user_unit,
        }
    }
}

impl Default for PageBox {
    fn default() -> Self {
        Self {
            width_pt: 0.0,
            height_pt: 0.0,
            rotation: Rotation::R0,
            user_unit: 1.0,
        }
    }
}

/// A rendered page: RGBA8, row-major, y down, `width * height * 4` bytes.
///
/// y-down and RGBA are stated once, here, because the conversion from the
/// renderer's native format happens in exactly one place on the render side and
/// every consumer downstream assumes these two properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RasterImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RasterImage {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        Self {
            width,
            height,
            pixels,
        }
    }

    /// The expected byte length for these dimensions.
    ///
    /// `usize::MAX` on overflow rather than a wrapped or panicking product. The
    /// dimensions arrive from a damaged page by way of the renderer, so
    /// `u32::MAX × u32::MAX × 4` is reachable, and on a 64-bit target it exceeds
    /// `usize::MAX`. Returning the sentinel means [`RasterImage::is_consistent`]
    /// rejects the image — which is the outcome the caller wants — instead of the
    /// multiplication panicking in a debug build or silently wrapping in a release
    /// one. No real buffer is `usize::MAX` bytes, so the sentinel cannot collide
    /// with a legitimate length.
    pub fn expected_len(&self) -> usize {
        let pixels = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|area| area.checked_mul(4));
        match pixels {
            Some(len) => len,
            None => usize::MAX,
        }
    }

    /// True when `pixels` has exactly the length the dimensions imply. A
    /// mismatch means a row-stride bug, which must be refused rather than
    /// uploaded as a skewed page.
    pub fn is_consistent(&self) -> bool {
        self.pixels.len() == self.expected_len()
    }
}

/// One character with its box in **unrotated page space**, points, y up.
///
/// Font name and size stay optional here because the seam must also accept a
/// renderer that cannot supply them. FR-92 refuses to build a layout from such
/// glyphs rather than guessing a font from the box height.
#[derive(Debug, Clone, PartialEq)]
pub struct TextChar {
    pub ch: char,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
    pub top: f64,
    pub font_name: Option<String>,
    pub font_size_pt: Option<f64>,
}

impl TextChar {
    pub fn new(
        ch: char,
        left: f64,
        bottom: f64,
        right: f64,
        top: f64,
        font_name: Option<String>,
        font_size_pt: Option<f64>,
    ) -> Self {
        Self {
            ch,
            left,
            bottom,
            right,
            top,
            font_name,
            font_size_pt,
        }
    }
}

/// A line of text and the characters it is made of.
///
/// Both are kept: the string is what a copy operation puts on the clipboard, the
/// per-character boxes are what a selection highlight and a `/QuadPoints`
/// capture need.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextLine {
    pub text: String,
    pub chars: Vec<TextChar>,
}

impl TextLine {
    pub fn new(text: impl Into<String>, chars: Vec<TextChar>) -> Self {
        Self {
            text: text.into(),
            chars,
        }
    }

    /// True when the line carries no characters at all. A scanned page produces
    /// these, and the text exporter says so explicitly instead of emitting
    /// silence.
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
}

/// Turns a pinned source page into pixels.
pub trait PageRasterizer {
    /// The page's authoritative geometry.
    fn page_box(&self, key: &SourceKey, index: u32) -> Result<PageBox, CoreError>;

    /// The page's box only, which is all a layout needs before the first
    /// render and is much cheaper than a raster.
    fn page_count(&self, key: &SourceKey) -> Result<u32, CoreError>;

    /// Rasterises `index` at `dpi`, with the page's own rotation folded in
    /// before `rotation` is applied on top.
    fn rasterize(
        &self,
        key: &SourceKey,
        index: u32,
        dpi: u16,
        rotation: Rotation,
    ) -> Result<RasterImage, CoreError>;
}

/// Extracts a page's text with per-character boxes.
pub trait TextProvider {
    fn extract(&self, key: &SourceKey, index: u32) -> Result<Vec<TextLine>, CoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raster_is_consistent_only_when_the_buffer_matches_the_dimensions() {
        let good = RasterImage::new(2, 3, vec![0u8; 24]);
        assert_eq!(good.expected_len(), 24);
        assert!(good.is_consistent());

        let strided = RasterImage::new(2, 3, vec![0u8; 20]);
        assert!(!strided.is_consistent());
    }

    #[test]
    fn a_page_box_defaults_to_user_unit_one() {
        assert_eq!(PageBox::default().user_unit, 1.0);
        assert_eq!(PageBox::default().rotation, Rotation::R0);
    }
}
