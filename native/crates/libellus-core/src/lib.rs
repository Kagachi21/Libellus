#![forbid(unsafe_code)]
//! The portable Libellus engine.
//!
//! Two invariants hold for every item in this crate, and breaking either is a
//! defect rather than a design choice.
//!
//! **1. No user interface.** Nothing here may reference a window, a dialog, a
//! widget toolkit or a font atlas. The crate is usable from a headless binary, and
//! `cargo test -p libellus-core` must pass on a machine with no display and no
//! window manager. That is the property the whole four-crate split exists to buy
//! (ADR-11).
//!
//! **2. No renderer, and one PDF writer.** Nothing here may link or name the
//! native rasteriser. Where the engine needs pixels or extracted text it takes a
//! [`traits::PageRasterizer`] or a [`traits::TextProvider`], so the renderer stays
//! behind a seam this crate never sees through. The PDF *writer* does live here,
//! in [`pdf::graft`] and the single write path, because writing is an object-model
//! problem rather than a rendering one; `lopdf` is the one permitted PDF
//! dependency precisely because it is a pure-Rust object model with no native
//! library behind it, so this crate still builds and tests with nothing installed.
//!
//! Everything the product promises about document structure is decided here: the
//! page plan ([`plan`]), the operations on it ([`ops`]), the undo stack
//! ([`history`]), the pinned source store ([`store`]), the coordinate transform
//! ([`geom`]), the error taxonomy ([`error`]), the thread protocol
//! ([`message`]) and the lopdf layer ([`pdf`]). All of it is testable with no
//! native library present, which is the only reason a plan this large is credible
//! without a compiler.
//!
//! # Reading order
//!
//! [`error`] → [`limits`] → [`geom`] → [`source`] → [`store`] → [`plan`] →
//! [`ops`] → [`pdf`] → [`history`] → [`session`]. The dependency graph points that
//! way and does not loop.
//!
//! # Document citations
//!
//! Every reference to a document in this crate is **repo-root-relative**, so a
//! path never depends on where the citing file sits: a native document is
//! `native/docs/ARCHITECTURE.md`, and the Tauri build's report is
//! `docs/QA-REPORT.md` (Tauri build). The qualifier is belt-and-braces — the path
//! already tells the two apart.

pub mod ai;
pub mod annot;
pub mod background;
pub mod batch;
pub mod color;
pub mod compare;
pub mod compress;
pub mod crop;
pub mod docx;
pub mod edit;
pub mod error;
pub mod export;
pub mod font_subset;
pub mod form;
pub mod format;
pub mod geom;
pub mod handoff;
pub mod history;
pub mod image_edit;
pub mod image_redaction;
pub mod import;
mod ink;
pub mod job;
pub mod layers;
pub mod layout;
pub mod limits;
pub mod media;
pub mod message;
pub mod ocr;
pub mod ops;
pub mod overlay;
pub mod pdf;
pub mod platform;
pub mod plan;
pub mod pptx;
pub mod preflight;
pub mod print;
pub mod redact_candidates;
pub mod redaction;
pub mod scan;
pub mod search;
pub mod session;
pub mod sign;
pub mod source;
pub mod spell;
pub mod split;
pub mod store;
pub mod table;
pub mod textcodec;
pub mod traits;
pub mod ua;
pub mod xml;
pub mod xlsx;
pub mod zip;

