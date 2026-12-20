//! The single write path.
//!
//! Every save, every split and every export goes through [`write_document`].
//! There is no second route to disk, and that is the point: the ordering below is
//! the specification, and a caller that reimplements half of it loses the
//! guarantee the other half provides.
//!
//! The order, and why each step is where it is:
//!
//! 1. **`validate` the plan.** An invalid plan must not touch a source, a
//!    destination or a cache file. This is the cheapest refusal available and it
//!    happens before anything is opened.
//! 2. **Charge the graft budget, verify the fingerprints, then load each distinct
//!    source once** from the store's pinned bytes. The budget is charged against
//!    the *distinct* sources and before any of them is read, because a 500-page
//!    plan that repeats one 3 MB file must not be refused for two hundred copies
//!    of it; above [`limits::MAX_GRAFT_BYTES`] the save is [`ErrorCode::TooLarge`]
//!    and nothing is opened. A fingerprint that no longer matches is
//!    [`ErrorCode::SourceChanged`], never a silent re-read: the plan was validated
//!    against the bytes that were pinned, and reading the user's path instead is
//!    exactly the defect `store` exists to prevent.
//! 2b. **Check I8's containment clause** — the only invariant that needs a page's
//!    box, and therefore the only one that cannot live in `plan::validate`.
//! 3. **Graft.** The parsed sources become the output document.
//! 3b. **Materialise the plan's additions.** Image edits replace an image
//!    object under the same id or rewrite the named page's draw operator; they
//!    run before image redactions so the pixels cleared are the pixels written.
//!    Image redactions replace an XObject's
//!    samples under the same object id, so placement and every other page are
//!    untouched; a region over two images refuses the whole write. Text
//!    redactions remove glyph operators, re-read the edited bytes and paint an
//!    opaque rectangle; a region that still has text refuses the whole write. Block edits remove old glyph
//!    operators and write reflowed text at the same origin before anything is
//!    added. Backgrounds are prepended to the page's existing content,
//!    annotations are resolved from the side store by their `/NM` serial, and
//!    overlays and quick signatures are rendered against
//!    each output page's own box and rotation. Handoff placements append the
//!    edited region as one image over its sidecar rectangle, refused if the
//!    page or the file no longer matches the sidecar. An OCR layer (FR-108)
//!    appends a fitted substitute-face text layer in render mode 3 (or mode 0
//!    with `--show-layer`). Layer state changes edit `/D /OFF`
//!    and page properties without touching content. Link annotations (FR-56/57),
//!    bookmark edits (FR-55) and portfolio attachments (FR-63) are applied
//!    before imposition, so an imposed print job carries them. Imposition
//!    replaces the page tree with sheets. Each refuses the whole write when one
//!    item cannot be written; a save that drops one mark would be
//!    indistinguishable from a document that never had it.
//! 4. **Apply metadata, then sanitise (FR-46), then compress, then encrypt,
//!    then serialise to memory.** The
//!    sanitise pass runs after metadata so it can clear what metadata just wrote,
//!    and before serialisation so the bytes written are the bytes inspected.
//!    Compression (FR-50) rewrites image streams and content before encryption
//!    so the encryptor seals the compressed bytes. Encryption (FR-64) installs
//!    the `/Encrypt` dictionary and rewrites every object with the derived key
//!    in memory; it refuses the whole write when a certificate signature
//!    (FR-105) is present, because sealing the file would invalidate it.
//!    `save_to` is given a `Vec<u8>`,
//!    never a path. A certificate signature (FR-105) is the one case where
//!    serialisation runs more than once: the `/Sig` field and its zeroed
//!    `/Contents` placeholder are reserved, the document is serialised until
//!    `/ByteRange` matches the hole, the digest is signed, and the CMS hex fills
//!    the hole. The resulting bytes are what step 5 writes; the signature never
//!    gets a writer of its own.
//! 5. **Write.** [`atomic`] stays the only code in this crate that touches the
//!    filesystem for writing.
//! 6. **Re-baseline the fingerprint** of whatever was written.
//!
//! Cancellation is checked before the graft and again before the write; a
//! cancelled save writes nothing, which is why the last check is before
//! [`atomic::write`] rather than inside it.
//!
//! **If `save_to` fails, nothing has been written and the user's file is
//! untouched.** That is the property that lets a user press Save without fear,
//! and it holds because the bytes are assembled in memory before
//! [`atomic::write`] is called at all.
//!
//! ## Progress
//!
//! [`write_document`] reports at phase boundaries and at file boundaries, not per
//! page: the graft is one call that deliberately knows nothing about channels, so
//! threading a per-page callback through it would put the job protocol inside the
//! document builder. A 1000-page save therefore produces a handful of events
//! rather than a thousand.
//!
//! The `job` field of every [`Progress`] is [`JobId::from_raw`]`(0)`. This
//! function does not own a job identity — the CLI has none at all — so the job
//! thread stamps its own id over it with a struct update:
//! `|progress| send(Progress { job, ..progress })`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lopdf::{Document, ObjectId};

use crate::annot::{self, AnnotationId, AnnotationStore, AnnotationWriter};
use crate::background::{BackgroundSpec, BackgroundWriter};
use crate::crop::CropRequest;
use crate::edit::{self, EditSpec};
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::Rotation;
use crate::image_edit::{self, ImageEditReport, ImageEditSpec};
use crate::image_redaction::{self, ImageRedactionReport, ImageRedactionSpec};
use crate::job::{CancelToken, JobId, Phase, Progress};
use crate::layers::LayerMaterialisation;
use crate::limits;
use crate::overlay::{self, OverlaySpec, OverlayWriter, PageContext};
use crate::pdf::atomic::{self, CollisionPolicy, Written};
use crate::pdf::graft::{self, SourceSet};
use crate::pdf::inherit;
use crate::pdf::metadata;
use crate::pdf::objects;
use crate::pdf::PdfCtx;
use crate::plan::DocumentModel;
use crate::print::{self, PrintJob};
use crate::redaction::{self, RedactionReport, RedactionSpec};
use crate::sign::{QuickSign, SignWriter};
use crate::source::{SourceKey, SourceRef};
use crate::store::{SourceState, SourceStore};

/// The job identity carried by progress events from this module.
///
/// Zero, which `JobId` documents as "no job". The caller stamps its own.
const UNOWNED_JOB: JobId = JobId::from_raw(0);

/// The tolerance I8 allows, in points, on each side of a page's crop box.
///
/// `native/docs/ARCHITECTURE.md` §3.1 says "expanded by 1 pt", and the number is
/// the document's rather than this file's: it is stated once here so that the
/// constant and the sentence it implements can be compared by a reader.
const CONTAINMENT_TOLERANCE_POINTS: f64 = 1.0;

