//! Page space, display space, and the single function that maps between them.
//!
//! Three frames exist in this product and confusing them is the most repeated
//! bug in its history (`docs/QA-REPORT.md` (Tauri build) QA-12, QA-13):
//!
//! | Frame | Definition |
//! |---|---|
//! | **Page space** | PDF user space: origin at the crop box's lower-left, y up, points. Where annotations and overlays are stored. |
//! | **Display space** | Origin at the top-left of the page *as drawn on screen*, y down, points at 100 % zoom. The frame the pointer speaks. |
//! | **Device space** | Physical pixels. Only the viewer and the texture cache know it. Never in this crate. |
//!
//! The invariant this module protects: `PageTransform` is the **only**
//! implementation of the mapping in either direction, and `Rotation` has
//! exactly four constructible values. Every rotation bug in the previous build
//! came from a second, slightly different copy of one of these formulas.
//!
//! `PageTransform` carries the **composed** rotation of the page as it is drawn:
//! `norm90(source /Rotate + plan rotation + view rotation)`. The value that is
//! written into the output file's `/Rotate` is the same number minus the view
//! rotation, which is why the caller composes it and `written_rot` exists to
//! make the distinction explicit at the call site.

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult, ErrorCode};

// ---------------------------------------------------------------------------
// Rotation
// ---------------------------------------------------------------------------

/// A multiple of 90 degrees, normalised into `[0, 360)`.
///
/// The type is the invariant: no other value can be constructed, so invariant
/// I4 of `native/docs/ARCHITECTURE.md` §3.1 ("`Rotation` is one of four values") holds
/// without a runtime check. It serialises as a plain `u16` degree value, so the
/// session file stays readable and a hand-edited file with `450` is rejected by
/// `TryFrom` rather than silently normalised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub enum Rotation {
    R0,
    R90,
    R180,
    R270,
}

impl Rotation {
    /// The four values, in degree order.
    ///
    /// Exists so a test can assert "exactly four" and a caller can iterate
    /// without re-listing them; there is no `From<u8>` and no other constructor,
    /// so the array cannot drift out of step with the type.
    pub const ALL_VALUES: [Rotation; 4] = [
        Rotation::R0,
        Rotation::R90,
        Rotation::R180,
        Rotation::R270,
    ];

    /// The rotation in degrees: `0`, `90`, `180` or `270`.
    pub fn degrees(self) -> u16 {
        match self {
            Rotation::R0 => 0,
            Rotation::R90 => 90,
            Rotation::R180 => 180,
            Rotation::R270 => 270,
        }
    }

    /// Normalises any degree count into the four representable values.
    ///
    /// Used for a source page's own `/Rotate`, which a file may declare as
    /// `-90` or `450`, and by the graft to fold a source rotation together with
    /// the plan's. **This is the only normaliser in the crate.** It used to
    /// share that job with `pdf::graft::floor_to_quarter`, and the two
    /// disagreed: this function sent `45` to `R270`, the other to `R0`, so a
    /// `/Rotate 45` page displayed one way and was written another. One
    /// function, one answer.
    ///
    /// The order is normalise-then-floor, and both halves are deliberate:
    ///
    /// - `45` → `R0`, not `R90`. A `/Rotate` that is not a quarter turn is
    ///   malformed; flooring puts it with the value below it rather than
    ///   inventing a rotation the author never asked for.
    /// - `-45` → `R270`, because `-45` normalises into `[0, 360)` as `315`, and
    ///   `315` floors to `270`. The order matters: flooring before normalising
    ///   gives `-90` and then `270` here, but the two orders diverge elsewhere,
    ///   so the order is stated rather than left to be inferred.
    /// - `450` → `R90`: one full turn plus a quarter.
    ///
    /// [`Rotation::try_from`] stays strict on purpose and is **not** a second
    /// normaliser. It is the session-file deserialiser, where a hand-edited
    /// `450` must be rejected rather than silently floored: the file is claiming
    /// a value the type cannot hold, and accepting it would hide the edit.
    pub fn from_degrees(degrees: i32) -> Rotation {
        match floor_to_quarter(degrees) {
            0 => Rotation::R0,
            90 => Rotation::R90,
            180 => Rotation::R180,
            _ => Rotation::R270,
        }
    }

