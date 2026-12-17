//! Appearance streams.
//!
//! Every annotation this product writes carries a generated `/AP`. pdfium, which
//! is our own renderer, does not synthesise one, so a mark without an appearance
//! is invisible in Libellus after reopen while visible in Acrobat: the user draws,
//! sees it, saves, and it is gone. That is the defect this module exists to
//! prevent, and it is why "the mark is drawn" and "the mark is saved" are two
//! different claims.
//!
//! **The coordinate system.** An appearance stream is drawn in its own space: the
//! origin is the annotation's lower-left corner and the `/BBox` is
//! `[0 0 width height]`. Every mark here is computed in page space, so the stream
//! opens with one `cm` that translates page coordinates into that space, and
//! nothing else subtracts the origin. One transform, one place to be wrong.
//!
//! **Resources belong to the caller.** A stream that names `/F1` or `/GS0` is only
//! legal if the object that owns the stream declares them. The names are
//! constants here, and `needs_font` / `needs_alpha` tell the writer which entries
//! it must add. A stream that names an undeclared resource is silently ignored by
//! readers, which looks exactly like a missing annotation.

use crate::error::{CoreError, ErrorCode};
use crate::pdf::content::ContentBuilder;

use super::model::{AnnotKind, Annotation, Quadding};
use super::quad::PdfQuad;

/// The resource names live in `pdf::content`, because every stream producer uses
/// the same two. Re-exported here so a caller writing an appearance does not have
/// to know where the definition sits.
pub use crate::pdf::content::{ALPHA_RESOURCE, FONT_RESOURCE};

/// A generated appearance stream and what its resources must contain.
#[derive(Debug, Clone, PartialEq)]
pub struct Appearance {
    /// `/BBox` width in points.
    pub width: f64,
    /// `/BBox` height in points.
    pub height: f64,
    pub content: Vec<u8>,
    /// True when the stream names [`ALPHA_RESOURCE`].
    pub needs_alpha: bool,
    /// The value that graphics state must carry. The stream names `/GS0` but does
    /// not contain the number, so the writer takes it from here rather than
    /// re-deriving it from the annotation, which could disagree.
    pub opacity: f64,
    /// True when the stream names [`FONT_RESOURCE`].
    pub needs_font: bool,
    /// Characters WinAnsi could not represent, to be shown before applying.
    pub substitutions: usize,
}

/// Builds the appearance for one annotation.
pub fn build(annotation: &Annotation) -> Result<Appearance, CoreError> {
    annotation.validate()?;

    let width = annotation.rect.width();
    let height = annotation.rect.height();
    let needs_alpha = annotation.opacity < 1.0;

    let mut builder = ContentBuilder::new();
    builder.save_state();
    builder.translate(-annotation.rect.llx, -annotation.rect.lly);
    if needs_alpha {
        builder.set_graphics_state(ALPHA_RESOURCE);
    }

    let (r, g, b) = annotation.colour.as_f64();
    let mut substitutions = 0usize;
    let needs_font = match &annotation.kind {
        AnnotKind::Highlight { quads } => {
            builder.set_fill_colour(r, g, b);
            for quad in quads {
                builder.fill_polygon(&quad.corners());
            }
            false
        }
        AnnotKind::StrikeOut { quads } => {
            builder.set_stroke_colour(r, g, b);
            for quad in quads {
                let (left, right) = quad.centre_line();
                builder.set_line_width(rule_thickness(*quad));
                builder.move_to(left);
                builder.line_to(right);
                builder.stroke();
            }
            false
        }
        AnnotKind::Underline { quads } => {
            builder.set_stroke_colour(r, g, b);
            for quad in quads {
                builder.set_line_width(rule_thickness(*quad));
                builder.move_to(quad.bottom_left);
                builder.line_to(quad.bottom_right);
                builder.stroke();
            }
            false
        }
        AnnotKind::TextNote { .. } => {
            // The icon is drawn as a bordered square rather than a glyph: a glyph
            // would need a symbol font, and the box is what every reader shows for
            // a note whose `/Name` it does not know.
            builder.set_fill_colour(r, g, b);
            builder.fill_rect(annotation.rect);
            builder.set_stroke_colour(0.35, 0.25, 0.0);
            builder.set_line_width(0.75);
            builder.stroke_rect(annotation.rect);
            false
        }
        AnnotKind::FreeText {
            font_size,
            quadding,
        } => {
            if !matches!(quadding, Quadding::Left) {
                return Err(CoreError::new(ErrorCode::Unsupported)
                    .with_message(
                        "Centred and right-aligned text boxes are not available yet.",
                    )
                    .with_detail(
                        "aligning text needs the Helvetica advance-width table, which is not built",
                    ));
            }
            builder.set_fill_colour(r, g, b);
            builder.begin_text();
            builder.set_font(FONT_RESOURCE, *font_size);
            let mut baseline = annotation.rect.ury - *font_size;
            for line in annotation.contents.split('\n') {
                builder.set_text_matrix(
                    1.0,
                    0.0,
                    0.0,
                    1.0,
                    annotation.rect.llx + TEXT_INSET_PT,
                    baseline,
                );
                // FR-106: an RTL line is shaped and drawn in visual order,
                // with /ActualText carrying the logical string so extraction
                // returns what the user typed.
                let prepared = crate::edit::rtl::prepare(line);
                if prepared.rtl {
                    builder.begin_actual_text(line);
                    substitutions += builder.show_text(&prepared.visual);
                    builder.end_marked_content();
                } else {
                    substitutions += builder.show_text(line);
                }
                baseline -= *font_size * LINE_HEIGHT_FACTOR;
            }
            builder.end_text();
            true
        }
        AnnotKind::Ink { strokes } => {
            builder.set_stroke_colour(r, g, b);
            for stroke in strokes {
                builder.set_line_width(stroke.width);
                let Some(first) = stroke.points.first() else {
                    continue;
                };
                builder.move_to(*first);
                for point in stroke.points.iter().skip(1) {
                    builder.line_to(*point);
                }
                builder.stroke();
            }
            false
        }
    };

    builder.restore_state();

    Ok(Appearance {
        width,
        height,
        content: builder.into_bytes(),
        needs_alpha,
        opacity: annotation.opacity,
        needs_font,
        substitutions,
    })
}

