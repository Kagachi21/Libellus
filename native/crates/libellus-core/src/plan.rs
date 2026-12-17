//! The page plan: the document as an index, not as a file.
//!
//! The invariant this module protects: **the document is a list of page
//! references into pinned sources, plus the edits layered on top.** It is never
//! a mutated PDF. Everything the product promises — undo that survives a save,
//! a reorder that does not re-read a 300 MB file, a second save that does not
//! double-rotate — follows from that one decision.
//!
//! Two structural choices are load-bearing:
//!
//! - **`PageEntry` is small and identity is `uid`, not position.** An entry is
//!   cloned into every undo snapshot, so it holds four fields and no payload.
//!   Reordering the plan cannot change what a page *is*.
//! - **Annotations live in a side map keyed by `uid`, not inside `PageEntry`.**
//!   A splice then never has to reason about annotation payloads, and
//!   `duplicate`/`delete`/`extract` handle the map explicitly.
//!
//! `validate` enforces the eight invariants of `native/docs/ARCHITECTURE.md` §3.1
//! before any write, and `save` re-checks them. I4 and I6 are not runtime
//! checks: I4 holds because `Rotation` has four constructible values, and I6
//! holds because no operation in `ops` removes a source.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, ErrorCode};
use crate::geom::{PdfRect, Rotation};
use crate::limits;
use crate::source::{SourceKey, SourceRef};

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

/// A page's identity within one session.
///
/// Monotonic, never reused, and never derived from position. Not a UUID: eight
/// bytes keeps 50 undo snapshots of a 500-page plan at ~2 MB, and a plan diff is
/// readable in a debugger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Uid(pub u64);

impl Uid {
    /// Wraps a raw value. Tests use this so a plan is reproducible; production
    /// code calls [`next_uid`].
    pub const fn from_raw(raw: u64) -> Self {
        Uid(raw)
    }

    /// The raw value.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// The next page identity. Process-global and monotonic, so two plans built in
/// the same process can never collide on a `uid`.
pub fn next_uid() -> Uid {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    Uid(NEXT.fetch_add(1, Ordering::Relaxed))
}

fn next_session_serial() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// The plan
// ---------------------------------------------------------------------------

/// One page of the output, and where its content comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageEntry {
    #[serde(default)]
    pub uid: Uid,
    #[serde(default)]
    pub source_key: SourceKey,
    /// 0-based index into the source document, not into the plan.
    #[serde(default)]
    pub source_index: u32,
    /// Rotation applied *on top of* the source page's own effective rotation.
    /// Folding happens once, at write time, so `R270 + R180` is `R90`.
    #[serde(default)]
    pub rotation: Rotation,
}

impl PageEntry {
    pub fn new(uid: Uid, source_key: SourceKey, source_index: u32, rotation: Rotation) -> Self {
        Self {
            uid,
            source_key,
            source_index,
            rotation,
        }
    }

    /// A copy with a fresh identity, for `duplicate`.
    pub fn with_fresh_uid(&self) -> Self {
        Self {
            uid: next_uid(),
            source_key: self.source_key.clone(),
            source_index: self.source_index,
            rotation: self.rotation,
        }
    }

    /// True when the entry is internally plausible: it names a source and a
    /// non-empty key. Whether the index exists is a question for the source.
    pub fn is_well_formed(&self) -> bool {
        !self.source_key.is_empty()
    }
}

/// The plan-layer view of an annotation: identity plus the geometry the plan
/// invariants need, and nothing else.
///
/// This is deliberately *not* the annotation model. `annot::model::Annotation`
/// (T-17) carries kind, colour, opacity, contents and the subtype-specific
/// geometry; the plan only needs to know which page an annotation belongs to and
/// whether its footprint is a sane rectangle. Keeping the payload out of
/// `DocumentModel` is what stops a 50-level undo snapshot from cloning every
/// quad on every page.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnnotFootprint {
    /// The `/NM` value, e.g. `libellus:7`. Empty when not yet assigned.
    #[serde(default)]
    pub id: String,
    /// The annotation's enclosing rectangle in unrotated page space.
    #[serde(default)]
    pub rect: PdfRect,
}

/// Annotations by page identity.
pub type AnnotMap = BTreeMap<Uid, Vec<AnnotFootprint>>;

