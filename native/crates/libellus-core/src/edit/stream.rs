//! Removal of glyph-showing operators from a content stream.
//!
//! This is the only implementation of that operation in the crate. FR-93 uses
//! it to make room for a reflowed block, and FR-99 uses it to make redaction
//! remove text instead of covering it. Both must agree on what a glyph operator
//! is, so there is no second copy of the tokenizer or the text-state tracker.
//! `remaining_in_rect` re-reads the edited bytes through the same pass, which is
//! the proof FR-99 needs before it writes a file.
//!
//! The stream is kept byte-for-byte except for the operators that are removed.
//! Everything else — colour, clipping, graphics-state balance, comments — stays
//! where the producer put it. A refusal leaves the file untouched.

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::{PdfPoint, PdfRect};

use super::Refusal;

/// Extra horizontal reach allowed when matching a text origin to a block.
const X_TOLERANCE_PT: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextMatrix {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl TextMatrix {
    pub fn identity() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn from_numbers(values: &[f64]) -> Self {
        Self {
            a: values[0],
            b: values[1],
            c: values[2],
            d: values[3],
            e: values[4],
            f: values[5],
        }
    }

    /// The matrix after a `Td`-style translation in text space.
    pub fn translated(self, tx: f64, ty: f64) -> Self {
        Self {
            a: self.a,
            b: self.b,
            c: self.c,
            d: self.d,
            e: self.a * tx + self.c * ty + self.e,
            f: self.b * tx + self.d * ty + self.f,
        }
    }

    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// `self · next`, the order a `cm` operand concatenates onto the CTM.
    pub fn concat(self, next: Self) -> Self {
        Self {
            a: self.a * next.a + self.c * next.b,
            b: self.b * next.a + self.d * next.b,
            c: self.a * next.c + self.c * next.d,
            d: self.b * next.c + self.d * next.d,
            e: self.a * next.e + self.c * next.f + self.e,
            f: self.b * next.e + self.d * next.f + self.f,
        }
    }

    pub fn is_axis_aligned(self) -> bool {
        self.b.abs() <= 0.01 && self.c.abs() <= 0.01
    }

    fn is_rotated(self) -> bool {
        self.b.abs() > 0.01 || self.c.abs() > 0.01
    }

    /// The rectangle a unit square maps to when this matrix is axis-aligned,
    /// unmirrored and non-degenerate. `None` otherwise, so the caller chooses
    /// which refusal to name.
    pub(crate) fn unit_square(self) -> Option<PdfRect> {
        if !self.is_axis_aligned() || self.a <= 0.0 || self.d <= 0.0 {
            return None;
        }
        let (x0, y0) = self.apply(0.0, 0.0);
        let (x1, y1) = self.apply(1.0, 1.0);
        let rect = PdfRect::from_corners(PdfPoint::new(x0, y0), PdfPoint::new(x1, y1));
        if rect.width() <= 0.0 || rect.height() <= 0.0 || !rect.is_finite() {
            return None;
        }
        Some(rect)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamEdit {
    pub bytes: Vec<u8>,
    pub removed_operators: u32,
    pub first_matrix: Option<TextMatrix>,
    pub first_font_size: f64,
}

#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Operand,
    Operator,
}

#[derive(Clone, Copy)]
struct Token {
    span: Span,
    kind: TokenKind,
}

struct Operation {
    operands: Vec<Span>,
    operator: Vec<u8>,
    start: usize,
    end: usize,
}

#[derive(Default)]
struct Guards {
    form: bool,
    clip: bool,
    rotated_text: bool,
}

#[derive(Clone, Copy)]
struct TextState {
    tm: TextMatrix,
    tlm: TextMatrix,
    leading: f64,
    size: f64,
    has_font: bool,
    in_text: bool,
}

impl Default for TextState {
    fn default() -> Self {
        Self {
            tm: TextMatrix::identity(),
            tlm: TextMatrix::identity(),
            leading: 0.0,
            size: 0.0,
            has_font: false,
            in_text: false,
        }
    }
}

impl TextState {
    fn move_line(&mut self, tx: f64, ty: f64) {
        self.tlm = self.tlm.translated(tx, ty);
        self.tm = self.tlm;
    }
}

struct Scan {
    removals: Vec<Span>,
    first: Option<(TextMatrix, f64)>,
    guards: Guards,
}

impl Scan {
    fn refuse(&self) -> CoreResult<()> {
        if self.guards.form {
            return Err(Refusal::FormXObject.error());
        }
        if self.guards.clip {
            return Err(Refusal::ClippedText.error());
        }
        if self.guards.rotated_text {
            return Err(Refusal::RotatedText.error());
        }
        Ok(())
    }
}

/// The one pass over a content stream that knows where glyphs are drawn.
///
/// Both callers need the same answer: FR-93 removes the operators of a block so
/// it can write a replacement, and FR-99 removes them so nothing can be
/// extracted. A second copy of this loop would be a second definition of "a
/// glyph-showing operator", which is the exact disagreement redaction cannot
/// afford.
fn scan(bytes: &[u8], rect: PdfRect) -> CoreResult<Scan> {
    let tokens = tokenize(bytes)?;
    let operations = group(&tokens, bytes);
    let mut state = TextState::default();
    let mut guards = Guards::default();
    let mut removals: Vec<Span> = Vec::new();
    let mut first: Option<(TextMatrix, f64)> = None;

    for op in &operations {
        match op.operator.as_slice() {
            b"Do" => guards.form = true,
            b"W" | b"W*" => guards.clip = true,
            b"BT" => {
                state = TextState::default();
                state.in_text = true;
            }
            b"ET" => state.in_text = false,
            b"Tm" => {
                let values = numbers(op, bytes);
                if values.len() >= 6 {
                    state.tm = TextMatrix::from_numbers(&values[..6]);
                    state.tlm = state.tm;
                }
            }
            b"Td" => {
                let values = numbers(op, bytes);
                if values.len() >= 2 {
                    state.move_line(values[0], values[1]);
                }
            }
            b"TD" => {
                let values = numbers(op, bytes);
                if values.len() >= 2 {
                    state.leading = -values[1];
                    state.move_line(values[0], values[1]);
                }
            }
            b"TL" => {
                if let Some(value) = numbers(op, bytes).first() {
                    state.leading = *value;
                }
            }
            b"T*" => state.move_line(0.0, -state.leading),
            b"Tf" if op.operands.iter().any(|span| is_name(&bytes[span.start..span.end])) => {
                state.has_font = true;
                if let Some(size) = numbers(op, bytes).last() {
                    state.size = *size;
                }
            }
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                if state.in_text && state.has_font && state.size > 0.0 && in_block(state.tm, state.size, rect) {
                    if state.tm.is_rotated() {
                        guards.rotated_text = true;
                    }
                    removals.push(Span {
                        start: op.start,
                        end: op.end,
                    });
                    if first.is_none() {
                        first = Some((state.tm, state.size));
                    }
                }
            }
            _ => {}
        }
    }

    Ok(Scan {
        removals,
        first,
        guards,
    })
}

/// Removes every glyph-showing operation whose text origin falls in `rect`.
pub fn remove_block_text(bytes: &[u8], rect: PdfRect) -> CoreResult<StreamEdit> {
    let scan = scan(bytes, rect)?;
    scan.refuse()?;
    if scan.removals.is_empty() {
        return Ok(StreamEdit {
            bytes: bytes.to_vec(),
            removed_operators: 0,
            first_matrix: None,
            first_font_size: 0.0,
        });
    }

    let removed_count = count(scan.removals.len());
    let mut out = Vec::with_capacity(bytes.len());
    let mut cursor = 0usize;
    for span in scan.removals {
        out.extend_from_slice(&bytes[cursor..span.start]);
        cursor = span.end;
    }
    out.extend_from_slice(&bytes[cursor..]);

    let (matrix, size) = scan.first.expect("a removal implies a first origin");
    Ok(StreamEdit {
        bytes: out,
        removed_operators: removed_count,
        first_matrix: Some(matrix),
        first_font_size: size,
    })
}

/// Re-reads edited bytes and counts glyph operators still drawn in `rect`.
///
/// Redaction calls this on the bytes it produced, before the opaque rectangle
/// is painted and before the file is written. Trusting the removal's own count
/// would prove nothing: a splice that skipped one operator would report success
/// and leave text behind.
pub fn remaining_in_rect(bytes: &[u8], rect: PdfRect) -> CoreResult<u32> {
    let scan = scan(bytes, rect)?;
    scan.refuse()?;
    Ok(count(scan.removals.len()))
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// One operator and its operand spans, for readers that track graphics state.
///
/// Exposed so FR-100 can find `cm`/`Do` through the same tokenizer. A second
/// lexer would disagree with this one on strings and inline images.
#[derive(Debug, Clone)]
pub(crate) struct ContentOperation {
    pub operator: Vec<u8>,
    pub operands: Vec<Vec<u8>>,
}

pub(crate) fn content_operations(bytes: &[u8]) -> CoreResult<Vec<ContentOperation>> {
    let tokens = tokenize(bytes)?;
    Ok(group(&tokens, bytes)
        .into_iter()
        .map(|op| ContentOperation {
            operator: op.operator,
            operands: op
                .operands
                .iter()
                .map(|span| bytes[span.start..span.end].to_vec())
                .collect(),
        })
        .collect())
}

/// One `Do` invocation: the XObject name, the CTM in force, and the byte span of
/// the whole operation so a writer can replace it in place.
pub(crate) struct XObjectDraw {
    pub name: String,
    pub matrix: TextMatrix,
    pub start: usize,
    pub end: usize,
}

/// Every `Do` in a content stream, through the one tokenizer.
///
/// FR-97 composes crop, rotate and resize into the placement matrix at the draw
/// operator. Reading the stream through this pass keeps `q`/`Q`/`cm` tracking in
/// one place, next to the glyph pass that already depends on the same lexer.
pub(crate) fn xobject_draws(bytes: &[u8]) -> CoreResult<Vec<XObjectDraw>> {
    let tokens = tokenize(bytes)?;
    let operations = group(&tokens, bytes);
    let mut ctm = TextMatrix::identity();
    let mut stack: Vec<TextMatrix> = Vec::new();
    let mut out = Vec::new();

    for op in &operations {
        match op.operator.as_slice() {
            b"q" => stack.push(ctm),
            b"Q" => ctm = stack.pop().unwrap_or_else(TextMatrix::identity),
            b"cm" => {
                let values = numbers(op, bytes);
                if values.len() >= 6 {
                    ctm = ctm.concat(TextMatrix::from_numbers(&values[..6]));
                }
            }
            b"Do" => {
                let Some(span) = op.operands.first() else {
                    continue;
                };
                let raw = &bytes[span.start..span.end];
                if raw.first() != Some(&b'/') {
                    continue;
                }
                out.push(XObjectDraw {
                    name: String::from_utf8_lossy(&raw[1..]).into_owned(),
                    matrix: ctm,
                    start: op.start,
                    end: op.end,
                });
            }
            _ => {}
        }
    }

    Ok(out)
}

/// Which structure type a marked-content span carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Paragraph,
    Figure,
}

/// One inserted marked-content sequence, in content-stream order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentMark {
    pub mcid: u32,
    pub kind: MarkKind,
}

