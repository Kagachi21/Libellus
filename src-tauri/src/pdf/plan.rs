//! The plan as Rust receives it, and the one place it is validated.
//!
//! Invariant this module protects: **a plan that reaches the graft engine is
//! internally consistent.** Every invariant in ARCHITECTURE §2.6 is re-checked
//! here rather than trusted from TypeScript, because a plan is the only input
//! that can turn into a corrupt output file. Validation fails with a specific
//! code per violation so the UI can name the file or the page at fault.
//!
//! Rotation is `u16` on the wire and validated to `{0, 90, 180, 270}`. An
//! out-of-range value is `invalid_plan`, never a silent clamp: a clamp would
//! mean the saved file disagrees with what the user saw.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::error::AppError;
use crate::pdf::MAX_PAGES;

/// How to treat an existing file at the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Collision {
    Replace,
    Skip,
    KeepBoth,
}

impl Collision {
    pub fn as_str(self) -> &'static str {
        match self {
            Collision::Replace => "replace",
            Collision::Skip => "skip",
            Collision::KeepBoth => "keepBoth",
        }
    }
}

/// One source document, as the session knows it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRef {
    pub key: String,
    pub path: String,
    pub page_count: u32,
    pub encrypted: bool,
    pub editable: bool,
    pub stability: String,
}

/// One page of the output, in output order.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageEntry {
    pub uid: String,
    pub source_key: String,
    /// 0-based index into the source document.
    pub source_index: u32,
    pub rotation: u16,
}

/// The metadata draft. Part of the plan so a save writes it (ADR-8).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataDraft {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    pub creator: Option<String>,
}

/// The whole plan: sources, pages, metadata.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanDoc {
    pub sources: Vec<SourceRef>,
    pub pages: Vec<PageEntry>,
    pub metadata: MetadataDraft,
}

/// One output file of a split. `start` and `end` are 0-based inclusive indices
/// into `pages`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub start: u32,
    pub end: u32,
    pub filename: String,
}

impl PlanDoc {
    /// The source with this key, if the plan declares it.
    pub fn source(&self, key: &str) -> Option<&SourceRef> {
        self.sources.iter().find(|source| source.key == key)
    }

    /// A plan containing only `pages[start..=end]`, with the sources they use.
    ///
    /// Used by split: one subset per output file, so every output goes through
    /// the same graft and the same atomic write as a normal save.
    pub fn subset(&self, start: u32, end: u32) -> Result<PlanDoc, AppError> {
        if start > end {
            return Err(AppError::invalid_plan(
                "A split range ends before it starts.",
                Some(format!("{start}-{end}")),
            ));
        }
        let last = self.pages.len().saturating_sub(1) as u32;
        if end > last {
            return Err(AppError::invalid_plan(
                "A split range is past the last page.",
                Some(format!("{}-{} of {}", start + 1, end + 1, self.pages.len())),
            ));
        }

        let pages: Vec<PageEntry> = self.pages[start as usize..=end as usize].to_vec();
        let mut used: BTreeSet<&str> = BTreeSet::new();
        for page in &pages {
            used.insert(page.source_key.as_str());
        }
        let sources: Vec<SourceRef> = self
            .sources
            .iter()
            .filter(|source| used.contains(source.key.as_str()))
            .cloned()
            .collect();

        Ok(PlanDoc {
            sources,
            pages,
            metadata: self.metadata.clone(),
        })
    }