/// What happens to undo history when the document is written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryPolicy {
    /// Undo remains valid across saves: the pinned sources are never mutated, so
    /// an older snapshot can still be materialised.
    #[default]
    Keep,
    /// History is trimmed at save, used when the source could not be pinned and
    /// an older snapshot could no longer be rebuilt faithfully.
    TrimOnSave,
}

/// The draft of the output Info dictionary.
///
/// `Producer` is not here on purpose: it is preserved verbatim from the source
/// and never replaced with a Libellus string.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataDraft {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    /// `/Keywords`, in three states rather than two.
    ///
    /// `None` means the dialog did not touch the field, so the source's keywords
    /// stay. `Some(vec![])` means the user cleared them, which `metadata::apply`
    /// writes as an empty string. `Some(list)` is written joined.
    ///
    /// An empty `Vec` could not say which of the first two it meant, and they are
    /// different instructions: one preserves, the other destroys. A session file
    /// written before this field had three states stored `[]` for "this document
    /// has no keywords", which the writer then skipped — so `[]` never meant
    /// "clear". [`crate::session`]'s version-1 migration is what stops an old file
    /// from being read as a request to clear, and it is the reason this field could
    /// change shape at all.
    #[serde(default)]
    pub keywords: Option<Vec<String>>,
    #[serde(default)]
    pub creator: Option<String>,
}

impl MetadataDraft {
    /// True when the draft asks for nothing, so a write need not touch the Info
    /// dictionary at all.
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.author.is_none()
            && self.subject.is_none()
            && self.keywords.is_none()
            && self.creator.is_none()
    }

    /// The keywords joined the way the Info dictionary wants them.
    ///
    /// `None` and `Some(vec![])` both produce the empty string. The difference
    /// between them is whether the key is written at all, and that decision belongs
    /// to `metadata::apply` rather than here.
    pub fn keywords_joined(&self) -> String {
        match &self.keywords {
            Some(list) => list.join(", "),
            None => String::new(),
        }
    }
}

/// The version of [`DocumentModel`]'s own shape.
///
/// `native/docs/ARCHITECTURE.md` §3.1 declares `schema_version: u32` as the
/// model's first field, and this is that number.
///
/// **2** is the change that made [`MetadataDraft::keywords`] three-state: an empty
/// list stopped meaning "this document has no keywords" and started meaning "clear
/// them". A field whose meaning moves is exactly what a schema version is for, and
/// the number moved with it — the discipline [`PLAN_PAYLOAD_VERSION`] carries a
/// comment about, applied here because the same change reached both shapes.
///
/// Two versions already exist beside this one, and neither replaces it:
/// [`crate::session::SCHEMA_VERSION`] versions the *file* that carries a model, and
/// [`PLAN_PAYLOAD_VERSION`] versions the CLI's *wire* shape. A consumer holding a
/// model and nothing else — a payload, a debug dump, a future recovery file — has
/// no other way to say which shape it has.
pub const MODEL_SCHEMA_VERSION: u32 = 2;

/// The document.
///
/// `save_point` is the history cursor at the last successful save. While a session
/// is live, `History` is the authority and `Session::mark_saved` keeps the two in
/// step; the field exists so a payload, a debug dump or a recovery file can say
/// where the last write happened.
///
/// It is **not** what tells a reopened session whether it is dirty, and it must not
/// be read as one. History is deliberately not persisted (PRD v1.1 §8), so a cursor
/// value recorded against a stack that no longer exists names nothing: reopening
/// starts a fresh history and the session file's own state becomes the save point.
/// That is the honest answer, because whether the PDF on disk matches this model
/// cannot be recovered from a session file — and inferring "clean" from a stale
/// index would be the same lie in the other direction that §8 warns about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentModel {
    /// The shape of this struct. See [`MODEL_SCHEMA_VERSION`].
    ///
    /// **`0` means "not recorded": this model was written before the field
    /// existed.** It is not a version this crate has ever written, so it cannot be
    /// mistaken for one. A plain `#[serde(default)]` rather than a default of
    /// [`MODEL_SCHEMA_VERSION`], because a model from a version-1 session file must
    /// not come back claiming to be version 2: the field exists to record a shape
    /// change, and reporting the current shape for a file that predates the change
    /// is a lie in exactly the files where the answer matters. Migration therefore
    /// keys on `SessionFile::schema_version`, which is present in every file that
    /// omits this one — never on this field.
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// Append-only for the session's life: an operation never removes a source,
    /// because an older undo snapshot may still reference it (I6).
    #[serde(default)]
    pub sources: Vec<SourceRef>,
    #[serde(default)]
    pub pages: Vec<PageEntry>,
    #[serde(default)]
    pub metadata: MetadataDraft,
    #[serde(default)]
    pub annots: AnnotMap,
    #[serde(default)]
    pub save_point: usize,
    #[serde(default)]
    pub history_policy: HistoryPolicy,
}