/// The stream with marks inserted and the MCIDs that were assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkEdit {
    pub bytes: Vec<u8>,
    pub marks: Vec<ContentMark>,
}

struct MarkRange {
    start: usize,
    end: usize,
    kind: MarkKind,
}

/// Wraps each text object that actually shows glyphs in `/P <</MCID n>> BDC
/// … EMC`, and each `Do` drawing a named image in `/Figure <</MCID n>> BDC
/// … EMC`. MCIDs are assigned in stream order, which is the reading order this
/// build can claim; no geometric column detection is attempted.
///
/// The same tokenizer as the removal and XObject passes defines "a glyph-showing
/// operator" and "a `Do` name". A second lexer here would disagree with them on
/// strings and inline images.
pub fn mark_content(bytes: &[u8], image_names: &[String]) -> CoreResult<MarkEdit> {
    let tokens = tokenize(bytes)?;
    let operations = group(&tokens, bytes);
    let mut ranges: Vec<MarkRange> = Vec::new();
    let mut text_start: Option<usize> = None;
    let mut text_has_glyph = false;

    for op in &operations {
        match op.operator.as_slice() {
            b"BT" => {
                text_start = Some(op.start);
                text_has_glyph = false;
            }
            b"ET" => {
                if let Some(start) = text_start.take() {
                    if text_has_glyph {
                        ranges.push(MarkRange {
                            start,
                            end: op.end,
                            kind: MarkKind::Paragraph,
                        });
                    }
                }
            }
            b"Tj" | b"TJ" | b"'" | b"\"" if text_start.is_some() => {
                text_has_glyph = true;
            }
            b"Do" => {
                let Some(span) = op.operands.first() else {
                    continue;
                };
                let raw = &bytes[span.start..span.end];
                if !is_name(raw) {
                    continue;
                }
                let name = String::from_utf8_lossy(&raw[1..]);
                if image_names.iter().any(|image| image == name.as_ref()) {
                    ranges.push(MarkRange {
                        start: op.start,
                        end: op.end,
                        kind: MarkKind::Figure,
                    });
                }
            }
            _ => {}
        }
    }

    ranges.sort_by_key(|range| range.start);
    let mut marks: Vec<ContentMark> = Vec::new();
    let mut out = Vec::with_capacity(bytes.len() + ranges.len() * 32);
    let mut cursor = 0usize;
    for range in ranges {
        // A `Do` inside a text object is already covered by the outer mark.
        if range.start < cursor {
            continue;
        }
        let mcid = marks.len() as u32;
        let tag = match range.kind {
            MarkKind::Paragraph => "P",
            MarkKind::Figure => "Figure",
        };
        out.extend_from_slice(&bytes[cursor..range.start]);
        out.extend_from_slice(format!("/{tag} << /MCID {mcid} >> BDC\n").as_bytes());
        out.extend_from_slice(&bytes[range.start..range.end]);
        out.extend_from_slice(b"\nEMC\n");
        cursor = range.end;
        marks.push(ContentMark {
            mcid,
            kind: range.kind,
        });
    }
    out.extend_from_slice(&bytes[cursor..]);
    Ok(MarkEdit {
        bytes: out,
        marks,
    })
}

