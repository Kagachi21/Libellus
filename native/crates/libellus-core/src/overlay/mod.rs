//! Overlays: a watermark, page numbers, a header or footer, Bates numbering.
//!
//! One engine, four features, because they are the same problem: place a short
//! run of text or one image at a position derived from the page box, and bake it
//! into the page's content stream. `pagenum` differs from `watermark` only in how
//! it builds its string, and Bates differs from a page number only in what the
//! string looks like.
//!
//! **Placement is resolved in display space, then mapped once.** "Bottom centre"
//! must mean the bottom of the page *as the reader sees it*, so the anchor is
//! computed against `PageTransform::display_size` and converted with
//! `to_pdf`. Computing the anchor in page space would put a bottom-centre stamp
//! on the left edge of every rotated page, which is the same class of defect as
//! the double-rotation bug and comes from the same place: two ideas about which
//! frame a coordinate lives in.
//!
//! **The text angle is the sum of two rotations**, the one the user asked for and
//! the one the page is written at. A stamp must read horizontally on screen; on a
//! page written at 90°, horizontal on screen is 90° in page space.
//!
//! **No clock in this module.** `{date}` comes from `PageContext::date`, already
//! formatted. A core function that reads the system clock is a function whose
//! output cannot be asserted in a test, and a stamp's date is the one thing a
//! reviewer checks first.
//!
//! **The output is a stream, not a file.** Appending it to a page without
//! touching the page's existing streams is the write path's job, so this module
//! never sees a document and is testable by reading bytes.

pub mod bates;
pub mod header_footer;
pub mod job;
pub mod pagenum;
pub mod stamp;
pub mod template;
pub mod watermark;
pub mod write;

use std::collections::BTreeSet;

use crate::error::{CoreError, ErrorCode};
use crate::geom::{PageTransform, PdfPoint, Rotation};

pub use bates::{BatesCounter, BatesSpec};
pub use bates::DEFAULT_FONT_SIZE as DEFAULT_BATES_FONT_SIZE;
pub use header_footer::HeaderFooterSpec;
pub use header_footer::{
    DEFAULT_FONT_SIZE as DEFAULT_HEADER_FOOTER_FONT_SIZE, DEFAULT_MARGIN_MM,
};
pub use job::{
    needs_date, WatermarkContent, WatermarkJobSpec, DEFAULT_BATES_WIDTH,
    DEFAULT_WATERMARK_ANCHOR, DEFAULT_WATERMARK_FONT_SIZE, DEFAULT_WATERMARK_OPACITY,
    MAX_BATES_WIDTH,
};
pub use pagenum::NumberSpec;
pub use pagenum::DEFAULT_FONT_SIZE as DEFAULT_PAGE_NUMBER_FONT_SIZE;
pub use stamp::StampKind;
pub use watermark::{ImageStamp, TextStamp};
pub use write::OverlayWriter;

/// The resource names live in `pdf::content`, because every stream producer uses
/// the same two. Re-exported here for the same reason as in `annot::ap`.
pub use crate::pdf::content::{ALPHA_RESOURCE, FONT_RESOURCE};

/// The one pre-apply sentence for every baked mark (FR-14).
///
/// It lives here rather than in a dialog because a watermark, a page number and
/// a quick signature all share the same consequence: once saved, Libellus has
/// no spec to undo from. Every surface reads this string, so the warning cannot
/// be softened in one of them without someone deliberately editing this line.
pub const STAMP_PERMANENCE: &str = "A baked mark cannot be removed by Libellus after saving. Save a copy if you may need to change it.";

/// One of the nine positions of the anchor grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopCentre,
    TopRight,
    MiddleLeft,
    Centre,
    MiddleRight,
    BottomLeft,
    BottomCentre,
    BottomRight,
}

