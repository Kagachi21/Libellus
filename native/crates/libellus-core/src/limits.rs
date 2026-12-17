//! Every ceiling in the product, in one file.
//!
//! The invariant this module protects: no numeric limit is written twice, and
//! no limit is applied without a sentence the UI can show when it refuses. A
//! refusal that says "too large" is a defect; a refusal that says
//! "This file is 2.4 GB; Libellus rebuilds files up to 2 GB" is the contract.
//!
//! These are ceilings, not tuning knobs. The two that may move under
//! measurement are `TEXTURE_CACHE_SIZE` and `TEXTURE_DPI_CAP`, in that order
//! (`native/docs/ARCHITECTURE.md` §9). The one that must not move is
//! `DOCUMENT_LRU_SIZE`: closing and reopening a parsed document costs a full
//! re-parse.

// ---------------------------------------------------------------------------
// Source bytes
// ---------------------------------------------------------------------------

/// Above this, opening still works but the session warns: editing a file this
/// size doubles its memory cost in the writer.
pub const MAX_OPEN_BYTES: u64 = 1 << 30; // 1 GiB

/// The sentence shown when a source crosses [`MAX_OPEN_BYTES`].
pub const MAX_OPEN_BYTES_MESSAGE: &str =
    "This file is larger than 1 GB. It opens, but editing it needs a lot of memory.";

/// A source at or below this is copied into the pinned cache when a hard link
/// is not possible. Above it, a copy is refused rather than silently costing
/// that much disk, and the source is recorded as `Stability::Unstable`.
pub const MAX_COPY_BYTES: u64 = 512 << 20; // 512 MiB

/// The sentence shown when a copy is refused.
pub const MAX_COPY_BYTES_MESSAGE: &str =
    "This file is larger than 512 MB, so it is used in place instead of being pinned. It must stay where it is while the document is open.";

/// Total source bytes one write may rebuild from.
pub const MAX_GRAFT_BYTES: u64 = 2 << 30; // 2 GiB

/// The sentence shown when a write is refused for total size.
pub const MAX_GRAFT_BYTES_MESSAGE: &str =
    "The pages being written total more than 2 GB. Split the document into smaller files first.";

// ---------------------------------------------------------------------------
// Pages and annotations
// ---------------------------------------------------------------------------

/// Pages in one output document.
pub const MAX_PAGES: u32 = 20_000;

/// The sentence shown when a plan is refused for page count.
pub const MAX_PAGES_MESSAGE: &str =
    "This document would have more than 20,000 pages. Split it into smaller files first.";

/// Annotations on one page. A page carrying more than this is a generator bug,
/// not a document a person annotated.
pub const MAX_ANNOTS_PER_PAGE: usize = 2_000;

/// The sentence shown when an annotation list is refused.
pub const MAX_ANNOTS_PER_PAGE_MESSAGE: &str =
    "One page carries more than 2,000 annotations. Remove some before adding more.";

/// A page edge, in points. Guards a coordinate that came from a damaged file or
/// an arithmetic bug from becoming a 10-metre page.
pub const MAX_PAGE_POINTS: f64 = 14_400.0; // 200 inches

/// The sentence shown when a page box is refused.
pub const MAX_PAGE_POINTS_MESSAGE: &str =
    "A page in this document is larger than 200 inches on a side, which Libellus does not handle.";

// ---------------------------------------------------------------------------
// Undo
// ---------------------------------------------------------------------------

/// Undo levels held in memory. A `PageEntry` is cloned into every snapshot, so
/// this number times the page count is the history's memory cost.
pub const MAX_UNDO_DEPTH: usize = 50;

/// The sentence shown when the oldest undo level is discarded.
pub const MAX_UNDO_DEPTH_MESSAGE: &str =
    "Undo holds the last 50 changes. Older changes cannot be undone.";

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// Resident page textures. Five at the 144 bucket is 40.1 MB, and the cap-rule
/// worst case is 64.2 MB; both are computed in `native/docs/ARCHITECTURE.md` §9,
/// and §6.1 states the capacity as 5 because PRD v1.1 FR-28/29 allows 3–5 and 5 is
/// the top of that range.
///
/// This was 6, and the six was drift rather than a decision: the constant's own
/// comment cited a §9 table that is computed at 5. Five is the number the memory
/// budget is argued from, so five is the number here (QA-18). Moving it again is
/// legitimate — §9 calls the texture capacity the first knob if measurement
/// disagrees — but it has to move in the document too, or the budget stops
/// describing the program.
pub const TEXTURE_CACHE_SIZE: usize = 5;

/// At most this many resident textures may sit above the 192 bucket, which caps
/// the worst case at 80.2 MB rather than 192 MB.
pub const TEXTURE_CACHE_ABOVE_192_MAX: usize = 1;

/// The DPI buckets. A target DPI is quantised **up** to the nearest bucket so a
/// bucket is never under-sampled.
pub const DPI_BUCKETS: [u16; 5] = [72, 96, 144, 192, 288];