    /// Composition, folded mod 360. `R270 + R180 == R90`, never `R450`.
    pub fn add(self, other: Rotation) -> Rotation {
        Rotation::from_degrees(self.degrees() as i32 + other.degrees() as i32)
    }

    /// The inverse rotation, so `r.add(r.inverse()) == R0`.
    pub fn inverse(self) -> Rotation {
        match self {
            Rotation::R0 => Rotation::R0,
            Rotation::R90 => Rotation::R270,
            Rotation::R180 => Rotation::R180,
            Rotation::R270 => Rotation::R90,
        }
    }

    /// True when the display box is the page box transposed.
    pub fn swaps_axes(self) -> bool {
        matches!(self, Rotation::R90 | Rotation::R270)
    }

    /// The `/Rotate` integer this rotation writes.
    pub fn as_i64(self) -> i64 {
        self.degrees() as i64
    }
}

impl Default for Rotation {
    fn default() -> Self {
        Rotation::R0
    }
}

impl From<Rotation> for u16 {
    fn from(rotation: Rotation) -> u16 {
        rotation.degrees()
    }
}

impl TryFrom<u16> for Rotation {
    type Error = CoreError;

    fn try_from(degrees: u16) -> Result<Self, Self::Error> {
        match degrees {
            0 => Ok(Rotation::R0),
            90 => Ok(Rotation::R90),
            180 => Ok(Rotation::R180),
            270 => Ok(Rotation::R270),
            other => Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "A rotation of {other} degrees is not a multiple of 90."
                ))
                .with_detail("Rotation accepts only 0, 90, 180 and 270")),
        }
    }
}

impl TryFrom<i32> for Rotation {
    type Error = CoreError;

    fn try_from(degrees: i32) -> Result<Self, Self::Error> {
        let normalised = normalise_degrees(degrees);
        match normalised {
            0 => Ok(Rotation::R0),
            90 => Ok(Rotation::R90),
            180 => Ok(Rotation::R180),
            270 => Ok(Rotation::R270),
            other => Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "A rotation of {degrees} degrees normalises to {other}, which is not a multiple of 90."
                ))
                .with_detail("Rotation accepts only multiples of 90")),
        }
    }
}

/// `((degrees % 360) + 360) % 360`, so `-90` becomes `270`.
fn normalise_degrees(degrees: i32) -> i32 {
    ((degrees % 360) + 360) % 360
}

/// `degrees` reduced into `[0, 360)` and then down to the nearest multiple of 90.
///
/// The single flooring rule, and the reason this function is here rather than in
/// `pdf::graft`: it was in both places and the two disagreed, which is the defect
/// class `geom` exists to prevent. `-45` normalises to `315` and floors to `270`;
/// `45` floors to `0`.
fn floor_to_quarter(degrees: i32) -> i32 {
    let normalised = normalise_degrees(degrees);
    (normalised / 90) * 90
}

// ---------------------------------------------------------------------------
// Points and rectangles
// ---------------------------------------------------------------------------

/// A point in page space: points, y up, origin at the crop box's lower-left.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PdfPoint {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

impl PdfPoint {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// An axis-aligned rectangle in page space.
///
/// "Normalised" means `llx <= urx` and `lly <= ury`. A rectangle that is not
/// normalised is a bug in the caller, not a rectangle to be repaired silently:
/// `validate` refuses it (invariant I8), because a reader that receives an
/// inverted `/Rect` draws nothing and says nothing.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PdfRect {
    #[serde(default)]
    pub llx: f64,
    #[serde(default)]
    pub lly: f64,
    #[serde(default)]
    pub urx: f64,
    #[serde(default)]
    pub ury: f64,
}

