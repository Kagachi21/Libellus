//! Jobs, their identifiers, their progress and their cancellation.
//!
//! The invariant this module protects: **cancellation is not a shared flag on
//! the render path**. A raster request is cancelled by a per-page generation
//! counter owned by the viewer's texture cache; a *job* — a linear loop over
//! pages or files — is cancelled by a `CancelToken` checked at every page and
//! file boundary. Two mechanisms because the two shapes are different, and
//! using one where the other belongs produces either a stale upload or a job
//! that ignores Cancel.
//!
//! `JobId` is monotonic and process-local. It is never persisted: a job does not
//! survive the process, so an identifier that could appear in a file would be a
//! promise the product cannot keep.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::compress::CompressSpec;
use crate::export::job::ExportFile;
use crate::import::office::OfficeFormat;
use crate::pdf::atomic::CollisionPolicy;
use crate::pdf::save::Materialisation;
use crate::plan::DocumentModel;
use crate::store::SourceStore;

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

/// A job identifier. Carried by every `Event::Progress` and by
/// `Event::JobDone`, which is what closes the "job id never reaches the UI"
/// defect (`docs/QA-REPORT.md` (Tauri build) QA-05).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub u64);

impl JobId {
    /// Allocates the next identifier. Monotonic within the process, starting
    /// at 1 so that 0 reads as "no job" in a debugger.
    pub fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        JobId(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// Wraps a raw value. For tests and for a message that round-tripped
    /// through a log; production code calls `next`.
    pub const fn from_raw(raw: u64) -> Self {
        JobId(raw)
    }

    /// The raw value.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

// ---------------------------------------------------------------------------
// Cancellation
// ---------------------------------------------------------------------------

/// A shared cancel flag, one per running job.
///
/// Cloned into the job and kept by the UI. `cancel()` is the only writer and it
/// never unsets: a cancelled job stays cancelled, because a job that resumed
/// after Cancel would have to reason about which pages it already wrote.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    /// Requests cancellation. Safe to call from any thread, any number of times.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// True once `cancel()` has been called. Checked at page and file
    /// boundaries only, so the check is never the hot path.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// True when the job must stop, which means `cancel()` has been called.
    ///
    /// Deliberately the same answer as [`CancelToken::is_cancelled`], and named
    /// separately only because call sites read better as "should I stop?" than
    /// "is it cancelled?". **Dropping a token does not stop a job**: the token is
    /// an `Arc<AtomicBool>` and a job holds its own clone, so an abandoned handle
    /// leaves the work running. Dropping a handle is not a cancellation protocol,
    /// and inventing one here would give the application a second way to stop a
    /// job — the first being this flag, which the UI's Cancel button sets.
    pub fn should_stop(&self) -> bool {
        self.is_cancelled()
    }
}

// ---------------------------------------------------------------------------
// Progress
// ---------------------------------------------------------------------------

/// Which part of a job is running. Shown in the status bar job slot, so the
/// user can tell "Reading" from "Writing" on a slow file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Reading,
    Grafting,
    Overlaying,
    Writing,
    Rasterising,
    Recognising,
    Encoding,
    /// A search pass over extracted text.
    ///
    /// `native/docs/ARCHITECTURE.md` §3.4 declares it because search reports
    /// progress and can be cancelled like any other long pass, even though it runs
    /// on the render thread rather than the job thread: text extraction is a
    /// pdfium call and pdfium is owned by that thread (ADR-05). Matching lives in
    /// [`crate::search`].
    Searching,
}

impl Phase {
    /// The label shown in the job slot.
    pub fn label(self) -> &'static str {
        match self {
            Phase::Reading => "Reading",
            Phase::Grafting => "Building pages",
            Phase::Overlaying => "Applying overlays",
            Phase::Writing => "Writing",
            Phase::Rasterising => "Rendering",
            Phase::Recognising => "Recognising text",
            Phase::Encoding => "Encoding",
            Phase::Searching => "Searching",
        }
    }
}