impl Anchor {
    /// The nine positions in the order a reader scans a page: top row, middle
    /// row, bottom row. A form can offer this list directly instead of keeping
    /// a second list of names that would drift from `as_str`.
    pub const ALL: [Anchor; 9] = [
        Anchor::TopLeft,
        Anchor::TopCentre,
        Anchor::TopRight,
        Anchor::MiddleLeft,
        Anchor::Centre,
        Anchor::MiddleRight,
        Anchor::BottomLeft,
        Anchor::BottomCentre,
        Anchor::BottomRight,
    ];

    /// The horizontal third: `0` left, `1` centre, `2` right.
    pub fn column(self) -> u8 {
        match self {
            Anchor::TopLeft | Anchor::MiddleLeft | Anchor::BottomLeft => 0,
            Anchor::TopCentre | Anchor::Centre | Anchor::BottomCentre => 1,
            Anchor::TopRight | Anchor::MiddleRight | Anchor::BottomRight => 2,
        }
    }

    /// The name a command line or a dialog writes for this anchor.
    pub fn as_str(self) -> &'static str {
        match self {
            Anchor::TopLeft => "top-left",
            Anchor::TopCentre => "top-centre",
            Anchor::TopRight => "top-right",
            Anchor::MiddleLeft => "middle-left",
            Anchor::Centre => "centre",
            Anchor::MiddleRight => "middle-right",
            Anchor::BottomLeft => "bottom-left",
            Anchor::BottomCentre => "bottom-centre",
            Anchor::BottomRight => "bottom-right",
        }
    }

    /// The vertical third: `0` top, `1` middle, `2` bottom.
    pub fn row(self) -> u8 {
        match self {
            Anchor::TopLeft | Anchor::TopCentre | Anchor::TopRight => 0,
            Anchor::MiddleLeft | Anchor::Centre | Anchor::MiddleRight => 1,
            Anchor::BottomLeft | Anchor::BottomCentre | Anchor::BottomRight => 2,
        }
    }
}

/// Parses the nine anchor names.
///
/// The page *range* parser stays at the CLI boundary because it knows about
/// 1-based human page numbers. An anchor name has no such boundary concern, and
/// putting the names here means the value a dialog writes and the value the CLI
/// accepts cannot drift.
pub fn parse_anchor(text: &str) -> Option<Anchor> {
    match text.trim().to_ascii_lowercase().as_str() {
        "top-left" => Some(Anchor::TopLeft),
        "top-centre" => Some(Anchor::TopCentre),
        "top-right" => Some(Anchor::TopRight),
        "middle-left" => Some(Anchor::MiddleLeft),
        "centre" => Some(Anchor::Centre),
        "middle-right" => Some(Anchor::MiddleRight),
        "bottom-left" => Some(Anchor::BottomLeft),
        "bottom-centre" => Some(Anchor::BottomCentre),
        "bottom-right" => Some(Anchor::BottomRight),
        _ => None,
    }
}

/// Which pages an overlay lands on.
///
/// Indices, not a range string. The range parser is the CLI's and the viewer's,
/// and it already exists in one place; a second parser here would be the same
/// fact written twice, and the two would disagree about `1-3,` on the day someone
/// tidied one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageSelection {
    All,
    /// 0-based page indices.
    Indices(BTreeSet<u32>),
}

impl PageSelection {
    pub fn selects(&self, index: u32) -> bool {
        match self {
            PageSelection::All => true,
            PageSelection::Indices(set) => set.contains(&index),
        }
    }
}

/// What the overlay needs to know about one page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageContext {
    pub width_pt: f64,
    pub height_pt: f64,
    /// The rotation that will be written as `/Rotate`, which is the frame the
    /// reader draws in.
    pub rotation: Rotation,
    /// 1-based page number in the output document.
    pub number: u32,
    pub total: u32,
    /// The `{date}` token's value, already formatted by the caller.
    pub date: String,
}

impl PageContext {
    pub fn transform(&self) -> PageTransform {
        PageTransform::new(self.rotation, self.width_pt, self.height_pt)
    }
}