fn in_block(matrix: TextMatrix, size: f64, rect: PdfRect) -> bool {
    let (x, y) = matrix.apply(0.0, 0.0);
    let pad_y = size.max(1.0);
    x >= rect.llx - X_TOLERANCE_PT
        && x <= rect.urx + X_TOLERANCE_PT
        && y >= rect.lly - pad_y
        && y <= rect.ury + pad_y
}

fn group(tokens: &[Token], bytes: &[u8]) -> Vec<Operation> {
    let mut out = Vec::new();
    let mut operands: Vec<Span> = Vec::new();

    for token in tokens {
        if token.kind == TokenKind::Operand {
            operands.push(token.span);
            continue;
        }
        let start = operands.first().map(|span| span.start).unwrap_or(token.span.start);
        out.push(Operation {
            operands: std::mem::take(&mut operands),
            operator: bytes[token.span.start..token.span.end].to_vec(),
            start,
            end: token.span.end,
        });
    }
    out
}

fn numbers(op: &Operation, bytes: &[u8]) -> Vec<f64> {
    op.operands
        .iter()
        .filter_map(|span| parse_number(&bytes[span.start..span.end]))
        .collect()
}

fn is_name(value: &[u8]) -> bool {
    value.first() == Some(&b'/')
}

fn parse_number(value: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(value).ok()?;
    let number = text.parse::<f64>().ok()?;
    number.is_finite().then_some(number)
}