/// How far a job has got.
///
/// `total == 0` means "the job cannot say" and the surface shows an
/// indeterminate bar rather than dividing by zero. Progress is throttled to
/// `limits::PROGRESS_EVENTS_PER_SECOND` by the job thread, so a 200-page run
/// produces roughly 200 events over its whole duration rather than one per word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub job: JobId,
    pub phase: Phase,
    pub done: u32,
    pub total: u32,
}

impl Progress {
    pub fn new(job: JobId, phase: Phase, done: u32, total: u32) -> Self {
        Self {
            job,
            phase,
            done,
            total,
        }
    }

    /// Completion in `0.0..=1.0`, or `None` when the total is unknown.
    pub fn fraction(&self) -> Option<f32> {
        if self.total == 0 {
            return None;
        }
        let done = self.done.min(self.total);
        Some(done as f32 / self.total as f32)
    }

    /// True when every unit is done.
    pub fn is_complete(&self) -> bool {
        self.total > 0 && self.done >= self.total
    }
}

// ---------------------------------------------------------------------------
// Job results
// ---------------------------------------------------------------------------

/// What a finished job produced, for the one field of `Event::JobDone` that
/// carries a result rather than an outcome.
///
/// `native/docs/ARCHITECTURE.md` §3.4 declares `payload: Option<JobPayload>` and
/// does not define the type. This is a **summary, not a per-kind result**: the job
/// slot shows one line — what was written or opened, how big, how many pages — and
/// nothing else reads it, which is why it is three optional scalars rather than an
/// enum with a variant per [`JobKind`]. The write path's own return value is
/// `Option<pdf::atomic::Written>` — a path and a `created` flag — and it does not
/// cross a channel; a job that needs more than this adds it here rather than
/// sending the engine's internals, because the protocol carries values a surface
/// can show.
///
/// A cancelled or failed job sends `None`: a partial result is not a result, and
/// the fields are not a progress report (`Progress` is).
///
/// [`JobKind::Open`] fills all three from a file it *read* rather than wrote: a
/// path, the bytes behind it and a page count are what a file just opened produces,
/// and they are the same three a save reports. One summary serves both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobPayload {
    /// The file or directory the job wrote, when it wrote one; for an `Open` job,
    /// the file it read.
    pub path: Option<PathBuf>,
    /// Bytes written, or read, when the job measured them.
    pub bytes: Option<u64>,
    /// Pages or files processed, when the job counted them.
    pub pages: Option<u32>,
}

// ---------------------------------------------------------------------------
// Job kinds
// ---------------------------------------------------------------------------

/// How a document is being written.
///
/// `WriteBack` writes over the file the session was opened from and refreshes
/// that path's fingerprint afterwards. `Copy` and `Extract` never touch the
/// source. The mode is a field rather than a boolean because the three have
/// different failure surfaces: `WriteBack` must verify the fingerprint first,
/// the other two must not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveMode {
    WriteBack,
    Copy,
    Extract,
}

/// One output file of a split: a 1-based inclusive page range and the file it
/// becomes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    #[serde(default)]
    pub first: u32,
    #[serde(default)]
    pub last: u32,
    #[serde(default)]
    pub filename: String,
}

impl Segment {
    pub fn new(first: u32, last: u32, filename: impl Into<String>) -> Self {
        Self {
            first,
            last,
            filename: filename.into(),
        }
    }

    /// How many pages the segment covers, or 0 for an inverted range.
    ///
    /// Saturating, because both ends are `#[serde(default)]` and `first: 0` is
    /// what a *missing* field takes: `Segment::new(0, u32::MAX, "a.pdf")` is the
    /// default input, and `last - first + 1` overflows on it. A page count that
    /// saturates at `u32::MAX` is wrong; a panic inside the function that was
    /// asked to count pages is worse.
    pub fn page_count(&self) -> u32 {
        if self.last < self.first {
            0
        } else {
            self.last.saturating_sub(self.first).saturating_add(1)
        }
    }
}

