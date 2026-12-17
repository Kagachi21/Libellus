//! The object the app thread constructs and hands to the render thread.
//!
//! This module deliberately names no pdfium type. It owns the document cache,
//! which owns the bound library and every parsed document; the two trait
//! implementations are in `raster.rs` and `text.rs`, where the pdfium calls
//! belong. An API mismatch therefore stays in those files plus `library.rs`
//! and `doc.rs`.

use std::cell::RefCell;

use libellus_core::error::CoreError;
use libellus_core::message::RenderUnavailableReason;
use libellus_core::source::SourceKey;

use crate::doc::DocumentCache;
use crate::library;

/// The renderer's whole state.
///
/// Construct it on the dedicated render thread: the pdfium handle is owned by
/// one thread and is not shared (`native/docs/ADR.md` ADR-05). `RefCell` is
/// intentional — the trait methods take `&self`, and a single thread needs no
/// lock to mark a document as recently used.
pub struct Renderer {
    documents: RefCell<DocumentCache>,
}

impl Renderer {
    /// Binds the library, returning a reason instead of panicking when it is
    /// absent (`native/docs/ADR.md` ADR-14).
    pub fn new() -> Result<Self, RenderUnavailableReason> {
        let library = library::bind()?;
        Ok(Self {
            documents: RefCell::new(DocumentCache::new(library)),
        })
    }

    /// Parses a caller-supplied source once and keeps it under `key`.
    ///
    /// Bytes come from the pinned store, not from a path: the caller has
    /// already made the pin authoritative, and re-reading a user path here
    /// would let an external edit change what is drawn.
    pub fn open_source(
        &self,
        key: SourceKey,
        bytes: &[u8],
        password: Option<&str>,
    ) -> Result<(), CoreError> {
        self.documents.borrow_mut().open(&key, bytes, password)
    }

    /// Releases one parsed document, for the close-source command.
    pub fn close_source(&self, key: &SourceKey) {
        self.documents.borrow_mut().close(key);
    }

    pub(crate) fn documents(&self) -> &RefCell<DocumentCache> {
        &self.documents
    }
}