impl PdfRect {
    pub fn new(llx: f64, lly: f64, urx: f64, ury: f64) -> Self {
        Self { llx, lly, urx, ury }
    }

    /// The smallest rectangle enclosing two corners in any order.
    pub fn from_corners(a: PdfPoint, b: PdfPoint) -> Self {
        Self {
            llx: a.x.min(b.x),
            lly: a.y.min(b.y),
            urx: a.x.max(b.x),
            ury: a.y.max(b.y),
        }
    }

    pub fn width(&self) -> f64 {
        self.urx - self.llx
    }

    pub fn height(&self) -> f64 {
        self.ury - self.lly
    }

    pub fn center(&self) -> PdfPoint {
        PdfPoint::new((self.llx + self.urx) / 2.0, (self.lly + self.ury) / 2.0)
    }

    pub fn is_finite(&self) -> bool {
        self.llx.is_finite() && self.lly.is_finite() && self.urx.is_finite() && self.ury.is_finite()
    }

    pub fn is_normalized(&self) -> bool {
        self.llx <= self.urx && self.lly <= self.ury
    }

    /// Grows the rectangle by `amount` on every side.
    pub fn expand(&self, amount: f64) -> Self {
        Self {
            llx: self.llx - amount,
            lly: self.lly - amount,
            urx: self.urx + amount,
            ury: self.ury + amount,
        }
    }

    /// True when `point` lies inside, boundary included.
    pub fn contains(&self, point: PdfPoint) -> bool {
        point.x >= self.llx
            && point.x <= self.urx
            && point.y >= self.lly
            && point.y <= self.ury
    }

    /// True when `other` lies entirely inside, boundary included.
    pub fn contains_rect(&self, other: &PdfRect) -> bool {
        other.llx >= self.llx
            && other.lly >= self.lly
            && other.urx <= self.urx
            && other.ury <= self.ury
    }
}

// ---------------------------------------------------------------------------
// The transform
// ---------------------------------------------------------------------------

/// The one implementation of display space ↔ page space.
///
/// `rotation` is the **composed** rotation the page is drawn at, and
/// `page_w`/`page_h` are the crop box's width and height in points. The crop box
/// is assumed normalised to the origin, which is what `/CropBox` at
/// `[0 0 w h]` means and what the writer produces; a source page whose crop box
/// has a non-zero origin is normalised by the caller before the transform is
/// built, because carrying an origin through two tables is how the third copy of
/// the formula appears.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageTransform {
    pub rotation: Rotation,
    pub page_w: f64,
    pub page_h: f64,
}

impl PageTransform {
    pub fn new(rotation: Rotation, page_w: f64, page_h: f64) -> Self {
        Self {
            rotation,
            page_w,
            page_h,
        }
    }

    /// The rotation that will be stored as `/Rotate` in the output file.
    ///
    /// The transform is constructed with the composed rotation, so this is the
    /// identity accessor. It exists so a call site that places a page number
    /// says `transform.written_rot()` and is visibly using the *written* frame
    /// rather than the *displayed* one. Overlays use this; annotation capture
    /// uses `rotation`.
    pub fn written_rot(&self) -> Rotation {
        self.rotation
    }

    /// The page box in page space: `[0 0 page_w page_h]`.
    pub fn page_box(&self) -> PdfRect {
        PdfRect::new(0.0, 0.0, self.page_w, self.page_h)
    }

    /// The page's size as drawn: `(w, h)` for 0°/180°, `(h, w)` for 90°/270°.
    pub fn display_size(&self) -> (f64, f64) {
        if self.rotation.swaps_axes() {
            (self.page_h, self.page_w)
        } else {
            (self.page_w, self.page_h)
        }
    }