fn damaged(detail: &str) -> CoreError {
    CoreError::new(ErrorCode::Damaged)
        .with_message("A page content stream could not be read.")
        .with_detail(detail)
}

fn tokenize(bytes: &[u8]) -> CoreResult<Vec<Token>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if byte == b'%' {
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }

        let start = i;
        let kind = match byte {
            b'(' => {
                i = scan_literal(bytes, i)?;
                TokenKind::Operand
            }
            b'<' if bytes.get(i + 1) == Some(&b'<') => {
                i = scan_dict(bytes, i)?;
                TokenKind::Operand
            }
            b'<' => {
                i = scan_hex(bytes, i)?;
                TokenKind::Operand
            }
            b'[' => {
                i = scan_array(bytes, i)?;
                TokenKind::Operand
            }
            b'/' => {
                i += 1;
                while i < bytes.len() && !is_delimiter(bytes[i]) {
                    i += 1;
                }
                TokenKind::Operand
            }
            _ => {
                while i < bytes.len() && !is_delimiter(bytes[i]) {
                    i += 1;
                }
                if i == start {
                    return Err(damaged("a stray delimiter in a content stream"));
                }
                let word = &bytes[start..i];
                let is_literal = word == b"true".as_slice()
                    || word == b"false".as_slice()
                    || word == b"null".as_slice();
                if parse_number(word).is_some() || is_literal {
                    TokenKind::Operand
                } else {
                    TokenKind::Operator
                }
            }
        };
        out.push(Token {
            span: Span { start, end: i },
            kind,
        });
    }
    Ok(out)
}

fn is_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn scan_literal(bytes: &[u8], start: usize) -> CoreResult<usize> {
    let mut i = start + 1;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if depth == 0 {
        Ok(i)
    } else {
        Err(damaged("an unterminated literal string"))
    }
}

fn scan_hex(bytes: &[u8], start: usize) -> CoreResult<usize> {
    let mut i = start + 1;
    while i < bytes.len() && bytes[i] != b'>' {
        i += 1;
    }
    if i < bytes.len() {
        Ok(i + 1)
    } else {
        Err(damaged("an unterminated hex string"))
    }
}