/// Where on the page, and at what angle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub anchor: Anchor,
    /// Offset from the anchor in millimetres, positive moving inward from the
    /// edge: rightwards for a left anchor, leftwards for a right one, and the
    /// same for top and bottom. Stated once here because the alternative is a
    /// sign convention every call site would have to rediscover.
    pub offset_mm: (f64, f64),
    /// Clockwise on screen, in degrees.
    pub rotation_degrees: f64,
}

impl Placement {
    pub fn new(anchor: Anchor) -> Self {
        Self {
            anchor,
            offset_mm: (0.0, 0.0),
            rotation_degrees: 0.0,
        }
    }
}

/// The thing being stamped.
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayContent {
    Text(TextStamp),
    Image(ImageStamp),
    Number(NumberSpec),
    HeaderFooter(HeaderFooterSpec),
}

/// A complete overlay: what, where, and on which pages.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlaySpec {
    pub content: OverlayContent,
    pub placement: Placement,
    pub pages: PageSelection,
    pub opacity: f64,
}

impl OverlaySpec {
    pub fn text(text: TextStamp, placement: Placement, opacity: f64) -> Self {
        Self {
            content: OverlayContent::Text(text),
            placement,
            pages: PageSelection::All,
            opacity,
        }
    }

    pub fn number(spec: NumberSpec, placement: Placement, opacity: f64) -> Self {
        Self {
            content: OverlayContent::Number(spec),
            placement,
            pages: PageSelection::All,
            opacity,
        }
    }

    pub fn image(image: ImageStamp, placement: Placement, opacity: f64) -> Self {
        Self {
            content: OverlayContent::Image(image),
            placement,
            pages: PageSelection::All,
            opacity,
        }
    }

    /// A header/footer block carries its own corner per slot, so `placement`
    /// is stored but unused by the renderer; `Anchor::TopLeft` is the neutral
    /// value a caller passes through `OverlaySpec::header_footer`.
    pub fn header_footer(spec: HeaderFooterSpec, opacity: f64) -> Self {
        Self {
            content: OverlayContent::HeaderFooter(spec),
            placement: Placement::new(Anchor::TopLeft),
            pages: PageSelection::All,
            opacity,
        }
    }
}

/// A generated overlay stream and what its resources must contain.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedOverlay {
    pub content: Vec<u8>,
    pub needs_alpha: bool,
    pub needs_font: bool,
    /// Characters WinAnsi could not represent, to be shown before applying.
    pub substitutions: usize,
}

/// Renders the overlay for one page, or `None` when this page is not selected.
///
/// `None` rather than an empty stream: an empty stream is still an object, and
/// appending one to a page changes the page's `/Contents` for no reason.
pub fn render(
    spec: &OverlaySpec,
    index: u32,
    context: &PageContext,
) -> Result<Option<RenderedOverlay>, CoreError> {
    if !spec.pages.selects(index) {
        return Ok(None);
    }
    if !spec.opacity.is_finite() || !(0.0..=1.0).contains(&spec.opacity) {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("The overlay opacity is outside 0 to 100 percent.")
            .with_detail(format!("opacity {}", spec.opacity)));
    }

    let rendered = match &spec.content {
        OverlayContent::Text(text) => {
            Some(watermark::render_text(text, &spec.placement, spec.opacity, context)?)
        }
        OverlayContent::Image(image) => Some(watermark::render_image(
            image,
            &spec.placement,
            spec.opacity,
            context,
        )?),
        OverlayContent::Number(numbers) => {
            pagenum::render(numbers, &spec.placement, spec.opacity, context)?
        }
        OverlayContent::HeaderFooter(block) => {
            header_footer::render(block, spec.opacity, context)?
        }
    };
    Ok(rendered)
}

/// Millimetres to points, the one conversion in this module.
pub fn mm_to_pt(mm: f64) -> f64 {
    mm * 72.0 / 25.4
}

