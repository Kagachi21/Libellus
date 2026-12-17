//! The four corners a text markup is drawn through.
//!
//! A `/QuadPoints` entry is not a rectangle: each line of marked text gets its
//! own quadrilateral, and a highlight over a wrapped paragraph has one per line.
//! Storing them as boxes would lose the distinction between "this line" and "the
//! smallest box around all of them", and the second one paints a diagonal band
//! across the paragraph that the user never selected.
//!
//! **Order is part of the format.** PDF writes the corners upper-left,
//! upper-right, lower-left, lower-right. A reader that receives them in any other
//! order draws a bow-tie, and nothing in the file says so. `to_array` and
//! `from_array` are the only two places that order exists.
//!
//! **Capture is not here.** Display space to page space is
//! `geom::PageTransform::rect_to_pdf`, and a second function for the same mapping
//! is exactly the defect `geom` exists to prevent. What this module owns is the
//! conversion from a page-space box to the quad that gets written.

use crate::geom::{PdfPoint, PdfRect};

/// One line's markup: four corners in page space, points, y up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfQuad {
    pub top_left: PdfPoint,
    pub top_right: PdfPoint,
    pub bottom_left: PdfPoint,
    pub bottom_right: PdfPoint,
}

impl PdfQuad {
    /// The quad enclosing `rect`. A line box from the text layer is already the
    /// right shape, so this is the common constructor.
    pub fn from_rect(rect: &PdfRect) -> Self {
        Self {
            top_left: PdfPoint::new(rect.llx, rect.ury),
            top_right: PdfPoint::new(rect.urx, rect.ury),
            bottom_left: PdfPoint::new(rect.llx, rect.lly),
            bottom_right: PdfPoint::new(rect.urx, rect.lly),
        }
    }

    /// The corners in the order `/QuadPoints` stores them.
    pub fn corners(self) -> [PdfPoint; 4] {
        [
            self.top_left,
            self.top_right,
            self.bottom_left,
            self.bottom_right,
        ]
    }

    /// The eight numbers `/QuadPoints` holds, in the order PDF reads them.
    pub fn to_array(self) -> [f64; 8] {
        [
            self.top_left.x,
            self.top_left.y,
            self.top_right.x,
            self.top_right.y,
            self.bottom_left.x,
            self.bottom_left.y,
            self.bottom_right.x,
            self.bottom_right.y,
        ]
    }

    /// Reads eight numbers back, or `None` when the entry is not eight finite
    /// values.
    ///
    /// A malformed quad is refused rather than repaired: a markup the reader
    /// cannot place is better shown as absent than drawn somewhere the author did
    /// not put it.
    pub fn from_array(values: &[f64]) -> Option<Self> {
        if values.len() != 8 || !values.iter().all(|value| value.is_finite()) {
            return None;
        }
        Some(Self {
            top_left: PdfPoint::new(values[0], values[1]),
            top_right: PdfPoint::new(values[2], values[3]),
            bottom_left: PdfPoint::new(values[4], values[5]),
            bottom_right: PdfPoint::new(values[6], values[7]),
        })
    }

    /// The smallest axis-aligned rectangle containing all four corners.
    pub fn bounds(self) -> PdfRect {
        let corners = self.corners();
        PdfRect::new(
            corners.iter().map(|point| point.x).fold(f64::INFINITY, f64::min),
            corners.iter().map(|point| point.y).fold(f64::INFINITY, f64::min),
            corners.iter().map(|point| point.x).fold(f64::NEG_INFINITY, f64::max),
            corners.iter().map(|point| point.y).fold(f64::NEG_INFINITY, f64::max),
        )
    }

    /// The horizontal centre line of the quad, which is where a strikeout is
    /// drawn.
    pub fn centre_line(self) -> (PdfPoint, PdfPoint) {
        let mid = |a: PdfPoint, b: PdfPoint| PdfPoint::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        (mid(self.top_left, self.bottom_left), mid(self.top_right, self.bottom_right))
    }
}