/// The work a job thread can be asked to do.
///
/// Variants are **additive**: later batches extend this enum and never renumber
/// or repurpose an existing variant. The model is boxed because a 1000-page plan
/// is moved into the job, not copied, and the enum is otherwise kept small
/// enough to sit in a bounded channel.
#[derive(Debug, Clone)]
pub enum JobKind {
    /// Materialise the plan to `dest` through the single write path.
    Save {
        dest: PathBuf,
        mode: SaveMode,
        model: Box<DocumentModel>,
    },
    /// The UI's save: the same single write path, plus the side inputs a
    /// dialog can change (crop and collision policy) and the store clone the
    /// worker needs to read pinned bytes.
    SaveWith {
        dest: PathBuf,
        policy: CollisionPolicy,
        mode: SaveMode,
        model: Box<DocumentModel>,
        store: SourceStore,
        materialisation: Box<Materialisation>,
    },
    /// Materialise one output file per segment into `dir`.
    SplitToDir {
        dir: PathBuf,
        segments: Vec<Segment>,
        model: Box<DocumentModel>,
    },
    /// Lossless recompression, with the no-reduction guard.
    Compress {
        dest: PathBuf,
        model: Box<DocumentModel>,
    },
    /// Open a file: pin it, fingerprint it, parse it, and report what was read.
    ///
    /// `native/docs/ARCHITECTURE.md` §11.1's open sequence runs this on the job
    /// thread, and the reason is size rather than tidiness: pinning and parsing a
    /// 300 MB file is seconds of work that needs a progress bar and a Cancel
    /// button, and on the caller's thread it is a window that does not repaint.
    ///
    /// The three facts it reports — the path, the bytes read and the page count —
    /// are exactly [`JobPayload`]'s three fields, which is the shape that type was
    /// drawn for. The session itself is answered with the richer `Event::Opened
    /// { key, info }`, which is §11.1's next step and carries the version, the
    /// encryption state and the Info dictionary as well; `Event::JobDone` still
    /// closes the job either way, because a job slot with no terminal event is a
    /// spinner that never stops.
    ///
    /// **No password field.** This build's load path offers none —
    /// `pdf::save::load_sources` passes `None` deliberately, because an encrypted
    /// source cannot be edited here — and an encrypted file is reported
    /// `NeedsPassword` with the sentence that says it can still be viewed. A job
    /// carrying a secret it cannot use could only fail later, with a worse message.
    /// `Command::Open` on the render thread does carry one, because the renderer is
    /// what handles passwords (`DEVIATIONS.md` V9).
    Open {
        path: PathBuf,
    },
    /// One saved image becomes one PDF page through `images_to_pdf`.
    ///
    /// This is a PDF write, but it is not a plan materialisation: there is no
    /// page to graft. The one entry point still calls `write_document` for the
    /// final file, so no second PDF writer appears here.
    ///
    /// `cleanup` runs on the decoded pixels before the page is built. It is
    /// [`crate::scan::clean::ScanCleanup::NONE`] for capture and image import;
    /// the scan dialog is where the three steps are opted into.
    ImagesToPdf {
        input: PathBuf,
        output: PathBuf,
        dpi: u16,
        policy: CollisionPolicy,
        cache_root: PathBuf,
        cleanup: crate::scan::clean::ScanCleanup,
    },
    /// Writes bytes already encoded by the export command on the render thread.
    ///
    /// The bytes are shared, not cloned: a 40-page PNG batch can be large, and
    /// this channel is a pointer move. The format's limitation sentence travels
    /// with the job so the completion message needs no second copy of it.
    WriteExport {
        files: Arc<Vec<ExportFile>>,
        note: Option<String>,
    },
    /// FR-109: convert one Office file with the converter binary the user named.
    ///
    /// The converter writes into `work_root`; the PDF it produced is verified
    /// and placed at `output` through the same atomic write as every other
    /// import. `format` is the format resolved from the input's extension, so
    /// the worker never re-derives it from the path.
    OfficeToPdf {
        input: PathBuf,
        format: OfficeFormat,
        converter: PathBuf,
        output: PathBuf,
        policy: CollisionPolicy,
        work_root: PathBuf,
    },
    /// FR-70: one file of a batch compress.
    ///
    /// The app drives the batch one file per job, so a file that fails is
    /// recorded and the next still runs. The worker opens `input`, builds the
    /// one-source plan and writes `dest` through the single write path with
    /// `spec` in the materialisation; `dest` is the full output path the app
    /// derived with `batch::output_name`, and the write keeps an existing file
    /// under a new name instead of overwriting it.
    BatchCompress {
        input: PathBuf,
        dest: PathBuf,
        spec: CompressSpec,
    },
    // OCR does not add a variant here: `Command::OcrPrepare` produces the
    // fitted layer specs on the render thread and the app writes them through
    // `SaveWith` with `Materialisation.ocr_layers`, so the single write path
    // still owns the file.
}

