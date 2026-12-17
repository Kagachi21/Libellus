//! WinAnsi transliteration and PDF string escaping.
//!
//! The invariant this module protects: **a character that cannot be represented
//! is counted, never silently dropped.** A "CONFIDENTIAL" stamp that quietly
//! loses a letter is worse than one that shows a `?`, and both are worse than a
//! dialog that says "3 characters were substituted" before the user commits. So
//! `transliterate` returns the substituted count alongside the text, and every
//! caller that shows text to a user is expected to show that number.
//!
//! Why transliterate at all: overlays and metadata are written with base-14
//! Helvetica in `WinAnsiEncoding`, which is the only encoding every reader is
//! required to provide and the only one whose byte values need no `ToUnicode` map
//! (ADR-09). Embedding a Unicode font would mean shipping a TTF, which cannot be
//! authored in this environment and would be a second binary asset to license.
//!
//! Two functions, two jobs, and the difference matters:
//!
//! - `escape_pdf_literal` escapes PDF *syntax* only. It assumes the text is
//!   already representable; anything that is not becomes `?`.
//! - `escape_pdf_string` transliterates first, then escapes, and returns the whole
//!   `( … )` literal together with the substitution count.
//!
//! The same file owns the inverse direction, because a second table is a second
//! thing to be wrong. `decode_pdf_text` reads a PDF text value — UTF-16BE when it
//! carries a byte-order mark, WinAnsi otherwise — and `winansi_char` is the
//! byte-to-character table `winansi_byte` implies. Anything that reads a Title or
//! an Author goes through them, so there is exactly one place where a byte becomes
//! a character.

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// The WinAnsi (CP1252) byte for `character`, or `None` when there is none.
///
/// `0x20..=0x7E` and `0xA0..=0xFF` map to themselves; the `0x80..=0x9F` range is
/// where CP1252 differs from Latin-1, so those code points are listed explicitly.
/// Tab, line feed and carriage return are representable and are included so that
/// `escape_pdf_literal` writes them as octal rather than replacing them with a
/// question mark. Other control bytes are refused: nothing in a watermark, a page
/// number or a metadata field has a use for them, and emitting one raw inside a
/// PDF literal string is legal but unreadable.
pub fn winansi_byte(character: char) -> Option<u8> {
    let code = character as u32;
    match code {
        0x09 | 0x0A | 0x0D => Some(code as u8),
        0x20..=0x7E => Some(code as u8),
        0xA0..=0xFF => Some(code as u8),
        0x20AC => Some(0x80), // euro
        0x201A => Some(0x82), // single low quotation mark
        0x0192 => Some(0x83), // florin
        0x201E => Some(0x84), // double low quotation mark
        0x2026 => Some(0x85), // ellipsis
        0x2020 => Some(0x86), // dagger
        0x2021 => Some(0x87), // double dagger
        0x02C6 => Some(0x88), // circumflex
        0x2030 => Some(0x89), // per mille
        0x0160 => Some(0x8A), // S caron
        0x2039 => Some(0x8B), // single left angle quote
        0x0152 => Some(0x8C), // OE
        0x017D => Some(0x8E), // Z caron
        0x2018 => Some(0x91), // left single quotation mark
        0x2019 => Some(0x92), // right single quotation mark
        0x201C => Some(0x93), // left double quotation mark
        0x201D => Some(0x94), // right double quotation mark
        0x2022 => Some(0x95), // bullet
        0x2013 => Some(0x96), // en dash
        0x2014 => Some(0x97), // em dash
        0x02DC => Some(0x98), // small tilde
        0x2122 => Some(0x99), // trade mark
        0x0161 => Some(0x9A), // s caron
        0x203A => Some(0x9B), // single right angle quote
        0x0153 => Some(0x9C), // oe
        0x017E => Some(0x9E), // z caron
        0x0178 => Some(0x9F), // Y diaeresis
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

/// The character a WinAnsi (CP1252) byte stands for.
///
/// The inverse of [`winansi_byte`] for every byte that has one, and the identity
/// for `0x00..=0x7F`. Bytes with no CP1252 assignment (`0x81`, `0x8D`, `0x8F`,
/// `0x90`, `0x9D`) fall through to their Latin-1 code point, which is what every
/// reader does with them; the alternative — refusing the whole string — would lose
/// a document's title over one bad byte.
pub fn winansi_char(byte: u8) -> char {
    let code: u32 = match byte {
        0x80 => 0x20AC, // euro
        0x82 => 0x201A, // single low quotation mark
        0x83 => 0x0192, // florin
        0x84 => 0x201E, // double low quotation mark
        0x85 => 0x2026, // ellipsis
        0x86 => 0x2020, // dagger
        0x87 => 0x2021, // double dagger
        0x88 => 0x02C6, // circumflex
        0x89 => 0x2030, // per mille
        0x8A => 0x0160, // S caron
        0x8B => 0x2039, // single left angle quote
        0x8C => 0x0152, // OE
        0x8E => 0x017D, // Z caron
        0x91 => 0x2018, // left single quotation mark
        0x92 => 0x2019, // right single quotation mark
        0x93 => 0x201C, // left double quotation mark
        0x94 => 0x201D, // right double quotation mark
        0x95 => 0x2022, // bullet
        0x96 => 0x2013, // en dash
        0x97 => 0x2014, // em dash
        0x98 => 0x02DC, // small tilde
        0x99 => 0x2122, // trade mark
        0x9A => 0x0161, // s caron
        0x9B => 0x203A, // single right angle quote
        0x9C => 0x0153, // oe
        0x9E => 0x017E, // z caron
        0x9F => 0x0178, // Y diaeresis
        other => other as u32,
    };
    char::from_u32(code).unwrap_or('\u{FFFD}')
}

/// Decodes a PDF text value.
///
/// Three cases, in order:
///
/// 1. a `FE FF` byte-order mark means UTF-16BE;
/// 2. an `EF BB BF` mark means UTF-8, which is not legal in PDF but appears in
///    files written by tools that forgot that, so it is read rather than rejected;
/// 3. anything else is WinAnsi, which is what a `Literal` string with no mark
///    almost always is.
///
/// Undecodable input degrades to replacement characters instead of an error:
/// metadata is decoration, and a title is not worth refusing a document over.
pub fn decode_pdf_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return decode_utf16_be(bytes.get(2..).unwrap_or_default());
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(bytes.get(3..).unwrap_or_default()).into_owned();
    }

    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        out.push(winansi_char(*byte));
    }
    out
}