/// The parts of a write that `DocumentModel` deliberately does not carry.
///
/// The plan holds annotation footprints, not marks, so undo snapshots stay
/// small. It holds no overlay specs either, because a watermark is an instruction
/// to the writer rather than an edit to a page. This struct is the one place
/// those two inputs meet the plan, so the write path has a single argument to
/// pass through and no caller can supply half of one without the other.
///
/// `date` is the value of the `{date}` token. It is a string rather than a clock
/// read: core has no clock, and a stamp whose text depends on the day it was
/// written could not be asserted in a test. A caller that leaves it empty gets
/// an empty token, which is honest.
///
/// `crops` maps **0-based output page indices** to unresolved crop requests. It
/// holds requests rather than validated specs because the rectangle a caller
/// parsed has to be checked against the page that will actually be written; the
/// same check then decides whether an annotation still lies inside the crop box.
#[derive(Debug, Default, Clone)]
pub struct Materialisation {
    pub annotations: AnnotationStore,
    /// Libellus serials to remove from the grafted pages before writing marks.
    /// Omitting a mark is not deletion: the graft copied it, so it must be
    /// removed here or it survives into the output file.
    pub removed_annots: BTreeSet<AnnotationId>,
    /// Backgrounds are prepended to a page's existing content; overlays are
    /// appended after it. Keeping them in separate fields makes that ordering a
    /// property of the write path rather than a convention a caller remembers.
    pub backgrounds: Vec<BackgroundSpec>,
    pub overlays: Vec<OverlaySpec>,
    /// Quick signatures are appended after overlays so the name and the image
    /// sit on top of any stamp the same save applied.
    pub signatures: Vec<QuickSign>,
    /// Imposition is a terminal step: it replaces the page tree with sheets
    /// after every mark has been materialised, so a stamp and a signature are
    /// carried into the placed page rather than painted on the bare sheet.
    pub print: Option<PrintJob>,
    pub crops: BTreeMap<u32, CropRequest>,
    /// FR-93 block replacements. They run before any added content so the new
    /// text sits where the removed glyphs were, not on top of a watermark.
    pub edits: Vec<EditSpec>,
    /// Filled by the write path with one report per applied edit. A caller that
    /// printed its own numbers would be guessing how many operators were removed.
    pub edit_reports: RefCell<Vec<crate::edit::EditReport>>,
    /// FR-100 image redactions. They replace image samples in place, so the
    /// page's placement matrix and every other object stay as they were.
    pub image_redactions: Vec<ImageRedactionSpec>,
    /// Filled by the write path; a caller printing its own lengths would be
    /// guessing what the encoder produced.
    pub image_redaction_reports: RefCell<Vec<ImageRedactionReport>>,
    /// FR-97 image edits. Replace overwrites the image object under the same id;
    /// crop, rotate, resize and opacity rewrite only the draw operator on the
    /// named page. They run before image redaction, so a redaction clears the
    /// pixels of the image that was actually written.
    pub image_edits: Vec<ImageEditSpec>,
    pub image_edit_reports: RefCell<Vec<ImageEditReport>>,
    /// FR-98 handoff placements. They append an image over the sidecar's
    /// rectangle after signatures and before imposition, so a print job carries
    /// the placed region on its sheet.
    pub handoffs: Vec<crate::handoff::HandoffPlacement>,
    pub handoff_reports: RefCell<Vec<crate::handoff::HandoffReport>>,
    /// FR-102/104 form fields: additions, fills, then calculations. They run
    /// after annotations and before overlays, so a field's appearance is part
    /// of the page rather than painted over by a later mark.
    pub form_adds: Vec<crate::form::FieldSpec>,
    pub form_fills: Vec<crate::form::FieldFill>,
    pub form_calcs: Vec<crate::form::CalcSpec>,
    pub form_reports: RefCell<Vec<crate::form::FieldReport>>,
    /// FR-99 text redactions. They run before any mark is added, so the opaque
    /// rectangle sits over the region the glyphs were removed from.
    pub redactions: Vec<RedactionSpec>,
    pub redaction_reports: RefCell<Vec<RedactionReport>>,
    /// Layer state changes are catalog and resource-dictionary edits. Empty
    /// changes leave the copied `/OCProperties` untouched.
    pub layers: LayerMaterialisation,
    /// FR-105 certificate signatures. Applied after metadata and before
    /// `atomic::write`, as the last step of the write path. One per save: a
    /// second reservation would shift the first signature's `/ByteRange`.
    pub certificate_signatures: Vec<crate::pdf::sign::SignatureSpec>,
    /// Filled by the write path with one report per applied certificate
    /// signature.
    pub certificate_signature_reports: RefCell<Vec<crate::pdf::sign::SignatureReport>>,
    /// FR-108 OCR layers: a fitted substitute-face layer per page. They run
    /// after handoff placements and before imposition, so a print job carries
    /// the layer on its sheet.
    pub ocr_layers: Vec<crate::ocr::OcrLayerSpec>,
    pub ocr_layer_reports: RefCell<Vec<crate::ocr::FontFitReport>>,
    /// FR-46 sanitising. Applied after metadata and immediately before
    /// serialisation, because the graft carries `/Names`, `/Outlines` and
    /// `/EmbeddedFiles` and an earlier pass would have its work undone.
    pub sanitise: Option<crate::pdf::sanitise::SanitiseSpec>,
    pub sanitise_reports: RefCell<Vec<crate::pdf::sanitise::SanitiseReport>>,
    /// FR-55 bookmark edits. Applied before imposition, so an imposed print job
    /// does not leave bookmark destinations pointing at replaced page objects.
    pub bookmark_edits: Vec<crate::pdf::outline::BookmarkEdit>,
    /// FR-56/57 link annotations. Applied before imposition for the same reason.
    pub links: Vec<crate::pdf::link::LinkSpec>,
    /// FR-63 portfolio attachments. Added to the catalog's `/Names
    /// /EmbeddedFiles` tree before sanitising, so a sanitising pass in the same
    /// save removes them along with the source's own attachments.
    pub attachments: Vec<crate::import::portfolio::Attachment>,
    /// FR-44/45 compression. Applied after sanitising and before the
    /// certificate signature and serialisation, so the bytes signed are the
    /// bytes compressed.
    pub compress: Option<crate::compress::CompressSpec>,
    pub compress_reports: RefCell<Vec<crate::compress::CompressReport>>,
    /// FR-64/66 encryption. Applied after sanitising and compression and
    /// before serialisation, so every object in the written file is encrypted.
    /// A save that also carries a certificate signature is refused: the
    /// signature's byte range cannot be encrypted after it is computed.
    pub encryption: Option<crate::pdf::encrypt::EncryptionSpec>,
    pub encryption_reports: RefCell<Vec<crate::pdf::encrypt::EncryptReport>>,
    /// PDF/UA structural tags. Applied after imposition and before metadata,
    /// so the marks cover the final page streams of the pages that are written.
    pub ua: Option<crate::ua::UaSpec>,
    pub ua_reports: RefCell<Vec<crate::ua::UaReport>>,
    pub date: String,
}

