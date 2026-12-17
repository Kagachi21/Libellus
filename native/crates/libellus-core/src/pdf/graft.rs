//! Building the output document from the plan.
//!
//! The invariant this module protects, and the one that silently corrupts
//! documents when it is broken: **a fresh remap per page entry — not per source,
//! not per document.**
//!
//! Two plan entries pointing at the same source page must produce two
//! *independent* object graphs. With a shared remap, duplicating page 5 produces
//! one object referenced twice: the page count is right, the acceptance test
//! passes, and editing one copy's content stream edits the other. Nothing catches
//! that until a user complains. `remap` is therefore declared inside the page
//! loop in [`graft`], and the test that proves it is
//! `duplicate_produces_independent_objects`.
//!
//! Three more rules, all of them the difference between a plausible file and a
//! correct one:
//!
//! - **`/Rotate` is folded exactly once, and the flooring rule lives in `geom`.**
//!   The source value is read raw and unnormalised by [`inherit::resolve`]; the
//!   plan's rotation is added; the sum goes to
//!   [`crate::geom::Rotation::from_degrees`]. A source `/Rotate 45` is malformed
//!   and floors to `0`. That used to be a claim about two implementations that
//!   disagreed — this module floored, `geom` rounded up to `270` — so the claim
//!   was false. It is now a delegation and there is nothing left to disagree. A
//!   source at 270 with the user asking for 180 writes 90, not 450 and not 270.
//! - **Inheritance is resolved on the source, then written onto the copy.**
//!   A page lifted out of its `/Pages` chain cannot keep inheriting `/Resources`
//!   from it. [`inherit::resolve`] reads the source and this module writes the
//!   resolved values onto the copy; the source is never mutated, because it is
//!   shared and immutable. `/CropBox` is not defaulted to `/MediaBox` on the way
//!   through.
//! - **A reference is copied as a reference.** Every object a page reaches is
//!   copied once into the output and reached through the new id, so the output
//!   document owns its own objects rather than pointing into a document that will
//!   be dropped when the source set goes out of scope.
//!
//! Document-level structures are carried from the **first** source only, and only
//! for the parts that survive the remap. `/Outlines` and the `/Names` `/Dests`
//! tree are rewritten through `first_copy` — the output id of the first plan entry
//! that used each source page — and an entry whose destination page is no longer
//! in the plan is **dropped**, because a bookmark that opens the wrong page is
//! worse than a missing bookmark. `/PageLabels` is carried only when the plan is
//! the identity order for that source; under a reorder or a partial extraction
//! the ranges no longer describe the output pages, so the key is omitted rather
//! than written as a lie.

use std::collections::{BTreeMap, BTreeSet};

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::Rotation;
use crate::pdf::inherit::{self, Inherited};
use crate::pdf::objects;
use crate::pdf::PdfCtx;
use crate::plan::DocumentModel;
use crate::source::SourceKey;

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

const KEY_TYPE: &[u8] = b"Type";
const KEY_KIDS: &[u8] = b"Kids";
const KEY_COUNT: &[u8] = b"Count";
const KEY_PARENT: &[u8] = b"Parent";
const KEY_PAGES: &[u8] = b"Pages";
const KEY_CATALOG: &[u8] = b"Catalog";
const KEY_ROOT: &[u8] = b"Root";
const KEY_INFO: &[u8] = b"Info";
const KEY_OUTLINES: &[u8] = b"Outlines";
const KEY_NAMES: &[u8] = b"Names";
const KEY_DESTS: &[u8] = b"Dests";
const KEY_EMBEDDED_FILES: &[u8] = b"EmbeddedFiles";
const KEY_URLS: &[u8] = b"URLS";
const KEY_IDS: &[u8] = b"IDS";
const KEY_RENDITIONS: &[u8] = b"Renditions";
const KEY_ALTERNATE_PRESENTATIONS: &[u8] = b"AlternatePresentations";
const KEY_PAGE_LABELS: &[u8] = b"PageLabels";
const KEY_OC_PROPERTIES: &[u8] = b"OCProperties";
const KEY_FIRST: &[u8] = b"First";
const KEY_LAST: &[u8] = b"Last";
const KEY_NEXT: &[u8] = b"Next";
const KEY_PREV: &[u8] = b"Prev";
const KEY_TITLE: &[u8] = b"Title";
const KEY_DEST: &[u8] = b"Dest";
const KEY_A: &[u8] = b"A";
const KEY_D: &[u8] = b"D";
const KEY_S: &[u8] = b"S";
const KEY_ANNOTS: &[u8] = b"Annots";
const KEY_P: &[u8] = b"P";
const KEY_POPUP: &[u8] = b"Popup";
const KEY_IRT: &[u8] = b"IRT";
const KEY_RESOURCES: &[u8] = b"Resources";
const KEY_MEDIA_BOX: &[u8] = b"MediaBox";
const KEY_CROP_BOX: &[u8] = b"CropBox";
const KEY_USER_UNIT: &[u8] = b"UserUnit";
const KEY_ROTATE: &[u8] = b"Rotate";

/// The version written when no source declares a readable one.
const DEFAULT_VERSION: &str = "1.7";

/// How deep a copy will follow references.
///
/// Not a PDF limit: a guard against a damaged file whose object graph is a
/// chain long enough to exhaust the stack. 64 is far beyond any real page's
/// nesting and far below the stack budget of a worker thread.
const MAX_COPY_DEPTH: usize = 64;

/// How deep an outline tree may nest.
const MAX_OUTLINE_DEPTH: usize = 32;

/// How many outline items one document may carry before the walk gives up.
const MAX_OUTLINE_ITEMS: usize = 10_000;

/// How deep a name tree may nest.
const MAX_NAME_TREE_DEPTH: usize = 32;

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

/// The parsed sources a graft reads from, keyed the way the plan refers to them.
///
/// Deliberately a plain container with no I/O: the caller parses each source
/// **once** and hands the contexts over, so a 300 MB file is read once for a
/// 400-page plan rather than once per page. Loading lives in
/// [`crate::pdf::save::load_sources`], which owns the store interaction.
///
/// Not named `SourceStore`: that type pins bytes and owns a cache directory.
/// This one owns parsed documents and nothing else.
#[derive(Debug, Default)]
pub struct SourceSet {
    contexts: BTreeMap<SourceKey, PdfCtx>,
}

impl SourceSet {
    /// An empty set.
    pub fn new() -> Self {
        Self {
            contexts: BTreeMap::new(),
        }
    }

    /// Adds a parsed source. A repeated key replaces the earlier context, which
    /// can only happen if a caller parsed the same file twice.
    pub fn insert(&mut self, key: SourceKey, context: PdfCtx) {
        let _previous = self.contexts.insert(key, context);
    }

    /// The parsed source for `key`.
    pub fn get(&self, key: &SourceKey) -> Option<&PdfCtx> {
        self.contexts.get(key)
    }

    /// True when `key` was supplied.
    pub fn contains(&self, key: &SourceKey) -> bool {
        self.contexts.contains_key(key)
    }

    /// How many sources were supplied.
    pub fn len(&self) -> usize {
        self.contexts.len()
    }

    /// True when nothing was supplied.
    pub fn is_empty(&self) -> bool {
        self.contexts.is_empty()
    }
}

/// What a graft produced.
pub struct GraftOutput {
    /// The new document. Its trailer `/Root` is the new catalog and its `/Info`,
    /// when the source had one, is a copy of the source's.
    pub doc: Document,
    /// Output page ids in plan order. Index 0 is output page 1.
    pub pages: Vec<ObjectId>,
}

// ---------------------------------------------------------------------------
// The graft
// ---------------------------------------------------------------------------

