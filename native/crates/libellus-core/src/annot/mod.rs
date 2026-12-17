//! Annotations: the model, the quads they are drawn through, and their
//! appearances.
//!
//! Each file has one job, and the split is what keeps each one testable without
//! a document:
//!
//! - [`model`] decides what an annotation *is*, and refuses one that could not be
//!   written faithfully.
//! - [`quad`] owns the four-corner form and its ordering, which is part of the PDF
//!   format rather than a detail of ours.
//! - [`ap`] turns a model into a stream, and reports which resources that stream
//!   names so the writer can declare them.
//! - [`store`] holds the full marks outside the page plan, which keeps undo
//!   snapshots cheap.
//! - [`import`] reads our own marks back out of a file on open. Foreign marks are
//!   left where the graft put them.
//! - [`scan`] reads every `/Annots` entry a page carries, ours or foreign, and is
//!   the one scan `inspect` and `annot --list` both project from.
//! - [`summary`] turns that scan into flat comment records and sorts or filters
//!   them for a comment panel (`annot --summary`).
//!
//! `write.rs` attaches marks to a page: it builds the appearance stream, the
//! annotation dictionary and the `/Annots` entry, appending to whatever the page
//! already carried while replacing any `/NM` serial it has written before. With
//! `import.rs` present, a saved Libellus mark can be read back into the model.
//!
//! **Identity.** Every annotation this product creates carries `/NM` of the form
//! `libellus:<serial>`, and that prefix is how a reopened document tells our marks
//! from Acrobat's. `format_nm` and `parse_nm` are the only two places the form
//! exists, so a change to it is one edit and one migration.

pub mod ap;
pub mod import;
pub mod model;
pub mod quad;
pub mod scan;
pub mod store;
pub mod summary;
pub mod write;

pub use ap::{build as appearance, Appearance, ALPHA_RESOURCE, FONT_RESOURCE};
pub use import::{all_contents, import_source, AnnotationBody, ImportReport};
pub use model::{
    AnnotKind, Annotation, AnnotationId, InkStroke, NoteIcon, Quadding,
    DEFAULT_FREE_TEXT_FONT_SIZE,
};
pub use quad::{bounds_of, quads_from_line_boxes, PdfQuad};
pub use scan::{document as scan_document, page as scan_page, PageScan, ScannedAnnotation};
pub use store::AnnotationStore;
pub use summary::{CommentRecord, SortKey};
pub use write::AnnotationWriter;

/// The colour type is shared with overlays and redaction, so it lives in
/// `crate::color` and is re-exported here for the paths that already use it.
pub use crate::color::Rgb;

/// The `/NM` prefix that marks an annotation as ours.
pub const NM_PREFIX: &str = "libellus:";

/// The `/NM` value for a serial.
pub fn format_nm(serial: u64) -> String {
    format!("{NM_PREFIX}{serial}")
}

/// The serial in an `/NM` value, or `None` when the value is not one of ours.
///
/// A foreign annotation returns `None` rather than an error: the caller's job is
/// to treat it as read-only, and an error would tempt a call site into skipping
/// the whole page's annotations instead of one entry.
pub fn parse_nm(text: &str) -> Option<u64> {
    text.strip_prefix(NM_PREFIX)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identity_round_trips_through_its_nm_form() {
        assert_eq!(format_nm(7), "libellus:7");
        assert_eq!(parse_nm("libellus:7"), Some(7));
        assert_eq!(AnnotationId(7).nm(), "libellus:7");
    }

    #[test]
    fn a_foreign_annotation_is_not_mistaken_for_ours() {
        assert_eq!(parse_nm("Acrobat-1234"), None);
        assert_eq!(parse_nm(""), None);
        assert_eq!(parse_nm("libellus:"), None);
        assert_eq!(parse_nm("libellus:not-a-number"), None);
    }
}