pub use ai::{
    ask::ask as ask_document, summarize::summarize as summarize_document,
    translate::translate as translate_document, AiRefusal, AskReport, LanguagePair,
    LexiconBackend, ModelPack, PageText, SummaryReport, TranslateReport, AI_LIMITATION,
};
pub use annot::{import_source, AnnotKind, Annotation, AnnotationId, AnnotationStore, ImportReport};
pub use batch::{BatchOp, BATCH_CONVERT_FORMATS, BATCH_LIMITATION};
pub use color::Rgb;
pub use compare::{
    compare as compare_documents, PageReport as ComparePage, Report as CompareReport,
    COMPARE_DPI, COMPARE_LIMITATION,
};
pub use compress::{CompressPreset, CompressReport, CompressSpec, COMPRESS_LIMITATION};
pub use docx::{write as write_docx, DocxExport, LAYOUT_NOT_RECONSTRUCTED};
pub use edit::{EditReport, EditSpec, Refusal, TextAlign};
pub use error::{CoreError, CoreResult, ErrorCode};
pub use export::job::{
    page_path as export_page_path, ExportFile, ExportFormat, ExportPage, ExportSpec,
    PreparedExport, JPEG_EXPORT_LIMITATION, PNG_EXPORT_LIMITATION,
};
pub use export::text::{
    render as render_text_export, TextFormat, TEXT_EXPORT_LIMITATION,
};
pub use export::tiff::{TiffExport, TIFF_LIMITATION};
pub use font_subset::{
    embed as embed_font, FontFace, FontRefusal, FONT_SUBSET_LIMITATION,
};
pub use form::{
    detect_fields, field_name_from_label, inspect as inspect_fields, CalcSpec, FieldCandidate,
    FieldFill, FieldInfo, FieldKind, FieldReport, FieldSpec, FormRefusal, CALC_LIMITATION,
    FIELD_DETECTION_LIMITATION, FORM_LIMITATION,
};
pub use geom::{PageTransform, PdfPoint, PdfRect, Rotation};
pub use handoff::{
    HandoffExport, HandoffPlacement, HandoffRefusal, HandoffReport, HandoffSidecar,
    HANDOFF_LIMITATION,
};
pub use history::History;
pub use image_edit::{
    ImageEditRefusal, ImageEditReport, ImageEditSpec, IMAGE_EDIT_LIMITATION,
};
pub use image_redaction::{
    inventory as image_inventory, ImageInfo, ImageRedactionRefusal, ImageRedactionReport,
    ImageRedactionSpec, IMAGE_REDACTION_LIMITATION,
};
pub use import::{
    add_attachments, blank_pdf, convert_office, extract_attachment, list_attachments,
    format_converter_sentence, Attachment, AttachmentInfo, BlankSpec, ConverterSpec,
    ImportOutcome, ImportRefusal, OfficeFormat, OfficeImportReport, PageSize,
    UnsupportedOfficeKind, CONVERTER_SETTING_KEY, IMPORT_LIMITATION, OFFICE_FORMATS,
    PAGE_SIZES, PORTFOLIO_LIMITATION,
};
pub use job::{CancelToken, JobId, JobKind, JobPayload, Phase, Progress, SaveMode, Segment};
pub use layout::{Block, LayoutLine, PageLayout};
pub use message::{Command, DocInfo, Event, RenderUnavailableReason};
pub use ocr::{
    detect::detect as detect_language,
    engine::{
        load_for_language as load_ocr_engine, load_for_languages as load_ocr_languages,
        GlyphOcrEngine, OcrEngine, OcrLine, OCR_ENGINE_LIMITATION, OCR_QUALITY_CAVEAT,
    },
    text_layer::{pages_without_text, recognise_pages, WORD_BOX_LIMITATION},
    words_from_lines, FontFitReport, LanguageSuggestion, OcrLayerSpec, RecognisedWord,
    DETECT_LIMITATION, FONT_FIT_LIMITATION, FONT_FIT_TOLERANCE_PT, OCR_LIMITATION,
};
pub use pdf::images::{images_to_pdf, IMAGE_PDF_LIMITATION};
pub use pdf::encrypt::{
    EncryptReport, EncryptionSpec, PermissionAction, PermissionSet, SecurityInfo,
    ENCRYPTION_LIMITATION, HANDLER_NAME,
};
pub use pdf::link::{LinkSpec, LinkTarget, LINK_LIMITATION};
pub use pdf::outline::{BookmarkEdit, OutlineNode, OUTLINE_LIMITATION};
pub use pdf::repair::{
    repair as repair_document, repair_bytes, RepairReport, REPAIR_LIMITATION,
};
pub use pdf::sanitise::{SanitiseReport, SanitiseSpec, SANITISE_LIMITATION};
pub use pdf::sign::{
    spec_from_pkcs12, spec_from_signer, SignatureLayout, SignatureRefusal, SignatureReport,
    SignatureSpec,
    SignatureVerification, SIGNATURE_LIMITATION, SIGNATURE_SUBFILTER,
};
pub use pdf::{PdfCtx, PdfVersion};
pub use platform::{
    capture_to_png, clipboard_image_to_png, scan_devices as platform_scan_devices,
    scan_page_png, scratch_png, PLATFORM_LIMITATION,
};
pub use plan::{
    identity, next_uid, AnnotFootprint, AnnotMap, DocumentModel, HistoryPolicy, MetadataDraft,
    PageEntry, Uid,
};
pub use preflight::{
    run as preflight, Finding, PreflightOptions, PreflightRefusal, PreflightReport, Severity,
    PREFLIGHT_LIMITATION,
    PREFLIGHT_PROFILES,
};
pub use redact_candidates::{
    scan as scan_candidates, select as select_candidates, Candidate, CandidateKind,
    CandidateRefusal, CandidateScan, CANDIDATE_LIMITATION, CANDIDATE_PRIORITY,
};
pub use redaction::{
    covering_rect, verify, RedactionRefusal, RedactionReport, RedactionSpec, Survivor,
    REDACTION_LIMITATION,
};
pub use scan::{
    clean_scan, list_devices as list_scanners, scan_page, write_scanned, ScanCleanup,
    ScanCleanupReport, ScanDevice, ScanRefusal, DEFAULT_SCAN_DPI, DESKEW_MAX_DEGREES,
    SCAN_CLEAN_LIMITATION, SCAN_LIMITATION, SPECKLE_MAX_PIXELS,
};
pub use search::{match_line, match_lines, Hit, HitRange, Query};
pub use session::{Session, SessionFile};
pub use source::{Fingerprint, SourceKey, SourceRef, Stability};
pub use spell::{Dictionary, Misspelling};
pub use split::{
    parse_size, plan_by_bookmark, plan_by_size, unique_bookmark_stem, BookmarkSplit, SizeSplit,
    SPLIT_LIMITATION,
};
pub use store::{OpenedSource, SourceState, SourceStatus, SourceStore};
pub use table::{detect as detect_tables, TableExtract, TableSheet, TABLE_DETECTION_LIMITATION};
pub use xlsx::{write as write_xlsx, XlsxExport};
pub use traits::{PageBox, PageRasterizer, RasterImage, TextChar, TextLine, TextProvider};
pub use ua::{materialise as materialise_ua, UaReport, UaSpec, UA_LIMITATION};