/// Materialises `model` into `dest` through the single write path.
///
/// **If serialisation fails, nothing has been written and the user's original
/// file is untouched.** The bytes are assembled in memory and only then handed
/// to [`atomic::write`], so "the write failed" and "the file was half replaced"
/// are never the same outcome. That is the property that makes the Save button
/// safe to press on the file the user opened.
///
/// `Ok(None)` means exactly one thing: the destination existed and `policy` was
/// [`CollisionPolicy::Skip`], so nothing was written. Every other successful
/// outcome is `Some`, including a write that replaced an existing file.
///
/// `store` is `&mut` because a successful write re-baselines the fingerprint of
/// whatever it wrote. Without that, the next save of the same document reports
/// "changed outside Libellus" — the defect that made a second consecutive save
/// fail.
pub fn write_document(
    model: &DocumentModel,
    store: &mut SourceStore,
    dest: &Path,
    policy: CollisionPolicy,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
    materialisation: &Materialisation,
) -> CoreResult<Option<Written>> {
    // 1. The plan first, before anything is opened.
    model.validate()?;

    if cancel.should_stop() {
        return Err(cancelled());
    }

    // 2. Fingerprints, then one parse per distinct source.
    let sources = load_sources(model, store, cancel, &mut *progress)?;

    if cancel.should_stop() {
        return Err(cancelled());
    }

    // 2b. I8's containment half, before anything is built. It is checked here
    //     because it needs each page's box, which only the parsed sources have;
    //     `plan::validate` never sees a PDF. A violation refuses the write, so a
    //     save that cannot be correct writes nothing rather than producing a file
    //     with a mark outside its own page.
    check_annotation_containment(model, &sources, &materialisation.crops)?;

    // 3. Build the document.
    let page_count = model.page_count() as u32;
    report(&mut *progress, Phase::Grafting, 0, page_count);

    let mut grafted = graft::graft(model, &sources)?;
    report(&mut *progress, Phase::Grafting, page_count, page_count);

    // 3b. The side inputs become objects now, with the output page ids in hand.
    //     Crops go first so annotation containment, backgrounds and overlays see
    //     the box the reader will see. Backgrounds are prepended before overlays
    //     are appended, so one stream sits behind the page and the other in front
    //     of it. Each refuses an impossible request, so a half-materialised
    //     document never reaches the serialiser.
    materialise_crops(&mut grafted.doc, &grafted.pages, &materialisation.crops)?;
    crate::layers::apply(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.layers,
    )?;
    let image_edit_reports = image_edit::materialise(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.image_edits,
    )?;
    *materialisation.image_edit_reports.borrow_mut() = image_edit_reports;
    let image_redaction_reports = image_redaction::materialise(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.image_redactions,
    )?;
    *materialisation.image_redaction_reports.borrow_mut() = image_redaction_reports;
    let redaction_reports = redaction::materialise(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.redactions,
    )?;
    *materialisation.redaction_reports.borrow_mut() = redaction_reports;
    let edit_reports =
        edit::materialise(&mut grafted.doc, &grafted.pages, &materialisation.edits)?;
    *materialisation.edit_reports.borrow_mut() = edit_reports;
    materialise_backgrounds(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.backgrounds,
    )?;
    materialise_annotations(
        model,
        &grafted.pages,
        &mut grafted.doc,
        &materialisation.annotations,
        &materialisation.removed_annots,
    )?;
    let form_reports = crate::form::materialise(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.form_adds,
        &materialisation.form_fills,
        &materialisation.form_calcs,
    )?;
    *materialisation.form_reports.borrow_mut() = form_reports;
    materialise_overlays(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.overlays,
        &materialisation.date,
    )?;
    materialise_signatures(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.signatures,
    )?;
    let handoff_reports = crate::handoff::materialise(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.handoffs,
    )?;
    *materialisation.handoff_reports.borrow_mut() = handoff_reports;
    let ocr_layer_reports = crate::ocr::materialise(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.ocr_layers,
    )?;
    *materialisation.ocr_layer_reports.borrow_mut() = ocr_layer_reports;
    let _links_written =
        crate::pdf::link::apply(&mut grafted.doc, &grafted.pages, &materialisation.links)?;
    crate::pdf::outline::apply(
        &mut grafted.doc,
        &grafted.pages,
        &materialisation.bookmark_edits,
    )?;
    crate::import::portfolio::add(&mut grafted.doc, &materialisation.attachments)?;
    if let Some(job) = &materialisation.print {
        let sheets = print::impose(&mut grafted.doc, &grafted.pages, job)?;
        grafted.pages = sheets;
    }
    if let Some(spec) = &materialisation.ua {
        let report = crate::ua::materialise(&mut grafted.doc, &grafted.pages, spec)?;
        *materialisation.ua_reports.borrow_mut() = vec![report];
    }

    // 4. Metadata, then sanitising, then bytes. `/Producer` is preserved from
    //    the source because the graft copied the Info dictionary; `apply` only
    //    writes the fields the draft actually sets. Sanitising runs after
    //    metadata and immediately before serialisation (FR-46).
    metadata::apply(&mut grafted.doc, &model.metadata)?;
    if let Some(spec) = &materialisation.sanitise {
        let report = crate::pdf::sanitise::apply(&mut grafted.doc, &grafted.pages, spec)?;
        *materialisation.sanitise_reports.borrow_mut() = vec![report];
    }
    if let Some(spec) = &materialisation.compress {
        let report = crate::compress::apply(&mut grafted.doc, &grafted.pages, spec)?;
        *materialisation.compress_reports.borrow_mut() = vec![report];
    }
    if let Some(spec) = &materialisation.encryption {
        if !materialisation.certificate_signatures.is_empty() {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(
                    "One save cannot encrypt the file and apply a certificate signature: the signature covers bytes that encryption would change.",
                )
                .with_detail("encryption+certificate_signature"));
        }
        let report = crate::pdf::encrypt::encrypt(&mut grafted.doc, spec)?;
        *materialisation.encryption_reports.borrow_mut() = vec![report];
    }
    let bytes = match materialisation.certificate_signatures.len() {
        0 => serialise(&mut grafted.doc)?,
        1 => {
            let spec = &materialisation.certificate_signatures[0];
            let reserved =
                crate::pdf::sign::reserve(&mut grafted.doc, &grafted.pages, &spec.layout)?;
            let (bytes, report) = crate::pdf::sign::apply(&mut grafted.doc, &reserved, spec)?;
            *materialisation.certificate_signature_reports.borrow_mut() = vec![report];
            bytes
        }
        count => {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "One save can carry one certificate signature, but {count} were requested, so nothing was written."
                ))
                .with_detail(format!("certificate_signatures={count}")));
        }
    };

    if cancel.should_stop() {
        return Err(cancelled());
    }

    // 5. The only filesystem write in the crate.
    report(&mut *progress, Phase::Writing, 0, page_count);
    let written = atomic::write(dest, &bytes, policy)?;
    report(&mut *progress, Phase::Writing, page_count, page_count);

    // 6. Re-baseline. Called for every successful write rather than only for a
    //    path this function recognises as a source: `note_saved` matches on the
    //    store's own paths and does nothing when the destination is not one of
    //    them, so the unconditional call is strictly safer than a comparison
    //    written here a second time.
    if let Some(written) = &written {
        store.note_saved(&written.path);
    }

    Ok(written)
}

/// Loads and parses every source the plan actually uses.
///
/// Each distinct source is read once and parsed once, no matter how many pages
/// refer to it. The fingerprint check happens first, because reading a file that
/// has changed underneath the plan and then refusing would still have cost the
/// read.
/// Measures the serialised size of `model` without writing anything.
///
/// Used by `split --by-size` (FR-42) to decide boundaries on the size the file
/// will actually have. It runs the same validate → load → graft → metadata →
/// serialise steps as [`write_document`] with no materialisation and no write,
/// so there is no second assembly path and no temporary file to clean up.
pub fn measure_document(model: &DocumentModel, store: &SourceStore) -> CoreResult<u64> {
    model.validate()?;
    let cancel = CancelToken::default();
    let mut progress = |_progress: Progress| {};
    let sources = load_sources(model, store, &cancel, &mut progress)?;
    let mut grafted = graft::graft(model, &sources)?;
    metadata::apply(&mut grafted.doc, &model.metadata)?;
    let bytes = serialise(&mut grafted.doc)?;
    Ok(bytes.len() as u64)
}

