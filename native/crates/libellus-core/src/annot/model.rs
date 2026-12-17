//! The annotation model.
//!
//! Six kinds, and the kind carries its own geometry. That is the decision this
//! module makes: a highlight has quads, an ink stroke has points, and a note has
//! neither. Flattening them into one struct with three optional payloads would
//! let a highlight exist without a quad, which is a state the writer would then
//! have to check for at every use.
//!
//! **All geometry is in unrotated page space**, points, y up. It is stored that
//! way and never transformed when a page's `/Rotate` changes: a conforming reader
//! applies the rotation to the page and its annotations together, so transforming
//! the geometry as well would move a mark off the page. The only transform is at
//! the UI boundary, in `geom::PageTransform`, and it is not repeated here.
//!
//! **Not `serde`.** Annotations are not persisted in the session file: they are
//! imported from the document on open and written back on save, and the file is
//! the only storage. Deriving `Serialize` before that is decided would invent a
//! persisted shape nobody has agreed to, and a shape on disk is the most
//! expensive thing in this product to change later.

use crate::color::Rgb;
use crate::error::{CoreError, ErrorCode};
use crate::geom::{PdfPoint, PdfRect};

use super::quad::PdfQuad;

/// The size a free-text box uses when a caller has no preference.
pub const DEFAULT_FREE_TEXT_FONT_SIZE: f64 = 10.0;

/// An annotation's identity: the serial written into `/NM` as `libellus:<n>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct AnnotationId(pub u64);

impl AnnotationId {
    /// The `/NM` string this id is written as.
    pub fn nm(self) -> String {
        super::format_nm(self.0)
    }
}

/// `/Q` — how a free-text box aligns its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quadding {
    #[default]
    Left,
    Centre,
    Right,
}

impl Quadding {
    pub fn as_i64(self) -> i64 {
        match self {
            Quadding::Left => 0,
            Quadding::Centre => 1,
            Quadding::Right => 2,
        }
    }
}

/// `/Name` on a sticky note: the icon a reader draws in place of the note.
///
/// Only the six names every reader knows are offered. A custom icon would need an
/// appearance stream of our own, which is a different feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoteIcon {
    #[default]
    Comment,
    Note,
    Help,
    NewParagraph,
    Paragraph,
    Insert,
}

impl NoteIcon {
    pub fn as_pdf_name(self) -> &'static str {
        match self {
            NoteIcon::Comment => "Comment",
            NoteIcon::Note => "Note",
            NoteIcon::Help => "Help",
            NoteIcon::NewParagraph => "NewParagraph",
            NoteIcon::Paragraph => "Paragraph",
            NoteIcon::Insert => "Insert",
        }
    }
}

/// One freehand stroke: the points in the order the pointer visited them, and the
/// width the user drew with.
#[derive(Debug, Clone, PartialEq)]
pub struct InkStroke {
    pub points: Vec<PdfPoint>,
    pub width: f64,
}

impl InkStroke {
    pub fn new(points: Vec<PdfPoint>, width: f64) -> Self {
        Self { points, width }
    }

    /// The box this stroke occupies, widened by half the line width on each side
    /// so the stroke is inside its own bounds rather than straddling them.
    pub fn bounds(&self) -> Option<PdfRect> {
        let first = self.points.first()?;
        let mut llx = first.x;
        let mut lly = first.y;
        let mut urx = first.x;
        let mut ury = first.y;
        for point in self.points.iter().skip(1) {
            llx = llx.min(point.x);
            lly = lly.min(point.y);
            urx = urx.max(point.x);
            ury = ury.max(point.y);
        }
        let half = self.width / 2.0;
        Some(PdfRect::new(llx - half, lly - half, urx + half, ury + half))
    }
}

