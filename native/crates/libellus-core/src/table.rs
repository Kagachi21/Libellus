//! FR-96: propose table rows and columns from FR-92 blocks.
//!
//! The blocks arrive already clustered by `layout.rs`. This module only reads
//! their boxes and text; it never groups characters into lines again. A column
//! is a cluster of left edges, and a row is a set of blocks whose vertical
//! ranges overlap. A row needs two distinct columns before it is proposed as
//! table structure, so a single paragraph is not silently turned into a
//! one-cell table.
//!
//! The result is a proposal with counts, not an accuracy claim. Text that does
//! not align with a proposed row is reported as untabulated and left out of the
//! sheet rather than being placed in an invented cell.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::layout::Block;

/// What the report shows instead of an accuracy percentage.
pub const TABLE_DETECTION_LIMITATION: &str = "Table detection proposes rows and columns from aligned text blocks. It is a suggestion, not an accuracy claim; free text outside a proposed table stays untabulated.";

/// Two left edges within this many points belong to the same column.
const COLUMN_TOLERANCE_PT: f64 = 6.0;
/// A vertical overlap must cover at least this fraction of the shorter block
/// for the two to share a row.
const ROW_OVERLAP_FRACTION: f64 = 0.5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSheet {
    /// 1-based page number.
    pub page: u32,
    /// Proposed columns for this page. A row has one cell per column.
    pub columns: u32,
    /// Proposed rows, each with one cell per column.
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableExtract {
    pub sheets: Vec<TableSheet>,
    /// Pages with at least one proposed row.
    pub tables: u32,
    pub rows: u32,
    /// The largest column count proposed on any page.
    pub columns: u32,
    pub untabulated_blocks: u32,
}

/// Proposes structure from one vector of blocks per selected page.
pub fn detect(pages: &[Vec<Block>]) -> CoreResult<TableExtract> {
    if pages.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("There are no pages to inspect for tables."));
    }

    let mut sheets = Vec::with_capacity(pages.len());
    let mut rows = 0usize;
    let mut columns = 0usize;
    let mut tables = 0usize;
    let mut untabulated = 0usize;

    for (index, blocks) in pages.iter().enumerate() {
        let edges = column_edges(blocks);
        let groups = row_groups(blocks);
        let mut sheet_rows: Vec<Vec<String>> = Vec::new();
        let mut page_untabulated = 0usize;

        for group in &groups {
            let mut cells = vec![String::new(); edges.len()];
            let mut used = BTreeSet::new();
            let mut unmatched = 0usize;
            for block in group {
                match nearest_edge(&edges, block.box_.llx) {
                    Some(column) => {
                        used.insert(column);
                        cells[column] = block.text.replace('\n', " ");
                    }
                    None => unmatched += 1,
                }
            }
            if used.len() >= 2 {
                sheet_rows.push(cells);
            } else {
                unmatched = group.len();
            }
            page_untabulated += unmatched;
        }

        let proposed_columns = if sheet_rows.is_empty() {
            0
        } else {
            edges.len()
        };
        if !sheet_rows.is_empty() {
            tables += 1;
            rows += sheet_rows.len();
            columns = columns.max(proposed_columns);
        }
        untabulated += page_untabulated;
        sheets.push(TableSheet {
            page: index as u32 + 1,
            columns: count(proposed_columns),
            rows: sheet_rows,
        });
    }

    Ok(TableExtract {
        sheets,
        tables: count(tables),
        rows: count(rows),
        columns: count(columns),
        untabulated_blocks: count(untabulated),
    })
}

fn column_edges(blocks: &[Block]) -> Vec<f64> {
    let mut lefts: Vec<f64> = blocks.iter().map(|block| block.box_.llx).collect();
    lefts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let mut edges: Vec<f64> = Vec::new();
    for left in lefts {
        if !left.is_finite() {
            continue;
        }
        match edges.last() {
            Some(last) if left - *last <= COLUMN_TOLERANCE_PT => {}
            _ => edges.push(left),
        }
    }
    edges
}