pub fn load_sources(
    model: &DocumentModel,
    store: &SourceStore,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> CoreResult<SourceSet> {
    let keys = used_keys(model);
    let total = keys.len() as u32;

    // The budget is charged against the distinct sources, because each is held in
    // memory once. Charging per plan entry would refuse a 500-page document that
    // duplicates one 3 MB file 200 times.
    let mut source_bytes: u64 = 0;
    for key in &keys {
        if let Some(size) = store.size_of(key) {
            source_bytes = source_bytes.saturating_add(size);
        }
    }
    if source_bytes > limits::MAX_GRAFT_BYTES {
        return Err(CoreError::new(ErrorCode::TooLarge)
            .with_message(limits::MAX_GRAFT_BYTES_MESSAGE)
            .with_detail(format!(
                "sources={source_bytes} limit={}",
                limits::MAX_GRAFT_BYTES
            )));
    }

    check_fingerprints(model, store, &keys)?;

    let mut set = SourceSet::new();
    let mut done = 0u32;

    for key in keys {
        if cancel.should_stop() {
            return Err(cancelled());
        }

        let bytes = store.read_bytes(&key)?;
        // No password is offered: an encrypted source cannot be edited in this
        // build, and `load_bytes` turns that into `NeedsPassword` with the
        // sentence that says the file can still be viewed.
        let context = PdfCtx::from_bytes(&bytes, None)?;
        set.insert(key, context);

        done = done.saturating_add(1);
        report(&mut *progress, Phase::Reading, done, total);
    }

    Ok(set)
}

/// Writes every requested `/CropBox` onto its output page.
///
/// A crop changes only what a reader sees. `/MediaBox` and the content streams
/// are not touched, which is why "Reset crop" can restore the full page and why
/// a crop is not redaction. The request is resolved against the grafted page's
/// media box here rather than against the source: by this point inheritance has
/// already been applied to the output document, so there is one box to check.
fn materialise_crops(
    doc: &mut Document,
    page_ids: &[ObjectId],
    crops: &BTreeMap<u32, CropRequest>,
) -> CoreResult<()> {
    for (index, request) in crops {
        let page_id = match usize::try_from(*index).ok().and_then(|at| page_ids.get(at)) {
            Some(page_id) => *page_id,
            None => {
                return Err(CoreError::new(ErrorCode::InvalidPlan)
                    .with_message(format!(
                        "A crop asks for page {}, but the document has {} page(s), so nothing was written.",
                        index.saturating_add(1),
                        page_ids.len()
                    )))
            }
        };

        let media = {
            let inherited = inherit::resolve(doc, page_id);
            match inherited.media_box {
                Some(rect) => rect,
                None => {
                    return Err(CoreError::new(ErrorCode::Damaged)
                        .with_message("A page has no media box, so a crop could not be written.")
                        .with_detail(format!("page {}", index.saturating_add(1))))
                }
            }
        };
        let spec = request.resolve(media)?;

        let page = objects::dictionary_mut(doc, page_id).ok_or_else(|| {
            CoreError::new(ErrorCode::Damaged)
                .with_message("A page is not a dictionary, so a crop could not be written.")
                .with_detail(format!("page {}", index.saturating_add(1)))
        })?;
        objects::set_object(
            page,
            b"CropBox".as_slice(),
            objects::array_object(objects::array_from_rect(spec.rect())),
        );
    }

    Ok(())
}

/// Prepends each selected background against the output page's own crop box.
///
/// Two backgrounds on one output page are refused. Each would prepend a stream,
/// so the second one requested would end up *behind* the first and the result
/// would depend on list order in a way a user cannot see in the dialog. A single
/// background per page has one unambiguous place: behind everything the source
/// already drew.
fn materialise_backgrounds(
    doc: &mut Document,
    page_ids: &[ObjectId],
    backgrounds: &[BackgroundSpec],
) -> CoreResult<()> {
    if backgrounds.is_empty() {
        return Ok(());
    }

    let writer = BackgroundWriter::new();

    for (position, page_id) in page_ids.iter().enumerate() {
        let index = u32::try_from(position).unwrap_or(u32::MAX);
        let selected: Vec<&BackgroundSpec> = backgrounds
            .iter()
            .filter(|spec| spec.pages.selects(index))
            .collect();
        if selected.is_empty() {
            continue;
        }
        if selected.len() > 1 {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "Page {} was given more than one background, so nothing was written.",
                    position.saturating_add(1)
                ))
                .with_detail(format!("backgrounds={}", selected.len())));
        }

        let inherited = inherit::resolve(doc, *page_id);
        let page_box = match inherited.crop_box.or(inherited.media_box) {
            Some(rect) => rect,
            None => {
                return Err(CoreError::new(ErrorCode::Damaged)
                    .with_message("A page has no box, so a background could not be painted.")
                    .with_detail(format!("page {}", position.saturating_add(1))))
            }
        };

        writer.write_page(doc, *page_id, page_box, selected[0])?;
    }

    Ok(())
}

/// Removes deleted serials, then resolves each plan footprint to its full mark.
///
/// The footprint and the mark both carry a rectangle, so there are two copies of
/// one fact. They are compared here rather than trusted: a drift between them
/// means the plan's invariant was checked against a rectangle that was never
/// written, which is the dangerous kind of "looks correct" defect.
fn materialise_annotations(
    model: &DocumentModel,
    page_ids: &[ObjectId],
    doc: &mut Document,
    store: &AnnotationStore,
    removed: &BTreeSet<AnnotationId>,
) -> CoreResult<()> {
    let mut writer = AnnotationWriter::new();
    let removed_nms: BTreeSet<String> = removed.iter().map(|id| id.nm()).collect();

    // Removal comes before writing, so an edited mark that keeps its serial is
    // deleted once and then recreated rather than appearing twice.
    for page_id in page_ids {
        writer.remove_nms(doc, *page_id, &removed_nms)?;
    }

    for (position, (entry, page_id)) in model.pages.iter().zip(page_ids).enumerate() {
        let footprints = match model.annots.get(&entry.uid) {
            Some(list) if !list.is_empty() => list,
            _ => continue,
        };
        let page_number = position.saturating_add(1);
        let mut marks = Vec::with_capacity(footprints.len());

        for footprint in footprints {
            let serial = annot::parse_nm(&footprint.id).ok_or_else(|| {
                CoreError::new(ErrorCode::InvalidPlan)
                    .with_message(format!(
                        "An annotation on page {page_number} has no Libellus identity, so nothing was written."
                    ))
                    .with_detail(format!(
                        "uid={} annot={}",
                        entry.uid.raw(),
                        footprint.id
                    ))
            })?;
            let mark = store.get(annot::AnnotationId(serial)).ok_or_else(|| {
                CoreError::new(ErrorCode::InvalidPlan)
                    .with_message(format!(
                        "An annotation on page {page_number} has no mark to write, so nothing was written."
                    ))
                    .with_detail(format!(
                        "uid={} annot={}",
                        entry.uid.raw(),
                        footprint.id
                    ))
            })?;
            if mark.rect != footprint.rect {
                return Err(CoreError::new(ErrorCode::InvalidPlan)
                    .with_message(format!(
                        "An annotation's plan rectangle disagrees with its mark, so nothing was written."
                    ))
                    .with_detail(format!(
                        "page={page_number} annot={} plan=[{} {} {} {}] mark=[{} {} {} {}]",
                        footprint.id,
                        footprint.rect.llx,
                        footprint.rect.lly,
                        footprint.rect.urx,
                        footprint.rect.ury,
                        mark.rect.llx,
                        mark.rect.lly,
                        mark.rect.urx,
                        mark.rect.ury
                    )));
            }
            marks.push(mark.clone());
        }

        writer.write_page(doc, *page_id, &marks)?;
    }

    Ok(())
}

