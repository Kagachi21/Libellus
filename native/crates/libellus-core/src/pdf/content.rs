//! The content-stream builder.
//!
//! One writer for every operator this product emits. Annotations, overlays, the
//! OCR text layer, page backgrounds and redaction all produce page content, and
//! each of them would otherwise carry its own string assembly with its own
//! number formatting and its own idea of when to wrap something in `q`/`Q`.
//!
//! **What this module does not do.** It does not decide where a mark goes, does
//! not own a page, and never touches `lopdf`. It appends operators to a buffer;
//! the caller supplies coordinates already in the target space and appends the
//! buffer to a page. That separation is what lets an appearance stream be tested
//! by reading its text with no document in sight.
//!
//! **Two formatting rules, both load-bearing.**
//!
//! - Numbers are written with at most four decimals, trailing zeros trimmed, and
//!   `-0` collapsed to `0`. A content stream is compared byte-for-byte in tests
//!   and in the per-page identity check, so `1.0000001` and `1` must not be two
//!   different streams for the same mark.
//! - Text is escaped by `textcodec`, never here. `show_text` returns the count of
//!   characters that had to be substituted, because the only correct place to
//!   show that number is the dialog where the user can still edit the text.

use std::fmt::Write as _;

use crate::geom::{PdfPoint, PdfRect};
use crate::textcodec::escape_pdf_string;

/// The font resource name a generated stream uses.
///
/// One definition for every producer. Annotations, overlays and the OCR text
/// layer all emit `/F1`, and two modules declaring the string independently is
/// two places to change and one place to forget: a stream that names a resource
/// its owner did not declare is silently ignored by every reader, which looks
/// exactly like a mark that was never written.
pub const FONT_RESOURCE: &str = "F1";

/// The graphics-state resource name a translucent stream uses, for the same
/// reason as [`FONT_RESOURCE`].
pub const ALPHA_RESOURCE: &str = "GS0";

/// Appends PDF content-stream operators to a buffer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentBuilder {
    buffer: String,
}

impl ContentBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn as_str(&self) -> &str {
        &self.buffer
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buffer.into_bytes()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// The number of bytes the stream will occupy.
    pub fn len(&self) -> usize {
        self.buffer.len()
    }

    // -----------------------------------------------------------------------
    // Graphics state
    // -----------------------------------------------------------------------

    /// `q` — push the graphics state. Every `save_state` needs a `restore_state`.
    pub fn save_state(&mut self) {
        self.buffer.push_str("q\n");
    }

    /// `Q` — pop the graphics state.
    pub fn restore_state(&mut self) {
        self.buffer.push_str("Q\n");
    }

    /// `w` — line width in points.
    pub fn set_line_width(&mut self, width: f64) {
        self.push_number(width);
        self.buffer.push_str(" w\n");
    }

    /// `rg` — non-stroking colour, components in `0.0..=1.0`.
    pub fn set_fill_colour(&mut self, r: f64, g: f64, b: f64) {
        self.push_components(&[r, g, b]);
        self.buffer.push_str(" rg\n");
    }

    /// `RG` — stroking colour.
    pub fn set_stroke_colour(&mut self, r: f64, g: f64, b: f64) {
        self.push_components(&[r, g, b]);
        self.buffer.push_str(" RG\n");
    }

    /// `/name gs` — apply a named graphics state from the page's or the
    /// appearance stream's `/Resources /ExtGState`.
    ///
    /// The builder cannot create that entry: a resource dictionary belongs to the
    /// object that owns the stream, so the caller names a state it has already
    /// registered. Passing a name that was not registered produces a stream a
    /// reader ignores, which is why the name is a parameter and not a default.
    pub fn set_graphics_state(&mut self, name: &str) {
        self.buffer.push('/');
        self.buffer.push_str(name);
        self.buffer.push_str(" gs\n");
    }

    /// `cm` — concatenate a matrix onto the current transform.
    pub fn concat_matrix(&mut self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) {
        self.push_components(&[a, b, c, d, e, f]);
        self.buffer.push_str(" cm\n");
    }