/// Big-endian UTF-16 to a `String`, pairing bytes two at a time.
///
/// An odd trailing byte is dropped: it cannot be half a code unit, and inventing
/// one would put a stray character at the end of every truncated title.
fn decode_utf16_be(bytes: &[u8]) -> String {
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len() / 2);
    let mut index = 0usize;
    while index + 1 < bytes.len() {
        let high = bytes.get(index).copied().unwrap_or(0) as u16;
        let low = bytes.get(index + 1).copied().unwrap_or(0) as u16;
        units.push((high << 8) | low);
        index += 2;
    }
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// Encodes `text` as a PDF text string in UTF-16BE with a byte-order mark.
///
/// The mirror of [`decode_pdf_text`]'s first case: `FE FF`, then big-endian code
/// units, surrogate pairs included for anything outside the basic plane. This is
/// the encoding `native/docs/ARCHITECTURE.md` §2.2 assigns to metadata, because
/// metadata is the one field a user types in their own language — a WinAnsi
/// transliteration of a title is a wrong title, not a degraded one, and the
/// alternative in this crate is a `?` where a character used to be.
///
/// A literal string rather than a hex string: both are legal PDF, and a literal is
/// what every writer this crate has looked at produces.
pub fn encode_utf16be(text: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = Vec::with_capacity(2 + text.len().saturating_mul(2));
    bytes.push(0xFE);
    bytes.push(0xFF);
    for unit in text.encode_utf16() {
        bytes.push((unit >> 8) as u8);
        bytes.push((unit & 0xFF) as u8);
    }
    bytes
}

// ---------------------------------------------------------------------------
// Transliteration table
// ---------------------------------------------------------------------------