/// Builds the output document from `model`, reading pages out of `sources`.
///
/// `validate` runs first, so an invalid plan is refused before any object is
/// allocated — a caller that ignores its own `validate` still cannot graft a
/// plan with a page index that does not exist.
pub fn graft(model: &DocumentModel, sources: &SourceSet) -> CoreResult<GraftOutput> {
    model.validate()?;

    // Held in a local so the version string outlives the call whatever
    // `with_version` takes: a `&str` coerces, and an `Into<String>` copies.
    let version = version_for(model, sources);
    let mut doc = Document::with_version(version.as_str());

    // Reserved before any page exists: every page dictionary carries `/Parent`
    // pointing here, and an id that arrives late would mean rewriting them all.
    let pages_id = objects::reserve_id(&mut doc);

    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(model.pages.len());
    let mut first_copy: BTreeMap<(SourceKey, u32), ObjectId> = BTreeMap::new();

    for entry in &model.pages {
        let context = sources.get(&entry.source_key).ok_or_else(|| {
            CoreError::new(ErrorCode::SourceMissing)
                .with_message("A page in the plan refers to a source that was not loaded.")
                .with_detail(format!(
                    "uid={} key={}",
                    entry.uid.raw(),
                    entry.source_key.as_str()
                ))
        })?;

        let index = entry.source_index as usize;
        let source_page = context.page_id(index).ok_or_else(|| {
            CoreError::new(ErrorCode::PageIndexOutOfRange)
                .with_message(format!(
                    // `saturating_add`: this branch runs exactly when the index is
                    // out of range, and `u32::MAX` is reachable from a hand-edited
                    // session file. The plain `+ 1` would panic in a debug build
                    // inside the branch built to report the problem.
                    "A page asks for page {} of {}, which has {} page(s).",
                    entry.source_index.saturating_add(1),
                    entry.source_key.as_str(),
                    context.page_count()
                ))
                .with_detail(format!(
                    "uid={} source_index={} page_count={}",
                    entry.uid.raw(),
                    entry.source_index,
                    context.page_count()
                ))
        })?;

        // Resolved on the source, before the copy exists: once the page is out
        // of its `/Pages` chain there is nothing left to inherit through.
        let inherited = inherit::resolve(&context.doc, source_page);

        // One remap per entry. See the module note: this is the line that makes
        // a duplicate two documents rather than one object referenced twice.
        let mut remap: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();

        // The output page id is reserved **before** the page is copied, because
        // every annotation on the page carries `/P` pointing back at it. The id
        // has to exist before those references are copied; reserving afterwards
        // leaves `/P` pointing into the source document, and stripping it instead
        // is the defect this ordering removes.
        let page_id = objects::reserve_id(&mut doc);

        // Seeded before anything is copied, so a reference to the source page —
        // an annotation's `/P`, at any depth, including inside the target of a
        // popup — resolves to the new page rather than being deep-copied or
        // dropped. This is also what stops one annotation from dragging a copy of
        // the source page tree into the output.
        let _seeded = remap.insert(source_page, page_id);

        let mut page = copy_page_dictionary(
            &mut doc,
            &context.doc,
            source_page,
            page_id,
            &mut remap,
        )?;
        objects::set_ref(&mut page, KEY_PARENT, pages_id);
        materialise(
            &mut doc,
            &context.doc,
            &mut page,
            &inherited,
            &mut remap,
            fold_rotation(inherited.rotate, entry.rotation),
        )?;
        objects::set_object_at(&mut doc, page_id, objects::dict_object(page));

        let _existing = first_copy
            .entry((entry.source_key.clone(), entry.source_index))
            .or_insert(page_id);
        page_ids.push(page_id);
    }

    write_pages_node(&mut doc, pages_id, &page_ids);
    let catalog_id = write_catalog(&mut doc, model, sources, pages_id, &page_ids, &first_copy)?;
    objects::trailer_set(&mut doc, KEY_ROOT, objects::ref_of(catalog_id));

    Ok(GraftOutput {
        doc,
        pages: page_ids,
    })
}

/// Writes the single `/Pages` node every page hangs from.
fn write_pages_node(doc: &mut Document, pages_id: ObjectId, page_ids: &[ObjectId]) {
    let kids: Vec<Object> = page_ids.iter().map(|id| objects::ref_of(*id)).collect();
    let count = kids.len() as i64;

    let mut pages = Dictionary::new();
    objects::set_object(&mut pages, KEY_TYPE, objects::name_object("Pages"));
    objects::set_object(&mut pages, KEY_KIDS, objects::array_object(kids));
    objects::set_object(&mut pages, KEY_COUNT, objects::integer_object(count));
    objects::set_object_at(doc, pages_id, objects::dict_object(pages));
}

/// Writes the catalog and carries the document-level structures onto it.
fn write_catalog(
    doc: &mut Document,
    model: &DocumentModel,
    sources: &SourceSet,
    pages_id: ObjectId,
    page_ids: &[ObjectId],
    first_copy: &BTreeMap<(SourceKey, u32), ObjectId>,
) -> CoreResult<ObjectId> {
    let mut catalog = Dictionary::new();
    objects::set_object(&mut catalog, KEY_TYPE, objects::name_object("Catalog"));
    objects::set_ref(&mut catalog, KEY_PAGES, pages_id);

    if let Some((key, context)) = first_source(model, sources) {
        let index = PageIndex::build(&key, context, first_copy);
        let source_catalog = objects::trailer_get(&context.doc, KEY_ROOT)
            .and_then(|root| objects::dict_of(&context.doc, root));

        if let Some(source_catalog) = source_catalog {
            // `/OCProperties` is carried as one copied graph. An OCG is named,
            // not page-bound, so it needs no page remap; dropping it would turn
            // every `/OC /Name BDC` in the copied content into marked content
            // with no layer behind it.
            if let Some(properties) = objects::dict_get(source_catalog, KEY_OC_PROPERTIES) {
                let mut remap = BTreeMap::new();
                let copied = copy_object(doc, &context.doc, properties, &mut remap, 0)?;
                objects::set_object(&mut catalog, KEY_OC_PROPERTIES, copied);
            }

            // `/Names` first: the `/Dests` tree it rebuilds is what an outline
            // item's named `/Dest` resolves against.
            let (names, destinations) = copy_names(doc, &context.doc, source_catalog, &index)?;
            if let Some(names) = names {
                objects::set_object(&mut catalog, KEY_NAMES, names);
            }

            if let Some(outlines) =
                copy_outlines(doc, &context.doc, source_catalog, &index, &destinations)?
            {
                objects::set_ref(&mut catalog, KEY_OUTLINES, outlines);
            }

            // `/PageLabels` is a number tree keyed by *output* page index, so it
            // may only be carried when the plan's indices are the source's own.
            //
            // `is_identity_for` is already a complete answer to that: it requires
            // the whole plan to be this source's pages in order, which forces this
            // source's page 0 to be output page 0 as well. **The offset test below
            // is therefore redundant today.** It is kept as belt-and-braces, not
            // as a fix: there is no live defect here. The `/PageLabels` shift was
            // raised in review, not by the audit — `native/docs/QA-REPORT.md` §4
            // clears this predicate by name — and that report's QA-06 is a
            // different finding, invariant I8's containment clause, which remains
            // open.
            //
            // It is worth its two lines because of where the guarantee lives
            // otherwise. `is_identity_for` earns it through a length check three
            // functions away, in a predicate whose name is about page *order*; a
            // later change that relaxes that predicate — to allow a trailing
            // partial source, say — would silently break the labels and would not
            // touch this block. Stating the offset here means such a change fails
            // in the function that actually depends on it.
            let starts_at_zero = match page_ids.first() {
                Some(first_output) => first_copy.get(&(key.clone(), 0)) == Some(first_output),
                None => false,
            };
            if starts_at_zero && is_identity_for(model, &key, context.page_count()) {
                if let Some(labels) = objects::dict_get(source_catalog, KEY_PAGE_LABELS) {
                    let copied = copy_object(doc, &context.doc, labels, &mut BTreeMap::new(), 0)?;
                    objects::set_object(&mut catalog, KEY_PAGE_LABELS, copied);
                }
            }
        }

        // `/Info` lives on the trailer, not the catalog, and is copied whether or
        // not the source had a readable catalog. Without it the source's
        // `/Producer` would be lost, and "never write Producer" would have
        // nothing left to preserve.
        if let Some(info) = objects::trailer_get(&context.doc, KEY_INFO) {
            let copied = copy_object(doc, &context.doc, info, &mut BTreeMap::new(), 0)?;
            objects::trailer_set(doc, KEY_INFO, copied);
        }
    }

    Ok(objects::add_object(doc, objects::dict_object(catalog)))
}