/// Written out rather than derived so a model this crate **constructs** is the
/// current version and not `0`. `SessionFile`'s hand-written `Default` needs this
/// impl for its `#[serde(default)] model` field.
///
/// The divergence from the serde default is deliberate and is the whole point:
/// `Default` is what an in-memory model gets, and a model built here *is* current;
/// a field absent from a file was written before the field existed and must not be
/// dressed up as current. Two paths, two answers, and `0` is the sentinel that
/// keeps them apart.
impl Default for DocumentModel {
    fn default() -> Self {
        Self {
            schema_version: MODEL_SCHEMA_VERSION,
            id: String::new(),
            title: String::new(),
            sources: Vec::new(),
            pages: Vec::new(),
            metadata: MetadataDraft::default(),
            annots: AnnotMap::new(),
            save_point: 0,
            history_policy: HistoryPolicy::default(),
        }
    }
}

impl DocumentModel {
    /// The source a page entry refers to, if the plan knows it.
    pub fn source_for(&self, entry: &PageEntry) -> Option<&SourceRef> {
        self.sources.iter().find(|source| source.key == entry.source_key)
    }

    /// The position of `uid` in the plan, if it is still there.
    pub fn index_of(&self, uid: Uid) -> Option<usize> {
        self.pages.iter().position(|entry| entry.uid == uid)
    }

    /// The page count of the output.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Every `uid` in plan order.
    pub fn uids(&self) -> Vec<Uid> {
        self.pages.iter().map(|entry| entry.uid).collect()
    }

    /// The title to show in a tab or a dialog: the explicit title, else the first
    /// source's stem, else a fixed placeholder.
    pub fn display_title(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        match self.sources.first() {
            Some(source) if !source.path.as_os_str().is_empty() => source.stem(),
            _ => "Untitled".to_string(),
        }
    }