    /// `cm` — translate by `(tx, ty)`.
    pub fn translate(&mut self, tx: f64, ty: f64) {
        self.concat_matrix(1.0, 0.0, 0.0, 1.0, tx, ty);
    }

    /// `cm` — scale by `(sx, sy)`.
    pub fn scale(&mut self, sx: f64, sy: f64) {
        self.concat_matrix(sx, 0.0, 0.0, sy, 0.0, 0.0);
    }

    /// `cm` — rotate counter-clockwise by `degrees`.
    ///
    /// Counter-clockwise because page space is y-up. A caller that wants the
    /// clockwise angle a person typed passes `-degrees`, and the negation happens
    /// at that call site rather than being a second convention here.
    pub fn rotate_degrees(&mut self, degrees: f64) {
        let radians = degrees.to_radians();
        let (sin, cos) = radians.sin_cos();
        self.concat_matrix(cos, sin, -sin, cos, 0.0, 0.0);
    }

    // -----------------------------------------------------------------------
    // Paths
    // -----------------------------------------------------------------------

    pub fn move_to(&mut self, point: PdfPoint) {
        self.push_components(&[point.x, point.y]);
        self.buffer.push_str(" m\n");
    }

    pub fn line_to(&mut self, point: PdfPoint) {
        self.push_components(&[point.x, point.y]);
        self.buffer.push_str(" l\n");
    }

    pub fn curve_to(&mut self, control_a: PdfPoint, control_b: PdfPoint, end: PdfPoint) {
        self.push_components(&[control_a.x, control_a.y, control_b.x, control_b.y, end.x, end.y]);
        self.buffer.push_str(" c\n");
    }

    pub fn close_path(&mut self) {
        self.buffer.push_str("h\n");
    }

    /// `f` — fill the current path.
    pub fn fill(&mut self) {
        self.buffer.push_str("f\n");
    }

    /// `S` — stroke the current path.
    pub fn stroke(&mut self) {
        self.buffer.push_str("S\n");
    }

    /// `B` — fill and stroke.
    pub fn fill_and_stroke(&mut self) {
        self.buffer.push_str("B\n");
    }

    /// `re` then `f`.
    pub fn fill_rect(&mut self, rect: PdfRect) {
        self.append_rect(rect);
        self.fill();
    }

    /// `re W n` — intersect the clip with a rectangle and end the path without
    /// painting. FR-97's crop uses this so the hidden part of an image is not
    /// drawn.
    pub fn clip_rect(&mut self, rect: PdfRect) {
        self.append_rect(rect);
        self.buffer.push_str("W n\n");
    }

    /// `re` then `S`.
    pub fn stroke_rect(&mut self, rect: PdfRect) {
        self.append_rect(rect);
        self.stroke();
    }

    /// A four-sided path through the corners, in the order given.
    ///
    /// Used for a `/QuadPoints` fill, where the four corners are not necessarily
    /// an axis-aligned box: a highlight over a rotated run of text has a quad
    /// that no `re` can express.
    pub fn fill_polygon(&mut self, corners: &[PdfPoint]) {
        let Some(first) = corners.first() else { return };
        self.move_to(*first);
        for corner in corners.iter().skip(1) {
            self.line_to(*corner);
        }
        self.close_path();
        self.fill();
    }

    fn append_rect(&mut self, rect: PdfRect) {
        self.push_components(&[rect.llx, rect.lly, rect.width(), rect.height()]);
        self.buffer.push_str(" re\n");
    }

    // -----------------------------------------------------------------------
    // Text
    // -----------------------------------------------------------------------

    pub fn begin_text(&mut self) {
        self.buffer.push_str("BT\n");
    }

    pub fn end_text(&mut self) {
        self.buffer.push_str("ET\n");
    }

    /// `/F1 10 Tf` — select a font resource the caller has registered.
    pub fn set_font(&mut self, name: &str, size: f64) {
        self.buffer.push('/');
        self.buffer.push_str(name);
        self.buffer.push(' ');
        self.push_number(size);
        self.buffer.push_str(" Tf\n");
    }