    /// Display space `(u, v)` — origin top-left, y down — to page space.
    ///
    /// | rotation | `x` | `y_from_top` |
    /// |---|---|---|
    /// | 0 | `u` | `v` |
    /// | 90 | `v` | `h − u` |
    /// | 180 | `w − u` | `h − v` |
    /// | 270 | `w − v` | `u` |
    ///
    /// then `x_pdf = x`, `y_pdf = page_h − y_from_top`.
    pub fn to_pdf(&self, u: f64, v: f64) -> PdfPoint {
        let w = self.page_w;
        let h = self.page_h;
        let (x, y_from_top) = match self.rotation {
            Rotation::R0 => (u, v),
            Rotation::R90 => (v, h - u),
            Rotation::R180 => (w - u, h - v),
            Rotation::R270 => (w - v, u),
        };
        PdfPoint::new(x, h - y_from_top)
    }

    /// Page space to display space `(u, v)` — origin top-left, y down.
    ///
    /// | rotation | `u` | `v` |
    /// |---|---|---|
    /// | 0 | `x` | `y_from_top` |
    /// | 90 | `h − y_from_top` | `x` |
    /// | 180 | `w − x` | `h − y_from_top` |
    /// | 270 | `y_from_top` | `w − x` |
    pub fn to_display(&self, point: PdfPoint) -> (f64, f64) {
        let w = self.page_w;
        let h = self.page_h;
        let x = point.x;
        let y_from_top = h - point.y;
        match self.rotation {
            Rotation::R0 => (x, y_from_top),
            Rotation::R90 => (h - y_from_top, x),
            Rotation::R180 => (w - x, h - y_from_top),
            Rotation::R270 => (y_from_top, w - x),
        }
    }

    /// Maps a display-space rectangle onto page space, returning the enclosing
    /// page-space rectangle. A rectangle is not rotation-invariant, so all four
    /// corners are mapped and the result re-normalised.
    pub fn rect_to_pdf(&self, u0: f64, v0: f64, u1: f64, v1: f64) -> PdfRect {
        let a = self.to_pdf(u0, v0);
        let b = self.to_pdf(u1, v0);
        let c = self.to_pdf(u0, v1);
        let d = self.to_pdf(u1, v1);
        PdfRect {
            llx: a.x.min(b.x).min(c.x).min(d.x),
            lly: a.y.min(b.y).min(c.y).min(d.y),
            urx: a.x.max(b.x).max(c.x).max(d.x),
            ury: a.y.max(b.y).max(c.y).max(d.y),
        }
    }
}

// ---------------------------------------------------------------------------
// Imposition
// ---------------------------------------------------------------------------

/// The one implementation of "put a page into a slot on a sheet".
///
/// Print (FR-87) is the only caller, but the transform lives here for the same
/// reason `PageTransform` does: a second copy of the matrix arithmetic would
/// place a page correctly in one feature and a fraction of a point off in the
/// other, and nothing would say which copy was wrong. `PageTransform` maps a
/// display pointer onto a page; this maps a whole page onto a sheet. They are
/// different transforms and neither may write the other's matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImpositionTransform {
    pub sheet_w: f64,
    pub sheet_h: f64,
    pub source_w: f64,
    pub source_h: f64,
    pub columns: u32,
    pub rows: u32,
    pub margin: f64,
    /// Zero-based slot column, left to right.
    pub column: u32,
    /// Zero-based slot row, **top to bottom** — display order, then converted
    /// once inside `matrix`.
    pub row: u32,
}