/// The anchor's position in display space: origin top-left, y down.
pub(crate) fn anchor_in_display(
    placement: &Placement,
    display_width: f64,
    display_height: f64,
) -> (f64, f64) {
    let (dx, dy) = (mm_to_pt(placement.offset_mm.0), mm_to_pt(placement.offset_mm.1));
    let x = match placement.anchor.column() {
        0 => dx,
        1 => display_width / 2.0 + dx,
        _ => display_width - dx,
    };
    let y = match placement.anchor.row() {
        0 => dy,
        1 => display_height / 2.0 + dy,
        _ => display_height - dy,
    };
    (x, y)
}

/// The baseline origin for text of `width` at `font_size`, in page space.
///
/// The vertical shift is the baseline's distance from the anchor: text anchored
/// at the top hangs below it, text anchored at the bottom sits above it. Both use
/// the usual proportions of a font's box (0.75 ascent, 0.2 descent) rather than
/// the font's own metrics, because the advance-width table does not exist yet.
pub(crate) fn text_origin(
    transform: &PageTransform,
    placement: &Placement,
    width: f64,
    font_size: f64,
) -> PdfPoint {
    let (display_width, display_height) = transform.display_size();
    let (ax, ay) = anchor_in_display(placement, display_width, display_height);
    let x = match placement.anchor.column() {
        0 => ax,
        1 => ax - width / 2.0,
        _ => ax - width,
    };
    let y = match placement.anchor.row() {
        0 => ay + font_size * 0.75,
        1 => ay + font_size * 0.35,
        _ => ay - font_size * 0.2,
    };
    transform.to_pdf(x, y)
}

/// The lower-left corner of a `width` × `height` box at the anchor, in page space.
///
/// Display space grows downward, so the box's lower-left corner has the *largest*
/// display y of the four: an image anchored at the top starts one box height below
/// the anchor, not at it. Getting this wrong places a top-anchored stamp off the
/// top edge, where it renders perfectly and cannot be seen.
pub(crate) fn image_origin(
    transform: &PageTransform,
    placement: &Placement,
    width: f64,
    height: f64,
) -> PdfPoint {
    let (left, top) = image_box_in_display(transform, placement, width, height);
    transform.to_pdf(left, top + height)
}

/// The left and top edges of a `width` × `height` box at the anchor, in display
/// space. One copy of the anchor arithmetic, used by image overlays and by the
/// quick-sign writer so the two cannot place the same anchor differently.
pub(crate) fn image_box_in_display(
    transform: &PageTransform,
    placement: &Placement,
    width: f64,
    height: f64,
) -> (f64, f64) {
    let (display_width, display_height) = transform.display_size();
    let (ax, ay) = anchor_in_display(placement, display_width, display_height);
    let left = match placement.anchor.column() {
        0 => ax,
        1 => ax - width / 2.0,
        _ => ax - width,
    };
    let top = match placement.anchor.row() {
        0 => ay,
        1 => ay - height / 2.0,
        _ => ay - height,
    };
    (left, top)
}