/// The first source **in plan order** that was actually supplied.
///
/// Plan order, not open order. `model.sources` is append-only for the session's
/// life (`ops` never removes a source, so an older undo snapshot can still be
/// rebuilt), which means it is *not* the order the user arranged. Deleting every
/// page that came from the first-opened file and saving would otherwise copy
/// `/Info` — and with it `/Title` and the preserved `/Producer` — out of a
/// document that contributes no pages to the output. `/Outlines`, `/Names` and
/// `/PageLabels` are all carried from the first source in the plan; `/Info` is
/// the same question and gets the same answer.
///
/// The `model.sources` fallback exists only for an empty plan, which `validate`
/// refuses before a graft runs. It is here so this function cannot be the thing
/// that panics or returns `None` for a caller that skipped validation.
fn first_source<'a>(
    model: &'a DocumentModel,
    sources: &'a SourceSet,
) -> Option<(SourceKey, &'a PdfCtx)> {
    for entry in &model.pages {
        if let Some(context) = sources.get(&entry.source_key) {
            return Some((entry.source_key.clone(), context));
        }
    }
    for source in &model.sources {
        if let Some(context) = sources.get(&source.key) {
            return Some((source.key.clone(), context));
        }
    }
    None
}

/// The header version to write: the highest any source declared.
///
/// Highest rather than first because a 1.7 page grafted into a 1.4 header would
/// lose whatever the 1.7 features need, and a reader that honours the header
/// would be within its rights to reject the file.
fn version_for(model: &DocumentModel, sources: &SourceSet) -> String {
    let mut best = crate::pdf::PdfVersion::UNKNOWN;
    for source in &model.sources {
        if let Some(context) = sources.get(&source.key) {
            if context.version > best {
                best = context.version;
            }
        }
    }
    if best.is_known() {
        best.to_string()
    } else {
        DEFAULT_VERSION.to_string()
    }
}

// ---------------------------------------------------------------------------
// Rotation
// ---------------------------------------------------------------------------

/// The `/Rotate` written for a page: the source's own rotation plus the plan's.
///
/// The sum is handed to [`Rotation::from_degrees`], which is the crate's single
/// normaliser. This function used to floor the sum itself, in a second
/// implementation that disagreed with `geom` on every positive non-multiple of
/// 90: `45` floored to `0` here and normalised to `270` there, so a page could
/// display one way and be written another. Adding the two rotations is all this
/// function does now; interpreting the sum is `geom`'s job, and its three
/// flooring cases are tested there.
fn fold_rotation(source_rotate: i32, plan_rotation: Rotation) -> Rotation {
    let total = source_rotate.saturating_add(plan_rotation.degrees() as i32);
    Rotation::from_degrees(total)
}

// ---------------------------------------------------------------------------
// Copying a page
// ---------------------------------------------------------------------------

/// Deep-copies a page dictionary into `doc`, except `/Parent` and `/Annots`.
///
/// `source_page` is the page's id in the source and `output_page` its reserved id
/// in the output. Both are needed: the first identifies the page in error detail
/// and is how a link that names this page is recognised, the second is what `/P`
/// and that link have to be rewritten to.
///
/// `/Parent` here is the page tree's back-reference, not an annotation's: the copy
/// gets its own, pointing at the output `/Pages` node. `/Annots` is not copied
/// object-by-object but handed to [`copy_annots`], which reserves every annotation
/// id before it copies anything, so the annotations on the page can point at each
/// other.
fn copy_page_dictionary(
    doc: &mut Document,
    source: &Document,
    source_page: ObjectId,
    output_page: ObjectId,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
) -> CoreResult<Dictionary> {
    let source_dict = objects::dictionary_of(source, source_page).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("A page in the plan is not a dictionary, so it cannot be copied.")
            .with_detail(format!("page={source_page:?}"))
    })?;

    let mut out = Dictionary::new();
    for (key, value) in objects::dict_entries(source_dict) {
        // `/Parent` is the page tree's back-reference. The copy gets its own,
        // pointing at the output `/Pages` node.
        if key == KEY_PARENT {
            continue;
        }
        if key == KEY_ANNOTS {
            // Every failure below refuses the save rather than dropping an
            // annotation. See `copy_annots` for why nothing is skipped.
            let annots = copy_annots(doc, source, value, remap, source_page, output_page)?;
            objects::set_object(&mut out, KEY_ANNOTS, annots);
            continue;
        }
        let copied = copy_object(doc, source, value, remap, 0)?;
        objects::set_object(&mut out, key, copied);
    }
    Ok(out)
}

/// Copies an `/Annots` value, remapping each annotation's back-references.
///
/// **Nothing is dropped.** A malformed `/Annots` refuses the save with
/// [`ErrorCode::Damaged`] rather than omitting the key, skipping the entry or
/// copying it through as it stands: a silently deleted signature is undetectable
/// by the user until the moment they need it, whereas a refused save that names
/// the page is a bug report. The three malformed shapes are a `/Annots` value
/// that does not resolve, one that is not an array, and an array element that is
/// neither a reference nor a dictionary.
///
/// **Every annotation id is reserved before any dictionary is copied.** That is
/// what lets two annotations point at each other: a popup carries `/Parent` to the
/// comment it belongs to and the comment carries `/Popup` back, and a reply carries
/// `/IRT` to the comment it answers. Copying depth-first would reach the popup while
/// the comment has no output id yet, so the link would have to be either dropped or
/// turned into a second copy of the annotation. With the reservation in place each
/// link is a lookup that always succeeds, and the pair survives the save still
/// pointing at each other.
///
/// An id that appears twice in the array keeps the one reservation and is copied
/// once. A repeated entry is untidy, not damaged, and refusing the save over it
/// would fail a document every other reader opens.
///
/// Adoption and filtering of `libellus:`-prefixed annotations is **not** done
/// here: that is the import step, and doing it during a plain save would make the
/// round-trip untestable. This function only moves what is already there.
fn copy_annots(
    doc: &mut Document,
    source: &Document,
    value: &Object,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    source_page: ObjectId,
    output_page: ObjectId,
) -> CoreResult<Object> {
    let resolved = objects::resolve(source, value)
        .ok_or_else(|| malformed_annots(source_page, "the /Annots value does not resolve"))?;

    let items = match resolved {
        Object::Array(items) => items,
        _ => {
            return Err(malformed_annots(
                source_page,
                "the /Annots value is not an array",
            ))
        }
    };

    // Pass one: an output id for every annotation on this page, before any of them
    // is read. This cannot wait until the entry is reached — see the doc comment.
    // An id already in `remap` keeps its mapping: a second reservation would leave
    // the links written in pass two pointing at an object nothing ever fills.
    for item in items {
        if let Object::Reference(id) = item {
            if !remap.contains_key(id) {
                let new_id = objects::reserve_id(doc);
                let _previous = remap.insert(*id, new_id);
            }
        }
    }

    // Pass two: copy each annotation into the id reserved for it. A reference that
    // appears twice is copied once and listed twice.
    let mut out: Vec<Object> = Vec::with_capacity(items.len());
    let mut copied: BTreeSet<ObjectId> = BTreeSet::new();
    for item in items {
        if let Object::Reference(id) = item {
            if !copied.insert(*id) {
                if let Some(new_id) = remap.get(id) {
                    out.push(objects::ref_of(*new_id));
                    continue;
                }
            }
        }
        out.push(copy_annotation(
            doc,
            source,
            item,
            remap,
            source_page,
            output_page,
        )?);
    }
    Ok(objects::array_object(out))
}