/// Renders every selected overlay against each output page and attaches it.
///
/// The box and rotation are read from the grafted page, not from the source.
/// A source page at 90 with a plan rotation of 180 is written at 270, and an
/// anchor described as the screen's bottom must be placed against that written
/// page. Reading the source would put the stamp on the wrong edge.
fn materialise_overlays(
    doc: &mut Document,
    page_ids: &[ObjectId],
    overlays: &[OverlaySpec],
    date: &str,
) -> CoreResult<()> {
    if overlays.is_empty() {
        return Ok(());
    }

    let total = u32::try_from(page_ids.len()).unwrap_or(u32::MAX);
    let mut writer = OverlayWriter::new();

    for (position, page_id) in page_ids.iter().enumerate() {
        let (page_box, rotation) = {
            let inherited = inherit::resolve(doc, *page_id);
            let page_box = match inherited.crop_box.or(inherited.media_box) {
                Some(rect) => rect,
                None => {
                    return Err(CoreError::new(ErrorCode::Damaged)
                        .with_message("A page has no box, so an overlay could not be placed.")
                        .with_detail(format!("page {}", position.saturating_add(1))))
                }
            };
            (page_box, Rotation::from_degrees(inherited.rotate))
        };
        let context = PageContext {
            width_pt: page_box.width(),
            height_pt: page_box.height(),
            rotation,
            number: u32::try_from(position).unwrap_or(u32::MAX).saturating_add(1),
            total,
            date: date.to_string(),
        };

        for (ordinal, spec) in overlays.iter().enumerate() {
            let index = u32::try_from(position).unwrap_or(u32::MAX);
            let Some(rendered) = overlay::render(spec, index, &context)? else {
                continue;
            };
            writer.write_page(doc, *page_id, ordinal, page_box, spec, &rendered)?;
        }
    }

    Ok(())
}

/// Appends each selected quick signature after the overlays have been drawn.
///
/// A signature is one Form XObject and one invocation per page, so it is one
/// baked block regardless of how many resources it carries. More than one
/// signature on a page is refused: two caption streams would overlap and the
/// last writer would appear to be the only signer.
fn materialise_signatures(
    doc: &mut Document,
    page_ids: &[ObjectId],
    signatures: &[QuickSign],
) -> CoreResult<()> {
    if signatures.is_empty() {
        return Ok(());
    }

    let writer = SignWriter::new();

    for (position, page_id) in page_ids.iter().enumerate() {
        let index = u32::try_from(position).unwrap_or(u32::MAX);
        let selected: Vec<&QuickSign> = signatures
            .iter()
            .filter(|sign| sign.pages.selects(index))
            .collect();
        if selected.is_empty() {
            continue;
        }
        if selected.len() > 1 {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "Page {} was given more than one quick signature, so nothing was written.",
                    position.saturating_add(1)
                ))
                .with_detail(format!("signatures={}", selected.len())));
        }

        let inherited = inherit::resolve(doc, *page_id);
        let page_box = match inherited.crop_box.or(inherited.media_box) {
            Some(rect) => rect,
            None => {
                return Err(CoreError::new(ErrorCode::Damaged)
                    .with_message("A page has no box, so a signature could not be placed.")
                    .with_detail(format!("page {}", position.saturating_add(1))))
            }
        };
        writer.write_page(
            doc,
            *page_id,
            page_box,
            Rotation::from_degrees(inherited.rotate),
            selected[0],
        )?;
    }

    Ok(())
}

/// I8's containment half: every annotation lies within its page's crop box,
/// expanded by 1 pt.
///
/// `native/docs/ARCHITECTURE.md` §3.1 states the invariant in exactly those words,
/// and the box it names is the **crop box**, not the media box. The point of
/// tolerance is not slack for its own sake: a highlight captured on the last line
/// of a page sits against the boundary, and refusing a rectangle a thousandth of a
/// point outside would be a save that fails on a correct document.
///
/// **It cannot live in `plan::validate`.** Containment needs the page's box, and
/// `validate` never sees a PDF, which is why this half of the invariant was
/// enforced nowhere until now. Here the parsed sources exist and the graft has not
/// run, so a refusal costs a parse that was going to happen anyway and writes
/// nothing.
///
/// The box is the one the **output** will clip to. It is the pending crop when
/// one was requested for that output page, and otherwise the source page's crop
/// box. An annotation's rectangle is in unrotated page space, which is the space
/// a `/CropBox` is in; resolving the pending request here means a mark excluded
/// by the new crop is refused before any bytes are written.
///
/// A page that declares no `/CropBox` uses its `/MediaBox`, which is what every
/// reader clips to and therefore what "the page's crop box" means for that page.
/// A page with neither is malformed and is skipped: there is no region to test
/// against, and refusing here would be a new refusal the product does not promise
/// — `inherit` deliberately does not default one box to the other, so the fallback
/// is made here, once, where the question being asked is "what does a reader clip
/// to" rather than "did the page declare a crop".
///
/// The plan's annotation is an id and a rectangle (`plan::AnnotFootprint`), so this
/// checks all the geometry the plan holds. The rest of an annotation — quads,
/// colour, appearance stream — lives outside `DocumentModel` (T-17), keyed by the
/// footprint's `id`, and is not this function's business: what the plan asserts
/// about a page is one rectangle, and that rectangle is what is checked here. The
/// quads are clamped when they are captured, which is what I8's failure column
/// means by "clamped on capture instead".
fn check_annotation_containment(
    model: &DocumentModel,
    sources: &SourceSet,
    crops: &BTreeMap<u32, CropRequest>,
) -> CoreResult<()> {
    for (position, entry) in model.pages.iter().enumerate() {
        let footprints = match model.annots.get(&entry.uid) {
            Some(list) if !list.is_empty() => list,
            _ => continue,
        };

        let context = match sources.get(&entry.source_key) {
            Some(context) => context,
            // `load_sources` loaded exactly the keys the plan uses, so this is
            // unreachable. Skipping rather than failing keeps this check from
            // becoming a second, differently worded `SourceMissing`.
            None => continue,
        };

        let page_id = match context.page_id(entry.source_index as usize) {
            Some(page_id) => page_id,
            None => continue,
        };

        let inherited = inherit::resolve(&context.doc, page_id);
        // A pending crop is the crop the *output* will have, so it replaces the
        // source box for this check. Otherwise the source's own crop box is the
        // one a reader clips to today.
        let index = u32::try_from(position).unwrap_or(u32::MAX);
        let allowed = match crops.get(&index) {
            Some(request) => {
                let media = match inherited.media_box {
                    Some(rect) => rect,
                    None => {
                        return Err(CoreError::new(ErrorCode::Damaged)
                            .with_message("A page has no media box, so its crop could not be checked.")
                            .with_detail(format!("page {}", index.saturating_add(1))))
                    }
                };
                request.resolve(media)?.rect()
            }
            None => match inherited.crop_box.or(inherited.media_box) {
                Some(rect) => rect,
                None => continue,
            },
        }
        .expand(CONTAINMENT_TOLERANCE_POINTS);

        for footprint in footprints {
            if !allowed.contains_rect(&footprint.rect) {
                return Err(CoreError::new(ErrorCode::InvalidPlan)
                    .with_message(format!(
                        // The page number is the *output* page's, because that is
                        // the one the user is looking at in the plan.
                        "An annotation on page {} falls outside the page's crop box, so nothing was written.",
                        position.saturating_add(1)
                    ))
                    .with_detail(format!(
                        "uid={} annot={} rect=[{} {} {} {}] allowed=[{} {} {} {}]",
                        entry.uid.raw(),
                        footprint.id,
                        footprint.rect.llx,
                        footprint.rect.lly,
                        footprint.rect.urx,
                        footprint.rect.ury,
                        allowed.llx,
                        allowed.lly,
                        allowed.urx,
                        allowed.ury
                    )));
            }
        }
    }

    Ok(())
}