    /// The eight invariants of `native/docs/ARCHITECTURE.md` §3.1.
    ///
    /// Returns the first violation, with a code, because a plan that fails two
    /// invariants is one bug and the second failure is usually a consequence.
    pub fn validate(&self) -> Result<(), CoreError> {
        // I1 — at least one page.
        if self.pages.is_empty() {
            return Err(CoreError::new(ErrorCode::EmptyPlan)
                .with_message("The plan has no pages, so there is nothing to write."));
        }

        // I1b — the ceiling on page count, which is a limit rather than an
        // invariant but is checked in the same pass so a write cannot cross it.
        if self.pages.len() > limits::MAX_PAGES as usize {
            return Err(CoreError::new(ErrorCode::TooLarge)
                .with_message(limits::MAX_PAGES_MESSAGE)
                .with_detail(format!(
                    "pages={} limit={}",
                    self.pages.len(),
                    limits::MAX_PAGES
                )));
        }

        let mut by_key: BTreeMap<&SourceKey, &SourceRef> = BTreeMap::new();
        for source in &self.sources {
            by_key.insert(&source.key, source);
        }

        // I5 — uid unique within the model.
        let mut seen: BTreeSet<Uid> = BTreeSet::new();
        for entry in &self.pages {
            if !seen.insert(entry.uid) {
                return Err(CoreError::new(ErrorCode::InvalidPlan)
                    .with_message("Two pages in the plan share one identity.")
                    .with_detail(format!("uid={}", entry.uid.raw())));
            }
        }

        for entry in &self.pages {
            // I2 — the entry's source exists in the model.
            let source = match by_key.get(&entry.source_key) {
                Some(source) => *source,
                None => {
                    return Err(CoreError::new(ErrorCode::InvalidPlan)
                        .with_message("A page refers to a source this document does not list.")
                        .with_detail(format!(
                            "uid={} key={}",
                            entry.uid.raw(),
                            entry.source_key.as_str()
                        )))
                }
            };

            // I3 — the index exists in that source.
            if entry.source_index >= source.page_count {
                return Err(CoreError::new(ErrorCode::PageIndexOutOfRange)
                    .with_message(format!(
                        // `saturating_add`, because this branch runs exactly when
                        // the index is out of range and `u32::MAX` is reachable
                        // from a hand-edited session file. `source_index + 1`
                        // would panic in a debug build inside the branch built to
                        // report the problem.
                        "A page asks for page {} of {}, which has {} page(s).",
                        entry.source_index.saturating_add(1),
                        source.path.display(),
                        source.page_count
                    ))
                    .with_detail(format!(
                        "uid={} source_index={} page_count={}",
                        entry.uid.raw(),
                        entry.source_index,
                        source.page_count
                    )));
            }
        }

        // I7 — every annotation belongs to a page that is still in the plan.
        for (uid, list) in &self.annots {
            if !seen.contains(uid) {
                return Err(CoreError::new(ErrorCode::InvalidPlan)
                    .with_message("An annotation belongs to a page that is no longer in the plan.")
                    .with_detail(format!("uid={} annots={}", uid.raw(), list.len())));
            }

            // I8 — the geometry is a usable rectangle.
            //
            // The containment half of I8 (the rectangle lies inside the page's
            // crop box, expanded by 1 pt) needs the page's box, and `validate` never
            // sees a PDF. It is checked in `pdf::save::check_annotation_containment`,
            // against the box the source page declares, before the graft runs. What
            // is checked here is everything that needs no file: the rectangle is
            // finite, ordered, and not absurd.
            if list.len() > limits::MAX_ANNOTS_PER_PAGE {
                return Err(CoreError::new(ErrorCode::TooLarge)
                    .with_message(limits::MAX_ANNOTS_PER_PAGE_MESSAGE)
                    .with_detail(format!("uid={} annots={}", uid.raw(), list.len())));
            }
            for footprint in list {
                if !footprint.rect.is_finite() || !footprint.rect.is_normalized() {
                    return Err(CoreError::new(ErrorCode::InvalidPlan)
                        .with_message("An annotation's rectangle is inverted or not a number.")
                        .with_detail(format!(
                            "uid={} id={} rect=[{} {} {} {}]",
                            uid.raw(),
                            footprint.id,
                            footprint.rect.llx,
                            footprint.rect.lly,
                            footprint.rect.urx,
                            footprint.rect.ury
                        )));
                }
                if footprint.rect.width() > limits::MAX_PAGE_POINTS
                    || footprint.rect.height() > limits::MAX_PAGE_POINTS
                {
                    return Err(CoreError::new(ErrorCode::TooLarge)
                        .with_message(limits::MAX_PAGE_POINTS_MESSAGE)
                        .with_detail(format!("uid={} id={}", uid.raw(), footprint.id)));
                }
            }
        }

        Ok(())
    }

