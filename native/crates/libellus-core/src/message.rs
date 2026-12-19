//! The thread protocol: what the user interface sends to a worker and what a
//! worker sends back.
//!
//! Two dedicated threads, never a pool (ADR-05): one owns the native rasteriser,
//! one runs jobs. The UI never blocks on either — it drains the event channel with
//! `try_recv` at the top of the frame — so every message here is a value that
//! crosses a channel exactly once and is then dropped.
//!
//! Because of that, **nothing in this module is persisted and nothing here is
//! serialised.** These types carry `Debug` only. A `Command` holds a cancel token
//! and a `Event::PageRendered` holds an `Arc<[u8]>` of pixels; neither belongs in
//! a file, and giving them serde would invite exactly that.
//!
//! `pixels` is `Arc<[u8]>`, not `Vec<u8>`: an A4 page at 150 DPI is 8.7 MB and it
//! crosses the channel once, so it must be a pointer move rather than a copy.
//!
//! Variants are **additive**. Later batches extend these enums; nothing is
//! renumbered, repurposed or removed, and new variants are grouped with a comment
//! naming the batch that adds them.

use std::path::PathBuf;
use std::sync::Arc;

use crate::annot::{AnnotationStore, CommentRecord};
use crate::compare::Report as CompareReport;
use crate::error::ErrorCode;
use crate::export::job::{ExportFile, ExportFormat, ExportSpec};
use crate::font_subset::FontFace;
use crate::geom::{PdfRect, Rotation};
use crate::ocr::OcrLayerSpec;
use crate::pdf::metadata::InfoRead;
use crate::plan::{AnnotFootprint, Uid};
use crate::search::Hit;
use crate::source::SourceKey;
use crate::traits::{PageBox, TextLine};

pub use crate::job::{
    CancelToken, JobId, JobKind, JobPayload, Phase, Progress, SaveMode, Segment,
};

// ---------------------------------------------------------------------------
// Opening
// ---------------------------------------------------------------------------

/// What the reader learned about a source when it walked the page tree.
///
/// Kept separate from `SourceRef` because it is the reader's answer, not the
/// store's bookkeeping: the session joins the two.
#[derive(Debug, Clone, PartialEq)]
pub struct DocInfo {
    pub page_count: u32,
    /// The header version, e.g. `"1.7"`.
    pub pdf_version: String,
    pub encrypted: bool,
    /// False when the writer cannot decrypt the file or its permissions forbid
    /// modification. Viewing still works.
    pub editable: bool,
    pub title: Option<String>,
    pub author: Option<String>,
    /// The whole Info dictionary, for the metadata editor. `title` and `author`
    /// stay as the short form used by the tab strip and the command palette.
    pub info: InfoRead,
    /// Libellus marks adopted from this source, keyed by `/NM` serial.
    pub annotations: AnnotationStore,
    /// The one scan's comments, including foreign marks and Libellus marks.
    pub comments: Vec<CommentRecord>,
    /// Source index and plan footprint for each adopted Libellus mark. The app
    /// attaches these to the real page `Uid`s after it builds the model.
    pub annotation_footprints: Vec<(u32, AnnotFootprint)>,
    /// Highest serial seen, including broken marks that were not adopted. A new
    /// mark must start above it so a save cannot overwrite one of those marks.
    pub annotation_floor: u64,
    /// One authoritative box per source page, in document order.
    ///
    /// The viewer needs this before the first raster so a page has its real
    /// proportions while it is loading. It comes from `PageRasterizer::page_box`
    /// on the render thread: computing a second copy in the app would be another
    /// implementation of the same geometry question, and those two copies have
    /// drifted before.
    pub boxes: Vec<PageBox>,
}

impl Default for DocInfo {
    fn default() -> Self {
        Self {
            page_count: 0,
            pdf_version: String::new(),
            encrypted: false,
            editable: true,
            title: None,
            author: None,
            info: InfoRead::default(),
            annotations: AnnotationStore::new(),
            comments: Vec::new(),
            annotation_footprints: Vec::new(),
            annotation_floor: 0,
            boxes: Vec::new(),
        }
    }
}