/// Copies one annotation into the id reserved for it.
///
/// A reference entry is written at its reserved id with [`objects::set_object_at`],
/// not through [`objects::add_object`]: the reservation is what the other
/// annotations on the page are already pointing at, so the object has to appear
/// under that id. Anything that is not a resolvable dictionary refuses the save;
/// see [`copy_annots`] for why nothing is skipped.
fn copy_annotation(
    doc: &mut Document,
    source: &Document,
    item: &Object,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    source_page: ObjectId,
    output_page: ObjectId,
) -> CoreResult<Object> {
    match item {
        Object::Reference(id) => {
            let new_id = *remap.get(id).ok_or_else(|| {
                malformed_annots(
                    source_page,
                    &format!("/Annots entry {id:?} has no reserved output id"),
                )
            })?;
            let dict = objects::dictionary_of(source, *id).ok_or_else(|| {
                malformed_annots(
                    source_page,
                    &format!("/Annots entry {id:?} is not a dictionary"),
                )
            })?;
            let copied =
                copy_annotation_dictionary(doc, source, dict, remap, source_page, output_page)?;
            objects::set_object_at(doc, new_id, objects::dict_object(copied));
            Ok(objects::ref_of(new_id))
        }
        Object::Dictionary(dict) => Ok(objects::dict_object(copy_annotation_dictionary(
            doc,
            source,
            dict,
            remap,
            source_page,
            output_page,
        )?)),
        _ => Err(malformed_annots(
            source_page,
            "/Annots entry is neither a reference nor a dictionary",
        )),
    }
}

/// Copies one annotation dictionary, keeping `/P` and rewriting the keys that name
/// another annotation.
///
/// Three keys look alike and are not:
///
/// - **`/P` names the page the annotation belongs to and is kept**, written as the
///   new page's id. The source reference is deliberately *not* re-resolved through
///   `remap`: an annotation found in this page's `/Annots` belongs to this page, so
///   a source `/P` naming some other page is malformed and is corrected rather than
///   followed — following it would deep-copy that page into the output. The key is
///   written only when the source had it, because adding `/P` to an annotation
///   that never carried one would change a document the save is meant to leave
///   alone.
/// - **`/Parent`, `/Popup` and `/IRT` name another *annotation*.** They go through
///   [`remap_annotation_link`], which keeps the link when the target is an
///   annotation of this page, corrects it when the target is the page itself, and
///   drops it otherwise.
fn copy_annotation_dictionary(
    doc: &mut Document,
    source: &Document,
    dict: &Dictionary,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    source_page: ObjectId,
    output_page: ObjectId,
) -> CoreResult<Dictionary> {
    let mut out = Dictionary::new();
    for (key, value) in objects::dict_entries(dict) {
        if key == KEY_P {
            objects::set_ref(&mut out, KEY_P, output_page);
            continue;
        }
        if key == KEY_PARENT || key == KEY_POPUP || key == KEY_IRT {
            if let Some(link) = remap_annotation_link(value, remap, source_page, output_page) {
                objects::set_object(&mut out, key, link);
            }
            continue;
        }
        let copied = copy_object(doc, source, value, remap, 0)?;
        objects::set_object(&mut out, key, copied);
    }
    Ok(out)
}

/// Rewrites a key that names another annotation, or decides there is nothing to
/// point at.
///
/// Three outcomes:
///
/// 1. **The target is an annotation of this page.** Its id was reserved before any
///    dictionary was copied, so `remap` already holds the output id and the link
///    becomes a reference to the output annotation. This is the case that keeps a
///    popup and its parent — or a reply and the comment it answers — together.
/// 2. **The target is this page.** A malformed `/Parent` or `/Popup` naming a page
///    is rewritten to the output page, the same correction `/P` gets. The `remap`
///    seed already covers it, because the graft inserts `source_page → page_id`
///    before the page is copied, so this arm is belt-and-braces rather than the
///    mechanism; it is written out because the rule is "this page is a legitimate
///    target", not "the seed happens to contain it".
/// 3. **Anything else is dropped.** A link to an annotation on another page is not
///    followed: that annotation is not in this page's `/Annots`, so copying it
///    would drag a second, unreferenced copy of it into the output — a duplicate
///    reply or a duplicate widget — while the page it belongs to copies its own.
///    A value that is not a reference at all (an inline dictionary, or `null`) has
///    no id to rewrite and is dropped for the same reason.
fn remap_annotation_link(
    value: &Object,
    remap: &BTreeMap<ObjectId, ObjectId>,
    source_page: ObjectId,
    output_page: ObjectId,
) -> Option<Object> {
    match value {
        Object::Reference(id) if *id == source_page => Some(objects::ref_of(output_page)),
        Object::Reference(id) => remap.get(id).map(|mapped| objects::ref_of(*mapped)),
        _ => None,
    }
}

/// The one error a malformed `/Annots` produces.
///
/// `detail` names the page and the offending object, because that is what turns a
/// refusal into a report someone can act on. The message carries no object id: a
/// user cannot do anything with one, and the sentence they see should say what
/// happened rather than where the parser stopped.
fn malformed_annots(source_page: ObjectId, what: &str) -> CoreError {
    CoreError::new(ErrorCode::Damaged)
        .with_message(
            "A page carries an annotation that could not be read, so the document was not written.",
        )
        .with_detail(format!("page={source_page:?} {what}"))
}

/// Writes the resolved inherited attributes and the folded rotation onto a copy.
///
/// Two rules, and they differ deliberately:
///
/// - **An inherited attribute the page already declares is left alone.** It was
///   copied from the source page itself, which is nearer than any ancestor and
///   already the resolved value. This applies to `/Resources`, `/MediaBox`,
///   `/CropBox` and `/UserUnit`.
/// - **`/Rotate` is overwritten unconditionally**, including when the copy
///   already carries one. [`copy_page_dictionary`] copies the source page's own
///   `/Rotate`, so an "insert only when absent" rule would let a page-declared
///   rotation win and silently drop the plan's: the user rotates a page, saves,
///   and the rotation is gone. The folded value is the truth about this page, and
///   writing it always is what makes the output independent of whether the source
///   happened to declare the key.
fn materialise(
    doc: &mut Document,
    source: &Document,
    page: &mut Dictionary,
    inherited: &Inherited,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    written_rotation: Rotation,
) -> CoreResult<()> {
    if objects::dict_get(page, KEY_RESOURCES).is_none() {
        if let Some(resources) = &inherited.resources {
            // The inherited value is the *source's* object, possibly a reference
            // into the source document. It has to be copied through this entry's
            // remap or the output would point into a document that is about to be
            // dropped.
            let copied = copy_object(doc, source, resources, remap, 0)?;
            objects::set_object(page, KEY_RESOURCES, copied);
        }
    }

    if objects::dict_get(page, KEY_MEDIA_BOX).is_none() {
        if let Some(rect) = inherited.media_box {
            objects::set_object(
                page,
                KEY_MEDIA_BOX,
                objects::array_object(objects::array_from_rect(rect)),
            );
        }
    }

    // `/CropBox` is written only when an ancestor declared one. It is not
    // defaulted to `/MediaBox` here: the difference between "no crop" and
    // "cropped to the whole page" is one the crop tool needs, and defaulting it
    // in the writer would erase it.
    if objects::dict_get(page, KEY_CROP_BOX).is_none() {
        if let Some(rect) = inherited.crop_box {
            objects::set_object(
                page,
                KEY_CROP_BOX,
                objects::array_object(objects::array_from_rect(rect)),
            );
        }
    }

    // `/UserUnit 1` is the default; writing it would add a key the source did not
    // have for a value that changes nothing.
    if objects::dict_get(page, KEY_USER_UNIT).is_none()
        && (inherited.user_unit - 1.0).abs() > f64::EPSILON
    {
        objects::set_object(
            page,
            KEY_USER_UNIT,
            objects::real_object(inherited.user_unit),
        );
    }

    // `/Rotate` is written unconditionally, including `0`. The page is a fresh
    // dictionary built here, so the folded value is the truth about it, and
    // leaving a reader to apply a default is the kind of implicit rule that
    // produced the double-rotation defect in the first place.
    objects::set_object(
        page,
        KEY_ROTATE,
        objects::integer_object(written_rotation.as_i64()),
    );

    Ok(())
}

