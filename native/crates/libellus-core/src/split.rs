//! Planning for the size and bookmark split modes (FR-42, FR-43).
//!
//! The range split (`--ranges`) is a pure plan operation: the caller says which
//! pages go in which file. The two modes here decide the boundaries instead:
//!
//! - **By size** measures each candidate output through the same
//!   validate → load → graft → serialise steps as the write path
//!   (`pdf::save::measure_document`) and never writes a byte. A greedy binary
//!   search finds the largest page range that fits the target, so the split is
//!   decided on the size the file will actually have rather than on an estimate.
//!   A single page that alone exceeds the target is written alone and flagged
//!   `oversized`; the alternative — refusing the split — would leave a user with
//!   a 200-page scan and no way to split it at all.
//! - **By bookmark** cuts at the page each outline entry at a chosen level
//!   points at. The first entry's segment starts at its page, the last runs to
//!   the end of the document, and two entries on the same page are refused
//!   because the first segment would be empty.

use std::collections::BTreeSet;

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::job::Segment;
use crate::pdf::outline::OutlineNode;
use crate::pdf::save::measure_document;
use crate::plan::DocumentModel;
use crate::store::SourceStore;

/// The one sentence every split report carries for the two boundary modes.
pub const SPLIT_LIMITATION: &str = "A size split measures each candidate file through the single write path and never writes while deciding; the measured size includes the grafted pages and the metadata, so it matches the bytes written for the same range. A bookmark split cuts at the pages the outline entries at the chosen level point at; pages before the first entry are not in any output.";

/// One 1-based inclusive range as a person typed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRange {
    pub first: u32,
    pub last: u32,
    /// The token exactly as written, so an error can quote it back.
    pub token: String,
}

/// Parses `1-10,11-24,25` into ascending, non-overlapping ranges.
///
/// A gap is allowed. An overlap is refused because two ranges covering one page
/// would produce two files containing that page. The CLI and the Tools dialog
/// both call this function, so there is one grammar for a range list.
pub fn parse_ranges(text: &str, page_count: u32) -> CoreResult<Vec<PageRange>> {
    if text.trim().is_empty() {
        return Err(CoreError::new(ErrorCode::InvalidPlan).with_message(
            "The page ranges are empty. Give at least one, for example 1-10,11-24,25.",
        ));
    }

    let mut ranges: Vec<PageRange> = Vec::new();
    let mut previous_last: Option<u32> = None;
    for token in text.split(',') {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err(CoreError::new(ErrorCode::InvalidPlan).with_message(format!(
                "The page ranges contain an empty entry: `{text}` has two commas in a row or a trailing comma."
            )));
        }
        let (first, last) = parse_one_range(trimmed, page_count)?;
        if let Some(previous) = previous_last {
            if first <= previous {
                return Err(CoreError::new(ErrorCode::InvalidPlan).with_message(format!(
                    "The range `{trimmed}` overlaps the range before it: page {first} is already covered. Ranges must ascend without overlapping."
                )));
            }
        }
        previous_last = Some(last);
        ranges.push(PageRange {
            first,
            last,
            token: trimmed.to_string(),
        });
    }
    Ok(ranges)
}

fn parse_one_range(token: &str, page_count: u32) -> CoreResult<(u32, u32)> {
    let (first_text, last_text) = match token.split_once('-') {
        Some((first, last)) => (first.trim(), Some(last.trim())),
        None => (token, None),
    };
    let first = parse_page_number(first_text, token)?;
    let last = match last_text {
        Some(text) => parse_page_number(text, token)?,
        None => first,
    };
    if first == 0 || last == 0 {
        return Err(CoreError::new(ErrorCode::PageIndexOutOfRange)
            .with_message(format!("Page numbers start at 1, and `{token}` asks for page 0.")));
    }
    if last < first {
        return Err(CoreError::new(ErrorCode::InvalidPlan)
            .with_message(format!("The range `{token}` ends before it begins.")));
    }
    if last > page_count {
        return Err(CoreError::new(ErrorCode::PageIndexOutOfRange).with_message(format!(
            "The range `{token}` asks for page {last}, but the document has {page_count} page(s)."
        )));
    }
    Ok((first, last))
}

fn parse_page_number(text: &str, token: &str) -> CoreResult<u32> {
    text.parse::<u32>().map_err(|_| {
        CoreError::new(ErrorCode::InvalidPlan)
            .with_message(format!("`{token}` is not a page number or a page range."))
            .with_detail(format!("page_text={text}"))
    })
}