/// Refuses a source whose fingerprint no longer matches, before it is read.
fn check_fingerprints(
    model: &DocumentModel,
    store: &SourceStore,
    keys: &[SourceKey],
) -> CoreResult<()> {
    let used: Vec<SourceRef> = model
        .sources
        .iter()
        .filter(|source| keys.iter().any(|key| key == &source.key))
        .cloned()
        .collect();

    for status in store.verify(&used) {
        // A key the store does not know was never pinned, so `verify` has no
        // baseline of its own and falls back to the plan's copy of the
        // fingerprint. Comparing against that would report `Changed` — blaming
        // the user's file for a pin that does not exist. Skipping it lets
        // `read_bytes` report `SourceMissing`, which is the accurate code and
        // the one whose next action is right.
        if !store.contains(&status.key) {
            continue;
        }

        match status.state {
            SourceState::Ok => {}
            SourceState::Changed => {
                return Err(CoreError::new(ErrorCode::SourceChanged)
                    .with_message(format!(
                        "{} changed on disk after it was opened, so it was not read.",
                        status.path.display()
                    ))
                    .with_detail(format!("key={}", status.key.as_str())));
            }
            SourceState::Missing => {
                // A pinned source whose user path has gone is still graftable:
                // the bytes the plan was validated against are in the cache, and
                // refusing here would block a save that cannot fail. Without a
                // pin there is nothing to read, and the plan cannot be rebuilt.
                if store.cache_path_of(&status.key).is_none() {
                    return Err(CoreError::new(ErrorCode::SourceMissing)
                        .with_message(format!(
                            "{} is no longer there, and this document has no pinned copy of it.",
                            status.path.display()
                        ))
                        .with_detail(format!("key={}", status.key.as_str())));
                }
            }
        }
    }

    Ok(())
}

/// The distinct source keys the plan uses, in the order the plan first mentions
/// them.
///
/// Sources the plan lists but no longer uses are skipped: they are kept in the
/// model for undo's sake, and verifying or parsing one would make a save fail for
/// a file the output does not contain.
fn used_keys(model: &DocumentModel) -> Vec<SourceKey> {
    let mut seen: BTreeSet<SourceKey> = BTreeSet::new();
    let mut out: Vec<SourceKey> = Vec::new();
    for entry in &model.pages {
        if seen.insert(entry.source_key.clone()) {
            out.push(entry.source_key.clone());
        }
    }
    out
}

/// Serialises the document into memory.
///
/// **One of the three `lopdf` calls outside `objects.rs`** — the others are
/// `Document::load_mem` in `load::load_bytes` and `Document::with_version` in
/// `graft` — and **its signature is the one thing in this file nobody could
/// confirm with a compiler.** `[VERIFY]` is written in the sense `pdf::mod` uses
/// it: `Document::save_to<W: Write>(&mut self, target: &mut W)` is the shape in
/// `lopdf` 0.34, and a `Vec<u8>` is a `Write`, so the bytes land in memory rather
/// than at a path. If a later version takes a path or a `&self` receiver, this
/// function is the single place that changes — which is the whole reason it exists
/// rather than the call being inlined into [`write_document`].
///
/// Takes `&mut` because a writer operation's receiver has been `&mut` in every
/// version this crate has looked at. Taking the stronger borrow costs nothing
/// and removes the question.
pub(crate) fn serialise(doc: &mut Document) -> CoreResult<Vec<u8>> {
    let mut bytes: Vec<u8> = Vec::new();
    doc.save_to(&mut bytes).map_err(|error| {
        CoreError::new(ErrorCode::Internal)
            .with_message("The document could not be serialised, so nothing was written.")
            .with_detail(error.to_string())
    })?;
    Ok(bytes)
}

/// The one error a cancellation produces.
fn cancelled() -> CoreError {
    CoreError::new(ErrorCode::Cancelled)
        .with_message("The save was cancelled before it finished, so nothing was written.")
}