// ---------------------------------------------------------------------------
// The object copier
// ---------------------------------------------------------------------------

/// Copies `object` into `doc`, giving every object it reaches a new id — except a
/// page, which is never copied (see the reference arm).
///
/// References are resolved through `remap`, which is seeded **before** the
/// recursion so a cycle (`page → /Annots → /P → page`, or an outline's
/// `/Parent` chain) terminates on the second visit instead of looping.
fn copy_object(
    doc: &mut Document,
    source: &Document,
    object: &Object,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    depth: usize,
) -> CoreResult<Object> {
    if depth > MAX_COPY_DEPTH {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("The source nests objects more deeply than Libellus will copy.")
            .with_detail(format!("depth={depth} limit={MAX_COPY_DEPTH}")));
    }

    match object {
        Object::Reference(id) => {
            if let Some(mapped) = remap.get(id) {
                return Ok(objects::ref_of(*mapped));
            }

            let target = objects::object_at(source, *id).ok_or_else(|| {
                CoreError::new(ErrorCode::Damaged)
                    .with_message("The source refers to an object it does not contain.")
                    .with_detail(format!("missing={id:?}"))
            })?;

            // **A page is never deep-copied.** Reaching one through a reference
            // means the reference is a *destination* — an annotation's `/Dest`, or
            // a `/GoTo` action's `/D` — and copying it would pull in that page's
            // dictionary, its `/Parent` `/Pages` node and, through that node's
            // `/Kids`, every sibling page with its content streams. One
            // table-of-contents link would add the whole document to the output.
            // The page references the graft does want are seeded into `remap`
            // before the copy (`/P`, and the page being copied), so a page reached
            // here is one nothing asked for.
            //
            // `native/docs/QA-REPORT.md` QA-31 records the defect and the fix:
            // rewriting the destination through a page index, the way
            // `outline_destination` already does. Until it lands, a destination
            // that names a page resolves to null — which a reader ignores — rather
            // than to a second copy of the document.
            if is_page(target) {
                return Ok(Object::Null);
            }

            let new_id = objects::reserve_id(doc);
            let _previous = remap.insert(*id, new_id);
            let copied = copy_object(doc, source, target, remap, depth + 1)?;
            objects::set_object_at(doc, new_id, copied);
            Ok(objects::ref_of(new_id))
        }
        Object::Dictionary(dict) => Ok(objects::dict_object(copy_dictionary(
            doc,
            source,
            dict,
            remap,
            depth + 1,
        )?)),
        Object::Array(items) => {
            let mut out: Vec<Object> = Vec::with_capacity(items.len());
            for item in items {
                out.push(copy_object(doc, source, item, remap, depth + 1)?);
            }
            Ok(objects::array_object(out))
        }
        Object::Stream(stream) => {
            let dict = copy_dictionary(doc, source, &stream.dict, remap, depth + 1)?;
            // The bytes are copied, never interpreted. Decompressing and
            // recompressing a content stream here would be a second, unreviewed
            // implementation of the filter chain.
            Ok(Object::Stream(objects::make_stream(
                dict,
                stream.content.clone(),
            )))
        }
        other => Ok(other.clone()),
    }
}

/// True when `object` is a page dictionary.
///
/// `/Type /Page` is the test, and it is deliberately the only one: a page that
/// omits `/Type` is malformed, and the pages that actually reach here are the
/// targets of destinations, which are pages a producer has already had to make
/// addressable. The asymmetry is intentional — a false positive costs a
/// destination that resolves to null, which is exactly what the guard would have
/// produced anyway, while a false negative costs the duplicated page tree the
/// guard exists to prevent.
fn is_page(object: &Object) -> bool {
    match object {
        Object::Dictionary(dict) => objects::get_name(dict, KEY_TYPE) == Some("Page"),
        _ => false,
    }
}

