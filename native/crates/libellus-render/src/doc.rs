//! Open documents, keyed by source.
//!
//! Bytes arrive from the caller, which owns the pinned source; this module
//! never opens a file. The cache owns the bound library as well as the parsed
//! documents, so a document cannot outlive the handle it was made from.
//! Eviction drops the least recently used entry (`libellus_core::limits` owns
//! the capacity; it is not repeated here).

use libellus_core::error::{CoreError, ErrorCode};
use libellus_core::limits::DOCUMENT_LRU_SIZE;
use libellus_core::pdf::PdfCtx;
use libellus_core::source::SourceKey;
use pdfium_render::prelude::*;

use crate::library::PdfiumLibrary;

struct Entry {
    key: SourceKey,
    document: PdfDocument<'static>,
    /// Per-page `/UserUnit`, resolved once from the same bytes at open time.
    /// `None` when the page tree could not be read; `user_unit` fails closed.
    user_units: Option<Vec<f64>>,
    used: u64,
}

/// A bounded set of parsed documents owned by one render thread.
pub(crate) struct DocumentCache {
    entries: Vec<Entry>,
    pdfium: &'static Pdfium,
    clock: u64,
}

impl DocumentCache {
    pub(crate) fn new(library: PdfiumLibrary) -> Self {
        Self {
            entries: Vec::new(),
            pdfium: library.into_inner(),
            clock: 0,
        }
    }

    /// Parses `bytes` once and keeps the result under `key`.
    ///
    /// An already-cached key is left untouched: re-parsing pinned bytes would
    /// throw away the document the caller expects to still be open.
    pub(crate) fn open(
        &mut self,
        key: &SourceKey,
        bytes: &[u8],
        password: Option<&str>,
    ) -> Result<(), CoreError> {
        if self.entries.iter().any(|entry| &entry.key == key) {
            return Ok(());
        }

        let document = self
            .pdfium
            .load_pdf_from_byte_vec(bytes.to_vec(), password)
            .map_err(|err| {
                CoreError::new(ErrorCode::Damaged)
                    .with_message("The PDF could not be opened for rendering.")
                    .with_detail(err.to_string())
            })?;

        // pdfium-render 0.8.37 has no `/UserUnit` accessor, so the value comes
        // from the core's page-tree reader on the same bytes. A parse failure
        // is kept as `None` rather than defaulting to 1.0.
        let user_units = PdfCtx::from_bytes(bytes, password).ok().map(|ctx| {
            (0..ctx.page_count())
                .map(|index| {
                    ctx.inherited(index)
                        .map(|inherited| inherited.user_unit)
                        .unwrap_or(1.0)
                })
                .collect::<Vec<f64>>()
        });

        if self.entries.len() >= DOCUMENT_LRU_SIZE {
            let ticks: Vec<u64> = self.entries.iter().map(|entry| entry.used).collect();
            if let Some(victim) = least_recently_used(&ticks) {
                self.entries.remove(victim);
            }
        }

        self.clock = self.clock.saturating_add(1);
        self.entries.push(Entry {
            key: key.clone(),
            document,
            user_units,
            used: self.clock,
        });
        Ok(())
    }

    /// Borrows a document and marks it as the most recently used.
    pub(crate) fn get(&mut self, key: &SourceKey) -> Option<&PdfDocument<'static>> {
        let position = self.entries.iter().position(|entry| &entry.key == key)?;
        self.clock = self.clock.saturating_add(1);
        self.entries[position].used = self.clock;
        Some(&self.entries[position].document)
    }

    /// The page's declared `/UserUnit`, or a refusal when it could not be read.
    pub(crate) fn user_unit(&mut self, key: &SourceKey, index: u32) -> Result<f64, CoreError> {
        let entry = self
            .entries
            .iter()
            .find(|entry| &entry.key == key)
            .ok_or_else(|| {
                CoreError::new(ErrorCode::SourceMissing)
                    .with_message("This page cannot be measured because its document is not open.")
                    .with_detail("call Renderer::open_source with the pinned bytes first")
            })?;
        let Some(units) = entry.user_units.as_ref() else {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("This page's unit could not be read, so annotations cannot be placed on it.")
                .with_detail("user_unit_unreadable"));
        };
        units.get(index as usize).copied().ok_or_else(|| {
            CoreError::new(ErrorCode::PageIndexOutOfRange)
                .with_message("That page is not in the open document.")
                .with_detail(format!("page_index={index}"))
        })
    }

    /// Drops one document, for the close-source path.
    pub(crate) fn close(&mut self, key: &SourceKey) {
        self.entries.retain(|entry| &entry.key != key);
    }
}

/// The number of pages, refused when it does not fit the protocol's `u32`.
pub(crate) fn page_count(document: &PdfDocument) -> Result<u32, CoreError> {
    let count = document.pages().len();
    u32::try_from(count).map_err(|_| {
        CoreError::new(ErrorCode::TooLarge)
            .with_message("This document reports more pages than Libellus can address.")
            .with_detail(format!("pages={count}"))
    })
}

/// One page by zero-based index.
pub(crate) fn page<'a>(document: &'a PdfDocument<'_>, index: u32) -> Result<PdfPage<'a>, CoreError> {
    let out_of_range = || {
        CoreError::new(ErrorCode::PageIndexOutOfRange)
            .with_message("That page is not in the open document.")
            .with_detail(format!("page_index={index}"))
    };
    let position = u16::try_from(index).map_err(|_| out_of_range())?;
    document.pages().get(position).map_err(|_| out_of_range())
}

/// The page's own `/Rotate` in degrees, through the binding's rotation enum.
pub(crate) fn page_rotation_degrees(page: &PdfPage<'_>) -> Result<i32, CoreError> {
    page.rotation()
        .map(|rotation| rotation.as_degrees() as i32)
        .map_err(|err| {
            CoreError::new(ErrorCode::Internal)
                .with_message("pdfium could not read this page's rotation.")
                .with_detail(err.to_string())
        })
}

fn least_recently_used(ticks: &[u64]) -> Option<usize> {
    ticks
        .iter()
        .enumerate()
        .min_by_key(|(_, tick)| **tick)
        .map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_chooses_the_oldest_use() {
        assert_eq!(least_recently_used(&[9, 2, 7]), Some(1));
        assert_eq!(least_recently_used(&[1]), Some(0));
        assert_eq!(least_recently_used(&[]), None);
    }
}
