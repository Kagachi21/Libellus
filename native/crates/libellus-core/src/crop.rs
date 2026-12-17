//! Crop: a `/CropBox`, and nothing else.
//!
//! The invariant this module protects: **cropping changes what a reader shows and
//! never what the file contains.** The page's `/MediaBox` and its content streams
//! are untouched, so "Reset crop" is a real operation and a cropped-away paragraph
//! is still extractable. That is the honest behaviour, and it is also why the
//! dialog says, in one sentence, that crop is not redaction and points at the
//! feature that removes content.
//!
//! A crop that silently dropped objects would be a redaction feature wearing a
//! layout feature's name, and a user who believes they removed a client's address
//! because the page looks short is a liability the product must not create
//! (`native/docs/PRD-v1.1-native.md` §3.4).
//!
//! **The rectangle is validated against the page, not against itself.** A crop
//! outside the media box would show blank space and no error; a crop with no area
//! would show nothing at all. Both are refused here rather than written and
//! discovered later.
//!
//! `CropSpec` has a private field and one constructor for that reason: an invalid
//! crop cannot exist as a value, so the write path never has to re-check one.

use crate::error::{CoreError, ErrorCode};
use crate::geom::{PageTransform, PdfRect};

/// The smallest crop, in points. A crop smaller than this is a mis-drag, not an
/// intent: at 10 pt the page is a thumbnail, and a user who wanted a thumbnail
/// has the export feature.
pub const MIN_CROP_PT: f64 = 10.0;

/// What a caller asks for, before it has been checked against a page.
///
/// This deliberately holds a raw rectangle. A request can be wrong; a
/// [`CropSpec`] cannot. Resolving the request against the output page's media box
/// is the write path's job, so a crop parsed from a command line or a dialog is
/// validated once, against the document that will actually be written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CropRequest {
    /// Crop to these coordinates in unrotated page space.
    Rect(PdfRect),
    /// Crop by margins from each edge of the page's media box.
    ///
    /// The dialog uses this rather than asking for absolute coordinates: a PDF
    /// media box need not start at `(0, 0)`, and a number typed as if it did
    /// would crop the wrong part of the page. Resolving margins against the real
    /// page keeps that geometry question in the write path.
    Margins {
        left: f64,
        top: f64,
        right: f64,
        bottom: f64,
    },
    /// Write a `/CropBox` equal to the page's media box: "Reset crop".
    WholePage,
}

impl CropRequest {
    /// Resolves a request against the page it will be written to.
    pub fn resolve(self, page: PdfRect) -> Result<CropSpec, CoreError> {
        match self {
            CropRequest::Rect(rect) => CropSpec::new(rect, page),
            CropRequest::Margins {
                left,
                top,
                right,
                bottom,
            } => {
                let margins = [left, top, right, bottom];
                if !margins.iter().all(|value| value.is_finite() && *value >= 0.0) {
                    return Err(refusal("crop margins must be finite and not negative"));
                }
                let rect = PdfRect::new(
                    page.llx + left,
                    page.lly + bottom,
                    page.urx - right,
                    page.ury - top,
                );
                CropSpec::new(rect, page)
            }
            CropRequest::WholePage => Ok(CropSpec::whole_page(page)),
        }
    }
}

/// A validated crop rectangle in page space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropSpec {
    rect: PdfRect,
}

impl CropSpec {
    /// Accepts `rect` only if it lies inside `page` and has a usable area.
    pub fn new(rect: PdfRect, page: PdfRect) -> Result<Self, CoreError> {
        if !rect.is_finite() || !rect.is_normalized() {
            return Err(refusal("the crop rectangle is inverted or not finite"));
        }
        if rect.width() < MIN_CROP_PT || rect.height() < MIN_CROP_PT {
            return Err(refusal(format!(
                "the crop is smaller than {MIN_CROP_PT} points on a side"
            )));
        }
        if !page.contains_rect(&rect) {
            return Err(refusal(
                "the crop reaches outside the page's media box",
            ));
        }
        Ok(Self { rect })
    }

    /// The crop a drag in display space describes.
    ///
    /// The drag is mapped by `PageTransform`, which is the only implementation of
    /// that mapping: a rotated page would otherwise produce a crop transposed
    /// against the rectangle the user dragged.
    pub fn from_display(
        transform: &PageTransform,
        u0: f64,
        v0: f64,
        u1: f64,
        v1: f64,
    ) -> Result<Self, CoreError> {
        let rect = transform.rect_to_pdf(u0, v0, u1, v1);
        Self::new(rect, transform.page_box())
    }

    /// The whole page, which is what "Reset crop" writes: a `/CropBox` equal to
    /// the media box is the same as no crop at all, and writing it keeps the
    /// operation uniform with every other crop.
    pub fn whole_page(page: PdfRect) -> Self {
        Self { rect: page }
    }