    /// A plan payload for the CLI's `pages` command: a stable JSON description of
    /// the plan with no renderer-specific types in it.
    pub fn to_plan_payload(&self) -> PlanPayload {
        PlanPayload {
            schema_version: PLAN_PAYLOAD_VERSION,
            title: self.display_title(),
            sources: self
                .sources
                .iter()
                .map(|source| SourcePayload {
                    key: source.key.as_str().to_string(),
                    path: source.path.to_string_lossy().to_string(),
                    page_count: source.page_count,
                })
                .collect(),
            pages: self
                .pages
                .iter()
                .map(|entry| PagePayload {
                    uid: entry.uid.raw(),
                    source_key: entry.source_key.as_str().to_string(),
                    source_index: entry.source_index,
                    rotation: entry.rotation.degrees(),
                })
                .collect(),
            metadata: self.metadata.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Construction
// ---------------------------------------------------------------------------

/// Builds the identity plan: every page of every source, in order, unrotated.
///
/// This is the only way a session starts. A document that has been edited is
/// still this plan plus operations, never a plan built from a mutated file.
pub fn identity(sources: &[SourceRef]) -> DocumentModel {
    let mut pages = Vec::new();
    for source in sources {
        for index in 0..source.page_count {
            pages.push(PageEntry::new(
                next_uid(),
                source.key.clone(),
                index,
                Rotation::R0,
            ));
        }
    }

    let title = match sources.first() {
        Some(source) => source.stem(),
        None => String::new(),
    };

    DocumentModel {
        schema_version: MODEL_SCHEMA_VERSION,
        id: format!("session-{}", next_session_serial()),
        title,
        sources: sources.to_vec(),
        pages,
        metadata: MetadataDraft::default(),
        annots: AnnotMap::new(),
        save_point: 0,
        history_policy: HistoryPolicy::Keep,
    }
}

// ---------------------------------------------------------------------------
// Payload
// ---------------------------------------------------------------------------

/// The version of the payload shape below. Bumped when a field is removed or
/// changes meaning; adding a field does not bump it.
///
/// **2** made `metadata.keywords` nullable, and that is a change of meaning rather
/// than of shape: `null` now means "the dialog did not touch the field, so the
/// source's keywords stay" and `[]` means "the user cleared them". Under version 1
/// an empty array meant "this document has no keywords" and the writer skipped the
/// key, so a version-1 consumer that reads `null` as a type error and `[]` as an
/// instruction to clear the document's keywords is reading both correctly. A
/// consumer written against 1 must be able to notice, which is what the number is
/// for.
pub const PLAN_PAYLOAD_VERSION: u32 = 2;

/// A stable, renderer-free description of a plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanPayload {
    pub schema_version: u32,
    pub title: String,
    pub sources: Vec<SourcePayload>,
    pub pages: Vec<PagePayload>,
    pub metadata: MetadataDraft,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePayload {
    pub key: String,
    pub path: String,
    pub page_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PagePayload {
    pub uid: u64,
    pub source_index: u32,
    pub rotation: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_key: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn source(path: &str, page_count: u32) -> SourceRef {
        SourceRef::new(
            SourceKey::of_path(&PathBuf::from(path)),
            PathBuf::from(path),
            page_count,
        )
    }

    #[test]
    fn an_identity_plan_has_one_entry_per_source_page() {
        let model = identity(&[source("a.pdf", 3), source("b.pdf", 2)]);
        assert_eq!(model.pages.len(), 5);
        assert_eq!(model.pages[0].source_index, 0);
        assert_eq!(model.pages[3].source_index, 0);
        assert_eq!(model.pages[4].source_index, 1);
        assert!(model.validate().is_ok());
    }

    #[test]
    fn an_empty_source_set_produces_a_plan_that_is_refused() {
        let model = identity(&[]);
        assert_eq!(model.validate().err().map(|e| e.code), Some(ErrorCode::EmptyPlan));
    }

    #[test]
    fn a_payload_has_no_renderer_types() {
        let model = identity(&[source("a.pdf", 2)]);
        let payload = model.to_plan_payload();
        assert_eq!(payload.schema_version, PLAN_PAYLOAD_VERSION);
        assert_eq!(payload.pages.len(), 2);
        assert_eq!(payload.sources.len(), 1);
        assert_eq!(payload.pages[0].rotation, 0);
    }

    #[test]
    fn the_model_and_the_payload_version_themselves_separately() {
        let model = identity(&[source("a.pdf", 1)]);

        // §3.1's model version. `identity` is the only constructor a session uses,
        // and `Default` is what a missing field deserialises to; both must agree
        // with the constant or a loaded model would claim a shape it does not have.
        assert_eq!(model.schema_version, MODEL_SCHEMA_VERSION);
        assert_eq!(DocumentModel::default().schema_version, MODEL_SCHEMA_VERSION);

        // The payload's version is a different question with a different answer,
        // and it is not the model's number copied across.
        assert_eq!(model.to_plan_payload().schema_version, PLAN_PAYLOAD_VERSION);
        assert_eq!(PLAN_PAYLOAD_VERSION, 2);
        assert_eq!(MODEL_SCHEMA_VERSION, 2);
    }

    #[test]
    fn an_absent_schema_version_reads_as_zero_and_a_built_model_reads_as_current() {
        // A model written before the field existed. `0` is the sentinel — a version
        // this crate has never written, so it cannot be mistaken for a real one —
        // and the point of it is that such a model does **not** come back claiming
        // the current shape.
        let old: DocumentModel = serde_json::from_str(r#"{"pages": []}"#)
            .expect("a model that omits every field but pages");
        assert_eq!(old.schema_version, 0);
        assert_eq!(old.pages.len(), 0);

        // The other path: a model this crate constructs is current, because it was
        // built by this build. `identity` and `Default` must agree with the
        // constant, or a constructed model would under-report itself.
        let built = identity(&[source("a.pdf", 1)]);
        assert_eq!(built.schema_version, MODEL_SCHEMA_VERSION);
        assert_eq!(DocumentModel::default().schema_version, MODEL_SCHEMA_VERSION);
    }
}