    /// Checks every invariant before any bytes are produced.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.pages.is_empty() {
            return Err(AppError::empty_plan(
                "A PDF must keep at least one page.",
                None,
            ));
        }
        if self.pages.len() as u32 > MAX_PAGES {
            return Err(AppError::too_large(
                format!("This build cannot write more than {MAX_PAGES} pages."),
                Some(format!("{} pages in the plan", self.pages.len())),
            ));
        }
        if self.sources.is_empty() {
            return Err(AppError::invalid_plan(
                "The plan has no sources to read pages from.",
                None,
            ));
        }

        let mut seen_keys: BTreeSet<&str> = BTreeSet::new();
        for source in &self.sources {
            if source.key.is_empty() {
                return Err(AppError::invalid_plan(
                    "A source in the plan has no key.",
                    Some(source.path.clone()),
                ));
            }
            if !seen_keys.insert(source.key.as_str()) {
                return Err(AppError::invalid_plan(
                    "The plan declares the same source twice.",
                    Some(source.path.clone()),
                ));
            }
        }

        let mut by_key: BTreeMap<&str, &SourceRef> = BTreeMap::new();
        for source in &self.sources {
            by_key.insert(source.key.as_str(), source);
        }

        let mut seen_uids: BTreeSet<&str> = BTreeSet::new();
        for (position, page) in self.pages.iter().enumerate() {
            if !seen_uids.insert(page.uid.as_str()) {
                return Err(AppError::invalid_plan(
                    "Two pages in the plan share an identity.",
                    Some(page.uid.clone()),
                ));
            }

            if !matches!(page.rotation, 0 | 90 | 180 | 270) {
                return Err(AppError::invalid_plan(
                    "A page carries a rotation that is not a multiple of 90 degrees.",
                    Some(format!("page {}: {} degrees", position + 1, page.rotation)),
                ));
            }

            let source = match by_key.get(page.source_key.as_str()) {
                Some(source) => *source,
                None => {
                    return Err(AppError::invalid_plan(
                        "A page refers to a source the plan does not include.",
                        Some(format!("page {}: {}", position + 1, page.source_key)),
                    ))
                }
            };

            if source.encrypted || !source.editable {
                return Err(AppError::encrypted(
                    "A page comes from a file that cannot be edited.",
                    Some(source.path.clone()),
                ));
            }

            if page.source_index >= source.page_count {
                return Err(AppError::page_index_out_of_range(
                    "This file changed and can no longer be edited as opened.",
                    Some(format!(
                        "page {} of the plan asks for page {} of a {} page file",
                        position + 1,
                        page.source_index + 1,
                        source.page_count
                    )),
                ));
            }
        }

        Ok(())
    }

    /// Validates the segment list of a split against this plan.
    pub fn validate_segments(&self, segments: &[Segment]) -> Result<(), AppError> {
        if segments.is_empty() {
            return Err(AppError::invalid_plan(
                "There are no output files to write.",
                None,
            ));
        }

        let last = self.pages.len().saturating_sub(1) as u32;
        let mut ranges: Vec<(u32, u32)> = Vec::with_capacity(segments.len());

        for segment in segments {
            if segment.start > segment.end {
                return Err(AppError::invalid_plan(
                    "A split range ends before it starts.",
                    Some(segment.filename.clone()),
                ));
            }
            if segment.end > last {
                return Err(AppError::invalid_plan(
                    "A split range is past the last page.",
                    Some(segment.filename.clone()),
                ));
            }
            if segment.filename.trim().is_empty() {
                return Err(AppError::invalid_plan(
                    "An output file has no name.",
                    Some(format!("pages {}-{}", segment.start + 1, segment.end + 1)),
                ));
            }
            if segment.filename.contains('/') || segment.filename.contains('\\') {
                return Err(AppError::invalid_plan(
                    "An output file name contains a path separator.",
                    Some(segment.filename.clone()),
                ));
            }
            ranges.push((segment.start, segment.end));
        }

        ranges.sort_unstable();
        for window in ranges.windows(2) {
            if let [left, right] = window {
                if right.0 <= left.1 {
                    return Err(AppError::invalid_plan(
                        "Two split ranges overlap.",
                        Some(format!(
                            "pages {}-{} and {}-{}",
                            left.0 + 1,
                            left.1 + 1,
                            right.0 + 1,
                            right.1 + 1
                        )),
                    ));
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> SourceRef {
        SourceRef {
            key: String::from("k1"),
            path: String::from("/tmp/a.pdf"),
            page_count: 3,
            encrypted: false,
            editable: true,
            stability: String::from("linked"),
        }
    }

    fn page(index: u32) -> PageEntry {
        PageEntry {
            uid: format!("u{index}"),
            source_key: String::from("k1"),
            source_index: index,
            rotation: 0,
        }
    }

    fn plan(pages: Vec<PageEntry>) -> PlanDoc {
        PlanDoc {
            sources: vec![source()],
            pages,
            metadata: MetadataDraft::default(),
        }
    }

    #[test]
    fn an_empty_plan_is_rejected() {
        let error = plan(Vec::new()).validate().expect_err("must refuse");
        assert_eq!(error.code, crate::error::ErrorCode::EmptyPlan);
    }

    #[test]
    fn an_index_past_the_end_is_reported() {
        let error = plan(vec![page(0), page(3)]).validate().expect_err("must refuse");
        assert_eq!(error.code, crate::error::ErrorCode::PageIndexOutOfRange);
    }

    #[test]
    fn a_bad_rotation_is_not_clamped() {
        let mut entry = page(0);
        entry.rotation = 45;
        let error = plan(vec![entry]).validate().expect_err("must refuse");
        assert_eq!(error.code, crate::error::ErrorCode::InvalidPlan);
    }

    #[test]
    fn duplicate_uids_are_rejected() {
        let error = plan(vec![page(0), page(0)]).validate().expect_err("must refuse");
        assert_eq!(error.code, crate::error::ErrorCode::InvalidPlan);
    }

    #[test]
    fn subset_keeps_only_the_used_sources() {
        let mut second = source();
        second.key = String::from("k2");
        second.path = String::from("/tmp/b.pdf");

        let mut other = page(1);
        other.uid = String::from("other");
        other.source_key = String::from("k2");

        let full = PlanDoc {
            sources: vec![source(), second],
            pages: vec![page(0), other, page(2)],
            metadata: MetadataDraft::default(),
        };

        let subset = full.subset(1, 2).expect("subset");
        assert_eq!(subset.pages.len(), 2);
        assert_eq!(subset.sources.len(), 1);
        assert_eq!(subset.sources[0].key, "k2");
    }

    #[test]
    fn overlapping_segments_are_rejected() {
        let doc = plan(vec![page(0), page(1), page(2)]);
        let segments = vec![
            Segment {
                start: 0,
                end: 1,
                filename: String::from("a.pdf"),
            },
            Segment {
                start: 1,
                end: 2,
                filename: String::from("b.pdf"),
            },
        ];
        let error = doc.validate_segments(&segments).expect_err("must refuse");
        assert_eq!(error.code, crate::error::ErrorCode::InvalidPlan);
    }
}