impl JobKind {
    /// The phase a job starts in, so the first `Progress` event is not a lie.
    pub fn initial_phase(&self) -> Phase {
        match self {
            JobKind::Save { .. } | JobKind::SaveWith { .. } => Phase::Reading,
            JobKind::SplitToDir { .. } => Phase::Reading,
            JobKind::Compress { .. } => Phase::Reading,
            // Opening is reading: the pin, the fingerprint and the parse are the
            // three things `Phase::Reading` names, and there is no earlier step.
            JobKind::Open { .. } => Phase::Reading,
            JobKind::ImagesToPdf { .. } => Phase::Writing,
            // The slow part already ran on the render thread; this job only
            // puts the encoded bytes on disk.
            JobKind::WriteExport { .. } => Phase::Writing,
            // The converter is reading the Office file for most of the run and
            // writing its PDF at the end; the first phase is the honest one.
            JobKind::OfficeToPdf { .. } => Phase::Reading,
            JobKind::BatchCompress { .. } => Phase::Reading,
        }
    }

    /// How many units of work the job will report, or 0 when it cannot say.
    pub fn total_units(&self) -> u32 {
        match self {
            JobKind::Save { model, .. } | JobKind::SaveWith { model, .. } => {
                model.pages.len() as u32
            }
            JobKind::SplitToDir { model, .. } => model.pages.len() as u32,
            JobKind::Compress { model, .. } => model.pages.len() as u32,
            // The page count is what this job is finding out. Until the parse
            // returns there is no number to divide by, and `0` is `Progress`'s own
            // "cannot say" — an indeterminate bar, rather than one that jumps from
            // empty to done the moment the file opens.
            JobKind::Open { .. } => 0,
            JobKind::ImagesToPdf { .. } => 1,
            JobKind::WriteExport { files, .. } => files.len() as u32,
            // The page count is only known after the converter finishes.
            JobKind::OfficeToPdf { .. } => 0,
            // The page count is only known after the input opens.
            JobKind::BatchCompress { .. } => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_ids_are_monotonic_and_non_zero() {
        let first = JobId::next();
        let second = JobId::next();
        assert!(first.raw() >= 1);
        assert!(second.raw() > first.raw());
    }

    #[test]
    fn a_cancel_token_stays_cancelled() {
        let token = CancelToken::new();
        assert!(!token.is_cancelled());
        assert!(!token.should_stop());
        let clone = token.clone();
        clone.cancel();
        assert!(token.is_cancelled());
        assert!(token.should_stop());
    }

    #[test]
    fn progress_fraction_handles_an_unknown_total() {
        let job = JobId::from_raw(7);
        assert_eq!(Progress::new(job, Phase::Reading, 0, 0).fraction(), None);
        assert_eq!(
            Progress::new(job, Phase::Writing, 5, 10).fraction(),
            Some(0.5)
        );
        // A job that reports past its total is clamped, not allowed to exceed 1.
        assert_eq!(
            Progress::new(job, Phase::Writing, 40, 10).fraction(),
            Some(1.0)
        );
        assert!(Progress::new(job, Phase::Writing, 10, 10).is_complete());
    }

    #[test]
    fn segment_page_count_is_inclusive() {
        assert_eq!(Segment::new(1, 10, "a.pdf").page_count(), 10);
        assert_eq!(Segment::new(25, 25, "b.pdf").page_count(), 1);
        assert_eq!(Segment::new(10, 1, "c.pdf").page_count(), 0);
    }
}