/// The highest bucket a texture may be requested at.
pub const TEXTURE_DPI_CAP: u16 = 288;

/// The sentence shown when a zoom level asks for more than the cap.
pub const TEXTURE_DPI_CAP_MESSAGE: &str =
    "This zoom level needs more detail than Libellus renders. The page is shown at the highest supported resolution.";

/// Lowest and highest DPI accepted when pixels enter or leave the document.
///
/// The PPTX export, screenshot and scanner import all speak this range. One
/// pair of constants keeps their reports from disagreeing about what a caller
/// may ask for.
pub const EXPORT_DPI_MIN: u16 = 72;
pub const EXPORT_DPI_MAX: u16 = 600;
pub const DEFAULT_EXPORT_DPI: u16 = 150;

/// Recognition uses the same resolution range as pixels leaving or entering
/// the document. The default is higher than an export default because word
/// boxes degrade quickly below 300 DPI, but it is a default, not a second cap.
pub const OCR_DPI_MIN: u16 = EXPORT_DPI_MIN;
pub const OCR_DPI_MAX: u16 = EXPORT_DPI_MAX;
pub const DEFAULT_OCR_DPI: u16 = 300;

/// The bucket requested during a fast scroll, before the page settles.
pub const PREVIEW_DPI: u16 = 72;

/// The bucket boundary above which only one texture may be resident.
pub const TEXTURE_HIGH_BUCKET_THRESHOLD: u16 = 192;

/// Thumbnail width in pixels for the rail. The rail is 240 px wide with padding,
/// so 160 px is a 2× asset for a 1× layout.
pub const THUMBNAIL_WIDTH_PX: u32 = 160;

/// How long after the last scroll the visible pages are re-requested at the
/// target bucket.
pub const IDLE_DELAY_MS: u64 = 150;

/// Open parsed documents held at once. A fourth open evicts the least recently
/// used. This is the one ceiling that must not be lowered: a re-parse is a full
/// file read.
pub const DOCUMENT_LRU_SIZE: usize = 3;

/// The sentence shown when the document LRU has to evict.
pub const DOCUMENT_LRU_SIZE_MESSAGE: &str =
    "Libellus keeps 3 documents parsed at once. The least recently used one was closed and will be re-read if you return to it.";

// ---------------------------------------------------------------------------
// Jobs and progress
// ---------------------------------------------------------------------------

/// Progress events per second per job. Above this the progress surface becomes
/// the bottleneck instead of the work.
pub const PROGRESS_EVENTS_PER_SECOND: u32 = 10;

/// Commands that may be queued for the job thread before the sender blocks.
/// A stuck job applies backpressure instead of growing memory (ADR-05).
pub const JOB_COMMAND_QUEUE: usize = 8;

/// Commands that may be queued for the render thread. The render thread drains
/// and coalesces by page, so a deep queue is wasted work, not extra capacity.
pub const RENDER_COMMAND_QUEUE: usize = 8;

/// How long the inline Undo offered after a deletion stays available.
pub const UNDO_TOAST_MS: u64 = 8_000;

// ---------------------------------------------------------------------------
// Persisted lists
// ---------------------------------------------------------------------------

/// Recent files kept in `settings.json`.
pub const MAX_RECENTS: usize = 12;

/// The sentence shown when the recent list is trimmed.
pub const MAX_RECENTS_MESSAGE: &str =
    "The recent list holds 12 files. The oldest entry was removed.";

/// Output files one split job may produce.
pub const MAX_SPLIT_FILES: usize = 500;

/// The sentence shown when a split is refused for output count.
pub const MAX_SPLIT_FILES_MESSAGE: &str =
    "This split would produce more than 500 files. Choose fewer ranges.";

// ---------------------------------------------------------------------------
// Spelling
// ---------------------------------------------------------------------------

/// Bytes in one spelling pack, counting the `.aff` and `.dic` files together.
///
/// `en_US` is about 5 MB. The ceiling exists because the pack is a user-supplied
/// path and the reader loads both files into memory: without it, a wrong path
/// that happens to be a large archive is discovered by the allocator instead of
/// by a sentence.
pub const SPELL_PACK_MAX_BYTES: u64 = 64 << 20; // 64 MiB

/// The sentence shown when a spelling pack crosses [`SPELL_PACK_MAX_BYTES`].
pub const SPELL_PACK_MAX_BYTES_MESSAGE: &str =
    "This spelling pack is larger than 64 MB. Libellus reads packs up to 64 MB.";

// ---------------------------------------------------------------------------
// Derived helpers
// ---------------------------------------------------------------------------

/// Quantises a target DPI **up** to the nearest bucket, clamped to the cap.
///
/// Quantising up is the invariant: a bucket is never under-sampled, so a page
/// requested at 150 DPI is rendered at 192 and downscaled by the viewer, never
/// rendered at 144 and shown soft.
pub fn dpi_bucket_for(target: u16) -> u16 {
    for bucket in DPI_BUCKETS {
        if target <= bucket {
            return bucket;
        }
    }
    TEXTURE_DPI_CAP
}