/// Parses a byte size such as `5M`, `500K`, `1G` or a plain byte count.
///
/// The multipliers are binary (1024), matching the PRD's "≤ 5 MiB".
pub fn parse_size(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let digits_end = trimmed
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(trimmed.len());
    let (number, suffix) = trimmed.split_at(digits_end);
    if number.is_empty() {
        return None;
    }
    let value: f64 = number.parse().ok()?;
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let multiplier: f64 = match suffix.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    let bytes = value * multiplier;
    if !bytes.is_finite() || bytes < 1.0 || bytes > u64::MAX as f64 {
        return None;
    }
    Some(bytes.round() as u64)
}

/// One output of a size split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeSplit {
    /// 1-based inclusive first page.
    pub first: u32,
    /// 1-based inclusive last page.
    pub last: u32,
    /// Measured output size in bytes.
    pub bytes: u64,
    /// True when this is a single page that alone exceeds the target.
    pub oversized: bool,
}

/// One output of a bookmark split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookmarkSplit {
    pub title: String,
    pub first: u32,
    pub last: u32,
}

/// Plans a size split: the largest page range per file that fits `target_bytes`.
pub fn plan_by_size(
    model: &DocumentModel,
    store: &SourceStore,
    target_bytes: u64,
) -> CoreResult<Vec<SizeSplit>> {
    if target_bytes == 0 {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("A size split needs a positive target size.")
            .with_detail("target_bytes=0"));
    }
    let page_count = model.page_count();
    if page_count == 0 {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("The document has no pages, so there is nothing to split."));
    }
    let last_page = u32::try_from(page_count).map_err(|_| {
        CoreError::new(ErrorCode::TooLarge)
            .with_message("The document has more pages than a split can index.")
    })?;

    let mut groups: Vec<SizeSplit> = Vec::new();
    let mut start: u32 = 1;
    while start <= last_page {
        let single = measure_range(model, store, start, start)?;
        if single > target_bytes {
            groups.push(SizeSplit {
                first: start,
                last: start,
                bytes: single,
                oversized: true,
            });
            start = start.saturating_add(1);
            continue;
        }

        let mut best = start;
        let mut low = start;
        let mut high = last_page;
        while low <= high {
            let mid = low + (high - low) / 2;
            let size = measure_range(model, store, start, mid)?;
            if size <= target_bytes {
                best = mid;
                low = mid.saturating_add(1);
            } else if mid == low {
                break;
            } else {
                high = mid.saturating_sub(1);
            }
        }
        let bytes = measure_range(model, store, start, best)?;
        groups.push(SizeSplit {
            first: start,
            last: best,
            bytes,
            oversized: false,
        });
        start = best.saturating_add(1);
    }
    Ok(groups)
}

fn measure_range(
    model: &DocumentModel,
    store: &SourceStore,
    first: u32,
    last: u32,
) -> CoreResult<u64> {
    let segment = Segment::new(first, last, format!("split-{first}-{last}.pdf"));
    let documents = crate::ops::split_segments(model, &[segment])?;
    let document = documents.first().ok_or_else(|| {
        CoreError::new(ErrorCode::Internal)
            .with_message("The split segment produced no document to measure.")
            .with_detail(format!("first={first} last={last}"))
    })?;
    measure_document(document, store)
}

/// Plans a bookmark split at `level` (1 = top-level outline entries).
pub fn plan_by_bookmark(
    nodes: &[OutlineNode],
    page_count: u32,
    level: u32,
) -> CoreResult<Vec<BookmarkSplit>> {
    if level == 0 {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("A bookmark split needs a level of 1 or greater.")
            .with_detail("level=0"));
    }
    let mut entries: Vec<(String, u32)> = Vec::new();
    collect_level(nodes, level, 1, &mut entries);
    if entries.is_empty() {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message(format!(
                "No bookmark at level {level} names a page, so there is nothing to split at."
            ))
            .with_detail("no_bookmarks_at_level"));
    }

    let mut out: Vec<BookmarkSplit> = Vec::with_capacity(entries.len());
    for (index, (title, first)) in entries.iter().enumerate() {
        if *first == 0 || *first > page_count {
            return Err(CoreError::new(ErrorCode::PageIndexOutOfRange)
                .with_message(format!(
                    "Bookmark `{title}` points at page {first}, which is not in this {page_count}-page document."
                ))
                .with_detail(format!("page={first} page_count={page_count}")));
        }
        if index > 0 {
            let previous = entries[index - 1].1;
            if *first <= previous {
                return Err(CoreError::new(ErrorCode::InvalidPlan)
                    .with_message(format!(
                        "Bookmarks `{}` and `{title}` point at pages {previous} and {first}, so splitting at level {level} cannot give each its own file.",
                        entries[index - 1].0
                    ))
                    .with_detail(format!("pages={previous},{first}")));
            }
        }
        let last = match entries.get(index + 1) {
            Some((_, next)) => next.saturating_sub(1),
            None => page_count,
        };
        out.push(BookmarkSplit {
            title: title.clone(),
            first: *first,
            last,
        });
    }
    Ok(out)
}

