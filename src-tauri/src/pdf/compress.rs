//! Lossless size reduction.
//!
//! Invariant this module protects: **compression never makes the user's file
//! bigger and never writes to the file it read.** The caller compares the
//! produced bytes against the input and writes nothing at all when the result is
//! not smaller, returning `no_reduction` with the original size in `detail`.
//!
//! What "lossless" means here, precisely: content streams are re-encoded with
//! whatever the streams themselves declare, and object syntax is rebuilt by the
//! serialiser. No image is decoded, resampled or re-encoded, no font is subset,
//! and no content stream is interpreted. That is why there is no quality slider
//! in the UI — there is no quality trade to offer (PRD D-3).

use std::io::Cursor;

use lopdf::Document;

use crate::error::AppError;
use crate::pdf::plan::PlanDoc;

/// True when the plan is an identity mapping of a single source: same order,
/// same count, no rotation.
///
/// The distinction matters because an identity plan can be optimised in place,
/// while any other plan has to be rebuilt first. Rebuilding an identity plan
/// would add a new page tree and a new catalog, which can *increase* the file
/// size and would make "compress" quietly also mean "rewrite".
pub fn is_identity(plan: &PlanDoc) -> bool {
    if plan.sources.len() != 1 {
        return false;
    }
    let source = &plan.sources[0];
    if plan.pages.len() as u32 != source.page_count {
        return false;
    }
    plan.pages.iter().enumerate().all(|(position, page)| {
        page.source_key == source.key
            && page.source_index as usize == position
            && page.rotation == 0
    })
}

/// Serialises a document to bytes.
///
/// A `Cursor<Vec<u8>>` rather than a `Vec<u8>` because the serialiser is allowed
/// to seek while it back-patches the cross-reference table.
pub fn serialise(document: &mut Document) -> Result<Vec<u8>, AppError> {
    let mut buffer = Cursor::new(Vec::new());
    document.save_to(&mut buffer).map_err(|error| {
        AppError::internal(
            "The document could not be written.",
            Some(error.to_string()),
        )
    })?;
    Ok(buffer.into_inner())
}

/// Recompresses streams and returns the serialised result.
pub fn compress_document(document: &mut Document) -> Result<Vec<u8>, AppError> {
    document.compress();
    serialise(document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::plan::{MetadataDraft, PageEntry, SourceRef};

    fn source() -> SourceRef {
        SourceRef {
            key: String::from("k1"),
            path: String::from("/tmp/a.pdf"),
            page_count: 2,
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

    #[test]
    fn an_unmodified_plan_is_identity() {
        let plan = PlanDoc {
            sources: vec![source()],
            pages: vec![page(0), page(1)],
            metadata: MetadataDraft::default(),
        };
        assert!(is_identity(&plan));
    }

    #[test]
    fn reordering_breaks_identity() {
        let plan = PlanDoc {
            sources: vec![source()],
            pages: vec![page(1), page(0)],
            metadata: MetadataDraft::default(),
        };
        assert!(!is_identity(&plan));
    }

    #[test]
    fn rotation_breaks_identity() {
        let mut rotated = page(0);
        rotated.rotation = 90;
        let plan = PlanDoc {
            sources: vec![source()],
            pages: vec![rotated, page(1)],
            metadata: MetadataDraft::default(),
        };
        assert!(!is_identity(&plan));
    }

    #[test]
    fn a_missing_page_breaks_identity() {
        let plan = PlanDoc {
            sources: vec![source()],
            pages: vec![page(0)],
            metadata: MetadataDraft::default(),
        };
        assert!(!is_identity(&plan));
    }
}
