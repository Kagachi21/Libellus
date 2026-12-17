//! Where a writing command gets its pinned store and its parsed sources.
//!
//! The invariant this module protects: **a write never reads the user's path.**
//! `merge`, `split` and `rotate` pin every input into a scratch directory and
//! graft from the pinned bytes, exactly as the app does. That is not ceremony —
//! it is the fix for the double-rotation defect (`native/docs/DEVIATIONS.md`
//! T-03; `docs/QA-REPORT.md` (Tauri build) QA-04 lineage): a second save must
//! start from the page as it was *opened*, not from
//! the file the first save just wrote. A CLI that passed the user's path straight
//! to the writer would reintroduce that bug in the one tool used to prove it is
//! fixed.
//!
//! The scratch directory is created under the OS temporary directory, keyed by
//! process id and a counter, and removed when the [`Context`] is dropped. Removal
//! is best effort and ignores failure: a leftover directory under `%TEMP%` is a
//! tidiness problem, and failing a successful write because cleanup failed would
//! turn it into a data problem.
//!
//! Read-only commands (`probe`, `pages`, `inspect`) deliberately do **not** use
//! this type. They never write, so they have nothing to pin, and paying for a
//! copy of a 300 MB file to print its page count would be the wrong trade. They
//! read the bytes once and parse them once; see `cmd::read_bytes` and
//! `cmd::parse`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use libellus_core::error::ErrorCode;
use libellus_core::pdf::PdfCtx;
use libellus_core::source::SourceRef;
use libellus_core::store::SourceStore;

use crate::output::Failure;
use crate::EngineError;

/// A temporary directory that deletes itself.
///
/// The serial is process-local and monotonic, so two `Context`s in one process
/// never share a root even if the first is still alive.
pub struct Scratch {
    path: PathBuf,
}

impl Scratch {
    /// Creates a fresh directory under the OS temporary directory.
    pub fn create() -> Result<Self, Failure> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "libellus-cli-{}-{serial}",
            std::process::id()
        ));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    /// The directory.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Best effort. A failure here is a leftover directory, not a lost file.
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// A pinned store plus the scratch directory it lives in.
pub struct Context {
    /// Held for its `Drop`. Nothing reads it after construction, and that is the
    /// point: the directory must outlive the store.
    _scratch: Scratch,
    store: SourceStore,
}

impl Context {
    /// Creates a scratch directory and a store that pins into it.
    pub fn new() -> Result<Self, Failure> {
        let scratch = Scratch::create()?;
        let store = SourceStore::new(scratch.path().join("pinned"));
        Ok(Self {
            _scratch: scratch,
            store,
        })
    }

    /// The store, for the write path.
    pub fn store_mut(&mut self) -> &mut SourceStore {
        &mut self.store
    }

    /// The scratch directory this context owns. Commands that need a working
    /// directory for an intermediate file use it, so the directory is removed
    /// when the command ends.
    pub fn scratch(&self) -> &Path {
        self._scratch.path()
    }

    /// Pins `path`, parses **the pinned bytes**, and returns the plan's view of the
    /// source.
    ///
    /// Parsing the pin rather than the path is the whole contract of this type: if
    /// the user's file changes between the pin and the parse, the two would
    /// disagree, and the plan would be validated against one document while the
    /// graft read another.
    ///
    /// The parse is dropped unless a caller asks for `open_with_context`. The
    /// writer re-parses from the same pinned bytes through
    /// `pdf::save::load_sources`, and holding a second parse of every input alive
    /// across a merge would double the peak memory for no benefit. What the parse is
    /// for here is exactly two facts: the file is readable, and it has this many
    /// pages.
    pub fn open(&mut self, path: &Path) -> Result<SourceRef, Failure> {
        self.open_with_context(path).map(|(source, _)| source)
    }

    /// Pins and parses `path`, keeping the parse for callers that need page-tree
    /// facts at build time.
    ///
    /// Only annotation creation needs the parsed document here, to adopt our own
    /// marks before allocating a new `/NM` serial. Every other writer calls `open`
    /// and drops the parse, so this variant is opt-in rather than the default.
    pub fn open_with_context(&mut self, path: &Path) -> Result<(SourceRef, PdfCtx), Failure> {
        if !path.exists() {
            return Err(Failure::engine(
                EngineError::new(ErrorCode::SourceMissing)
                    .with_message(format!("{} is not there.", path.display())),
            ));
        }

        let opened = self.store.open(path)?;
        let bytes = self.store.read_bytes(&opened.key)?;
        let context = PdfCtx::from_bytes(&bytes, None)?;

        // The reader supplies the two facts only the page-tree walk knows; the store
        // supplies the stability grade, the size and the fingerprint from its own
        // record. `path` is overwritten afterwards because the store holds the
        // canonical path and the plan should display the one the user typed.
        let page_count = crate::count_as_u32(context.page_count());
        let pdf_version = context.version.to_string();

        let mut source = match self.store.source_ref(&opened.key, page_count, &pdf_version) {
            Some(source) => source,
            None => SourceRef::new(opened.key.clone(), path.to_path_buf(), page_count),
        };
        source.path = path.to_path_buf();
        // `encrypted` and `editable` are no longer restated here. `source_ref` sets
        // them, and its doc comment says why they are constants: `PdfCtx` has no
        // `encrypted` field on purpose — `load_bytes` returns `NeedsPassword` before
        // the type is constructed — so every source that reaches this line is
        // unencrypted and editable by construction. One statement of that reason, at
        // the one place that writes the values, is enough.
        //
        // The `None` arm cannot fire today: the key came from `open` on this same
        // store, so the entry exists. It stays because `source_ref` returns an
        // `Option` and a `None` here would otherwise be a panic in a CLI.

        Ok((source, context))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scratch_directory_is_created_and_removed() {
        let path = {
            let scratch = Scratch::create().expect("scratch");
            let path = scratch.path().to_path_buf();
            assert!(path.is_dir());
            path
        };
        assert!(!path.exists(), "the directory outlived its guard");
    }

    #[test]
    fn two_contexts_never_share_a_root() {
        let first = Context::new().expect("first");
        let second = Context::new().expect("second");
        assert_ne!(first.store.root(), second.store.root());
    }

    #[test]
    fn a_page_count_beyond_u32_saturates() {
        assert_eq!(crate::count_as_u32(3), 3);
        assert_eq!(crate::count_as_u32(usize::MAX), u32::MAX);
    }

    #[test]
    fn opening_a_path_that_is_not_there_is_a_missing_input() {
        let mut context = Context::new().expect("context");
        let failure = context
            .open(Path::new("definitely-not-a-file-here.pdf"))
            .err();
        match failure {
            Some(failure) => assert_eq!(failure.exit_code(), crate::output::EXIT_MISSING_INPUT),
            None => panic!("a missing file must fail"),
        }
    }
}