/// One quad per line box, in the order the lines were given.
///
/// The text layer hands out boxes in reading order, and `/QuadPoints` is read in
/// the order written, so preserving the order is the whole implementation. A
/// zero-area box is dropped: it would paint nothing and would inflate the
/// annotation's `/Rect`.
pub fn quads_from_line_boxes(boxes: &[PdfRect]) -> Vec<PdfQuad> {
    boxes
        .iter()
        .filter(|box_| box_.width() > 0.0 && box_.height() > 0.0)
        .map(PdfQuad::from_rect)
        .collect()
}

/// The rectangle enclosing every quad, or `None` when there is none.
pub fn bounds_of(quads: &[PdfQuad]) -> Option<PdfRect> {
    let first = quads.first()?.bounds();
    let mut bounds = first;
    for quad in quads.iter().skip(1) {
        let next = quad.bounds();
        bounds = PdfRect::new(
            bounds.llx.min(next.llx),
            bounds.lly.min(next.lly),
            bounds.urx.max(next.urx),
            bounds.ury.max(next.ury),
        );
    }
    Some(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_(llx: f64, lly: f64, urx: f64, ury: f64) -> PdfRect {
        PdfRect::new(llx, lly, urx, ury)
    }

    #[test]
    fn a_quad_round_trips_through_the_eight_number_form() {
        let quad = PdfQuad::from_rect(&box_(10.0, 20.0, 110.0, 32.0));
        let values = quad.to_array();
        assert_eq!(values, [10.0, 32.0, 110.0, 32.0, 10.0, 20.0, 110.0, 20.0]);
        assert_eq!(PdfQuad::from_array(&values), Some(quad));
    }

    #[test]
    fn the_corner_order_is_upper_left_first() {
        let quad = PdfQuad::from_rect(&box_(0.0, 0.0, 10.0, 10.0));
        assert_eq!(quad.corners()[0], PdfPoint::new(0.0, 10.0));
        assert_eq!(quad.corners()[1], PdfPoint::new(10.0, 10.0));
        assert_eq!(quad.corners()[2], PdfPoint::new(0.0, 0.0));
        assert_eq!(quad.corners()[3], PdfPoint::new(10.0, 0.0));
    }

    #[test]
    fn a_quad_that_is_not_eight_finite_numbers_is_refused() {
        assert_eq!(PdfQuad::from_array(&[0.0; 7]), None);
        assert_eq!(PdfQuad::from_array(&[0.0; 9]), None);
        assert_eq!(
            PdfQuad::from_array(&[0.0, 0.0, 1.0, f64::NAN, 0.0, 0.0, 1.0, 1.0]),
            None
        );
    }

    #[test]
    fn quads_keep_reading_order_and_drop_empty_boxes() {
        let quads = quads_from_line_boxes(&[
            box_(0.0, 100.0, 200.0, 112.0),
            box_(0.0, 100.0, 0.0, 112.0),
            box_(0.0, 86.0, 180.0, 98.0),
        ]);
        assert_eq!(quads.len(), 2);
        assert_eq!(quads[0].bounds().lly, 100.0);
        assert_eq!(quads[1].bounds().lly, 86.0);
    }

    #[test]
    fn the_enclosing_rectangle_spans_every_line() {
        let quads = quads_from_line_boxes(&[
            box_(10.0, 100.0, 200.0, 112.0),
            box_(10.0, 86.0, 180.0, 98.0),
        ]);
        let bounds = bounds_of(&quads).expect("two quads");
        assert_eq!(bounds, box_(10.0, 86.0, 200.0, 112.0));
    }

    #[test]
    fn a_strikeout_runs_through_the_middle_of_the_line() {
        let quad = PdfQuad::from_rect(&box_(0.0, 10.0, 100.0, 20.0));
        let (left, right) = quad.centre_line();
        assert_eq!(left, PdfPoint::new(0.0, 15.0));
        assert_eq!(right, PdfPoint::new(100.0, 15.0));
    }
}