/// What kind of mark this is, and the geometry only that kind has.
#[derive(Debug, Clone, PartialEq)]
pub enum AnnotKind {
    /// Text markup drawn through the quads, translucent.
    Highlight { quads: Vec<PdfQuad> },
    StrikeOut { quads: Vec<PdfQuad> },
    Underline { quads: Vec<PdfQuad> },
    /// A sticky note: an icon on the page and a body in `/Contents`.
    TextNote { icon: NoteIcon },
    /// A text box drawn on the page.
    FreeText { font_size: f64, quadding: Quadding },
    /// Freehand ink.
    Ink { strokes: Vec<InkStroke> },
}

impl AnnotKind {
    /// The `/Subtype` this kind writes.
    pub fn subtype(&self) -> &'static str {
        match self {
            AnnotKind::Highlight { .. } => "Highlight",
            AnnotKind::StrikeOut { .. } => "StrikeOut",
            AnnotKind::Underline { .. } => "Underline",
            AnnotKind::TextNote { .. } => "Text",
            AnnotKind::FreeText { .. } => "FreeText",
            AnnotKind::Ink { .. } => "Ink",
        }
    }

    /// True for the three kinds that carry `/QuadPoints`.
    pub fn is_markup(&self) -> bool {
        matches!(
            self,
            AnnotKind::Highlight { .. } | AnnotKind::StrikeOut { .. } | AnnotKind::Underline { .. }
        )
    }

    fn quads(&self) -> Option<&[PdfQuad]> {
        match self {
            AnnotKind::Highlight { quads }
            | AnnotKind::StrikeOut { quads }
            | AnnotKind::Underline { quads } => Some(quads),
            _ => None,
        }
    }
}

/// One annotation, complete.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    pub id: AnnotationId,
    pub kind: AnnotKind,
    /// The enclosing rectangle in page space. Derived from the kind's geometry by
    /// the constructors, and never allowed to disagree with it.
    pub rect: PdfRect,
    pub colour: Rgb,
    /// `/CA` for markup and `/ca` for a filled shape, in `0.0..=1.0`.
    pub opacity: f64,
    /// `/T`. Empty means the reader shows its own default, which is what an
    /// unattributed mark should show rather than "Libellus".
    pub author: String,
    /// `/Contents`. Empty for a bare highlight, which is legitimate.
    pub contents: String,
    /// `/CreationDate`, already in PDF date form. Formatting belongs to
    /// `textcodec`, so this is carried as written rather than as a `SystemTime`
    /// that would be reformatted at every use.
    pub created: String,
    /// Whether the comment is marked resolved. PDF has no standard resolved
    /// flag, so this is carried on our own dictionaries as
    /// `/LibellusResolved true`; a foreign annotation reads as unresolved.
    pub resolved: bool,
}

impl Annotation {
    /// A highlight over the given line boxes.
    pub fn highlight(id: AnnotationId, boxes: &[PdfRect]) -> Result<Self, CoreError> {
        Self::markup(id, AnnotKind::Highlight { quads: super::quad::quads_from_line_boxes(boxes) })
    }

    /// A strikeout over the given line boxes.
    pub fn strikeout(id: AnnotationId, boxes: &[PdfRect]) -> Result<Self, CoreError> {
        Self::markup(id, AnnotKind::StrikeOut { quads: super::quad::quads_from_line_boxes(boxes) })
    }

    /// An underline under the given line boxes.
    pub fn underline(id: AnnotationId, boxes: &[PdfRect]) -> Result<Self, CoreError> {
        Self::markup(id, AnnotKind::Underline { quads: super::quad::quads_from_line_boxes(boxes) })
    }

    fn markup(id: AnnotationId, kind: AnnotKind) -> Result<Self, CoreError> {
        let quads = kind.quads().unwrap_or_default();
        let rect = super::quad::bounds_of(quads).ok_or_else(|| {
            CoreError::new(ErrorCode::InvalidPlan)
                .with_message("A text mark needs at least one line of text under it.")
                .with_detail("no non-empty line boxes were given")
        })?;
        Ok(Self {
            id,
            kind,
            rect,
            colour: Rgb::HIGHLIGHT_YELLOW,
            opacity: 0.4,
            author: String::new(),
            contents: String::new(),
            created: String::new(),
            resolved: false,
        })
    }

