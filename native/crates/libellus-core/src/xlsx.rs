//! FR-96: XLSX package from proposed table structure.
//!
//! This module consumes `TableExtract` and writes one sheet per selected page.
//! It does not inspect the PDF, group lines or decide what a table is: those
//! decisions belong to `table.rs`, and both read the same FR-92 blocks. Cells
//! use inline strings, so no shared-string table can go stale when one sheet
//! changes.
//!
//! The archive writer and the XML escaper are shared with the other Office
//! exporters. Package parts are deterministic for identical input.

use std::fmt::Write as _;

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::table::TableExtract;
use crate::{xml, zip};

const SHEET_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const DOC_REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const PKG_CONTENT_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XlsxExport {
    pub bytes: Vec<u8>,
    pub sheets: u32,
    pub tables: u32,
    pub rows: u32,
    pub columns: u32,
    pub untabulated_blocks: u32,
}

/// Builds a workbook from already proposed table rows.
pub fn write(extract: &TableExtract) -> CoreResult<XlsxExport> {
    if extract.sheets.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("There are no sheets to write to XLSX."));
    }

    let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(5 + extract.sheets.len());
    entries.push(("[Content_Types].xml".to_string(), content_types(extract.sheets.len())));
    entries.push(("_rels/.rels".to_string(), root_rels()));
    entries.push(("xl/workbook.xml".to_string(), workbook(extract.sheets.len())));
    entries.push(("xl/_rels/workbook.xml.rels".to_string(), workbook_rels(extract.sheets.len())));
    entries.push(("xl/styles.xml".to_string(), styles()));

    for (index, sheet) in extract.sheets.iter().enumerate() {
        let number = index + 1;
        entries.push((format!("xl/worksheets/sheet{number}.xml"), worksheet(sheet.rows.iter())));
    }

    Ok(XlsxExport {
        bytes: zip::pack(entries)?,
        sheets: count(extract.sheets.len()),
        tables: extract.tables,
        rows: extract.rows,
        columns: extract.columns,
        untabulated_blocks: extract.untabulated_blocks,
    })
}

fn content_types(sheet_count: usize) -> Vec<u8> {
    let mut body = format!(
        "<Types xmlns=\"{PKG_CONTENT_NS}\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>"
    );
    for number in 1..=sheet_count {
        let _ = write!(
            body,
            "<Override PartName=\"/xl/worksheets/sheet{number}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        );
    }
    body.push_str("</Types>");
    xml::declaration(&body)
}

fn root_rels() -> Vec<u8> {
    xml::declaration(&format!(
        "<Relationships xmlns=\"{PKG_REL_NS}\"><Relationship Id=\"rId1\" Type=\"{DOC_REL_NS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
    ))
}

fn workbook(sheet_count: usize) -> Vec<u8> {
    let mut body = format!("<workbook xmlns=\"{SHEET_NS}\" xmlns:r=\"{DOC_REL_NS}\"><sheets>");
    for number in 1..=sheet_count {
        let name = xml::escape_text(&format!("Page {number}"));
        let _ = write!(
            body,
            "<sheet name=\"{name}\" sheetId=\"{number}\" r:id=\"rId{number}\"/>"
        );
    }
    body.push_str("</sheets></workbook>");
    xml::declaration(&body)
}

fn workbook_rels(sheet_count: usize) -> Vec<u8> {
    let mut body = format!("<Relationships xmlns=\"{PKG_REL_NS}\">");
    for number in 1..=sheet_count {
        let _ = write!(
            body,
            "<Relationship Id=\"rId{number}\" Type=\"{DOC_REL_NS}/worksheet\" Target=\"worksheets/sheet{number}.xml\"/>"
        );
    }
    body.push_str("</Relationships>");
    xml::declaration(&body)
}

fn styles() -> Vec<u8> {
    xml::declaration(&format!(
        "<styleSheet xmlns=\"{SHEET_NS}\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"1\"><fill><patternFill patternType=\"none\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"1\"><xf/></cellXfs></styleSheet>"
    ))
}

fn worksheet<'a>(rows: impl Iterator<Item = &'a Vec<String>>) -> Vec<u8> {
    let mut body = format!("<worksheet xmlns=\"{SHEET_NS}\"><sheetData>");
    for (row_index, cells) in rows.enumerate() {
        let row_number = row_index + 1;
        let _ = write!(body, "<row r=\"{row_number}\">");
        for (column_index, text) in cells.iter().enumerate() {
            let reference = format!("{}{row_number}", column_letters(column_index));
            let _ = write!(
                body,
                "<c r=\"{reference}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                xml::escape_text(text)
            );
        }
        body.push_str("</row>");
    }
    body.push_str("</sheetData></worksheet>");
    xml::declaration(&body)
}

fn column_letters(mut index: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    out.iter().rev().collect()
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::TableSheet;

    fn extract() -> TableExtract {
        TableExtract {
            sheets: vec![TableSheet {
                page: 1,
                columns: 2,
                rows: vec![vec!["Name".to_string(), "Ali".to_string()]],
            }],
            tables: 1,
            rows: 1,
            columns: 2,
            untabulated_blocks: 0,
        }
    }

    #[test]
    fn a_proposed_row_becomes_an_inline_string_row() {
        let export = write(&extract()).expect("xlsx");
        let text = String::from_utf8(export.bytes).unwrap_or_default();
        assert!(text.contains("<c r=\"A1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">Name</t>"));
        assert!(text.contains("<c r=\"B1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">Ali</t>"));
    }

    #[test]
    fn the_workbook_has_one_sheet_per_page() {
        let export = write(&extract()).expect("xlsx");
        let text = String::from_utf8(export.bytes).unwrap_or_default();
        assert!(text.contains("<sheet name=\"Page 1\" sheetId=\"1\" r:id=\"rId1\"/>"));
        assert_eq!(export.sheets, 1);
    }

    #[test]
    fn column_references_continue_past_z() {
        assert_eq!(column_letters(0), "A");
        assert_eq!(column_letters(25), "Z");
        assert_eq!(column_letters(26), "AA");
    }

    #[test]
    fn markup_in_a_cell_is_escaped() {
        let mut input = extract();
        input.sheets[0].rows[0][1] = "a & b".to_string();
        let text = String::from_utf8(write(&input).expect("xlsx").bytes).unwrap_or_default();
        assert!(text.contains("a &amp; b"));
    }

    #[test]
    fn an_empty_workbook_is_refused() {
        let empty = TableExtract {
            sheets: Vec::new(),
            tables: 0,
            rows: 0,
            columns: 0,
            untabulated_blocks: 0,
        };
        assert_eq!(write(&empty).err().map(|error| error.code), Some(ErrorCode::EmptyPlan));
    }
}