fn scan_dict(bytes: &[u8], start: usize) -> CoreResult<usize> {
    let mut i = start + 2;
    let mut depth = 1usize;
    while i < bytes.len() {
        if bytes[i] == b'<' && bytes.get(i + 1) == Some(&b'<') {
            depth += 1;
            i += 2;
            continue;
        }
        if bytes[i] == b'>' && bytes.get(i + 1) == Some(&b'>') {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return Ok(i);
            }
            continue;
        }
        if bytes[i] == b'(' {
            i = scan_literal(bytes, i)?;
            continue;
        }
        if bytes[i] == b'<' {
            i = scan_hex(bytes, i)?;
            continue;
        }
        i += 1;
    }
    Err(damaged("an unterminated inline dictionary"))
}

fn scan_array(bytes: &[u8], start: usize) -> CoreResult<usize> {
    let mut i = start + 1;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'(' => i = scan_literal(bytes, i)?,
            b'<' if bytes.get(i + 1) == Some(&b'<') => i = scan_dict(bytes, i)?,
            b'<' => i = scan_hex(bytes, i)?,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if depth == 0 {
        Ok(i)
    } else {
        Err(damaged("an unterminated array"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> PdfRect {
        PdfRect::new(10.0, 700.0, 200.0, 720.0)
    }

    fn count_for(stream: &str, rect: PdfRect) -> u32 {
        remove_block_text(stream.as_bytes(), rect)
            .expect("a readable stream")
            .removed_operators
    }

    #[test]
    fn only_the_show_operator_at_the_block_origin_is_removed() {
        let stream = "BT /F1 10 Tf 10 705 Tm (old) Tj 10 600 Tm (keep) Tj ET\n";
        let edit = remove_block_text(stream.as_bytes(), rect()).expect("an edit");
        assert_eq!(edit.removed_operators, 1);
        assert!(String::from_utf8_lossy(&edit.bytes).contains("(keep) Tj"));
        assert!(!String::from_utf8_lossy(&edit.bytes).contains("(old) Tj"));
    }

    #[test]
    fn a_line_move_is_followed_so_the_second_line_has_its_own_origin() {
        let stream = "BT /F1 10 Tf 10 705 Tm (one) Tj 0 -12 Td (two) Tj ET\n";
        assert_eq!(count_for(stream, rect()), 1);
    }

    #[test]
    fn a_form_xobject_is_refused_before_anything_is_removed() {
        let stream = "/Fm0 Do BT /F1 10 Tf 10 705 Tm (old) Tj ET\n";
        let error = remove_block_text(stream.as_bytes(), rect()).expect_err("a refusal");
        assert_eq!(error.detail.as_deref(), Some(Refusal::FormXObject.code()));
    }

    #[test]
    fn a_clip_is_refused_before_anything_is_removed() {
        let stream = "q 10 10 100 100 re W n BT /F1 10 Tf 10 705 Tm (old) Tj ET Q\n";
        let error = remove_block_text(stream.as_bytes(), rect()).expect_err("a refusal");
        assert_eq!(error.detail.as_deref(), Some(Refusal::ClippedText.code()));
    }

    #[test]
    fn a_rotated_text_matrix_is_refused() {
        let stream = "BT /F1 10 Tf 0 1 -1 0 10 705 Tm (old) Tj ET\n";
        let error = remove_block_text(stream.as_bytes(), rect()).expect_err("a refusal");
        assert_eq!(error.detail.as_deref(), Some(Refusal::RotatedText.code()));
    }

    #[test]
    fn an_array_show_operator_is_removed_with_its_operands() {
        let stream = "BT /F1 10 Tf 10 705 Tm [(a) -120 (b)] TJ ET\n";
        let edit = remove_block_text(stream.as_bytes(), rect()).expect("an edit");
        assert!(!String::from_utf8_lossy(&edit.bytes).contains("TJ"));
    }

    #[test]
    fn an_unterminated_string_is_damaged_not_guessed() {
        let error = remove_block_text(b"BT (oops".as_slice(), rect()).expect_err("damaged");
        assert_eq!(error.code, ErrorCode::Damaged);
    }

    #[test]
    fn a_removed_glyph_is_gone_when_the_bytes_are_read_again() {
        let source = "BT /F1 10 Tf 10 705 Tm (secret) Tj 10 600 Tm (keep) Tj ET\n";
        let edited = remove_block_text(source.as_bytes(), rect())
            .expect("an edit")
            .bytes;
        assert_eq!(
            remaining_in_rect(&edited, rect()).expect("a re-read"),
            0
        );
        assert_eq!(remaining_in_rect(source.as_bytes(), rect()).expect("a read"), 1);
    }
}