/// Why rendering is unavailable. This is a first-class application state, not a
/// startup failure (ADR-14): the window opens and shows a designed panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderUnavailableReason {
    /// The library was not found. `searched` is every path tried, in order, so
    /// the panel can show them and `hint` names the exact command to run.
    LibraryMissing {
        searched: Vec<PathBuf>,
        hint: String,
    },
    /// The library loaded but is the wrong ABI or architecture. Both paths are
    /// named, because "incompatible" without saying with what is not an error
    /// message.
    Incompatible { expected: String, loaded: String },
    /// Anything else, already phrased for a person.
    Other(String),
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// One output page for the render thread's OCR pass.
///
/// The plan may reorder, rotate or duplicate pages from several sources, so a
/// page is named by its source plus the 1-based position it occupies in the
/// plan. `page` is where the fitted layer is attached; the pixels come from
/// `key`/`index` rendered at `rotation`.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrPageRequest {
    pub key: SourceKey,
    pub index: u32,
    pub rotation: Rotation,
    /// 1-based page in the plan the text layer is written to.
    pub page: u32,
}

/// Work for the render thread or the job thread.
///
/// Which thread a variant belongs to is decided by the caller: `Open`,
/// `CloseSource`, `RenderPage`, `ExtractText`, `Search`, `Compare`, `Export`,
/// `BatchConvert` and `OcrPrepare` go to the render thread; `Run` and `Cancel`
/// go to the job thread (`Cancel` reaches both, because an export is cancelled
/// on the render thread and its final write is cancelled on the job thread);
/// `Shutdown` goes to both.
#[derive(Debug)]
pub enum Command {
    // --- render thread ---------------------------------------------------
    /// Open a source and report its page tree as `Event::Opened`.
    Open {
        path: PathBuf,
        password: Option<String>,
    },
    /// Drop a source from the renderer's document cache.
    CloseSource { key: SourceKey },
    /// Rasterise one page.
    ///
    /// `generation` is the slot's generation at request time. The renderer echoes
    /// it back unchanged; the texture cache drops any reply whose generation is
    /// stale. That echo **is** the cancellation mechanism for rendering, which is
    /// why there is no cancel flag on this path.
    RenderPage {
        uid: Uid,
        key: SourceKey,
        index: u32,
        rotation: Rotation,
        dpi_bucket: u16,
        generation: u64,
    },
    /// Extract one page's text with per-character boxes.
    ExtractText {
        key: SourceKey,
        index: u32,
        generation: u64,
    },
    /// Search a source's pages for a query.
    ///
    /// Runs on the **render** thread, not the job thread: the matching itself is
    /// pure text work, but the text comes from pdfium and pdfium belongs to that
    /// thread (ADR-05). It therefore carries the same two mechanisms a render
    /// request carries, for the same two reasons: `generation` invalidates a scan
    /// whose query the user has already replaced — the results are dropped rather
    /// than shown against the wrong query — and `cancel` stops one that is still
    /// wanted but no longer needed.
    Search {
        key: SourceKey,
        /// 0-based page indices to scan, in the order the caller wants them
        /// reported.
        pages: Vec<u32>,
        query: String,
        case_sensitive: bool,
        generation: u64,
        cancel: CancelToken,
    },
    /// Compares two PDFs on the render thread.
    ///
    /// Both files are read and opened here because pdfium owns open documents;
    /// the comparison itself is the same core function the CLI calls. The job
    /// id is allocated by the UI so the result and the terminal `JobDone` land
    /// in the same slot.
    Compare {
        id: JobId,
        first: PathBuf,
        second: PathBuf,
        cancel: CancelToken,
    },
    /// Encodes one export request on the render thread.
    ///
    /// The renderer owns pdfium, so extraction and rasterisation cannot move to
    /// the job thread. The worker does not write files: it sends
    /// `Event::ExportPrepared`, and the app forwards the encoded bytes as a
    /// `JobKind::WriteExport` job. That split keeps one pdfium owner and one
    /// atomic byte writer.
    Export {
        id: JobId,
        spec: ExportSpec,
        cancel: CancelToken,
    },
    /// Prepares one file of a batch convert on the render thread (FR-70).
    ///
    /// The batch loop lives in the app: it sends one input at a time, forwards
    /// the encoded bytes to the job thread as a `JobKind::WriteExport`, and
    /// sends the next input after the write reports back. The worker still
    /// writes nothing, so the split that keeps one pdfium owner and one atomic
    /// byte writer is unchanged. `index` is the input's position in the batch
    /// and is echoed on the reply, so a late reply is matched to its own row.
    BatchConvert {
        id: JobId,
        index: u32,
        input: PathBuf,
        format: ExportFormat,
        dpi: u16,
        /// Folder the output file is named into, with `batch::output_name`.
        out_dir: PathBuf,
        cancel: CancelToken,
    },
    /// Recognises plan pages on the render thread (FR-15…FR-19, FR-108).
    ///
    /// The worker loads the local language packs, skips pages that already
    /// carry text when `only_without_text` is set, rasterises each remaining
    /// page through pdfium and runs the recogniser. It writes nothing: the app
    /// forwards the fitted layer specs to the job thread as a `SaveWith` copy,
    /// so the single write path still writes every file. `page` is 1-based in
    /// the plan, which is what the layer is attached to.
    OcrPrepare {
        id: JobId,
        pages: Vec<OcrPageRequest>,
        only_without_text: bool,
        dpi: u16,
        languages: Vec<String>,
        pack_root: Option<PathBuf>,
        face: FontFace,
        show_layer: bool,
        cancel: CancelToken,
    },