impl ImpositionTransform {
    pub fn new(
        sheet_w: f64,
        sheet_h: f64,
        source_w: f64,
        source_h: f64,
        columns: u32,
        rows: u32,
        margin: f64,
        column: u32,
        row: u32,
    ) -> CoreResult<Self> {
        let values = [sheet_w, sheet_h, source_w, source_h, margin];
        if values.iter().any(|value| !value.is_finite() || *value < 0.0)
            || source_w == 0.0
            || source_h == 0.0
            || columns == 0
            || rows == 0
            || column >= columns
            || row >= rows
        {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("An imposition slot is not finite or is outside the sheet."));
        }
        Ok(Self {
            sheet_w,
            sheet_h,
            source_w,
            source_h,
            columns,
            rows,
            margin,
            column,
            row,
        })
    }

    /// The available rectangle for one slot, before centring the page in it.
    pub fn slot_size(&self) -> (f64, f64) {
        (
            (self.sheet_w - 2.0 * self.margin) / f64::from(self.columns),
            (self.sheet_h - 2.0 * self.margin) / f64::from(self.rows),
        )
    }

    /// The page's rectangle after scaling and centring, in sheet page space.
    pub fn placed_rect(&self) -> PdfRect {
        let (scale, _, _, _, x, y) = self.matrix();
        PdfRect::new(x, y, x + self.source_w * scale, y + self.source_h * scale)
    }

    /// The six components of the `cm` that places the source page on the sheet.
    ///
    /// Scaling is uniform and never enlarges a page: a letter page on an A4
    /// sheet stays its own size rather than being blown up to fill the slot.
    pub fn matrix(&self) -> (f64, f64, f64, f64, f64, f64) {
        let (slot_w, slot_h) = self.slot_size();
        let scale = (slot_w / self.source_w).min(slot_h / self.source_h);
        let placed_w = self.source_w * scale;
        let placed_h = self.source_h * scale;
        let x = self.margin + f64::from(self.column) * slot_w + (slot_w - placed_w) / 2.0;
        let row_top = self.sheet_h - self.margin - f64::from(self.row) * slot_h;
        let y = row_top - slot_h + (slot_h - placed_h) / 2.0;
        (scale, 0.0, 0.0, scale, x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 595.0;
    const H: f64 = 842.0;

    fn transform(rotation: Rotation) -> PageTransform {
        PageTransform::new(rotation, W, H)
    }

    #[test]
    fn display_size_is_transposed_for_quarter_turns() {
        assert_eq!(transform(Rotation::R0).display_size(), (W, H));
        assert_eq!(transform(Rotation::R90).display_size(), (H, W));
        assert_eq!(transform(Rotation::R180).display_size(), (W, H));
        assert_eq!(transform(Rotation::R270).display_size(), (H, W));
    }

    #[test]
    fn zero_degrees_maps_display_corners_onto_page_corners() {
        let t = transform(Rotation::R0);
        // display top-left -> page top-left
        assert_eq!(t.to_pdf(0.0, 0.0), PdfPoint::new(0.0, H));
        // display top-right -> page top-right
        assert_eq!(t.to_pdf(W, 0.0), PdfPoint::new(W, H));
        // display bottom-left -> page bottom-left
        assert_eq!(t.to_pdf(0.0, H), PdfPoint::new(0.0, 0.0));
        // display bottom-right -> page bottom-right
        assert_eq!(t.to_pdf(W, H), PdfPoint::new(W, 0.0));
    }

    #[test]
    fn ninety_degrees_maps_the_transposed_display_box() {
        let t = transform(Rotation::R90);
        let (dw, dh) = t.display_size();
        assert_eq!((dw, dh), (H, W));
        // display top-left -> page bottom-left
        assert_eq!(t.to_pdf(0.0, 0.0), PdfPoint::new(0.0, 0.0));
        // display top-right -> page top-left
        assert_eq!(t.to_pdf(dw, 0.0), PdfPoint::new(0.0, H));
        // display bottom-left -> page bottom-right
        assert_eq!(t.to_pdf(0.0, dh), PdfPoint::new(W, 0.0));
        // display bottom-right -> page top-right
        assert_eq!(t.to_pdf(dw, dh), PdfPoint::new(W, H));
    }

    #[test]
    fn one_eighty_degrees_maps_corners_onto_opposite_corners() {
        let t = transform(Rotation::R180);
        assert_eq!(t.to_pdf(0.0, 0.0), PdfPoint::new(W, 0.0));
        assert_eq!(t.to_pdf(W, 0.0), PdfPoint::new(0.0, 0.0));
        assert_eq!(t.to_pdf(0.0, H), PdfPoint::new(W, H));
        assert_eq!(t.to_pdf(W, H), PdfPoint::new(0.0, H));
    }

    #[test]
    fn two_seventy_degrees_maps_the_transposed_display_box() {
        let t = transform(Rotation::R270);
        let (dw, dh) = t.display_size();
        assert_eq!((dw, dh), (H, W));
        assert_eq!(t.to_pdf(0.0, 0.0), PdfPoint::new(W, H));
        assert_eq!(t.to_pdf(dw, 0.0), PdfPoint::new(W, 0.0));
        assert_eq!(t.to_pdf(0.0, dh), PdfPoint::new(0.0, H));
        assert_eq!(t.to_pdf(dw, dh), PdfPoint::new(0.0, 0.0));
    }

    #[test]
    fn every_display_corner_stays_inside_the_page_box() {
        for rotation in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
            let t = transform(rotation);
            let (dw, dh) = t.display_size();
            let corners = [(0.0, 0.0), (dw, 0.0), (0.0, dh), (dw, dh)];
            for (u, v) in corners {
                let p = t.to_pdf(u, v);
                assert!(
                    t.page_box().expand(1e-9).contains(p),
                    "rotation {rotation:?} put display corner ({u}, {v}) at ({}, {})",
                    p.x,
                    p.y
                );
            }
        }
    }

    #[test]
    fn to_pdf_and_to_display_round_trip() {
        // A fixed set of points, deliberately not pseudo-random: a fixed set is
        // reproducible and covers the centre, the corners and the edges.
        let samples = [
            (0.0, 0.0),
            (1.0, 1.0),
            (0.5, 0.5),
            (W, H),
            (W, 0.0),
            (0.0, H),
            (W / 2.0, 0.0),
            (0.0, H / 2.0),
            (W / 3.0, H / 7.0),
            (W * 0.999, H * 0.001),
            (17.25, 611.75),
            (-0.0, -0.0),
        ];
        for rotation in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
            let t = transform(rotation);
            for sample in samples {
                let point = PdfPoint::new(sample.0, sample.1);
                let (u, v) = t.to_display(point);
                let back = t.to_pdf(u, v);
                assert!(
                    (back.x - point.x).abs() < 1e-9 && (back.y - point.y).abs() < 1e-9,
                    "rotation {rotation:?}: ({}, {}) round-tripped to ({}, {})",
                    point.x,
                    point.y,
                    back.x,
                    back.y
                );
            }
        }
    }

    #[test]
    fn display_round_trip_is_also_identity() {
        for rotation in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
            let t = transform(rotation);
            let (dw, dh) = t.display_size();
            let samples = [
                (0.0, 0.0),
                (dw, 0.0),
                (0.0, dh),
                (dw, dh),
                (dw / 2.0, dh / 2.0),
                (dw * 0.25, dh * 0.75),
            ];
            for (u, v) in samples {
                let p = t.to_pdf(u, v);
                let (bu, bv) = t.to_display(p);
                assert!(
                    (bu - u).abs() < 1e-9 && (bv - v).abs() < 1e-9,
                    "rotation {rotation:?}: ({u}, {v}) round-tripped to ({bu}, {bv})"
                );
            }
        }
    }

    #[test]
    fn rotation_has_exactly_four_values() {
        assert_eq!(Rotation::ALL_VALUES.len(), 4);
        for (index, rotation) in Rotation::ALL_VALUES.iter().enumerate() {
            assert_eq!(rotation.degrees() as usize, index * 90);
            assert_eq!(Rotation::from_degrees(index as i32 * 90), *rotation);
        }
        assert!(Rotation::try_from(45_u16).is_err());
        assert!(Rotation::try_from(450_u16).is_err());
        assert_eq!(Rotation::from_degrees(-90), Rotation::R270);
        assert_eq!(Rotation::from_degrees(450), Rotation::R90);
    }

    #[test]
    fn a_malformed_rotation_floors_after_normalising() {
        // The three cases that pin the single normaliser. They live here, beside
        // the function, rather than in the graft that calls it: the point of the
        // fix is that there is exactly one place a rotation is interpreted, so
        // there is exactly one place its behaviour is tested.
        assert_eq!(Rotation::from_degrees(45), Rotation::R0, "45 floors down, not up");
        assert_eq!(Rotation::from_degrees(-45), Rotation::R270, "-45 normalises to 315, then floors");
        assert_eq!(Rotation::from_degrees(450), Rotation::R90, "one turn plus a quarter");
        // The neighbours, so a future "round instead of floor" is caught here.
        assert_eq!(Rotation::from_degrees(89), Rotation::R0);
        assert_eq!(Rotation::from_degrees(90), Rotation::R90);
        assert_eq!(Rotation::from_degrees(359), Rotation::R270);
        assert_eq!(Rotation::from_degrees(-90), Rotation::R270);
        assert_eq!(Rotation::from_degrees(0), Rotation::R0);
    }

    #[test]
    fn rotation_composition_folds_mod_360() {
        assert_eq!(Rotation::R270.add(Rotation::R180), Rotation::R90);
        assert_eq!(Rotation::R90.add(Rotation::R90), Rotation::R180);
        assert_eq!(Rotation::R180.add(Rotation::R180), Rotation::R0);
        for rotation in Rotation::ALL_VALUES {
            assert_eq!(rotation.add(Rotation::R0), rotation);
            assert_eq!(rotation.add(rotation.inverse()), Rotation::R0);
        }
    }

    #[test]
    fn written_rotation_is_the_composed_rotation() {
        let t = PageTransform::new(Rotation::R90, W, H);
        assert_eq!(t.written_rot(), Rotation::R90);
        assert_eq!(t.written_rot().as_i64(), 90);
    }

    #[test]
    fn a_four_up_sheet_places_four_slots_without_overlap() {
        let mut rects = Vec::new();
        for row in 0..2 {
            for column in 0..2 {
                let t =
                    ImpositionTransform::new(842.0, 595.0, 595.0, 842.0, 2, 2, 0.0, column, row)
                        .expect("slot");
                rects.push((t.placed_rect(), t.matrix()));
            }
        }
        let (_, first_matrix) = rects[0];
        assert!((first_matrix.0 - 0.3533).abs() < 0.001, "{first_matrix:?}");
        for first in 0..rects.len() {
            for second in (first + 1)..rects.len() {
                let (a, _) = rects[first];
                let (b, _) = rects[second];
                let overlap = a.llx < b.urx && b.llx < a.urx && a.lly < b.ury && b.lly < a.ury;
                assert!(!overlap, "slots {first} and {second} overlap");
            }
        }
    }

    #[test]
    fn an_imposition_never_enlarges_the_source_page() {
        let t = ImpositionTransform::new(1200.0, 1200.0, 595.0, 842.0, 1, 1, 0.0, 0, 0)
            .expect("slot");
        assert!(t.matrix().0 <= 1.0);
    }

    #[test]
    fn a_slot_outside_the_grid_is_refused() {
        assert!(ImpositionTransform::new(842.0, 595.0, 595.0, 842.0, 2, 2, 0.0, 2, 0).is_err());
    }

    #[test]
    fn rect_mapping_is_normalised_for_every_rotation() {
        for rotation in Rotation::ALL_VALUES {
            let t = transform(rotation);
            let (dw, dh) = t.display_size();
            let rect = t.rect_to_pdf(dw * 0.2, dh * 0.8, dw * 0.4, dh * 0.9);
            assert!(rect.is_normalized());
            assert!(rect.is_finite());
            assert!(t.page_box().expand(1e-9).contains_rect(&rect));
        }
    }
}