/// A replacement for a character WinAnsi cannot represent, when a sensible one
/// exists. Multi-character replacements are allowed so a ligature becomes the two
/// letters it stands for.
fn replacement_for(character: char) -> Option<&'static str> {
    match character {
        // Typographic characters that WinAnsi lacks but that have an obvious
        // ASCII spelling. Note that the em dash, en dash, the curly quotes and the
        // non-breaking space are *in* WinAnsi and never reach this table: fidelity
        // beats substitution wherever the encoding allows it.
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2015}' | '\u{2212}' => Some("-"),
        '\u{201F}' => Some("\""),
        '\u{2032}' => Some("'"),
        '\u{2033}' => Some("\""),
        '\u{2007}' | '\u{2008}' | '\u{2009}' | '\u{200A}' | '\u{202F}' => Some(" "),
        '\u{200B}' | '\u{FEFF}' => Some(""),
        // Latin ligatures.
        '\u{FB00}' => Some("ff"),
        '\u{FB01}' => Some("fi"),
        '\u{FB02}' => Some("fl"),
        '\u{FB03}' => Some("ffi"),
        '\u{FB04}' => Some("ffl"),
        '\u{FB05}' => Some("st"),
        '\u{FB06}' => Some("st"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Transliteration
// ---------------------------------------------------------------------------

/// Rewrites `text` so that every remaining character has a WinAnsi byte.
///
/// Returns the rewritten text and the number of source characters that were
/// **substituted or dropped**. A character WinAnsi can represent is passed
/// through unchanged; a character it cannot represent becomes its documented
/// replacement, or `?` when there is none. The count is what the overlay dialog
/// shows before the user commits.
pub fn transliterate(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut substituted = 0usize;

    for character in text.chars() {
        if winansi_byte(character).is_some() {
            out.push(character);
            continue;
        }
        substituted += 1;
        match replacement_for(character) {
            Some(replacement) => out.push_str(replacement),
            None => out.push('?'),
        }
    }

    (out, substituted)
}

// ---------------------------------------------------------------------------
// Escaping
// ---------------------------------------------------------------------------

/// Escapes the body of a PDF literal string.
///
/// `\`, `(` and `)` are the three characters PDF syntax reserves inside a literal
/// string. Everything outside `0x20..=0x7E` is written as a three-digit octal
/// escape, which is legal, unambiguous, and legible in a hex dump. A character
/// with no WinAnsi byte becomes `?` (`\077`): this function escapes, it does not
/// transliterate, and silently emitting a byte that means something else would be
/// worse than a question mark.
pub fn escape_pdf_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);

    for character in text.chars() {
        match winansi_byte(character) {
            Some(b'\\') => out.push_str("\\\\"),
            Some(b'(') => out.push_str("\\("),
            Some(b')') => out.push_str("\\)"),
            Some(byte) if (0x20..=0x7E).contains(&byte) => out.push(byte as char),
            Some(byte) => push_octal(&mut out, byte),
            None => push_octal(&mut out, b'?'),
        }
    }

    out
}

/// Transliterates, escapes and wraps: the whole `( … )` literal, plus the count
/// of substituted characters.
///
/// The count is returned rather than logged because the only correct place to
/// show it is the dialog where the user can still change the text.
pub fn escape_pdf_string(text: &str) -> (String, usize) {
    let (transliterated, substituted) = transliterate(text);
    let body = escape_pdf_literal(&transliterated);
    let mut out = String::with_capacity(body.len() + 2);
    out.push('(');
    out.push_str(&body);
    out.push(')');
    (out, substituted)
}