    // --- job thread ------------------------------------------------------
    /// Run a job. The id is allocated by the UI so `Event::Progress` and
    /// `Event::JobDone` can be matched to the job slot that offered Cancel; the
    /// cancel token travels with it so that slot keeps a second handle.
    Run {
        id: JobId,
        job: JobKind,
        cancel: CancelToken,
    },
    /// Request cancellation of a running job by identity.
    Cancel { job: JobId },

    // --- both ------------------------------------------------------------
    /// Exit the thread's loop. The only message a worker must always honour.
    Shutdown,
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// What a worker reports back.
#[derive(Debug)]
pub enum Event {
    // --- opening ---------------------------------------------------------
    /// A source was read successfully.
    ///
    /// `path` travels with the answer because the app has to pin the same file
    /// the worker parsed. Carrying it here, rather than trusting an "opening"
    /// field on the app, means two overlapping opens cannot attach the second
    /// worker's page boxes to the first file's tab.
    Opened {
        key: SourceKey,
        path: PathBuf,
        info: DocInfo,
    },
    /// A source could not be read. `message` is already phrased for a person;
    /// `detail` is for the log.
    OpenFailed {
        code: ErrorCode,
        message: String,
        detail: Option<String>,
    },

    // --- rendering -------------------------------------------------------
    /// One page's pixels, RGBA8, row-major, y down.
    ///
    /// `generation` and `dpi_bucket` are echoed from the request so the cache can
    /// decide whether this reply still matters.
    PageRendered {
        uid: Uid,
        generation: u64,
        dpi_bucket: u16,
        width: u32,
        height: u32,
        pixels: Arc<[u8]>,
    },
    /// One page failed to render. The page keeps its place in the layout and
    /// shows an error badge; the document does not fail.
    PageRenderFailed {
        uid: Uid,
        generation: u64,
        code: ErrorCode,
        message: String,
    },
    /// One page's text, with per-character boxes in page space.
    TextExtracted {
        key: SourceKey,
        index: u32,
        generation: u64,
        lines: Vec<TextLine>,
    },
    /// The two files were compared. The report is shared because the render
    /// worker produces it once and the dialog only reads it.
    ComparePrepared {
        job: JobId,
        report: Arc<CompareReport>,
    },
    /// An export has been encoded and is ready for the job thread to write.
    ///
    /// `files` is shared so the same bytes cross to the job worker without a
    /// second copy. `note` is the format's limitation sentence, shown once in
    /// the completion message.
    ExportPrepared {
        job: JobId,
        files: Arc<Vec<ExportFile>>,
        pages: u32,
        note: Option<String>,
    },
    /// One batch input was converted and is ready for the job thread to write.
    BatchPrepared {
        job: JobId,
        index: u32,
        files: Arc<Vec<ExportFile>>,
        note: Option<String>,
    },
    /// One batch input could not be converted. The batch is not over: the app
    /// records this row and asks for the next input.
    BatchFailed {
        job: JobId,
        index: u32,
        message: String,
    },
    /// The OCR pass finished and produced one layer spec per page with words.
    ///
    /// `cancelled` is true when Cancel stopped the run after some pages; the
    /// specs hold the pages that finished, which are still written. `note`
    /// says how many pages were recognised or that the run was cut short.
    OcrPrepared {
        job: JobId,
        specs: Vec<OcrLayerSpec>,
        pages: u32,
        cancelled: bool,
        note: Option<String>,
    },