    /// A sticky note at `rect`, which is the icon's box.
    pub fn note(id: AnnotationId, rect: PdfRect, icon: NoteIcon) -> Self {
        Self {
            id,
            kind: AnnotKind::TextNote { icon },
            rect,
            colour: Rgb::new(255, 205, 60),
            opacity: 1.0,
            author: String::new(),
            contents: String::new(),
            created: String::new(),
            resolved: false,
        }
    }

    /// A text box at `rect`, 10 pt unless the caller says otherwise.
    pub fn free_text(id: AnnotationId, rect: PdfRect, font_size: f64) -> Self {
        Self {
            id,
            kind: AnnotKind::FreeText {
                font_size,
                quadding: Quadding::Left,
            },
            rect,
            colour: Rgb::BLACK,
            opacity: 1.0,
            author: String::new(),
            contents: String::new(),
            created: String::new(),
            resolved: false,
        }
    }

    /// Freehand ink. The rectangle is the union of the strokes' bounds.
    pub fn ink(id: AnnotationId, strokes: Vec<InkStroke>) -> Result<Self, CoreError> {
        let mut bounds: Option<PdfRect> = None;
        for stroke in &strokes {
            let Some(next) = stroke.bounds() else { continue };
            bounds = Some(match bounds {
                None => next,
                Some(current) => PdfRect::new(
                    current.llx.min(next.llx),
                    current.lly.min(next.lly),
                    current.urx.max(next.urx),
                    current.ury.max(next.ury),
                ),
            });
        }
        let rect = bounds.ok_or_else(|| {
            CoreError::new(ErrorCode::InvalidPlan)
                .with_message("An ink mark needs at least one stroke with a point in it.")
                .with_detail("every stroke was empty")
        })?;
        Ok(Self {
            id,
            kind: AnnotKind::Ink { strokes },
            rect,
            colour: Rgb::RED,
            opacity: 1.0,
            author: String::new(),
            contents: String::new(),
            created: String::new(),
            resolved: false,
        })
    }