    /// `Tm` — replace the text matrix. Not `Td`: a caller placing one line of a
    /// stamp wants an absolute position, and `Td` composes with whatever the
    /// previous line left behind.
    pub fn set_text_matrix(&mut self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) {
        self.push_components(&[a, b, c, d, e, f]);
        self.buffer.push_str(" Tm\n");
    }

    /// `Tr` — render mode. `3` draws nothing and keeps the text extractable,
    /// which is what the OCR layer needs.
    pub fn set_render_mode(&mut self, mode: u8) {
        self.buffer.push_str(&mode.to_string());
        self.buffer.push_str(" Tr\n");
    }

    /// `Tj` — show one line of text.
    ///
    /// Returns the number of characters WinAnsi could not represent. The caller
    /// shows that number; this function does not swallow it.
    pub fn show_text(&mut self, text: &str) -> usize {
        let (literal, substituted) = escape_pdf_string(text);
        self.buffer.push_str(&literal);
        self.buffer.push_str(" Tj\n");
        substituted
    }

    /// `/Span << /ActualText <FEFF…> >> BDC` — opens a marked-content span
    /// whose extracted text is `actual` regardless of the glyph order drawn
    /// inside it. FR-106 uses this so an Arabic line is drawn visually and
    /// extracted logically.
    pub fn begin_actual_text(&mut self, actual: &str) {
        self.buffer.push_str("/Span << /ActualText <FEFF");
        for unit in actual.encode_utf16() {
            let _ = write!(self.buffer, "{unit:04X}");
        }
        self.buffer.push_str("> >> BDC\n");
    }

    /// `EMC` — closes the marked-content span opened by [`begin_actual_text`].
    pub fn end_marked_content(&mut self) {
        self.buffer.push_str("EMC\n");
    }

    /// `<0041...> Tj` — show two-byte glyph ids from an embedded CID font.
    ///
    /// A literal string would be read as single-byte codes and the wrong glyphs
    /// would appear, so an embedded face has its own show operator. The caller
    /// supplies CIDs, never bytes it escaped itself.
    pub fn show_codes(&mut self, codes: &[u16]) {
        self.buffer.push('<');
        for code in codes {
            let _ = write!(self.buffer, "{code:04X}");
        }
        self.buffer.push_str("> Tj\n");
    }

    /// `TJ` — show text with a horizontal adjustment before each run.
    ///
    /// `adjust` is in thousandths of an em, the unit `TJ` uses; a negative value
    /// moves the next run right. Only the run text is escaped, never the numbers.
    /// The adjustment paired with the first run is ignored, because it would move
    /// the line's start, which is `Tm`'s job.
    pub fn show_text_adjusted(&mut self, runs: &[(String, f64)]) -> usize {
        let mut substituted = 0usize;
        self.buffer.push('[');
        for (index, (text, adjust)) in runs.iter().enumerate() {
            if index > 0 {
                self.buffer.push(' ');
                self.push_number(*adjust);
                self.buffer.push(' ');
            }
            let (literal, count) = escape_pdf_string(text);
            substituted += count;
            self.buffer.push_str(&literal);
        }
        self.buffer.push_str("] TJ\n");
        substituted
    }

    // -----------------------------------------------------------------------
    // External objects
    // -----------------------------------------------------------------------

    /// `/name Do` — paint a registered XObject.
    pub fn draw_xobject(&mut self, name: &str) {
        self.buffer.push('/');
        self.buffer.push_str(name);
        self.buffer.push_str(" Do\n");
    }

    // -----------------------------------------------------------------------
    // Numbers
    // -----------------------------------------------------------------------

    fn push_components(&mut self, values: &[f64]) {
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                self.buffer.push(' ');
            }
            self.push_number(*value);
        }
    }

    fn push_number(&mut self, value: f64) {
        self.buffer.push_str(&format_number(value));
    }
}