/// Writes `\ddd`, exactly three digits, no leading zero suppression.
fn push_octal(out: &mut String, byte: u8) {
    out.push('\\');
    out.push((b'0' + ((byte >> 6) & 0o3)) as char);
    out.push((b'0' + ((byte >> 3) & 0o7)) as char);
    out.push((b'0' + (byte & 0o7)) as char);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_passes_through_with_no_substitutions() {
        let (text, substituted) = transliterate("CONFIDENTIAL");
        assert_eq!(text, "CONFIDENTIAL");
        assert_eq!(substituted, 0);
    }

    #[test]
    fn characters_winansi_has_are_preserved_rather_than_replaced() {
        // The em dash, the curly quotes and the ellipsis are all in WinAnsi, so
        // they keep their own byte and cost nothing.
        let (text, substituted) = transliterate("a\u{2014}b\u{2019}c\u{201C}d\u{201D}e\u{2026}");
        assert_eq!(text, "a\u{2014}b\u{2019}c\u{201C}d\u{201D}e\u{2026}");
        assert_eq!(substituted, 0);
        assert_eq!(winansi_byte('\u{2014}'), Some(0x97));
        assert_eq!(winansi_byte('\u{2019}'), Some(0x92));
        assert_eq!(winansi_byte('\u{20AC}'), Some(0x80));
    }

    #[test]
    fn a_ligature_expands_and_counts_once() {
        let (text, substituted) = transliterate("of\u{FB01}ce");
        assert_eq!(text, "office");
        assert_eq!(substituted, 1);
    }

    #[test]
    fn an_unrepresentable_character_becomes_a_question_mark_and_is_counted() {
        let (text, substituted) = transliterate("\u{4E2D}\u{6587}");
        assert_eq!(text, "??");
        assert_eq!(substituted, 2);
    }

    #[test]
    fn latin_one_letters_keep_their_own_byte() {
        assert_eq!(winansi_byte('é'), Some(0xE9));
        let (text, substituted) = transliterate("café");
        assert_eq!(text, "café");
        assert_eq!(substituted, 0);
    }

    #[test]
    fn literal_escaping_covers_the_three_reserved_characters() {
        assert_eq!(escape_pdf_literal("a(b)c\\"), "a\\(b\\)c\\\\");
        assert_eq!(escape_pdf_literal("plain"), "plain");
    }

    #[test]
    fn literal_escaping_writes_high_bytes_as_octal() {
        // 0xE9 is 233, which is 0351 in octal.
        assert_eq!(escape_pdf_literal("é"), "\\351");
        assert_eq!(escape_pdf_literal("a\tb"), "a\\011b");
        // A character with no WinAnsi byte becomes the octal for '?'.
        assert_eq!(escape_pdf_literal("\u{4E2D}"), "\\077");
    }

    #[test]
    fn a_pdf_string_is_wrapped_and_reports_substitutions() {
        let (literal, substituted) = escape_pdf_string("plain");
        assert_eq!(literal, "(plain)");
        assert_eq!(substituted, 0);

        let (literal, substituted) = escape_pdf_string("a(b)c");
        assert_eq!(literal, "(a\\(b\\)c)");
        assert_eq!(substituted, 0);

        let (literal, substituted) = escape_pdf_string("50\u{4E2D}");
        assert_eq!(literal, "(50\\077)");
        assert_eq!(substituted, 1);
    }

    #[test]
    fn a_winansi_byte_decodes_to_the_character_it_was_encoded_from() {
        // Round trip every character the encoder accepts, which is the only way to
        // prove the two tables agree without listing 224 pairs by hand.
        for code in 0x00u32..=0x10FFFFu32 {
            let character = match char::from_u32(code) {
                Some(character) => character,
                None => continue,
            };
            let byte = match winansi_byte(character) {
                Some(byte) => byte,
                None => continue,
            };
            assert_eq!(
                winansi_char(byte),
                character,
                "byte {byte:#04x} decoded to the wrong character"
            );
        }
    }

    #[test]
    fn the_cp1252_punctuation_range_decodes_to_punctuation() {
        assert_eq!(winansi_char(0x97), '\u{2014}');
        assert_eq!(winansi_char(0x92), '\u{2019}');
        assert_eq!(winansi_char(0x80), '\u{20AC}');
        // Bytes with no CP1252 assignment fall through to their code point.
        assert_eq!(winansi_char(0x81), '\u{0081}');
    }

    #[test]
    fn a_literal_string_decodes_as_winansi() {
        // 0xE9 is e-acute in WinAnsi and in Latin-1, so this pins the common case.
        assert_eq!(decode_pdf_text(&[b'c', b'a', b'f', 0xE9]), "café");
        assert_eq!(decode_pdf_text(b"plain"), "plain");
        assert_eq!(decode_pdf_text(b""), "");
    }

    #[test]
    fn a_byte_order_mark_selects_utf16be() {
        // FE FF then "AB" then a euro sign (U+20AC).
        let bytes = [0xFE, 0xFF, 0x00, 0x41, 0x00, 0x42, 0x20, 0xAC];
        assert_eq!(decode_pdf_text(&bytes), "AB\u{20AC}");
    }

    #[test]
    fn an_odd_utf16_tail_is_dropped_rather_than_invented() {
        let bytes = [0xFE, 0xFF, 0x00, 0x41, 0x00];
        assert_eq!(decode_pdf_text(&bytes), "A");
    }

    #[test]
    fn a_utf8_byte_order_mark_is_tolerated() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("naïve".as_bytes());
        assert_eq!(decode_pdf_text(&bytes), "naïve");
    }
}