fn report(progress: &mut dyn FnMut(Progress), phase: Phase, done: u32, total: u32) {
    progress(Progress::new(UNOWNED_JOB, phase, done, total));
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::{Annotation, AnnotationId, AnnotationStore, NoteIcon};
    use crate::background::{BackgroundFill, BackgroundSpec};
    use crate::color::Rgb;
    use crate::geom::PdfRect;
    use crate::overlay::{Anchor, NumberSpec, OverlaySpec, PageSelection, Placement};
    use crate::pdf::objects;
    use crate::plan::{identity, AnnotFootprint, PageEntry};
    use lopdf::{Dictionary, Object};
    use std::path::PathBuf;

    fn source_ref(path: &str, page_count: u32) -> SourceRef {
        SourceRef::new(
            SourceKey::of_path(&PathBuf::from(path)),
            PathBuf::from(path),
            page_count,
        )
    }

    #[test]
    fn used_keys_lists_each_source_once_in_plan_order() {
        let model = identity(&[source_ref("a.pdf", 3), source_ref("b.pdf", 2)]);
        let keys = used_keys(&model);
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0], SourceKey::of_path(&PathBuf::from("a.pdf")));
        assert_eq!(keys[1], SourceKey::of_path(&PathBuf::from("b.pdf")));
    }

    #[test]
    fn a_source_the_plan_no_longer_uses_is_not_loaded() {
        let mut model = identity(&[source_ref("a.pdf", 2), source_ref("b.pdf", 2)]);
        // Keep only the pages of the second source, leaving the first listed for
        // undo's sake.
        model.pages.retain(|entry| entry.source_key == SourceKey::of_path(&PathBuf::from("b.pdf")));
        let keys = used_keys(&model);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0], SourceKey::of_path(&PathBuf::from("b.pdf")));
    }

    #[test]
    fn a_cancellation_is_the_only_error_that_is_silent() {
        let error = cancelled();
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert!(error.is_cancelled());
        assert!(error.message.contains("nothing was written"));
    }

    #[test]
    fn the_progress_callback_sees_phases_in_order_and_never_a_bare_zero_total() {
        let mut seen: Vec<(Phase, u32, u32)> = Vec::new();
        let mut collect = |progress: Progress| {
            seen.push((progress.phase, progress.done, progress.total));
        };
        report(&mut collect, Phase::Grafting, 0, 5);
        report(&mut collect, Phase::Grafting, 5, 5);
        report(&mut collect, Phase::Writing, 0, 5);

        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0].0, Phase::Grafting);
        assert_eq!(seen[2].0, Phase::Writing);
        assert!(seen.iter().all(|(_, _, total)| *total == 5));
    }

    #[test]
    fn an_unowned_job_is_stamped_zero_so_the_caller_can_replace_it() {
        let mut job = JobId::from_raw(99);
        {
            let mut capture = |progress: Progress| {
                job = progress.job;
            };
            report(&mut capture, Phase::Writing, 1, 1);
        }
        assert_eq!(job, UNOWNED_JOB);
        assert_eq!(job.raw(), 0);
    }

    #[test]
    fn a_page_entry_with_no_source_still_produces_a_key_the_loader_can_refuse() {
        // `used_keys` does not validate: it reports what the plan says. Refusing
        // an entry whose source is not listed is `validate`'s job, and this test
        // pins that the two are separate rather than accidentally duplicated.
        let mut model = identity(&[source_ref("a.pdf", 1)]);
        model.pages.push(PageEntry::new(
            crate::plan::next_uid(),
            SourceKey::of_path(&PathBuf::from("ghost.pdf")),
            0,
            crate::geom::Rotation::R0,
        ));
        let keys = used_keys(&model);
        assert_eq!(keys.len(), 2);
        assert_eq!(model.validate().err().map(|error| error.code), Some(ErrorCode::InvalidPlan));
    }

    // -----------------------------------------------------------------------
    // I8's containment half
    // -----------------------------------------------------------------------

    /// A parsed source whose single page declares `crop` as its `/CropBox`, or no
    /// `/CropBox` at all, over a 612 × 792 `/MediaBox`.
    fn sources_with_box(crop: Option<PdfRect>) -> SourceSet {
        let mut doc = Document::with_version("1.7");
        let mut page = Dictionary::new();
        objects::set_object(
            &mut page,
            b"Type".as_slice(),
            objects::name_object("Page"),
        );
        objects::set_object(
            &mut page,
            b"MediaBox".as_slice(),
            objects::array_object(objects::array_from_rect(PdfRect::new(0.0, 0.0, 612.0, 792.0))),
        );
        if let Some(crop) = crop {
            objects::set_object(
                &mut page,
                b"CropBox".as_slice(),
                objects::array_object(objects::array_from_rect(crop)),
            );
        }
        let page_id = objects::add_object(&mut doc, objects::dict_object(page));

        let mut set = SourceSet::new();
        set.insert(
            SourceKey::of_path(&PathBuf::from("a.pdf")),
            PdfCtx {
                doc,
                pages: vec![page_id],
                version: crate::pdf::PdfVersion::new(1, 7),
            },
        );
        set
    }

    fn model_with_one_annotation(rect: PdfRect) -> DocumentModel {
        let mut model = identity(&[source_ref("a.pdf", 1)]);
        let uid = model.pages[0].uid;
        model.annots.insert(
            uid,
            vec![AnnotFootprint {
                id: "libellus:1".to_string(),
                rect,
            }],
        );
        model
    }

    #[test]
    fn an_annotation_outside_the_crop_box_refuses_the_write() {
        let sources = sources_with_box(Some(PdfRect::new(0.0, 0.0, 200.0, 200.0)));
        let model = model_with_one_annotation(PdfRect::new(0.0, 0.0, 300.0, 50.0));

        let error = check_annotation_containment(&model, &sources, &BTreeMap::new()).expect_err("outside the box");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
        assert!(
            error.message.contains("crop box") && error.message.contains("nothing was written"),
            "the refusal must say which box and that the file is untouched: {}",
            error.message
        );
        // The detail carries both rectangles, because the numbers are the only way
        // a bug report can be acted on.
        let detail = error.detail.unwrap_or_default();
        assert!(detail.contains("rect=[0 0 300 50]"), "detail was {detail}");
        assert!(detail.contains("allowed=[-1 -1 201 201]"), "detail was {detail}");
    }

    #[test]
    fn the_one_point_tolerance_is_the_difference_between_a_save_and_a_refusal() {
        let sources = sources_with_box(Some(PdfRect::new(0.0, 0.0, 200.0, 200.0)));

        // A tenth of a point outside: inside once the box is expanded by 1 pt.
        let just_outside = model_with_one_annotation(PdfRect::new(0.0, 0.0, 200.1, 200.0));
        assert!(
            check_annotation_containment(&just_outside, &sources, &BTreeMap::new()).is_ok(),
            "1 pt of tolerance is part of I8, not an optimisation of it"
        );

        // Two points outside is outside.
        let well_outside = model_with_one_annotation(PdfRect::new(0.0, 0.0, 202.0, 200.0));
        assert!(check_annotation_containment(&well_outside, &sources, &BTreeMap::new()).is_err());
    }

    #[test]
    fn a_page_with_no_crop_box_is_checked_against_its_media_box() {
        // I8 names the crop box, and a page that declares none has a crop box that
        // is its media box — which is what every reader clips to. A rectangle
        // inside 612 × 792 therefore passes, and one outside does not.
        let sources = sources_with_box(None);

        let inside = model_with_one_annotation(PdfRect::new(10.0, 10.0, 600.0, 780.0));
        assert!(check_annotation_containment(&inside, &sources, &BTreeMap::new()).is_ok());

        let outside = model_with_one_annotation(PdfRect::new(10.0, 10.0, 700.0, 780.0));
        assert!(check_annotation_containment(&outside, &sources, &BTreeMap::new()).is_err());
    }

    #[test]
    fn a_plan_with_no_annotations_passes_without_touching_a_source() {
        // The common case, and the one that must stay free: no annotation map, no
        // parse, no work. An empty `SourceSet` proves nothing was consulted.
        let model = identity(&[source_ref("a.pdf", 1)]);
        assert!(check_annotation_containment(&model, &SourceSet::new(), &BTreeMap::new()).is_ok());
    }

    fn model_with_footprint(rect: PdfRect) -> DocumentModel {
        let mut model = identity(&[source_ref("a.pdf", 1)]);
        let uid = model.pages[0].uid;
        model.annots.insert(
            uid,
            vec![AnnotFootprint {
                id: "libellus:1".to_string(),
                rect,
            }],
        );
        model
    }

    fn page_in_document() -> (Document, ObjectId) {
        let mut doc = Document::with_version("1.7");
        let page_id = objects::add_object(&mut doc, objects::dict_object(Dictionary::new()));
        (doc, page_id)
    }

    fn page_with_media(rect: PdfRect) -> (Document, ObjectId) {
        let (mut doc, page_id) = page_in_document();
        let page = objects::dictionary_mut(&mut doc, page_id).expect("page dictionary");
        objects::set_object(
            page,
            b"MediaBox".as_slice(),
            objects::array_object(objects::array_from_rect(rect)),
        );
        (doc, page_id)
    }

    #[test]
    fn a_crop_request_writes_only_the_crop_box() {
        let media = PdfRect::new(0.0, 0.0, 612.0, 792.0);
        let wanted = PdfRect::new(20.0, 30.0, 400.0, 600.0);
        let (mut doc, page_id) = page_with_media(media);
        let crops = BTreeMap::from([(0u32, CropRequest::Rect(wanted))]);

        materialise_crops(&mut doc, &[page_id], &crops).expect("crop written");

        let page = objects::dictionary_of(&doc, page_id).expect("page");
        let written = objects::get_array(page, b"CropBox".as_slice())
            .and_then(|items| objects::rect_from_array(items))
            .expect("crop box");
        assert_eq!(written, wanted);
        let unchanged = objects::get_array(page, b"MediaBox".as_slice())
            .and_then(|items| objects::rect_from_array(items))
            .expect("media box");
        assert_eq!(unchanged, media);
    }

    #[test]
    fn a_reset_crop_writes_the_media_box_back() {
        let media = PdfRect::new(0.0, 0.0, 612.0, 792.0);
        let (mut doc, page_id) = page_with_media(media);
        let crops = BTreeMap::from([(0u32, CropRequest::WholePage)]);

        materialise_crops(&mut doc, &[page_id], &crops).expect("reset written");

        let page = objects::dictionary_of(&doc, page_id).expect("page");
        let written = objects::get_array(page, b"CropBox".as_slice())
            .and_then(|items| objects::rect_from_array(items))
            .expect("crop box");
        assert_eq!(written, media);
    }

    #[test]
    fn a_crop_outside_the_page_refuses_before_writing_a_crop_box() {
        let (mut doc, page_id) = page_with_media(PdfRect::new(0.0, 0.0, 612.0, 792.0));
        let crops = BTreeMap::from([(
            0u32,
            CropRequest::Rect(PdfRect::new(0.0, 0.0, 700.0, 600.0)),
        )]);

        let error = materialise_crops(&mut doc, &[page_id], &crops).expect_err("outside the page");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
        let page = objects::dictionary_of(&doc, page_id).expect("page");
        assert!(objects::dict_get(page, b"CropBox".as_slice()).is_none());
    }

    #[test]
    fn a_crop_for_a_page_that_does_not_exist_refuses_before_writing() {
        let (mut doc, page_id) = page_with_media(PdfRect::new(0.0, 0.0, 612.0, 792.0));
        let crops = BTreeMap::from([(
            7u32,
            CropRequest::Rect(PdfRect::new(20.0, 30.0, 400.0, 600.0)),
        )]);

        let error = materialise_crops(&mut doc, &[page_id], &crops).expect_err("no page 8");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
        assert!(error.message.contains("page 8"));
    }

    #[test]
    fn a_crop_refuses_an_annotation_that_would_fall_outside_the_new_box() {
        let sources = sources_with_box(None);
        let model = model_with_one_annotation(PdfRect::new(0.0, 0.0, 100.0, 50.0));
        let crops = BTreeMap::from([(
            0u32,
            CropRequest::Rect(PdfRect::new(300.0, 300.0, 500.0, 500.0)),
        )]);

        let error = check_annotation_containment(&model, &sources, &crops)
            .expect_err("the mark is outside the crop");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
        assert!(error.message.contains("crop box"));
    }

    #[test]
    fn two_signatures_on_one_page_are_refused_instead_of_overlapping() {
        let (mut doc, page_id) = page_with_media(PdfRect::new(0.0, 0.0, 595.0, 842.0));
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x09, 8, 0, 8, 0, 8, 3, 1];
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        let image = crate::sign::SignatureImage::Jpeg(
            crate::pdf::xobject::JpegImage::from_bytes(bytes).expect("jpeg"),
        );
        let sign = crate::sign::QuickSign::new(
            "A. Rahman",
            "14 December 2026",
            image.clone(),
            crate::overlay::Placement::new(crate::overlay::Anchor::BottomRight),
            45.0,
            15.0,
        );

        let error = materialise_signatures(&mut doc, &[page_id], &[sign.clone(), sign])
            .expect_err("two signatures on one page");
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert!(error.message.contains("page 1"));
    }

    #[test]
    fn a_background_is_prepended_to_the_existing_content() {
        let (mut doc, page_id) = page_with_media(PdfRect::new(0.0, 0.0, 200.0, 100.0));
        let original = crate::pdf::append::append_to_page(&mut doc, page_id, b"original\n")
            .expect("appended")
            .expect("an id");
        let spec = BackgroundSpec::new(
            BackgroundFill::Colour(Rgb::new(255, 248, 225)),
            PageSelection::All,
        );

        materialise_backgrounds(&mut doc, &[page_id], &[spec]).expect("background written");

        let page = objects::dictionary_of(&doc, page_id).expect("page");
        match objects::dict_get(page, b"Contents".as_slice()) {
            Some(Object::Array(items)) => {
                assert_eq!(items.len(), 2);
                assert_ne!(items[0], Object::Reference(original));
                let id = match items[0] {
                    Object::Reference(id) => id,
                    _ => panic!("expected a stream reference"),
                };
                let stream = match objects::object_at(&doc, id) {
                    Some(Object::Stream(stream)) => stream,
                    other => panic!("expected a stream, got {other:?}"),
                };
                let (bytes, decoded) = objects::stream_content(stream);
                assert!(decoded);
                let text = String::from_utf8(bytes.into_owned()).expect("utf-8");
                assert!(text.contains("0 0 200 100 re"), "{text}");
                assert!(text.ends_with("Q\n"));
            }
            other => panic!("expected an array, got {other:?}"),
        }
    }

    #[test]
    fn two_backgrounds_for_one_page_are_refused() {
        let (mut doc, page_id) = page_with_media(PdfRect::new(0.0, 0.0, 200.0, 100.0));
        let spec = BackgroundSpec::new(BackgroundFill::Colour(Rgb::WHITE), PageSelection::All);
        let error = materialise_backgrounds(&mut doc, &[page_id], &[spec.clone(), spec])
            .expect_err("two backgrounds have no defined order");
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert!(error.message.contains("more than one background"));
    }

    #[test]
    fn a_footprint_without_its_mark_refuses_the_write() {
        let model = model_with_footprint(PdfRect::new(0.0, 0.0, 10.0, 10.0));
        let (mut doc, page_id) = page_in_document();
        let error = materialise_annotations(
            &model,
            &[page_id],
            &mut doc,
            &AnnotationStore::new(),
            &BTreeSet::new(),
        )
        .expect_err("a footprint with no mark must be refused");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
        assert!(error.message.contains("no mark to write"));
    }

    #[test]
    fn a_rectangle_that_drifts_from_the_mark_refuses_the_write() {
        let model = model_with_footprint(PdfRect::new(0.0, 0.0, 10.0, 10.0));
        let (mut doc, page_id) = page_in_document();
        let mut store = AnnotationStore::new();
        store.insert(Annotation::note(
            AnnotationId(1),
            PdfRect::new(1.0, 1.0, 11.0, 11.0),
            NoteIcon::Comment,
        ));

        let error = materialise_annotations(&model, &[page_id], &mut doc, &store, &BTreeSet::new())
            .expect_err("two rectangles for one mark must be refused");
        assert_eq!(error.code, ErrorCode::InvalidPlan);
        assert!(error.message.contains("disagrees"));
    }

    #[test]
    fn a_resolved_footprint_becomes_an_annotation_on_the_output_page() {
        let rect = PdfRect::new(0.0, 0.0, 10.0, 10.0);
        let model = model_with_footprint(rect);
        let (mut doc, page_id) = page_in_document();
        let mut store = AnnotationStore::new();
        store.insert(Annotation::note(AnnotationId(1), rect, NoteIcon::Comment));

        materialise_annotations(&model, &[page_id], &mut doc, &store, &BTreeSet::new())
            .expect("written");
        let page = objects::dictionary_of(&doc, page_id).expect("page");
        match objects::dict_get(page, b"Annots".as_slice()) {
            Some(Object::Array(items)) => assert_eq!(items.len(), 1),
            other => panic!("expected one annotation, got {other:?}"),
        }
    }

    #[test]
    fn a_removed_serial_is_taken_off_the_output_page() {
        let model = identity(&[source_ref("a.pdf", 1)]);
        let (mut doc, page_id) = page_in_document();
        let old = objects::add_object(&mut doc, objects::dict_object({
            let mut dict = Dictionary::new();
            dict.set(b"NM".as_slice(), objects::string_object(b"libellus:1".to_vec()));
            dict
        }));
        {
            let page = objects::dictionary_mut(&mut doc, page_id).expect("page");
            objects::set_object(page, b"Annots", objects::array_object(vec![objects::ref_of(old)]));
        }

        materialise_annotations(
            &model,
            &[page_id],
            &mut doc,
            &AnnotationStore::new(),
            &BTreeSet::from([AnnotationId(1)]),
        )
        .expect("removal written");

        let page = objects::dictionary_of(&doc, page_id).expect("page");
        match objects::dict_get(page, b"Annots".as_slice()) {
            Some(Object::Array(items)) => assert!(items.is_empty()),
            other => panic!("expected an empty /Annots array, got {other:?}"),
        }
    }

    #[test]
    fn an_overlay_reaches_the_output_page_resources_and_content() {
        let mut doc = Document::with_version("1.7");
        let mut page = Dictionary::new();
        objects::set_object(
            &mut page,
            b"MediaBox".as_slice(),
            objects::array_object(objects::array_from_rect(PdfRect::new(
                0.0, 0.0, 200.0, 100.0,
            ))),
        );
        objects::set_object(
            &mut page,
            b"Rotate".as_slice(),
            objects::integer_object(0),
        );
        let page_id = objects::add_object(&mut doc, objects::dict_object(page));
        let spec = OverlaySpec::number(
            NumberSpec::default(),
            Placement::new(Anchor::BottomCentre),
            1.0,
        );

        materialise_overlays(&mut doc, &[page_id], &[spec], "11 December 2026")
            .expect("overlay written");

        let page = objects::dictionary_of(&doc, page_id).expect("page");
        assert!(objects::dict_get(page, b"Resources".as_slice()).is_some());
        assert!(objects::dict_get(page, b"Contents".as_slice()).is_some());
    }
}
