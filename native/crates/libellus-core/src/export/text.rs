//! Plain-text, Markdown, RTF and HTML export (FR-20, FR-21, FR-58, FR-59).
//!
//! The input is one string per page, already extracted through `TextProvider`.
//! Nothing here re-clusters lines or invents headings: the text content of every
//! format is the same text, and the difference is only the wrapper each format
//! requires. That is what makes "the RTF text equals the txt output, with page
//! breaks as `\page`" and "one `<section>` per page, no invented headings" true
//! by construction rather than by a test that has to keep up with two copies of
//! the formatting logic.

/// The one sentence every text-export report carries.
pub const TEXT_EXPORT_LIMITATION: &str = "Text export writes the extracted text as it was read, in line order. It does not reconstruct columns or reading order, and it performs no OCR: a scanned page with no text layer exports as empty.";

/// One output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFormat {
    /// Plain text: pages separated by a blank line.
    Txt,
    /// Markdown: pages separated by a horizontal rule.
    Markdown,
    /// Rich Text Format: `{\rtf1` header, `\page` between pages.
    Rtf,
    /// HTML: one `<section>` per page, escaped paragraphs.
    Html,
}

impl TextFormat {
    /// Every format, in the order the CLI help lists them.
    pub const ALL: [TextFormat; 4] = [
        TextFormat::Txt,
        TextFormat::Markdown,
        TextFormat::Rtf,
        TextFormat::Html,
    ];

    /// Parses the CLI spelling. Accepts `text` for `txt` and `markdown` for `md`.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "txt" | "text" => Some(TextFormat::Txt),
            "md" | "markdown" => Some(TextFormat::Markdown),
            "rtf" => Some(TextFormat::Rtf),
            "html" | "htm" => Some(TextFormat::Html),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TextFormat::Txt => "txt",
            TextFormat::Markdown => "md",
            TextFormat::Rtf => "rtf",
            TextFormat::Html => "html",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            TextFormat::Txt => "txt",
            TextFormat::Markdown => "md",
            TextFormat::Rtf => "rtf",
            TextFormat::Html => "html",
        }
    }
}

/// Renders `pages` in `format`.
///
/// `pages` is indexed by page order; an empty page is rendered as an empty
/// section/paragraph rather than dropped, so the page count of the output
/// matches the page count of the input.
pub fn render(pages: &[String], format: TextFormat) -> String {
    match format {
        TextFormat::Txt => render_txt(pages),
        TextFormat::Markdown => render_markdown(pages),
        TextFormat::Rtf => render_rtf(pages),
        TextFormat::Html => render_html(pages),
    }
}

fn render_txt(pages: &[String]) -> String {
    let mut out = String::new();
    for (index, page) in pages.iter().enumerate() {
        if index > 0 {
            out.push_str("\n\n");
        }
        out.push_str(page.trim_end());
    }
    out
}

fn render_markdown(pages: &[String]) -> String {
    let mut out = String::new();
    for (index, page) in pages.iter().enumerate() {
        if index > 0 {
            out.push_str("\n\n---\n\n");
        }
        out.push_str(page.trim_end());
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn render_rtf(pages: &[String]) -> String {
    let mut out = String::from("{\\rtf1\\ansi\\deff0\n");
    for (page_index, page) in pages.iter().enumerate() {
        if page_index > 0 {
            out.push_str("\\page\n");
        }
        for (line_index, line) in page.lines().enumerate() {
            if line_index > 0 {
                out.push_str("\\par\n");
            }
            out.push_str(&escape_rtf(line));
        }
        out.push('\n');
    }
    out.push('}');
    out
}

fn render_html(pages: &[String]) -> String {
    let mut out = String::from(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Document</title>\n</head>\n<body>\n",
    );
    for page in pages {
        out.push_str("<section>\n");
        for line in page.lines() {
            out.push_str("<p>");
            out.push_str(&escape_html(line));
            out.push_str("</p>\n");
        }
        out.push_str("</section>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}

/// Escapes text for RTF: `\`, `{` and `}` are control characters, and anything
/// outside ASCII is written as a `\uN?` Unicode escape over UTF-16 code units.
fn escape_rtf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\t' => out.push_str("\\tab "),
            c if (' '..='~').contains(&c) => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let signed = *unit as i32;
                    let signed = if signed > 32767 { signed - 65536 } else { signed };
                    out.push_str(&format!("\\u{signed}?"));
                }
            }
        }
    }
    out
}

/// Escapes text for HTML element content.
fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages() -> Vec<String> {
        vec![
            "First line\nSecond line".to_string(),
            "Page two".to_string(),
        ]
    }

    #[test]
    fn txt_separates_pages_with_a_blank_line() {
        let text = render(&pages(), TextFormat::Txt);
        assert_eq!(text, "First line\nSecond line\n\nPage two");
    }

    #[test]
    fn rtf_starts_with_the_rtf_header_and_breaks_pages() {
        let text = render(&pages(), TextFormat::Rtf);
        assert!(text.starts_with("{\\rtf1"));
        assert!(text.ends_with('}'));
        assert!(text.contains("\\page"));
        assert!(text.contains("First line\\par\nSecond line"));
        assert!(text.contains("Page two"));
    }

    #[test]
    fn rtf_escapes_braces_and_backslashes() {
        let text = render(&["a {b} \\ c".to_string()], TextFormat::Rtf);
        assert!(text.contains("a \\{b\\} \\\\ c"));
    }

    #[test]
    fn html_has_one_section_per_page_and_no_invented_headings() {
        let text = render(&pages(), TextFormat::Html);
        assert_eq!(text.matches("<section>").count(), 2);
        assert_eq!(text.matches("</section>").count(), 2);
        assert!(!text.contains("<h1"));
        assert!(text.contains("<p>First line</p>"));
        assert!(text.contains("<p>Page two</p>"));
    }

    #[test]
    fn html_escapes_markup_in_the_text() {
        let text = render(&["a < b & c".to_string()], TextFormat::Html);
        assert!(text.contains("<p>a &lt; b &amp; c</p>"));
    }

    #[test]
    fn markdown_separates_pages_with_a_rule() {
        let text = render(&pages(), TextFormat::Markdown);
        assert!(text.contains("\n\n---\n\n"));
        assert!(text.contains("Page two"));
    }

    #[test]
    fn every_format_name_parses_and_prints_itself() {
        for format in TextFormat::ALL {
            assert_eq!(TextFormat::parse(format.as_str()), Some(format));
        }
        assert_eq!(TextFormat::parse("text"), Some(TextFormat::Txt));
        assert_eq!(TextFormat::parse("markdown"), Some(TextFormat::Markdown));
        assert_eq!(TextFormat::parse("pdf"), None);
    }
}