/// The angle to draw text at, in page space.
pub(crate) fn page_angle(placement: &Placement, rotation: Rotation) -> f64 {
    placement.rotation_degrees + rotation.degrees() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 595.0;
    const H: f64 = 842.0;

    fn context(rotation: Rotation) -> PageContext {
        PageContext {
            width_pt: W,
            height_pt: H,
            rotation,
            number: 1,
            total: 10,
            date: "11 December 2026".to_string(),
        }
    }

    #[test]
    fn bottom_centre_is_the_bottom_of_an_unrotated_page() {
        let transform = context(Rotation::R0).transform();
        let origin = text_origin(&transform, &Placement::new(Anchor::BottomCentre), 100.0, 12.0);
        assert!((origin.x - (W / 2.0 - 50.0)).abs() < 1e-9);
        assert!((origin.y - 12.0 * 0.2).abs() < 1e-9);
    }

    #[test]
    fn bottom_centre_follows_the_rotation_so_it_stays_on_screen_bottom() {
        // On a page written at 90° the displayed page is H wide and W tall, and
        // the display bottom is the page's right edge. "Bottom centre" therefore
        // lands near x = W with y at the page's mid-height, which is nowhere near
        // the unrotated answer.
        let transform = context(Rotation::R90).transform();
        let origin = text_origin(&transform, &Placement::new(Anchor::BottomCentre), 0.0, 12.0);
        assert!(
            (origin.x - (W - 12.0 * 0.2)).abs() < 1e-9,
            "x comes from the rotated frame: {origin:?}"
        );
        assert!((origin.y - H / 2.0).abs() < 1e-9);
    }

    #[test]
    fn an_offset_moves_inward_from_the_edge() {
        let transform = context(Rotation::R0).transform();
        let mut placement = Placement::new(Anchor::TopLeft);
        placement.offset_mm = (10.0, 10.0);
        let origin = text_origin(&transform, &placement, 0.0, 10.0);
        let ten_mm = mm_to_pt(10.0);
        assert!((origin.x - ten_mm).abs() < 1e-9);
        assert!((origin.y - (H - ten_mm - 7.5)).abs() < 1e-9);
    }

    #[test]
    fn a_right_anchor_subtracts_the_offset_rather_than_adding_it() {
        let transform = context(Rotation::R0).transform();
        let mut placement = Placement::new(Anchor::TopRight);
        placement.offset_mm = (10.0, 0.0);
        let origin = text_origin(&transform, &placement, 0.0, 10.0);
        assert!((origin.x - (W - mm_to_pt(10.0))).abs() < 1e-9);
    }

    #[test]
    fn the_text_angle_adds_the_page_rotation() {
        let placement = Placement {
            anchor: Anchor::Centre,
            offset_mm: (0.0, 0.0),
            rotation_degrees: 45.0,
        };
        assert_eq!(page_angle(&placement, Rotation::R0), 45.0);
        assert_eq!(page_angle(&placement, Rotation::R90), 135.0);
    }

    #[test]
    fn an_unselected_page_produces_no_stream_at_all() {
        let spec = OverlaySpec {
            content: OverlayContent::Text(TextStamp::new("DRAFT")),
            placement: Placement::new(Anchor::Centre),
            pages: PageSelection::Indices([2u32].into_iter().collect()),
            opacity: 0.2,
        };
        assert!(render(&spec, 0, &context(Rotation::R0)).expect("rendered").is_none());
        assert!(render(&spec, 2, &context(Rotation::R0)).expect("rendered").is_some());
    }

    #[test]
    fn an_opacity_outside_the_range_is_refused() {
        let spec = OverlaySpec {
            content: OverlayContent::Text(TextStamp::new("DRAFT")),
            placement: Placement::new(Anchor::Centre),
            pages: PageSelection::All,
            opacity: 1.5,
        };
        assert!(render(&spec, 0, &context(Rotation::R0)).is_err());
    }

    #[test]
    fn every_anchor_name_round_trips_through_its_parser() {
        for anchor in [
            Anchor::TopLeft,
            Anchor::TopCentre,
            Anchor::TopRight,
            Anchor::MiddleLeft,
            Anchor::Centre,
            Anchor::MiddleRight,
            Anchor::BottomLeft,
            Anchor::BottomCentre,
            Anchor::BottomRight,
        ] {
            assert_eq!(parse_anchor(anchor.as_str()), Some(anchor));
        }
        assert_eq!(parse_anchor("middle center"), None);
    }

    #[test]
    fn the_anchor_grid_has_nine_distinct_positions() {
        let mut seen = Vec::new();
        for anchor in [
            Anchor::TopLeft,
            Anchor::TopCentre,
            Anchor::TopRight,
            Anchor::MiddleLeft,
            Anchor::Centre,
            Anchor::MiddleRight,
            Anchor::BottomLeft,
            Anchor::BottomCentre,
            Anchor::BottomRight,
        ] {
            seen.push((anchor.column(), anchor.row()));
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 9);
    }
}
