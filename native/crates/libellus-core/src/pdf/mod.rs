//! The `lopdf` layer: reading a source, resolving what a page inherits, and
//! writing a file without ever touching the user's original in place.
//!
//! **`PdfCtx` is the only type the command surface needs for reading.** A caller
//! opens bytes or a path, asks how many pages there are, asks for a page
//! dictionary or a page's inherited attributes, and asks for the Info dictionary.
//! Everything else here is an implementation detail of those four answers, which
//! is what keeps `libellus-cli` from growing a second copy of the page-tree walk.
//!
//! Writing has exactly one entry point, [`save::write_document`], and the
//! document builder behind it is [`graft`]. Neither is a second way to read a
//! file; both take already-parsed [`PdfCtx`] values, so a 300 MB source is parsed
//! once for a 400-page plan rather than once per page.
//!
//! The layer exists for one structural reason: `lopdf` is a pure-Rust object
//! model with no native library, so it is the only PDF dependency this crate may
//! take. That is what makes `cargo test -p libellus-core` meaningful on a machine
//! with nothing installed — the renderer is behind [`crate::traits`], the writer
//! is behind this module, and neither can drag a `.so` into the test binary.
//!
//! Two rules hold across every file below and are repeated in the one that
//! enforces them:
//!
//! 1. **`lopdf` object access lives in `objects.rs`.** Reading a dictionary entry,
//!    a stream's content, a rect array or an object id goes through it, so a
//!    signature change is a one-file fix rather than a sweep. Three calls are
//!    deliberately outside it, and each is a whole-document operation rather than
//!    an object access: `Document::load_mem` in `load::load_bytes`,
//!    `Document::with_version` in `graft`, which builds the output document, and
//!    `Document::save_to` in `save::serialise`. Wrapping those would make
//!    `objects.rs` a document factory and a serialiser, which is not the job its
//!    name gives it — and each of the three is already the single place its
//!    operation happens, so the one-file property the rule exists for still holds.
//! 2. **Nothing here normalises a rotation.** `/Rotate` is carried raw from the
//!    page tree to the graft and folded exactly once, at write time. Normalising
//!    in two places is the entire double-rotation class of bugs.

pub mod append;
pub mod atomic;
pub mod content;
pub mod encrypt;
pub mod graft;
pub mod images;
pub mod inherit;
pub mod link;
pub mod load;
pub mod metadata;
pub mod objects;
pub mod outline;
pub mod repair;
pub mod resources;
pub mod sanitise;
pub mod save;
pub mod sign;
pub mod xobject;
pub mod zlib;

use std::path::Path;

use lopdf::ObjectId;

use crate::error::CoreResult;

/// The header version, e.g. `1.7`.
///
/// Kept as a pair of small integers rather than a string so that "is this at
/// least 1.5" is a comparison rather than a parse, and so that a header of
/// `1.10` does not sort before `1.7`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct PdfVersion {
    pub major: u8,
    pub minor: u8,
}

impl PdfVersion {
    /// The version written when a source does not declare one.
    pub const UNKNOWN: PdfVersion = PdfVersion { major: 0, minor: 0 };

    pub fn new(major: u8, minor: u8) -> Self {
        Self { major, minor }
    }

    /// True when a real header was found. `0.0` means the sniff failed.
    pub fn is_known(&self) -> bool {
        self.major != 0
    }
}

impl std::fmt::Display for PdfVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// A parsed source: the object model, the page order and the header version.
///
/// `pages` is the whole point of the type. `lopdf` exposes a page map whose key
/// convention changed across 0.3x (`[VERIFY]` `get_pages()` key convention), so
/// this crate walks the page tree itself and stores a plain `Vec` indexed from
/// zero. Everything downstream — the plan, the CLI, the graft — speaks
/// `pages[0]` and never sees a page number.
///
/// There is deliberately **no `encrypted` field**. An encrypted file never
/// produces a `PdfCtx` at all: [`load::load_bytes`] returns `NeedsPassword` or
/// `Unsupported` before it constructs one. A `pub` field that could only ever be
/// `false` would invite `if ctx.encrypted { … }` at a call site, and the branch
/// would look like handling for a case the type cannot represent. The error is
/// the only signal, and it cannot be missed.
pub struct PdfCtx {
    pub doc: lopdf::Document,
    /// Page object ids in document order. Index 0 is page 1.
    pub pages: Vec<ObjectId>,
    pub version: PdfVersion,
}

impl PdfCtx {
    /// Parses `bytes`.
    pub fn from_bytes(bytes: &[u8], password: Option<&str>) -> CoreResult<Self> {
        load::load_bytes(bytes, password)
    }

    /// Reads and parses `path`. Reading is the only thing this crate ever does to
    /// a user's path; writing goes through [`atomic`].
    pub fn from_path(path: &Path, password: Option<&str>) -> CoreResult<Self> {
        load::load_path(path, password)
    }

    /// Pages in the document.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The page dictionary at `index`, or `None` when the index is out of range.
    ///
    /// Returns `None` rather than an error: an out-of-range index is a caller bug
    /// or a stale plan, and the caller has the context to turn it into
    /// `PageIndexOutOfRange` with the right message.
    pub fn page_dict(&self, index: usize) -> Option<&lopdf::Dictionary> {
        let id = *self.pages.get(index)?;
        objects::dictionary_of(&self.doc, id)
    }

    /// The attributes the page at `index` inherits from its ancestors.
    ///
    /// The result is raw: `/Rotate` is unnormalised and `/CropBox` is `None` when
    /// the page declares none. Resolving a `PageBox` from it is the caller's job,
    /// because only the caller knows whether the view rotation is part of the
    /// question.
    pub fn inherited(&self, index: usize) -> Option<inherit::Inherited> {
        let id = *self.pages.get(index)?;
        Some(inherit::resolve(&self.doc, id))
    }

    /// The document information dictionary, decoded.
    pub fn info(&self) -> metadata::InfoRead {
        metadata::read(&self.doc)
    }

    /// The object id of the page at `index`, for a caller that needs to address
    /// the page rather than read it.
    pub fn page_id(&self, index: usize) -> Option<ObjectId> {
        self.pages.get(index).copied()
    }
}

impl std::fmt::Debug for PdfCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfCtx")
            .field("version", &self.version)
            .field("pages", &self.pages.len())
            .field("objects", &self.doc.objects.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_prints_as_major_dot_minor() {
        assert_eq!(PdfVersion::new(1, 7).to_string(), "1.7");
        assert_eq!(PdfVersion::new(2, 0).to_string(), "2.0");
    }

    #[test]
    fn versions_compare_numerically_not_lexically() {
        // "1.10" sorts after "1.7" as a number and before it as a string. The
        // pair representation is what makes the numeric answer the only one.
        assert!(PdfVersion::new(1, 10) > PdfVersion::new(1, 7));
        assert!(PdfVersion::new(2, 0) > PdfVersion::new(1, 10));
    }

    #[test]
    fn the_unknown_version_is_the_only_un_known_one() {
        assert!(!PdfVersion::UNKNOWN.is_known());
        assert!(PdfVersion::new(1, 0).is_known());
    }
}
