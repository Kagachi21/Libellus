//! FR-95: DOCX text flow from the one paragraph model.
//!
//! The caller supplies `Vec<Vec<Block>>`, one vector of FR-92 blocks per
//! selected page. This module never clusters lines and never reads a PDF: a
//! second paragraph model would disagree with `layout.rs` on the same page.
//! Each line becomes a Word paragraph in the order the blocks already have,
//! and a page break separates selected pages.
//!
//! What is exported is editable text. Positions, columns, images and font
//! faces are not reconstructed — that would need a layout engine this product
//! does not contain. [`LAYOUT_NOT_RECONSTRUCTED`] is printed by every surface
//! that offers the export.

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::layout::Block;
use crate::{xml, zip};

/// The limit stated in the report, in one place.
pub const LAYOUT_NOT_RECONSTRUCTED: &str = "The DOCX contains editable text flow from the paragraph model. Positions, columns, images and font faces are not reconstructed.";

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The package bytes and the counts the report prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocxExport {
    pub bytes: Vec<u8>,
    pub pages: u32,
    pub blocks: u32,
    pub paragraphs: u32,
}

/// Builds a WordprocessingML package from already clustered blocks.
pub fn write(pages: &[Vec<Block>]) -> CoreResult<DocxExport> {
    if pages.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("There are no pages to export to DOCX."));
    }

    let mut body = String::new();
    let mut blocks = 0usize;
    let mut paragraphs = 0usize;
    for (page, layout) in pages.iter().enumerate() {
        if page > 0 {
            body.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>");
        }
        blocks += layout.len();
        for block in layout {
            if block.lines.is_empty() {
                for line in block.text.split('\n') {
                    paragraph(&mut body, line);
                    paragraphs += 1;
                }
            } else {
                for line in &block.lines {
                    paragraph(&mut body, &line.text);
                    paragraphs += 1;
                }
            }
        }
    }

    let mut entries = Vec::with_capacity(5);
    entries.push(("[Content_Types].xml".to_string(), content_types()));
    entries.push(("_rels/.rels".to_string(), root_rels()));
    entries.push(("word/document.xml".to_string(), document(&body)));
    entries.push(("word/styles.xml".to_string(), styles()));
    entries.push(("word/_rels/document.xml.rels".to_string(), document_rels()));

    Ok(DocxExport {
        bytes: zip::pack(entries)?,
        pages: count(pages.len()),
        blocks: count(blocks),
        paragraphs: count(paragraphs),
    })
}

fn paragraph(out: &mut String, text: &str) {
    out.push_str("<w:p><w:r><w:t xml:space=\"preserve\">");
    out.push_str(&xml::escape_text(text));
    out.push_str("</w:t></w:r></w:p>");
}

fn content_types() -> Vec<u8> {
    xml::declaration(
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
</Types>",
    )
}

fn root_rels() -> Vec<u8> {
    xml::declaration(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
</Relationships>",
    )
}

fn document_rels() -> Vec<u8> {
    xml::declaration(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
</Relationships>",
    )
}

fn styles() -> Vec<u8> {
    xml::declaration(&format!(
        "<w:styles xmlns:w=\"{W_NS}\"><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style></w:styles>"
    ))
}

fn document(body: &str) -> Vec<u8> {
    xml::declaration(&format!(
        "<w:document xmlns:w=\"{W_NS}\"><w:body>{body}</w:body></w:document>"
    ))
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::PdfRect;
    use crate::layout::{Block, Font, LayoutLine};

    fn block(text: &str) -> Block {
        let font = Font {
            name: "Helvetica".to_string(),
            size_pt: 10.0,
        };
        let lines = text
            .split('\n')
            .map(|line| LayoutLine {
                box_: PdfRect::new(0.0, 0.0, 10.0, 10.0),
                font: font.clone(),
                text: line.to_string(),
                char_count: count(line.len()),
            })
            .collect::<Vec<_>>();
        Block {
            index: 1,
            box_: PdfRect::new(0.0, 0.0, 10.0, 10.0),
            font,
            line_count: count(lines.len()),
            text: text.to_string(),
            lines,
        }
    }

    #[test]
    fn one_block_line_becomes_one_editable_paragraph() {
        let export = write(&[vec![block("Hello world")]]).expect("docx");
        let xml = String::from_utf8(export.bytes).unwrap_or_default();
        assert!(xml.contains("<w:t xml:space=\"preserve\">Hello world</w:t>"));
        assert_eq!(export.blocks, 1);
        assert_eq!(export.paragraphs, 1);
    }

    #[test]
    fn selected_pages_are_separated_by_one_page_break() {
        let export = write(&[vec![block("first")], vec![block("second")]]).expect("docx");
        let xml = String::from_utf8(export.bytes).unwrap_or_default();
        assert_eq!(xml.matches("w:type=\"page\"").count(), 1);
        assert_eq!(export.pages, 2);
        assert_eq!(export.paragraphs, 2);
    }

    #[test]
    fn exported_text_uses_the_shared_xml_escaper() {
        let export = write(&[vec![block("a & b < c")]]).expect("docx");
        let text = String::from_utf8(export.bytes).unwrap_or_default();
        assert!(text.contains("a &amp; b &lt; c"));
    }

    #[test]
    fn an_empty_export_is_refused() {
        assert_eq!(write(&[]).err().map(|error| error.code), Some(ErrorCode::EmptyPlan));
    }

    #[test]
    fn the_package_is_a_zip_archive() {
        let export = write(&[vec![block("x")]]).expect("docx");
        assert!(export.bytes.starts_with(&0x0403_4b50u32.to_le_bytes()));
    }
}