fn copy_dictionary(
    doc: &mut Document,
    source: &Document,
    dict: &Dictionary,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    depth: usize,
) -> CoreResult<Dictionary> {
    let mut out = Dictionary::new();
    for (key, value) in objects::dict_entries(dict) {
        let copied = copy_object(doc, source, value, remap, depth)?;
        objects::set_object(&mut out, key, copied);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Named destinations
// ---------------------------------------------------------------------------

/// A destination that resolved to a page still in the plan.
#[derive(Debug, Clone)]
struct Destination {
    /// The output page id.
    page: ObjectId,
    /// Everything after the page reference: `/Fit`, or `/XYZ left top zoom`.
    rest: Vec<Object>,
}

/// Maps a source page id onto the output page id of the first entry that used it.
#[derive(Debug)]
struct PageIndex {
    by_id: BTreeMap<ObjectId, u32>,
    new_page: BTreeMap<u32, ObjectId>,
}

impl PageIndex {
    fn build(
        key: &SourceKey,
        context: &PdfCtx,
        first_copy: &BTreeMap<(SourceKey, u32), ObjectId>,
    ) -> Self {
        let mut by_id: BTreeMap<ObjectId, u32> = BTreeMap::new();
        for (position, id) in context.pages.iter().enumerate() {
            if let Ok(index) = u32::try_from(position) {
                by_id.insert(*id, index);
            }
        }

        let mut new_page: BTreeMap<u32, ObjectId> = BTreeMap::new();
        for ((entry_key, index), page_id) in first_copy {
            if entry_key == key {
                new_page.insert(*index, *page_id);
            }
        }

        Self { by_id, new_page }
    }

    /// The output page for a source page, or `None` when that page is not in the
    /// plan.
    fn resolve_page(&self, source_page: ObjectId) -> Option<ObjectId> {
        let index = self.by_id.get(&source_page)?;
        self.new_page.get(index).copied()
    }
}

/// Copies the `/Names` dictionary, rebuilding `/Dests` through the page map.
///
/// Returns the new `/Names` value and the surviving named destinations, which the
/// outline walk needs in order to resolve a `/Dest (name)`.
///
/// **The rule for every `/Names` subtree**, because "carry what looks harmless"
/// is how a reorder ends up writing a reference into a document that is about to
/// be dropped. A name tree's values are opaque until you look at them, so each
/// key is decided once, here:
///
/// | Key | Treatment | Why |
/// |---|---|---|
/// | `/Dests` | **remapped** | every value is a page destination; the page ids change, so an entry whose page is not in the plan is dropped rather than repointed |
/// | `/URLS` | carried whole | every value is a `/URI` action — a string and a flag, no page reference to go stale |
/// | `/IDS` | carried whole | values are byte strings identifying the file for a web bug or a submission; nothing in them names a page |
/// | `/Renditions` | carried whole | media rendition dictionaries describe alternate presentations of the *document*; they carry no page reference |
/// | `/AlternatePresentations` | carried whole | presentation lists, same reasoning as `/Renditions` |
/// | `/EmbeddedFiles` | carried whole | the attachments are the user's data, and a reorder is not a reason to drop them |
/// | `/Templates` | **dropped** | a template dictionary names the page it belongs to in `/P`. Remapping it is not possible here — the template's whole meaning is a named rectangle *on a page* — and copying it blind would leave `/P` pointing into a document the output no longer contains |
/// | `/Pages` | **dropped** | the deprecated page name tree maps names to page objects by id; none of those ids exist in the output |
/// | `/JavaScript` | **not carried** | a page reorder must not be the step that starts executing another document's scripts |
///
/// The three dropped keys are not an oversight and not a gap to close later:
/// carrying them would put a reference to a page outside the output into a file
/// the user is about to trust.
///
/// The **catalog-level `/Dests` dictionary** is the same argument one level up: a
/// pre-1.2 file stores named destinations there as a plain dictionary rather than
/// as a `/Names /Dests` subtree, and this function never reads it, so a name kept
/// in that form is lost and a link referring to it no longer jumps. It is not
/// carried blind because its values are page references in the *source* document,
/// and an id that names nothing in the output is worse than a link that does not
/// jump — the same reason `/Templates` and `/Pages` above are dropped. Closing it
/// means running [`resolve_destination`] over that dictionary, which is a change
/// to this function rather than to the rule.
fn copy_names(
    doc: &mut Document,
    source: &Document,
    source_catalog: &Dictionary,
    index: &PageIndex,
) -> CoreResult<(Option<Object>, BTreeMap<Vec<u8>, Destination>)> {
    let mut destinations: BTreeMap<Vec<u8>, Destination> = BTreeMap::new();
    let names_value = match objects::dict_get(source_catalog, KEY_NAMES) {
        Some(value) => value,
        None => return Ok((None, destinations)),
    };

    let source_names = match objects::dict_of(source, names_value) {
        Some(dict) => dict,
        None => return Ok((None, destinations)),
    };

    let mut out = Dictionary::new();
    let mut wrote_anything = false;

    if let Some(dests) = objects::dict_get(source_names, KEY_DESTS) {
        if let Some(dests_dict) = objects::dict_of(source, dests) {
            let mut pairs: Vec<(Vec<u8>, Object)> = Vec::new();
            flatten_name_tree(source, dests_dict, &mut pairs, 0);

            let mut names_array: Vec<Object> = Vec::new();
            for (name, value) in pairs {
                // `destinations` is passed as the named table as well, so a name
                // that points at another name resolves through the entries
                // already rebuilt. The borrow ends before the insert below.
                let destination = resolve_destination(doc, source, &value, index, &destinations)?;
                let destination = match destination {
                    Some(destination) => destination,
                    // The page this name pointed at is not in the output. The
                    // name goes with it rather than pointing at a stranger.
                    None => continue,
                };
                names_array.push(objects::string_object(name.clone()));
                names_array.push(destination_object(&destination));
                let _previous = destinations.insert(name, destination);
            }

            if !names_array.is_empty() {
                let mut dests_out = Dictionary::new();
                objects::set_object(&mut dests_out, KEY_NAMES, objects::array_object(names_array));
                objects::set_object(&mut out, KEY_DESTS, objects::dict_object(dests_out));
                wrote_anything = true;
            }
        }
    }

    // The subtrees whose values name no page, so a reorder cannot invalidate
    // them. Listed together rather than copied one key at a time so that adding
    // a sixth is a one-line change and the decision stays visible; the table in
    // this function's doc comment is the argument for each entry.
    for key in [
        KEY_URLS,
        KEY_IDS,
        KEY_RENDITIONS,
        KEY_ALTERNATE_PRESENTATIONS,
    ] {
        if let Some(value) = objects::dict_get(source_names, key) {
            let copied = copy_object(doc, source, value, &mut BTreeMap::new(), 0)?;
            objects::set_object(&mut out, key, copied);
            wrote_anything = true;
        }
    }

    // `/EmbeddedFiles` is data the user's document carries, so it is copied
    // whole. Kept out of the loop above only because it is the one carried
    // subtree a reader is most likely to ask about, and it deserves its own
    // sentence: an attachment is not decoration, it is a file somebody put
    // inside this one.
    if let Some(embedded) = objects::dict_get(source_names, KEY_EMBEDDED_FILES) {
        let copied = copy_object(doc, source, embedded, &mut BTreeMap::new(), 0)?;
        objects::set_object(&mut out, KEY_EMBEDDED_FILES, copied);
        wrote_anything = true;
    }

    // Dropped on purpose, and named here so a reader does not have to infer the
    // omission from the absence of a branch: `/Templates` and `/Pages` both
    // resolve to page objects by id, and `/JavaScript` is refused on principle.
    // See the table in this function's doc comment.

    if !wrote_anything {
        return Ok((None, destinations));
    }
    Ok((Some(objects::dict_object(out)), destinations))
}

/// Flattens a name tree into its `(name, value)` pairs.
///
/// Both shapes appear in real files: a flat `/Names` array and a `/Kids` tree.
/// A tree deeper than [`MAX_NAME_TREE_DEPTH`] is truncated rather than followed,
/// because the walk is reading a file somebody else wrote.
fn flatten_name_tree(
    source: &Document,
    node: &Dictionary,
    out: &mut Vec<(Vec<u8>, Object)>,
    depth: usize,
) {
    if depth > MAX_NAME_TREE_DEPTH {
        return;
    }

    if let Some(array) = objects::get_array(node, KEY_NAMES) {
        let mut index = 0usize;
        while index + 1 < array.len() {
            if let (Some(name), Some(value)) = (array.get(index), array.get(index + 1)) {
                if let Some(bytes) = objects::string_bytes(name) {
                    out.push((bytes.to_vec(), value.clone()));
                }
            }
            index += 2;
        }
    }

    if let Some(kids) = objects::get_array(node, KEY_KIDS) {
        for kid in kids {
            if let Some(kid_dict) = objects::dict_of(source, kid) {
                flatten_name_tree(source, kid_dict, out, depth + 1);
            }
        }
    }
}

/// The array form of a resolved destination.
fn destination_object(destination: &Destination) -> Object {
    let mut items: Vec<Object> = Vec::with_capacity(destination.rest.len() + 1);
    items.push(objects::ref_of(destination.page));
    for extra in &destination.rest {
        items.push(extra.clone());
    }
    objects::array_object(items)
}

/// Resolves a `/Dest` or `/D` value to a page that is in the output.
///
/// `None` means the value is not a page destination this build can rewrite, which
/// the caller has to distinguish from "a destination that pointed at a page that
/// is gone": the first is a `/URI` action and must be kept, the second must be
/// dropped.
fn resolve_destination(
    doc: &mut Document,
    source: &Document,
    value: &Object,
    index: &PageIndex,
    named: &BTreeMap<Vec<u8>, Destination>,
) -> CoreResult<Option<Destination>> {
    let resolved = match objects::resolve(source, value) {
        Some(resolved) => resolved,
        None => return Ok(None),
    };

    match resolved {
        Object::Array(items) => {
            let first = match items.first() {
                Some(first) => first,
                None => return Ok(None),
            };
            // A destination may name the page by object id or, in files from
            // before 1.2, by 1-based page number. Only the id form can be
            // remapped with confidence, and a wrong bookmark is worse than none.
            let page = match first {
                Object::Reference(id) => index.resolve_page(*id),
                _ => None,
            };
            let page = match page {
                Some(page) => page,
                None => return Ok(None),
            };

            let mut rest: Vec<Object> = Vec::with_capacity(items.len().saturating_sub(1));
            for extra in items.iter().skip(1) {
                rest.push(copy_object(doc, source, extra, &mut BTreeMap::new(), 0)?);
            }
            Ok(Some(Destination { page, rest }))
        }
        Object::Name(name) => Ok(named.get(name.as_slice()).cloned()),
        Object::String(bytes, _format) => Ok(named.get(bytes.as_slice()).cloned()),
        _ => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Outlines
// ---------------------------------------------------------------------------

/// What an outline item's destination turned out to be.
enum DestOutcome {
    /// A page in the output; the item is rewritten to point at it.
    Page(Destination),
    /// No page destination to rewrite — a `/URI` action, or an item that only
    /// groups children. The item is kept as it stands.
    Keep,
    /// The item pointed at a page that is not in the output. The item and its
    /// subtree are dropped.
    Drop,
}

/// Copies the outline tree, dropping items whose destination page is gone.
fn copy_outlines(
    doc: &mut Document,
    source: &Document,
    source_catalog: &Dictionary,
    index: &PageIndex,
    named: &BTreeMap<Vec<u8>, Destination>,
) -> CoreResult<Option<ObjectId>> {
    let outlines_value = match objects::dict_get(source_catalog, KEY_OUTLINES) {
        Some(value) => value,
        None => return Ok(None),
    };
    let outlines_dict = match objects::dict_of(source, outlines_value) {
        Some(dict) => dict,
        None => return Ok(None),
    };
    let first = match objects::dict_get(outlines_dict, KEY_FIRST) {
        Some(first) => first.clone(),
        // An `/Outlines` node with no `/First` is an empty tree; carrying it
        // would add a key that says nothing.
        None => return Ok(None),
    };

    // Reserved before the walk: every top-level item carries `/Parent` pointing
    // at this node.
    let root_id = objects::reserve_id(doc);
    let (new_first, new_last, count) =
        copy_outline_children(doc, source, Some(root_id), Some(&first), index, named, 0)?;

    if count == 0 {
        // Every item was dropped. The reserved slot stays an unreferenced null,
        // which the prune pass removes and no reader follows.
        return Ok(None);
    }

    let mut root = Dictionary::new();
    objects::set_object(&mut root, KEY_TYPE, objects::name_object("Outlines"));
    if let Some(first) = new_first {
        objects::set_ref(&mut root, KEY_FIRST, first);
    }
    if let Some(last) = new_last {
        objects::set_ref(&mut root, KEY_LAST, last);
    }
    objects::set_object(&mut root, KEY_COUNT, objects::integer_object(count as i64));
    objects::set_object_at(doc, root_id, objects::dict_object(root));

    Ok(Some(root_id))
}

/// Copies one sibling list and the subtree under each item.
///
/// Returns `(first, last, descendants)` for the new list. The `/Next` and `/Prev`
/// links are rebuilt rather than copied, because a copied link would point into
/// the source document.
fn copy_outline_children(
    doc: &mut Document,
    source: &Document,
    new_parent: Option<ObjectId>,
    source_first: Option<&Object>,
    index: &PageIndex,
    named: &BTreeMap<Vec<u8>, Destination>,
    depth: usize,
) -> CoreResult<(Option<ObjectId>, Option<ObjectId>, usize)> {
    if depth > MAX_OUTLINE_DEPTH {
        return Ok((None, None, 0));
    }

    let mut first_new: Option<ObjectId> = None;
    let mut last_new: Option<ObjectId> = None;
    let mut previous_new: Option<ObjectId> = None;
    let mut total = 0usize;

    let mut cursor: Option<Object> = source_first.cloned();
    let mut visited: BTreeSet<ObjectId> = BTreeSet::new();
    let mut walked = 0usize;

    while let Some(item) = cursor {
        walked += 1;
        if walked > MAX_OUTLINE_ITEMS {
            break;
        }

        let item_id = match objects::object_id(&item) {
            Some(id) => id,
            // An outline item is always an indirect object; an inline one has no
            // siblings to walk.
            None => break,
        };
        if !visited.insert(item_id) {
            // A `/Next` loop. Stop rather than walk it forever.
            break;
        }

        let item_dict = match objects::dictionary_of(source, item_id) {
            Some(dict) => dict,
            None => break,
        };

        // Read the next sibling before anything can drop this one.
        cursor = objects::dict_get(item_dict, KEY_NEXT).cloned();

        let outcome = outline_destination(doc, source, item_dict, index, named)?;
        let destination = match outcome {
            DestOutcome::Drop => continue,
            DestOutcome::Keep => None,
            DestOutcome::Page(destination) => Some(destination),
        };

        let mut new_item = Dictionary::new();

        if let Some(title) = objects::dict_get(item_dict, KEY_TITLE) {
            let copied = copy_object(doc, source, title, &mut BTreeMap::new(), 0)?;
            objects::set_object(&mut new_item, KEY_TITLE, copied);
        }
        if let Some(parent) = new_parent {
            objects::set_ref(&mut new_item, KEY_PARENT, parent);
        }
        if let Some(previous) = previous_new {
            objects::set_ref(&mut new_item, KEY_PREV, previous);
        }

        match &destination {
            Some(destination) => {
                objects::set_object(&mut new_item, KEY_DEST, destination_object(destination));
            }
            None => {
                // The item is kept for a reason other than a page destination: a
                // `/URI` action, or children that carry the real links.
                if let Some(action) = objects::dict_get(item_dict, KEY_A) {
                    let copied = copy_object(doc, source, action, &mut BTreeMap::new(), 0)?;
                    objects::set_object(&mut new_item, KEY_A, copied);
                }
            }
        }

        let item_new_id = objects::add_object(doc, objects::dict_object(new_item));

        let source_child = objects::dict_get(item_dict, KEY_FIRST).cloned();
        let (child_first, child_last, child_count) = copy_outline_children(
            doc,
            source,
            Some(item_new_id),
            source_child.as_ref(),
            index,
            named,
            depth + 1,
        )?;

        if child_count > 0 {
            if let Some(dict) = objects::dictionary_mut(doc, item_new_id) {
                if let Some(first) = child_first {
                    objects::set_ref(dict, KEY_FIRST, first);
                }
                if let Some(last) = child_last {
                    objects::set_ref(dict, KEY_LAST, last);
                }
                objects::set_object(dict, KEY_COUNT, objects::integer_object(child_count as i64));
            }
        }

        if let Some(previous) = previous_new {
            if let Some(dict) = objects::dictionary_mut(doc, previous) {
                objects::set_ref(dict, KEY_NEXT, item_new_id);
            }
        }

        if first_new.is_none() {
            first_new = Some(item_new_id);
        }
        last_new = Some(item_new_id);
        previous_new = Some(item_new_id);
        total += 1 + child_count;
    }

    Ok((first_new, last_new, total))
}

/// Classifies an outline item's destination.
fn outline_destination(
    doc: &mut Document,
    source: &Document,
    item: &Dictionary,
    index: &PageIndex,
    named: &BTreeMap<Vec<u8>, Destination>,
) -> CoreResult<DestOutcome> {
    if let Some(dest) = objects::dict_get(item, KEY_DEST) {
        return Ok(
            match resolve_destination(doc, source, dest, index, named)? {
                Some(destination) => DestOutcome::Page(destination),
                None => DestOutcome::Drop,
            },
        );
    }

    if let Some(action) = objects::dict_get(item, KEY_A) {
        let action_dict = match objects::dict_of(source, action) {
            Some(dict) => dict,
            None => return Ok(DestOutcome::Keep),
        };
        // Only a `/GoTo` action carries a destination inside this file. A
        // `/URI`, `/Launch` or `/GoToR` points somewhere a page remap cannot
        // touch, so the item is kept as it stands.
        if objects::get_name(action_dict, KEY_S) != Some("GoTo") {
            return Ok(DestOutcome::Keep);
        }
        if let Some(dest) = objects::dict_get(action_dict, KEY_D) {
            return Ok(
                match resolve_destination(doc, source, dest, index, named)? {
                    Some(destination) => DestOutcome::Page(destination),
                    None => DestOutcome::Drop,
                },
            );
        }
        return Ok(DestOutcome::Drop);
    }

    // No destination at all: a section heading that groups its children. Kept.
    Ok(DestOutcome::Keep)
}

// ---------------------------------------------------------------------------
// Page labels
// ---------------------------------------------------------------------------

/// True when the plan is exactly this source's pages, in order, once each.
///
/// `/PageLabels` describes page *indices*, so it can only be carried when the
/// indices are unchanged. Under a reorder, a deletion or a partial extraction the
/// ranges would describe pages that are not there, and a wrong label range is a
/// printed page number that disagrees with the document.
///
/// **This is also the answer to the offset question**, which is not obvious and
/// has been argued both ways, so here is the reason. The length test rejects any
/// plan whose page count differs from this source's, and the `all` clause then
/// requires entry *i* to be this source's page *i* for every *i*. Together they
/// force the plan to be exactly `[key:0, key:1, …]`, so this source's page 0 is
/// necessarily output page 0. A plan that puts another source's pages in front
/// (`B0, A0, A1, A2`) fails the length test.
///
/// So this predicate alone is sufficient. The `/PageLabels` shift was raised in
/// review rather than by the audit: `native/docs/QA-REPORT.md` §4 clears this
/// predicate by name, and that report's QA-06 is a different finding — invariant
/// I8's containment clause — which remains open. The caller still tests the offset
/// explicitly before carrying the labels — not because this is wrong, but because
/// the guarantee it needs is only *implied* here, by a length check in a predicate
/// named for page order. See the note at that call site.
fn is_identity_for(model: &DocumentModel, key: &SourceKey, page_count: usize) -> bool {
    if model.pages.len() != page_count {
        return false;
    }
    model.pages.iter().enumerate().all(|(position, entry)| {
        entry.source_key == *key && entry.source_index as usize == position
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceRef;
    use std::path::PathBuf;

    fn source_ref(key: &str, page_count: u32) -> SourceRef {
        SourceRef::new(
            SourceKey::of_path(&PathBuf::from(key)),
            PathBuf::from(key),
            page_count,
        )
    }

    #[test]
    fn folding_a_source_rotation_adds_the_plan_rotation_once() {
        assert_eq!(fold_rotation(0, Rotation::R0), Rotation::R0);
        assert_eq!(fold_rotation(270, Rotation::R180), Rotation::R90);
        assert_eq!(fold_rotation(90, Rotation::R270), Rotation::R0);
        assert_eq!(fold_rotation(-90, Rotation::R0), Rotation::R270);
        assert_eq!(fold_rotation(450, Rotation::R0), Rotation::R90);
    }

    #[test]
    fn a_malformed_source_rotation_floors_towards_zero() {
        // The flooring rule itself moved to `geom::Rotation::from_degrees`, and
        // the three cases that pin it (`45 → R0`, `-45 → R270`, `450 → R90`) are
        // tested there, beside the function. What is left to test here is the
        // part the graft owns: adding the plan's rotation to the source's, once.
        assert_eq!(fold_rotation(45, Rotation::R0), Rotation::R0);
        assert_eq!(fold_rotation(45, Rotation::R90), Rotation::R90);
        assert_eq!(fold_rotation(-45, Rotation::R0), Rotation::R270);
        assert_eq!(fold_rotation(359, Rotation::R0), Rotation::R270);
        assert_eq!(fold_rotation(-90, Rotation::R0), Rotation::R270);
    }

    #[test]
    fn every_quarter_turn_survives_the_fold() {
        for plan in Rotation::ALL_VALUES {
            assert_eq!(fold_rotation(0, plan), plan);
            assert_eq!(fold_rotation(360, plan), plan);
            assert_eq!(fold_rotation(0, plan.add(Rotation::R180)), fold_rotation(180, plan));
        }
    }

    #[test]
    fn identity_means_every_page_in_order_and_nothing_else() {
        let key = SourceKey::of_path(&PathBuf::from("a.pdf"));
        let model = crate::plan::identity(&[source_ref("a.pdf", 3)]);
        assert!(is_identity_for(&model, &key, 3));

        // One page fewer than the source: a partial extraction.
        let mut partial = model.clone();
        let _removed = partial.pages.pop();
        assert!(!is_identity_for(&partial, &key, 3));

        // Same pages, different order.
        let mut reordered = model.clone();
        reordered.pages.swap(0, 2);
        assert!(!is_identity_for(&reordered, &key, 3));

        // A page repeated in place of another.
        let mut repeated = model.clone();
        repeated.pages[2] = repeated.pages[0].clone();
        assert!(!is_identity_for(&repeated, &key, 3));
    }

    /// A flat `/Names` array, which is the shape `flatten_name_tree` reads first.
    fn name_tree(pairs: &[(&str, Object)]) -> Dictionary {
        let mut names: Vec<Object> = Vec::new();
        for (name, value) in pairs {
            names.push(objects::string_object(name.as_bytes().to_vec()));
            names.push(value.clone());
        }
        let mut dict = Dictionary::new();
        objects::set_object(&mut dict, KEY_NAMES, objects::array_object(names));
        dict
    }

    #[test]
    fn a_names_tree_carries_what_cannot_go_stale_and_drops_what_can() {
        // QA-17's case. `/Names` carries five subtrees and only one of them names
        // a page: `/Dests` must be rebuilt through the page map, the subtrees with
        // no page reference must survive, and `/Templates` — which names its page
        // in `/P` — must not be carried at all.
        let mut source = Document::with_version("1.7");
        let source_page = objects::add_object(&mut source, objects::dict_object(Dictionary::new()));

        let mut uri_action = Dictionary::new();
        objects::set_object(&mut uri_action, KEY_S, objects::name_object("URI"));
        objects::set_object(
            &mut uri_action,
            b"URI".as_slice(),
            objects::string_object(b"https://example.invalid/".to_vec()),
        );

        let mut file_spec = Dictionary::new();
        objects::set_object(&mut file_spec, KEY_TYPE, objects::name_object("Filespec"));
        objects::set_object(
            &mut file_spec,
            b"F".as_slice(),
            objects::string_object(b"data.csv".to_vec()),
        );

        let mut template = Dictionary::new();
        objects::set_object(&mut template, KEY_TYPE, objects::name_object("Template"));
        objects::set_ref(&mut template, KEY_P, source_page);

        let mut names = Dictionary::new();
        objects::set_object(
            &mut names,
            KEY_DESTS,
            objects::dict_object(name_tree(&[(
                "chapter-one",
                objects::array_object(vec![
                    objects::ref_of(source_page),
                    objects::name_object("Fit"),
                ]),
            )])),
        );
        objects::set_object(
            &mut names,
            KEY_URLS,
            objects::dict_object(name_tree(&[("site", objects::dict_object(uri_action))])),
        );
        objects::set_object(
            &mut names,
            KEY_EMBEDDED_FILES,
            objects::dict_object(name_tree(&[("data.csv", objects::dict_object(file_spec))])),
        );
        objects::set_object(
            &mut names,
            b"Templates".as_slice(),
            objects::dict_object(name_tree(&[("tpl", objects::dict_object(template))])),
        );

        let mut catalog = Dictionary::new();
        objects::set_object(&mut catalog, KEY_NAMES, objects::dict_object(names));

        let mut doc = Document::with_version("1.7");
        let output_page = objects::add_object(&mut doc, objects::dict_object(Dictionary::new()));

        let mut by_id: BTreeMap<ObjectId, u32> = BTreeMap::new();
        by_id.insert(source_page, 0);
        let mut new_page: BTreeMap<u32, ObjectId> = BTreeMap::new();
        new_page.insert(0, output_page);
        let index = PageIndex { by_id, new_page };

        let (value, destinations) =
            copy_names(&mut doc, &source, &catalog, &index).expect("copy /Names");
        let value = value.expect("/Names survived");
        let copied = objects::dict_of(&doc, &value).expect("/Names is a dictionary");

        assert!(
            objects::dict_get(copied, KEY_DESTS).is_some(),
            "/Dests must be rebuilt, not dropped"
        );
        assert!(
            objects::dict_get(copied, KEY_URLS).is_some(),
            "/URLS carries no page reference, so it survives"
        );
        assert!(
            objects::dict_get(copied, KEY_EMBEDDED_FILES).is_some(),
            "an attachment is the user's data, not decoration"
        );
        assert!(
            objects::dict_get(copied, b"Templates".as_slice()).is_none(),
            "/Templates names its page in /P, which the output no longer contains"
        );
        assert!(
            objects::dict_get(copied, b"JavaScript".as_slice()).is_none(),
            "a reorder must not start executing another document's scripts"
        );

        let destination = destinations
            .get(b"chapter-one".as_slice())
            .expect("the named destination survived");
        assert_eq!(
            destination.page, output_page,
            "a named destination must point at the output page, not the source page"
        );
    }

    #[test]
    fn a_source_set_is_keyed_by_source_and_reports_what_it_holds() {
        let key = SourceKey::of_path(&PathBuf::from("a.pdf"));
        let mut set = SourceSet::new();
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);

        let doc = Document::with_version("1.7");
        set.insert(
            key.clone(),
            PdfCtx {
                doc,
                pages: Vec::new(),
                version: crate::pdf::PdfVersion::new(1, 7),
            },
        );

        assert_eq!(set.len(), 1);
        assert!(set.contains(&key));
        assert!(set.get(&key).is_some());
        assert!(set
            .get(&SourceKey::of_path(&PathBuf::from("b.pdf")))
            .is_none());
    }
}