    pub fn rect(&self) -> PdfRect {
        self.rect
    }

    /// The four numbers `/CropBox` holds, in the order PDF reads them.
    pub fn as_array(&self) -> [f64; 4] {
        [self.rect.llx, self.rect.lly, self.rect.urx, self.rect.ury]
    }

    /// True when this crop leaves the page as it was, so a writer can skip
    /// writing a `/CropBox` that changes nothing.
    pub fn is_whole_page(&self, page: PdfRect) -> bool {
        self.rect == page
    }
}

fn refusal(reason: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidPlan)
        .with_message("The crop cannot be applied to this page.")
        .with_detail(reason.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rotation;

    const W: f64 = 595.0;
    const H: f64 = 842.0;

    fn page() -> PdfRect {
        PdfRect::new(0.0, 0.0, W, H)
    }

    #[test]
    fn a_crop_inside_the_page_is_accepted_and_kept_as_written() {
        let crop = CropSpec::new(PdfRect::new(20.0, 30.0, 400.0, 600.0), page()).expect("valid");
        assert_eq!(crop.as_array(), [20.0, 30.0, 400.0, 600.0]);
        assert!(!crop.is_whole_page(page()));
    }

    #[test]
    fn an_inverted_crop_is_refused() {
        assert!(CropSpec::new(PdfRect::new(400.0, 600.0, 20.0, 30.0), page()).is_err());
    }

    #[test]
    fn a_crop_smaller_than_the_minimum_is_refused() {
        assert!(CropSpec::new(PdfRect::new(0.0, 0.0, 5.0, 600.0), page()).is_err());
    }

    #[test]
    fn a_crop_outside_the_page_is_refused_rather_than_showing_blank_space() {
        assert!(CropSpec::new(PdfRect::new(0.0, 0.0, W + 10.0, H), page()).is_err());
    }

    #[test]
    fn reset_writes_the_page_box_back() {
        let reset = CropSpec::whole_page(page());
        assert!(reset.is_whole_page(page()));
        assert_eq!(reset.as_array(), [0.0, 0.0, W, H]);
    }

    #[test]
    fn a_request_is_validated_against_the_page_it_will_be_written_to() {
        let outside = CropRequest::Rect(PdfRect::new(20.0, 30.0, W + 10.0, 600.0));
        assert!(outside.resolve(page()).is_err());
        assert_eq!(
            CropRequest::WholePage.resolve(page()).expect("reset"),
            CropSpec::whole_page(page())
        );
    }

    #[test]
    fn margins_are_measured_from_a_page_that_does_not_start_at_zero() {
        let page = PdfRect::new(100.0, 200.0, 100.0 + W, 200.0 + H);
        let request = CropRequest::Margins {
            left: 20.0,
            top: 30.0,
            right: 40.0,
            bottom: 50.0,
        };
        let crop = request.resolve(page).expect("margins");
        assert_eq!(crop.as_array(), [120.0, 250.0, 100.0 + W - 40.0, 200.0 + H - 30.0]);
    }

    #[test]
    fn negative_or_overlapping_margins_are_refused() {
        let negative = CropRequest::Margins {
            left: -1.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };
        assert!(negative.resolve(page()).is_err());

        let too_wide = CropRequest::Margins {
            left: W - 5.0,
            top: 0.0,
            right: W - 5.0,
            bottom: 0.0,
        };
        assert!(too_wide.resolve(page()).is_err());
    }

    #[test]
    fn a_drag_on_an_unrotated_page_maps_to_the_same_corners() {
        let transform = PageTransform::new(Rotation::R0, W, H);
        let crop = CropSpec::from_display(&transform, 100.0, 200.0, 400.0, 500.0).expect("valid");
        assert_eq!(crop.as_array(), [100.0, H - 500.0, 400.0, H - 200.0]);
    }

    #[test]
    fn a_drag_on_a_rotated_page_is_not_transposed_against_the_page() {
        // The displayed page is H wide and W tall, so a drag 200 wide and 300 tall
        // on screen becomes a crop 300 wide and 200 tall in page space. Reporting
        // it the other way round is what a second, unrotated mapping would do.
        let transform = PageTransform::new(Rotation::R90, W, H);
        let crop = CropSpec::from_display(&transform, 100.0, 200.0, 300.0, 500.0).expect("valid");
        let rect = crop.rect();
        assert!((rect.width() - 300.0).abs() < 1e-9, "{rect:?}");
        assert!((rect.height() - 200.0).abs() < 1e-9, "{rect:?}");
    }

    #[test]
    fn a_drag_that_lands_outside_the_page_is_refused() {
        let transform = PageTransform::new(Rotation::R0, W, H);
        assert!(CropSpec::from_display(&transform, -50.0, 0.0, 100.0, 100.0).is_err());
    }
}