fn collect_level(
    nodes: &[OutlineNode],
    wanted: u32,
    depth: u32,
    out: &mut Vec<(String, u32)>,
) {
    for node in nodes {
        if depth == wanted {
            if let Some(page) = node.page {
                let title = node.title.trim();
                if !title.is_empty() {
                    out.push((title.to_string(), page));
                }
            }
        } else if depth < wanted {
            collect_level(&node.children, wanted, depth.saturating_add(1), out);
        }
    }
}

/// Turns a bookmark title into a file-name stem, unique against `used`.
///
/// Keeps ASCII letters, digits, `-` and `_`; whitespace becomes `_`; everything
/// else is dropped. A name that collides gets `_2`, `_3`, … so two chapters with
/// the same title cannot overwrite each other under `--force`.
pub fn unique_bookmark_stem(stem: &str, title: &str, used: &mut BTreeSet<String>) -> String {
    let mut cleaned = String::new();
    for character in title.chars() {
        if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
            cleaned.push(character);
        } else if character.is_whitespace() {
            cleaned.push('_');
        }
    }
    let trimmed = cleaned.trim_matches('_').to_string();
    let base = if trimmed.is_empty() {
        "bookmark".to_string()
    } else {
        trimmed.chars().take(60).collect::<String>()
    };
    let mut candidate = format!("{stem}_{base}");
    let mut serial = 2u32;
    while used.contains(&candidate) {
        candidate = format!("{stem}_{base}_{serial}");
        serial = serial.saturating_add(1);
    }
    used.insert(candidate.clone());
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_ascend_without_overlapping_and_keep_the_typed_token() {
        let ranges = parse_ranges("1-10, 12, 15-20", 24).expect("ranges");
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0], PageRange { first: 1, last: 10, token: "1-10".to_string() });
        assert_eq!(ranges[1], PageRange { first: 12, last: 12, token: "12".to_string() });
        assert_eq!(ranges[2], PageRange { first: 15, last: 20, token: "15-20".to_string() });
    }

    #[test]
    fn an_overlapping_range_is_refused() {
        let error = parse_ranges("1-10,8-12", 24).expect_err("overlap");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
        assert!(error.user_message().contains("overlaps"));
    }

    #[test]
    fn a_range_past_the_last_page_is_refused() {
        let error = parse_ranges("1-30", 24).expect_err("out of range");
        assert_eq!(error.code, ErrorCode::PageIndexOutOfRange);
    }

    #[test]
    fn size_strings_are_binary_multiples() {
        assert_eq!(parse_size("5M"), Some(5 * 1024 * 1024));
        assert_eq!(parse_size("5MiB"), Some(5 * 1024 * 1024));
        assert_eq!(parse_size("500k"), Some(500 * 1024));
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("1G"), Some(1024 * 1024 * 1024));
        assert_eq!(parse_size("0"), None);
        assert_eq!(parse_size("abc"), None);
        assert_eq!(parse_size("5X"), None);
    }

    #[test]
    fn bookmarks_at_a_level_become_page_segments() {
        let tree = vec![OutlineNode {
            title: "Part 1".to_string(),
            page: Some(1),
            children: vec![
                OutlineNode {
                    title: "Ch 1".to_string(),
                    page: Some(1),
                    children: Vec::new(),
                },
                OutlineNode {
                    title: "Ch 2".to_string(),
                    page: Some(4),
                    children: Vec::new(),
                },
            ],
        }];
        let segments = plan_by_bookmark(&tree, 6, 2).expect("segments");
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].title, "Ch 1");
        assert_eq!((segments[0].first, segments[0].last), (1, 3));
        assert_eq!(segments[1].title, "Ch 2");
        assert_eq!((segments[1].first, segments[1].last), (4, 6));
    }

    #[test]
    fn two_bookmarks_on_one_page_are_refused() {
        let tree = vec![
            OutlineNode {
                title: "One".to_string(),
                page: Some(2),
                children: Vec::new(),
            },
            OutlineNode {
                title: "Two".to_string(),
                page: Some(2),
                children: Vec::new(),
            },
        ];
        let error = plan_by_bookmark(&tree, 5, 1).expect_err("refused");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
    }

    #[test]
    fn duplicate_titles_get_distinct_file_stems() {
        let mut used = BTreeSet::new();
        let first = unique_bookmark_stem("report", "Chapter 1", &mut used);
        let second = unique_bookmark_stem("report", "Chapter 1", &mut used);
        assert_eq!(first, "report_Chapter_1");
        assert_eq!(second, "report_Chapter_1_2");
    }
}