    // --- searching -------------------------------------------------------
    /// One page's hits, streamed per page so the first results appear before the
    /// scan finishes. `generation` is echoed from the request, so a reply to a
    /// superseded query is dropped instead of shown.
    SearchHits {
        generation: u64,
        /// The 0-based source page index these hits are on.
        index: u32,
        /// The matcher's own `Hit`, not a protocol-shaped copy: a second shape
        /// here would be a second definition of what a search result contains.
        hits: Vec<Hit>,
    },
    /// The scan ended, one way or another. Always arrives, like `JobDone`:
    /// `cancelled` distinguishes "you stopped it" from "it finished", and a search
    /// bar with no terminal event is a spinner that never stops.
    SearchDone {
        generation: u64,
        /// How many pages were actually scanned, which is fewer than requested
        /// when the pass was cancelled.
        scanned: u32,
        cancelled: bool,
    },

    // --- jobs ------------------------------------------------------------
    /// Throttled to `limits::PROGRESS_EVENTS_PER_SECOND` per job.
    Progress { progress: Progress },
    /// A job finished, failed or was cancelled.
    ///
    /// This always arrives, including on cancel: a job slot with no terminal event
    /// is a spinner that never stops, which is the defect `docs/QA-REPORT.md`
    /// (Tauri build) QA-05 recorded — every long command minted a job id and
    /// emitted progress, and no command returned that id to the caller, so the
    /// status bar had nothing to show and no Cancel to offer.
    ///
    /// `code` is the machine-readable outcome and `message` is the sentence a
    /// surface shows; both are `None` when `ok` is true and the job has nothing
    /// particular to say. `payload` is what the job produced, for the toast and
    /// the "Reveal in folder" action.
    JobDone {
        job: JobId,
        ok: bool,
        code: Option<ErrorCode>,
        message: Option<String>,
        payload: Option<JobPayload>,
    },

    // --- environment -----------------------------------------------------
    /// The renderer is not usable. Arrives instead of a crash, so the shell can
    /// show the startup panel.
    RenderUnavailable { reason: RenderUnavailableReason },

    // --- general ---------------------------------------------------------
    /// A fact worth telling the user that is not an error: a page whose
    /// third-party annotations were dropped, a substituted-character count, a
    /// source that could not be pinned.
    ///
    /// Grouped last because it is the general-purpose variant and the one later
    /// batches are most likely to use.
    Info(String),

    /// A worker has stopped.
    Shutdown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rendered_page_carries_shared_pixels() {
        let pixels: Arc<[u8]> = Arc::from(vec![0u8, 1, 2, 3]);
        let event = Event::PageRendered {
            uid: Uid::from_raw(1),
            generation: 7,
            dpi_bucket: 144,
            width: 1,
            height: 1,
            pixels: Arc::clone(&pixels),
        };

        // Cloning the Arc is a pointer copy, not an 8.7 MB memcpy: two owners.
        assert_eq!(Arc::strong_count(&pixels), 2);

        match &event {
            Event::PageRendered {
                width,
                height,
                dpi_bucket,
                pixels: carried,
                ..
            } => {
                assert_eq!(*dpi_bucket, 144);
                assert_eq!(*width * *height * 4, carried.len() as u32);
                assert_eq!(Arc::strong_count(carried), 2);
            }
            _ => panic!("expected a rendered page"),
        }

        drop(event);
        assert_eq!(Arc::strong_count(&pixels), 1);
    }

