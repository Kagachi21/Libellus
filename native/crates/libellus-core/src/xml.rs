//! The one XML text escaper for generated Office packages.
//!
//! DOCX and XLSX both embed extracted text in XML. Two escapers would differ
//! on controls or on apostrophes, and one of the two packages would then be
//! unreadable in Word or Excel while its report still said it was written.

/// Escapes the five XML markup characters and drops controls that XML 1.0
/// forbids. A control left in the text makes the whole part unreadable, which
/// is worse than losing one glyph in an export that already states a limit.
pub fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// The XML declaration written once for every generated part.
pub fn declaration(body: &str) -> Vec<u8> {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>{body}").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_characters_are_escaped() {
        assert_eq!(
            escape_text("a & b < c > d \"e\" 'f'"),
            "a &amp; b &lt; c &gt; d &quot;e&quot; &apos;f&apos;"
        );
    }

    #[test]
    fn forbidden_controls_are_dropped() {
        assert_eq!(escape_text("a\u{0}b\u{1f}c"), "abc");
    }
}