/// A PDF real: at most four decimals, no trailing zeros, never `-0`, never an
/// exponent.
///
/// A non-finite value becomes `0` rather than `NaN`: an operator with `NaN` in it
/// makes a reader reject the whole stream, and a mark at the origin is a bug the
/// user can see and report. The alternative is a page that renders blank with no
/// error anywhere.
pub fn format_number(value: f64) -> String {
    if !value.is_finite() || value == 0.0 {
        return "0".to_string();
    }
    let rounded = (value * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 {
        return "0".to_string();
    }
    let mut text = format!("{rounded:.4}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text.is_empty() || text == "-" {
        "0".to_string()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: f64, y: f64) -> PdfPoint {
        PdfPoint::new(x, y)
    }

    #[test]
    fn whole_numbers_lose_their_decimal_point() {
        assert_eq!(format_number(1.0), "1");
        assert_eq!(format_number(-90.0), "-90");
        assert_eq!(format_number(0.0), "0");
    }

    #[test]
    fn a_fraction_keeps_at_most_four_decimals_and_no_trailing_zeros() {
        assert_eq!(format_number(0.5), "0.5");
        assert_eq!(format_number(1.234_567), "1.2346");
        assert_eq!(format_number(10.25), "10.25");
    }

    #[test]
    fn negative_zero_is_written_as_zero() {
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(-0.000_01), "0");
    }

    #[test]
    fn a_non_finite_number_cannot_reach_the_stream() {
        assert_eq!(format_number(f64::NAN), "0");
        assert_eq!(format_number(f64::INFINITY), "0");
    }

    #[test]
    fn a_saved_state_is_always_paired_by_the_caller() {
        let mut builder = ContentBuilder::new();
        builder.save_state();
        builder.fill_rect(PdfRect::new(0.0, 0.0, 10.0, 10.0));
        builder.restore_state();
        assert_eq!(builder.as_str(), "q\n0 0 10 10 re\nf\nQ\n");
    }

    #[test]
    fn a_rectangle_is_written_as_position_and_size() {
        let mut builder = ContentBuilder::new();
        builder.stroke_rect(PdfRect::new(5.0, 7.0, 15.0, 27.0));
        assert_eq!(builder.as_str(), "5 7 10 20 re\nS\n");
    }

    #[test]
    fn text_is_escaped_and_the_substitution_count_survives() {
        let mut builder = ContentBuilder::new();
        let substituted = builder.show_text("a (b) \u{4E2D}");
        assert_eq!(substituted, 1, "the CJK character has no WinAnsi byte");
        assert!(builder.as_str().contains("a \\(b\\) \\077"));
    }

    #[test]
    fn a_right_angle_rotation_writes_a_clean_matrix() {
        let mut builder = ContentBuilder::new();
        builder.rotate_degrees(90.0);
        // cos(90°) is 6.1e-17 in binary floating point; the rounding rule is what
        // keeps it from reaching the stream as 0.0000 or worse.
        assert_eq!(builder.as_str(), "0 1 -1 0 0 0 cm\n");
    }

    #[test]
    fn a_polygon_closes_before_filling() {
        let mut builder = ContentBuilder::new();
        builder.fill_polygon(&[point(0.0, 0.0), point(10.0, 0.0), point(10.0, 5.0)]);
        assert_eq!(builder.as_str(), "0 0 m\n10 0 l\n10 5 l\nh\nf\n");
    }

    #[test]
    fn an_empty_polygon_writes_nothing() {
        let mut builder = ContentBuilder::new();
        builder.fill_polygon(&[]);
        assert!(builder.is_empty());
    }

    #[test]
    fn an_actual_text_span_writes_utf16_hex_with_a_bom() {
        let mut builder = ContentBuilder::new();
        builder.begin_actual_text("A\u{0633}");
        builder.end_marked_content();
        assert_eq!(
            builder.as_str(),
            "/Span << /ActualText <FEFF00410633> >> BDC\nEMC\n"
        );
    }

    #[test]
    fn cid_codes_are_written_as_a_hex_string() {
        let mut builder = ContentBuilder::new();
        builder.show_codes(&[0x0042, 0x0100]);
        assert_eq!(builder.as_str(), "<00420100> Tj\n");
    }

    #[test]
    fn adjusted_text_writes_one_literal_and_one_number_per_run() {
        let mut builder = ContentBuilder::new();
        builder.show_text_adjusted(&[("A".to_string(), 0.0), ("B".to_string(), -120.0)]);
        assert_eq!(builder.as_str(), "[(A) -120 (B)] TJ\n");
    }
}
