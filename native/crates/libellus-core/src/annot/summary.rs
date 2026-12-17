//! Comment records: the list a comment panel sorts, filters and exports.
//!
//! The record is deliberately flat. A panel sorts by page, author or date and
//! filters by author and resolved state; each of those is a comparison on one
//! field, and a nested model would make every one of them a walk. The body is
//! `/Contents` as decoded, the date is `/CreationDate` as written, and
//! `resolved` is our own `/LibellusResolved` flag.
//!
//! **A foreign annotation is a comment too.** It appears in the summary with
//! `editable: false`; filtering by author keeps it, because the reader is
//! looking at comments, not at what Libellus may write.

use super::scan::ScannedAnnotation;

/// One comment, in the shape a summary emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentRecord {
    pub page: u32,
    /// `/NM`, empty when the annotation has none.
    pub nm: String,
    pub subtype: String,
    pub author: String,
    pub date: String,
    pub body: String,
    pub resolved: bool,
    pub editable: bool,
}

impl CommentRecord {
    pub fn of(annotation: &ScannedAnnotation) -> Self {
        Self {
            page: annotation.page,
            nm: annotation.nm.clone().unwrap_or_default(),
            subtype: annotation.subtype.clone(),
            author: annotation.author.clone(),
            date: annotation.created.clone(),
            body: annotation.contents.clone(),
            resolved: annotation.resolved,
            editable: annotation.editable,
        }
    }
}

/// The three orders a comment panel offers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortKey {
    #[default]
    Page,
    Author,
    Date,
}

impl SortKey {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "page" => Some(Self::Page),
            "author" => Some(Self::Author),
            "date" => Some(Self::Date),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Author => "author",
            Self::Date => "date",
        }
    }
}

/// Builds the records from one scan, in page order.
pub fn records(annotations: &[ScannedAnnotation]) -> Vec<CommentRecord> {
    annotations.iter().map(CommentRecord::of).collect()
}

/// Sorts records in place, keeping the page and name as tie-breakers so the
/// output of two runs on the same file is identical.
pub fn sort(records: &mut [CommentRecord], key: SortKey) {
    match key {
        SortKey::Page => records.sort_by(|a, b| {
            a.page
                .cmp(&b.page)
                .then_with(|| a.nm.cmp(&b.nm))
                .then_with(|| a.body.cmp(&b.body))
        }),
        SortKey::Author => records.sort_by(|a, b| {
            a.author
                .to_lowercase()
                .cmp(&b.author.to_lowercase())
                .then_with(|| a.page.cmp(&b.page))
                .then_with(|| a.nm.cmp(&b.nm))
        }),
        SortKey::Date => records.sort_by(|a, b| {
            a.date
                .cmp(&b.date)
                .then_with(|| a.page.cmp(&b.page))
                .then_with(|| a.nm.cmp(&b.nm))
        }),
    }
}

/// Keeps only the records whose author matches `author`, ignoring case and
/// surrounding whitespace. An empty author matches only records with no author.
pub fn filter_author(records: &[CommentRecord], author: &str) -> Vec<CommentRecord> {
    let wanted = author.trim().to_lowercase();
    records
        .iter()
        .filter(|record| record.author.trim().to_lowercase() == wanted)
        .cloned()
        .collect()
}

/// Keeps only the records whose resolved state matches.
pub fn filter_resolved(records: &[CommentRecord], resolved: bool) -> Vec<CommentRecord> {
    records
        .iter()
        .filter(|record| record.resolved == resolved)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scanned(page: u32, nm: &str, author: &str, date: &str, resolved: bool) -> ScannedAnnotation {
        ScannedAnnotation {
            page,
            subtype: "Text".to_string(),
            has_ap: true,
            ap_keys: vec!["N".to_string()],
            rect: None,
            flags: Some(4),
            nm: Some(nm.to_string()),
            author: author.to_string(),
            contents: format!("note on {page}"),
            created: date.to_string(),
            editable: true,
            resolved,
        }
    }

    #[test]
    fn a_record_carries_author_page_date_body_and_resolved() {
        let record = CommentRecord::of(&scanned(3, "libellus:2", "A. Rahman", "D:20261211", true));
        assert_eq!(record.page, 3);
        assert_eq!(record.author, "A. Rahman");
        assert_eq!(record.date, "D:20261211");
        assert_eq!(record.body, "note on 3");
        assert!(record.resolved);
    }

    #[test]
    fn sorting_by_author_puts_the_same_author_together_and_is_stable_by_page() {
        let mut list = records(&[
            scanned(1, "libellus:1", "Zoe", "D:20260102", false),
            scanned(2, "libellus:2", "Amir", "D:20260101", false),
            scanned(3, "libellus:3", "Amir", "D:20260103", false),
        ]);
        sort(&mut list, SortKey::Author);
        let authors: Vec<&str> = list.iter().map(|record| record.author.as_str()).collect();
        assert_eq!(authors, vec!["Amir", "Amir", "Zoe"]);
        assert_eq!(list[0].page, 2);
        assert_eq!(list[1].page, 3);
    }

    #[test]
    fn filtering_by_author_keeps_only_that_author() {
        let list = records(&[
            scanned(1, "libellus:1", "Zoe", "D:20260102", false),
            scanned(2, "libellus:2", "Amir", "D:20260101", true),
        ]);
        let kept = filter_author(&list, "amir");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].page, 2);
    }

    #[test]
    fn filtering_by_resolved_state_splits_the_set() {
        let list = records(&[
            scanned(1, "libellus:1", "Zoe", "D:20260102", false),
            scanned(2, "libellus:2", "Amir", "D:20260101", true),
        ]);
        assert_eq!(filter_resolved(&list, true).len(), 1);
        assert_eq!(filter_resolved(&list, false).len(), 1);
    }
}