    /// The `/Subtype` this annotation writes.
    pub fn subtype(&self) -> &'static str {
        self.kind.subtype()
    }

    /// Refuses a mark that could not be written faithfully.
    ///
    /// This checks the annotation against itself, not against the page: whether
    /// the mark lies inside its page is invariant I8 and is enforced in
    /// `pdf::save`, which is the only place that has the page's box.
    pub fn validate(&self) -> Result<(), CoreError> {
        if !self.rect.is_finite() || !self.rect.is_normalized() {
            return Err(self.refusal("its rectangle is inverted or not finite"));
        }
        if self.rect.width() <= 0.0 || self.rect.height() <= 0.0 {
            return Err(self.refusal("its rectangle has no area"));
        }
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err(self.refusal("its opacity is outside 0..1"));
        }
        match &self.kind {
            AnnotKind::Highlight { quads }
            | AnnotKind::StrikeOut { quads }
            | AnnotKind::Underline { quads } => {
                if quads.is_empty() {
                    return Err(self.refusal("a text mark has no quads"));
                }
                for quad in quads {
                    if !quad.to_array().iter().all(|value| value.is_finite()) {
                        return Err(self.refusal("a quad is not finite"));
                    }
                }
            }
            AnnotKind::FreeText { font_size, .. } => {
                if !font_size.is_finite() || !(4.0..=72.0).contains(font_size) {
                    return Err(self.refusal("its font size is outside 4..72 points"));
                }
            }
            AnnotKind::Ink { strokes } => {
                if strokes.is_empty() {
                    return Err(self.refusal("an ink mark has no strokes"));
                }
                for stroke in strokes {
                    if stroke.points.len() < 2 {
                        return Err(self.refusal("an ink stroke has fewer than two points"));
                    }
                    if !stroke.width.is_finite() || stroke.width <= 0.0 {
                        return Err(self.refusal("an ink stroke has no width"));
                    }
                }
            }
            AnnotKind::TextNote { .. } => {}
        }
        Ok(())
    }

    fn refusal(&self, reason: &str) -> CoreError {
        CoreError::new(ErrorCode::InvalidPlan)
            .with_message(format!("The annotation {} cannot be written.", self.id.nm()))
            .with_detail(reason.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_(llx: f64, lly: f64, urx: f64, ury: f64) -> PdfRect {
        PdfRect::new(llx, lly, urx, ury)
    }

    #[test]
    fn a_highlight_takes_its_rectangle_from_its_quads() {
        let annotation = Annotation::highlight(
            AnnotationId(1),
            &[box_(10.0, 100.0, 200.0, 112.0), box_(10.0, 86.0, 180.0, 98.0)],
        )
        .expect("two lines");
        assert_eq!(annotation.rect, box_(10.0, 86.0, 200.0, 112.0));
        assert_eq!(annotation.subtype(), "Highlight");
        assert_eq!(annotation.opacity, 0.4);
        assert!(annotation.validate().is_ok());
    }

    #[test]
    fn a_markup_with_no_lines_is_refused_rather_than_given_an_empty_rect() {
        let error = Annotation::highlight(AnnotationId(2), &[]).err().expect("refused");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
    }

    #[test]
    fn ink_bounds_include_half_the_stroke_width() {
        let stroke = InkStroke::new(
            vec![PdfPoint::new(10.0, 10.0), PdfPoint::new(30.0, 20.0)],
            4.0,
        );
        let bounds = stroke.bounds().expect("two points");
        assert_eq!(bounds, box_(8.0, 8.0, 32.0, 22.0));
    }

    #[test]
    fn an_ink_mark_with_one_point_per_stroke_is_refused() {
        let annotation = Annotation::ink(
            AnnotationId(3),
            vec![InkStroke::new(vec![PdfPoint::new(1.0, 1.0)], 2.0)],
        )
        .expect("bounds exist");
        assert!(annotation.validate().is_err());
    }

    #[test]
    fn an_opacity_outside_the_range_is_refused() {
        let mut annotation = Annotation::note(AnnotationId(4), box_(0.0, 0.0, 20.0, 20.0), NoteIcon::Comment);
        annotation.opacity = 1.5;
        assert!(annotation.validate().is_err());
        annotation.opacity = 0.25;
        assert!(annotation.validate().is_ok());
    }

    #[test]
    fn an_inverted_rectangle_is_refused() {
        let annotation = Annotation::free_text(AnnotationId(5), box_(10.0, 10.0, 0.0, 0.0), 10.0);
        assert!(annotation.validate().is_err());
    }

    #[test]
    fn a_free_text_size_outside_the_supported_range_is_refused() {
        let annotation = Annotation::free_text(AnnotationId(6), box_(0.0, 0.0, 100.0, 20.0), 2.0);
        assert!(annotation.validate().is_err());
    }

    #[test]
    fn the_subtype_names_are_the_ones_pdf_uses() {
        assert_eq!(AnnotKind::TextNote { icon: NoteIcon::Comment }.subtype(), "Text");
        assert_eq!(
            AnnotKind::FreeText { font_size: 10.0, quadding: Quadding::Left }.subtype(),
            "FreeText"
        );
        assert_eq!(NoteIcon::NewParagraph.as_pdf_name(), "NewParagraph");
        assert_eq!(Quadding::Right.as_i64(), 2);
    }

    #[test]
    fn a_colour_converts_to_unit_components_and_back_to_hex() {
        let (r, g, b) = Rgb::new(255, 128, 0).as_f64();
        assert!((r - 1.0).abs() < f64::EPSILON);
        assert!((g - 128.0 / 255.0).abs() < 1e-12);
        assert_eq!(b, 0.0);
        assert_eq!(Rgb::new(255, 128, 0).to_hex(), "#FF8000");
    }
}