fn nearest_edge(edges: &[f64], left: f64) -> Option<usize> {
    if !left.is_finite() {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    for (index, edge) in edges.iter().enumerate() {
        let distance = (left - *edge).abs();
        if distance <= COLUMN_TOLERANCE_PT && best.map_or(true, |(_, previous)| distance < previous) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

fn row_groups(blocks: &[Block]) -> Vec<Vec<&Block>> {
    let mut sorted: Vec<&Block> = blocks.iter().collect();
    sorted.sort_by(|a, b| {
        b.box_
            .ury
            .partial_cmp(&a.box_.ury)
            .unwrap_or(Ordering::Equal)
            .then_with(|| {
                a.box_
                    .llx
                    .partial_cmp(&b.box_.llx)
                    .unwrap_or(Ordering::Equal)
            })
    });

    let mut groups: Vec<(f64, f64, Vec<&Block>)> = Vec::new();
    for block in sorted {
        let top = block.box_.ury;
        let bottom = block.box_.lly;
        if !top.is_finite() || !bottom.is_finite() || top <= bottom {
            continue;
        }
        let group = groups
            .iter_mut()
            .find(|entry| overlaps(entry.0, entry.1, top, bottom));
        match group {
            Some((group_top, group_bottom, items)) => {
                *group_top = (*group_top).max(top);
                *group_bottom = (*group_bottom).min(bottom);
                items.push(block);
            }
            None => groups.push((top, bottom, vec![block])),
        }
    }
    groups.into_iter().map(|(_, _, items)| items).collect()
}

fn overlaps(top_a: f64, bottom_a: f64, top_b: f64, bottom_b: f64) -> bool {
    let shared_top = top_a.min(top_b);
    let shared_bottom = bottom_a.max(bottom_b);
    let shared = shared_top - shared_bottom;
    let shorter = (top_a - bottom_a).min(top_b - bottom_b);
    shared > 0.0 && shorter > 0.0 && shared >= shorter * ROW_OVERLAP_FRACTION
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::PdfRect;
    use crate::layout::Font;

    fn block(text: &str, left: f64, bottom: f64) -> Block {
        let font = Font {
            name: "Helvetica".to_string(),
            size_pt: 10.0,
        };
        Block {
            index: 1,
            box_: PdfRect::new(left, bottom, left + 40.0, bottom + 10.0),
            font,
            line_count: 1,
            text: text.to_string(),
            lines: Vec::new(),
        }
    }

    #[test]
    fn two_aligned_blocks_become_one_row_of_two_columns() {
        let found = detect(&[vec![block("Name", 10.0, 700.0), block("Ali", 90.0, 700.0)]])
            .expect("detect");
        assert_eq!(found.tables, 1);
        assert_eq!(found.rows, 1);
        assert_eq!(found.columns, 2);
        assert_eq!(found.sheets[0].rows[0], vec!["Name", "Ali"]);
        assert_eq!(found.untabulated_blocks, 0);
    }

    #[test]
    fn two_vertical_pairs_become_two_rows() {
        let found = detect(&[vec![
            block("Name", 10.0, 700.0),
            block("Ali", 90.0, 700.0),
            block("City", 10.0, 680.0),
            block("Padang", 90.0, 680.0),
        ]])
        .expect("detect");
        assert_eq!(found.rows, 2);
        assert_eq!(found.columns, 2);
    }

    #[test]
    fn a_lone_paragraph_is_not_a_table() {
        let found = detect(&[vec![block("only text", 10.0, 700.0)]]).expect("detect");
        assert_eq!(found.tables, 0);
        assert_eq!(found.rows, 0);
        assert_eq!(found.untabulated_blocks, 1);
    }

    #[test]
    fn an_empty_export_is_refused() {
        assert_eq!(detect(&[]).err().map(|error| error.code), Some(ErrorCode::EmptyPlan));
    }
}