    #[test]
    fn doc_info_defaults_to_an_editable_empty_document() {
        let info = DocInfo::default();
        assert_eq!(info.page_count, 0);
        assert!(info.editable);
        assert!(!info.encrypted);
    }

    #[test]
    fn the_search_protocol_can_be_constructed_end_to_end() {
        // A command, the two events it produces and the terminal job event all
        // have to be expressible, or the shapes §3.4 declares are a comment rather
        // than a contract. The shapes are asserted here rather than from a live
        // search, because a protocol test must not depend on a find bar being open.
        let cancel = CancelToken::new();
        let command = Command::Search {
            key: SourceKey::default(),
            pages: vec![0, 1],
            query: "revenue".to_string(),
            case_sensitive: false,
            generation: 4,
            cancel: cancel.clone(),
        };
        match &command {
            Command::Search { pages, generation, cancel, .. } => {
                assert_eq!(pages.len(), 2);
                assert_eq!(*generation, 4);
                cancel.cancel();
            }
            _ => panic!("expected a search command"),
        }
        assert!(cancel.is_cancelled(), "the token travels with the request");

        let hits = Event::SearchHits {
            generation: 4,
            index: 1,
            hits: vec![Hit {
                rect: PdfRect::new(72.0, 700.0, 180.0, 712.0),
                snippet: "revenue rose".to_string(),
                range: crate::search::HitRange { start: 0, end: 7 },
            }],
        };
        match &hits {
            Event::SearchHits { index, hits, .. } => {
                assert_eq!(*index, 1);
                assert_eq!(hits[0].snippet, "revenue rose");
            }
            _ => panic!("expected search hits"),
        }

        let done = Event::SearchDone {
            generation: 4,
            scanned: 2,
            cancelled: true,
        };
        match done {
            Event::SearchDone { scanned, cancelled, .. } => {
                assert_eq!(scanned, 2);
                assert!(cancelled);
            }
            _ => panic!("expected a finished search"),
        }

        let finished = Event::JobDone {
            job: JobId::from_raw(1),
            ok: true,
            code: None,
            message: None,
            payload: Some(JobPayload {
                path: None,
                bytes: Some(2048),
                pages: Some(2),
            }),
        };
        match finished {
            Event::JobDone { ok, payload, .. } => {
                assert!(ok);
                assert_eq!(payload.and_then(|payload| payload.bytes), Some(2048));
            }
            _ => panic!("expected a finished job"),
        }

        assert_eq!(Phase::Searching.label(), "Searching");
    }

    #[test]
    fn a_run_of_an_open_job_carries_its_path_and_starts_reading() {
        // There is no serde round trip here, and that is a property rather than a
        // gap: `Command` and `JobKind` carry `Debug` only, because a `Command` holds
        // a cancel token and an `Event` holds pixels, and the module doc above says
        // why neither belongs in a file. Adding `Serialize` to the protocol to get a
        // round trip would contradict the rule this module opens with. What is
        // asserted instead is the part a typo would break — that `Run` accepts an
        // `Open` job and the path survives the trip through two enums.
        let command = Command::Run {
            id: JobId::from_raw(7),
            job: JobKind::Open {
                path: PathBuf::from("a.pdf"),
            },
            cancel: CancelToken::new(),
        };

        match &command {
            Command::Run {
                job: JobKind::Open { path },
                ..
            } => assert_eq!(path, &PathBuf::from("a.pdf")),
            _ => panic!("expected a run of an open job"),
        }

        // The two questions the status bar asks before the first `Progress`
        // arrives. `JobKind` has no `label()` — `Phase::label` is the only label in
        // the protocol — so the sentence shown is the phase's.
        let job = JobKind::Open {
            path: PathBuf::from("a.pdf"),
        };
        assert_eq!(job.initial_phase(), Phase::Reading);
        assert_eq!(job.initial_phase().label(), "Reading");
        assert_eq!(
            job.total_units(),
            0,
            "an open job cannot say how many pages it has until it has parsed the file"
        );
    }
}