/// The line width for a strikeout or an underline over `quad`.
///
/// Proportional to the line's height so a 24 pt heading gets a visible rule and a
/// 6 pt footnote does not get a black bar, clamped at both ends because a
/// degenerate quad would otherwise produce a zero-width line that strokes nothing.
fn rule_thickness(quad: PdfQuad) -> f64 {
    (quad.bounds().height() * 0.06).clamp(0.8, 3.0)
}

/// Padding inside a free-text box, in points.
const TEXT_INSET_PT: f64 = 2.0;

/// Baseline-to-baseline distance as a multiple of the font size.
const LINE_HEIGHT_FACTOR: f64 = 1.2;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::model::{AnnotationId, InkStroke, NoteIcon};
    use crate::color::Rgb;
    use crate::geom::{PdfPoint, PdfRect};

    fn box_(llx: f64, lly: f64, urx: f64, ury: f64) -> PdfRect {
        PdfRect::new(llx, lly, urx, ury)
    }

    #[test]
    fn a_highlight_is_translated_into_appearance_space_and_asks_for_alpha() {
        let annotation = Annotation::highlight(AnnotationId(1), &[box_(10.0, 100.0, 60.0, 112.0)])
            .expect("one line");
        let appearance = build(&annotation).expect("built");
        let text = String::from_utf8(appearance.content).expect("utf-8");
        assert_eq!(appearance.width, 50.0);
        assert_eq!(appearance.height, 12.0);
        assert!(appearance.needs_alpha, "0.4 opacity needs a graphics state");
        assert!(text.starts_with("q\n1 0 0 1 -10 -100 cm\n"));
        assert!(text.contains("/GS0 gs"));
        assert!(text.contains("10 112 m"), "the quad is drawn in page coordinates: {text}");
        assert!(text.ends_with("Q\n"));
    }

    #[test]
    fn an_opaque_mark_does_not_name_a_graphics_state() {
        let annotation = Annotation::note(AnnotationId(2), box_(0.0, 0.0, 20.0, 20.0), NoteIcon::Comment);
        let appearance = build(&annotation).expect("built");
        assert!(!appearance.needs_alpha);
        let text = String::from_utf8(appearance.content).expect("utf-8");
        assert!(!text.contains(" gs"));
    }

    #[test]
    fn a_strikeout_strokes_through_the_middle_of_the_quad() {
        let annotation = Annotation::strikeout(AnnotationId(3), &[box_(0.0, 10.0, 100.0, 22.0)])
            .expect("one line");
        let appearance = build(&annotation).expect("built");
        let text = String::from_utf8(appearance.content).expect("utf-8");
        assert!(text.contains("0 16 m"), "the rule sits at the line's centre: {text}");
        assert!(text.contains("100 16 l"));
        assert!(text.contains(" S\n"));
    }

    #[test]
    fn an_underline_strokes_along_the_bottom_of_the_quad() {
        let annotation = Annotation::underline(AnnotationId(4), &[box_(0.0, 10.0, 100.0, 22.0)])
            .expect("one line");
        let appearance = build(&annotation).expect("built");
        let text = String::from_utf8(appearance.content).expect("utf-8");
        assert!(text.contains("0 10 m"));
        assert!(text.contains("100 10 l"));
    }

    #[test]
    fn free_text_asks_for_a_font_and_emits_one_line_per_newline() {
        let mut annotation = Annotation::free_text(AnnotationId(5), box_(20.0, 40.0, 200.0, 80.0), 10.0);
        annotation.contents = "first\nsecond".to_string();
        let appearance = build(&annotation).expect("built");
        assert!(appearance.needs_font);
        let text = String::from_utf8(appearance.content).expect("utf-8");
        assert_eq!(text.matches("BT\n").count(), 1);
        assert_eq!(text.matches(" Tm\n").count(), 2);
        assert!(text.contains("/F1 10 Tf"));
        assert!(text.contains("22 70 Tm"), "the first baseline is one em below the top: {text}");
    }

    #[test]
    fn an_arabic_free_text_line_is_drawn_visually_and_carries_its_logical_text() {
        let mut annotation = Annotation::free_text(AnnotationId(9), box_(20.0, 40.0, 200.0, 80.0), 12.0);
        annotation.contents = "\u{0633}\u{0644}\u{0645}".to_string();
        let appearance = build(&annotation).expect("built");
        let text = String::from_utf8(appearance.content).expect("utf-8");
        // The logical text is in the ActualText span as UTF-16 hex.
        assert!(text.contains("/ActualText <FEFF063306440645>"), "{text}");
        // The drawn run is the visual order: meem-final, lam-medial, seen-initial.
        assert!(text.contains("/Span << /ActualText"), "{text}");
        assert!(text.contains("EMC"), "{text}");
        // WinAnsi has no byte for presentation forms, and the count says so
        // rather than silently dropping them.
        assert_eq!(appearance.substitutions, 3);
    }

    #[test]
    fn centred_free_text_is_refused_rather_than_approximated() {
        let mut annotation = Annotation::free_text(AnnotationId(6), box_(0.0, 0.0, 100.0, 40.0), 10.0);
        if let AnnotKind::FreeText { quadding, .. } = &mut annotation.kind {
            *quadding = Quadding::Centre;
        }
        let error = build(&annotation).err().expect("refused");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }

    #[test]
    fn ink_writes_one_path_per_stroke() {
        let annotation = Annotation::ink(
            AnnotationId(7),
            vec![
                InkStroke::new(vec![PdfPoint::new(0.0, 0.0), PdfPoint::new(5.0, 5.0)], 2.0),
                InkStroke::new(vec![PdfPoint::new(10.0, 0.0), PdfPoint::new(15.0, 5.0)], 2.0),
            ],
        )
        .expect("two strokes");
        let appearance = build(&annotation).expect("built");
        let text = String::from_utf8(appearance.content).expect("utf-8");
        assert_eq!(text.matches(" m\n").count(), 2);
        assert_eq!(text.matches(" S\n").count(), 2);
    }

    #[test]
    fn the_rule_thickness_is_clamped_at_both_ends() {
        let tiny = PdfQuad::from_rect(&box_(0.0, 0.0, 10.0, 2.0));
        let huge = PdfQuad::from_rect(&box_(0.0, 0.0, 10.0, 200.0));
        assert_eq!(rule_thickness(tiny), 0.8);
        assert_eq!(rule_thickness(huge), 3.0);
    }

    #[test]
    fn an_invalid_annotation_is_refused_before_a_stream_exists() {
        let mut annotation = Annotation::note(AnnotationId(8), box_(0.0, 0.0, 20.0, 20.0), NoteIcon::Comment);
        annotation.colour = Rgb::BLACK;
        annotation.opacity = 2.0;
        assert!(build(&annotation).is_err());
    }
}
