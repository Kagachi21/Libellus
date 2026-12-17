//! The tab set: one `Session` per open document, and the view state that belongs
//! to that document rather than to the window.
//!
//! A `Tab` holds a `Session` rather than a `DocumentModel` and a `History` as two
//! separate fields, and that is the point rather than a shortcut.
//! `libellus-core/src/session.rs` opens with the invariant it protects: **`commit`
//! is the only way a `DocumentModel` changes**, and a second mutation path is the
//! defect `native/docs/ARCHITECTURE.md` §11.2 records. A tab that held the model
//! and the stack separately would be exactly that second path — two owners of one
//! fact, and an undo that could disagree with the document on screen. `Tab::model`
//! and `Tab::history` expose the session's own values for a caller that only
//! reads.
//!
//! Everything else a tab owns is genuinely per-document: where the viewer was
//! scrolled, how far it was zoomed, and how far the view is rotated. Scroll offset
//! and zoom are the user's place in *this* document, and switching tabs and
//! finding the other document at the top is the behaviour that makes tabs useless.
//!
//! There is no global mutable state here. `Tabs` is a plain struct with methods,
//! so the close rule is testable without a window.

// A `Tab` is the complete per-document record. A few accessors are kept for
// surfaces that arrive later, so a caller does not have to reach into the session
// to answer a question the tab already knows.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use libellus_core::annot::{AnnotationStore, CommentRecord};
use libellus_core::background::BackgroundSpec;
use libellus_core::error::CoreError;
use libellus_core::geom::Rotation;
use libellus_core::history::History;
use libellus_core::overlay::OverlaySpec;
use libellus_core::sign::QuickSign;
use libellus_core::media::MediaItem;
use libellus_core::pdf::metadata::InfoRead;
use libellus_core::plan::{DocumentModel, Uid};
use libellus_core::session::Session;
use libellus_core::source::SourceKey;
use libellus_core::traits::{PageBox, TextLine};

use crate::format;

/// A tab's identity for as long as the tab is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TabId(u64);

impl TabId {
    pub fn raw(self) -> u64 {
        self.0
    }
}

/// The zoom ladder of `docs/PRD.md` §7.2.
pub const ZOOM_LADDER: [u16; 9] = [25, 50, 75, 100, 125, 150, 200, 300, 400];

/// How a page is scaled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    /// The whole page width fits the viewport.
    FitWidth,
    /// The whole page fits the viewport.
    FitPage,
    Percent(u16),
}

impl Default for Zoom {
    fn default() -> Self {
        Zoom::FitWidth
    }
}

impl Zoom {
    /// The next rung up.
    ///
    /// A fitted zoom steps to 100 % rather than to the rung above whatever the fit
    /// currently resolves to. The fit is computed by the viewer, which does not
    /// exist yet (`native/docs/PLAN.md` T-34), so any other answer would be a
    /// guess about a number this code cannot see — and 100 % is the one value that
    /// is never a guess.
    pub fn next(self) -> Zoom {
        match self {
            Zoom::Percent(percent) => {
                let next = ZOOM_LADDER
                    .iter()
                    .copied()
                    .find(|step| *step > percent)
                    .unwrap_or(*ZOOM_LADDER.last().expect("the ladder is not empty"));
                Zoom::Percent(next)
            }
            Zoom::FitWidth | Zoom::FitPage => Zoom::Percent(100),
        }
    }

    /// The next rung down, with the same rule at the fitted end.
    pub fn previous(self) -> Zoom {
        match self {
            Zoom::Percent(percent) => {
                let previous = ZOOM_LADDER
                    .iter()
                    .copied()
                    .rev()
                    .find(|step| *step < percent)
                    .unwrap_or(*ZOOM_LADDER.first().expect("the ladder is not empty"));
                Zoom::Percent(previous)
            }
            Zoom::FitWidth | Zoom::FitPage => Zoom::Percent(100),
        }
    }

    /// What `Mod+0` does (`docs/PRD.md` §7.2).
    pub fn reset(self) -> Zoom {
        Zoom::FitWidth
    }

    pub fn label(self) -> String {
        match self {
            Zoom::FitWidth => "Fit width".to_string(),
            Zoom::FitPage => "Fit page".to_string(),
            Zoom::Percent(percent) => format!("{percent}%"),
        }
    }
}

/// The baked marks waiting for the next write.
///
/// These are instructions to the single write path, not page edits: the plan
/// deliberately holds no overlay specs. `date` is the one value every renderer
/// shares, so a stamp and a header cannot be stamped with two different days.
#[derive(Debug, Clone, Default)]
pub struct StagedMarks {
    pub backgrounds: Vec<BackgroundSpec>,
    pub overlays: Vec<OverlaySpec>,
    pub signatures: Vec<QuickSign>,
    pub date: String,
}

impl StagedMarks {
    pub fn is_empty(&self) -> bool {
        self.backgrounds.is_empty() && self.overlays.is_empty() && self.signatures.is_empty()
    }

    fn extend(&mut self, next: StagedMarks) {
        self.backgrounds.extend(next.backgrounds);
        self.overlays.extend(next.overlays);
        self.signatures.extend(next.signatures);
        if !next.date.is_empty() {
            self.date = next.date;
        }
    }
}

/// One open document and the view state that belongs to it.
#[derive(Debug)]
pub struct Tab {
    id: TabId,
    session: Session,
    origin: Option<PathBuf>,
    scroll_offset: f64,
    zoom: Zoom,
    view_rotation: Rotation,
    /// Core's FR-88 inventory. The viewer paints these labels and never uses
    /// the rectangles to attempt playback or 3D rendering.
    media: Vec<MediaItem>,
    /// Page geometry from the renderer, keyed by source and source page index.
    /// The viewer uses it for proportions before the first raster; keying by
    /// source keeps it valid when the plan is reordered, and the source key
    /// keeps a page inserted from another file from reading this file's box.
    page_boxes: HashMap<(SourceKey, u32), PageBox>,
    /// Extracted text by source page index, for the selection panel.
    text_pages: HashMap<u32, Vec<TextLine>>,
    /// Which source page the text panel is showing.
    text_page: u32,
    /// Echoed in `ExtractText` so a late reply from another page is dropped.
    text_generation: u64,
    /// Selected page identities, not plan positions. An edit can reorder or
    /// duplicate pages; a selection keyed by position would then point at a
    /// different page after the very command that used it.
    selection: BTreeSet<Uid>,
    /// The anchor a shift-click extends from. It is an identity for the same
    /// reason the selection itself is.
    selection_anchor: Option<Uid>,
    /// The source's Info dictionary, read once when the file opened. The
    /// metadata dialog edits a draft against these values, so a blank field can
    /// mean "leave it alone" and a cleared field can mean "write it empty".
    source_info: Option<InfoRead>,
    /// Full marks behind the plan's footprints. Kept here rather than in the
    /// plan so an undo snapshot stays small.
    annotations: AnnotationStore,
    /// The one scan's comments, including foreign marks. Locally added marks
    /// append to this list so the panel never rescans the source.
    comments: Vec<CommentRecord>,
    /// Highest `/NM` serial seen in the source, including broken marks.
    annotation_floor: u64,
    /// Baked marks keyed by the history cursor at which they were staged.
    ///
    /// Using the plan's own cursor instead of a second history is what makes
    /// Undo and Redo show and hide these marks in step with page edits. A new
    /// commit after an undo drops the batches that were on the abandoned redo
    /// branch; see [`Tab::stage_marks`].
    overlay_batches: BTreeMap<usize, StagedMarks>,
}

impl Tab {
    fn new(id: TabId, model: DocumentModel) -> Self {
        Self {
            id,
            session: Session::new(model),
            origin: None,
            scroll_offset: 0.0,
            zoom: Zoom::default(),
            view_rotation: Rotation::R0,
            media: Vec::new(),
            page_boxes: HashMap::new(),
            text_pages: HashMap::new(),
            text_page: 0,
            text_generation: 0,
            selection: BTreeSet::new(),
            selection_anchor: None,
            source_info: None,
            annotations: AnnotationStore::new(),
            comments: Vec::new(),
            annotation_floor: 0,
            overlay_batches: BTreeMap::new(),
        }
    }

    pub fn id(&self) -> TabId {
        self.id
    }

    /// The document, read-only. A change goes through `session_mut().commit`.
    pub fn model(&self) -> &DocumentModel {
        self.session.model()
    }

    pub fn history(&self) -> &History {
        self.session.history()
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    /// The title a tab shows, with the dirty marker when the document has unsaved
    /// changes (PRD v1.0 C-9: the marker is a glyph, not a colour).
    pub fn title(&self) -> String {
        format::tab_title(&self.session.model().display_title(), self.session.dirty())
    }

    pub fn dirty(&self) -> bool {
        self.session.dirty()
    }

    /// Where the document came from, when it came from a file. `None` for a
    /// document built by a tool — merge, split, extract — which is what makes
    /// `Save` on such a tab behave as `Save a copy` (PRD v1.0 open question 2).
    pub fn origin(&self) -> Option<&Path> {
        self.origin.as_deref()
    }

    pub fn set_origin(&mut self, path: PathBuf) {
        self.origin = Some(path);
    }

    pub fn source_info(&self) -> Option<&InfoRead> {
        self.source_info.as_ref()
    }

    pub fn set_source_info(&mut self, info: InfoRead) {
        self.source_info = Some(info);
    }

    pub fn scroll_offset(&self) -> f64 {
        self.scroll_offset
    }

    /// Records the viewer's offset. A non-finite value is ignored rather than
    /// stored: it would poison every page rectangle computed from it, and the
    /// viewer's own arithmetic is what produces it.
    pub fn set_scroll_offset(&mut self, offset: f64) {
        if offset.is_finite() {
            self.scroll_offset = offset.max(0.0);
        }
    }

    pub fn zoom(&self) -> Zoom {
        self.zoom
    }

    pub fn set_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
    }

    /// View rotation, which is session state and never written to the file
    /// (PRD v1.0 B-5). The content rotation lives in the plan.
    pub fn view_rotation(&self) -> Rotation {
        self.view_rotation
    }

    pub fn rotate_view(&mut self, by: Rotation) {
        self.view_rotation = self.view_rotation.add(by);
    }

    /// The FR-88 inventory for this document, from the core scanner.
    pub fn media_inventory(&self) -> &[MediaItem] {
        &self.media
    }

    /// Replaces the inventory. The scanner owns the labels; this method stores
    /// its result and adds no second spelling of the placeholder text.
    pub fn set_media_inventory(&mut self, items: Vec<MediaItem>) {
        self.media = items;
    }

    /// Records the renderer's geometry for one source's pages. A second call
    /// for another source adds to the map instead of replacing it, because a
    /// plan can hold pages from more than one file after an insert.
    pub fn set_page_boxes(&mut self, key: &SourceKey, boxes: Vec<PageBox>) {
        for (index, box_) in boxes.into_iter().enumerate() {
            self.page_boxes.insert((key.clone(), index as u32), box_);
        }
    }

    /// The renderer's box for a source page, independent of plan order.
    pub fn page_box(&self, key: &SourceKey, source_index: u32) -> Option<PageBox> {
        self.page_boxes.get(&(key.clone(), source_index)).copied()
    }

    /// The source page whose text the selection panel shows.
    pub fn text_page(&self) -> u32 {
        self.text_page
    }

    pub fn set_text_page(&mut self, index: u32) {
        self.text_page = index;
    }

    pub fn text(&self, index: u32) -> &[TextLine] {
        self.text_pages.get(&index).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn set_text(&mut self, index: u32, lines: Vec<TextLine>) {
        self.text_pages.insert(index, lines);
        self.text_page = index;
    }

    pub fn text_generation(&self) -> u64 {
        self.text_generation
    }

    /// Starts a new text request and returns the generation its reply must carry.
    pub fn next_text_generation(&mut self) -> u64 {
        self.text_generation = self.text_generation.wrapping_add(1);
        self.text_generation
    }

    /// Selected pages in plan order. Core operations take `&[Uid]`, and a stable
    /// order is what makes duplicate and extract predictable.
    pub fn selected_uids(&self) -> Vec<Uid> {
        self.model()
            .pages
            .iter()
            .filter(|page| self.selection.contains(&page.uid))
            .map(|page| page.uid)
            .collect()
    }

    pub fn has_selection(&self) -> bool {
        !self.selection.is_empty()
    }

    pub fn is_selected(&self, uid: Uid) -> bool {
        self.selection.contains(&uid)
    }

    pub fn select_only(&mut self, uid: Uid) {
        self.selection.clear();
        self.selection.insert(uid);
        self.selection_anchor = Some(uid);
    }

    pub fn toggle_selection(&mut self, uid: Uid) {
        if !self.selection.remove(&uid) {
            self.selection.insert(uid);
        }
        self.selection_anchor = Some(uid);
    }

    /// Extends from the anchor in plan order, replacing the selection with the
    /// inclusive span. Clicking an endpoint again therefore shrinks the span
    /// rather than leaving the old pages selected.
    pub fn select_range(&mut self, uid: Uid) {
        let Some(anchor) = self.selection_anchor else {
            self.select_only(uid);
            return;
        };
        let positions: Vec<(Uid, usize)> = self
            .model()
            .pages
            .iter()
            .enumerate()
            .filter(|(_, page)| page.uid == anchor || page.uid == uid)
            .map(|(index, page)| (page.uid, index))
            .collect();
        if positions.len() != 2 {
            self.select_only(uid);
            return;
        }
        let (from, to) = if positions[0].1 <= positions[1].1 {
            (positions[0].1, positions[1].1)
        } else {
            (positions[1].1, positions[0].1)
        };
        self.selection = self
            .model()
            .pages
            .iter()
            .skip(from)
            .take(to - from + 1)
            .map(|page| page.uid)
            .collect();
    }

    pub fn select_all(&mut self) {
        self.selection = self.model().pages.iter().map(|page| page.uid).collect();
        self.selection_anchor = self.model().pages.first().map(|page| page.uid);
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.selection_anchor = None;
    }

    /// Drops identities that are no longer in the plan. Undo and delete can
    /// remove a page without going through a click, so this runs after each edit
    /// rather than relying on the UI to notice.
    pub fn prune_selection(&mut self) {
        let live: BTreeSet<Uid> = self.model().pages.iter().map(|page| page.uid).collect();
        self.selection.retain(|uid| live.contains(uid));
        if self.selection_anchor.is_some_and(|anchor| !live.contains(&anchor)) {
            self.selection_anchor = self.selection.iter().next().copied();
        }
    }

    pub fn annotations(&self) -> &AnnotationStore {
        &self.annotations
    }

    pub fn insert_annotation(&mut self, annotation: libellus_core::annot::Annotation) {
        self.annotations.insert(annotation);
    }

    pub fn set_annotations(&mut self, annotations: AnnotationStore, floor: u64) {
        self.annotations = annotations;
        self.annotation_floor = floor;
    }

    pub fn next_annotation_id(&self) -> libellus_core::annot::AnnotationId {
        self.annotations.next_id_after(self.annotation_floor)
    }

    pub fn comments(&self) -> &[CommentRecord] {
        &self.comments
    }

    pub fn set_comments(&mut self, comments: Vec<CommentRecord>) {
        self.comments = comments;
    }

    pub fn add_comment(&mut self, comment: CommentRecord) {
        self.comments.push(comment);
    }

    /// Drops comment rows whose mark no longer exists in the written file.
    /// Called after a successful write-back, not when a mark is staged for
    /// deletion: undo can still bring its footprint back.
    pub fn prune_comments(&mut self, live_nms: &BTreeSet<String>) {
        self.comments.retain(|comment| live_nms.contains(&comment.nm));
    }

    /// Mirror a resolved toggle into both the writable mark and its flat
    /// comment. A foreign mark has no entry in the store and stays read-only.
    pub fn set_comment_resolved(&mut self, nm: &str, resolved: bool) -> bool {
        let Some(serial) = libellus_core::annot::parse_nm(nm) else {
            return false;
        };
        let id = libellus_core::annot::AnnotationId(serial);
        let Some(mark) = self.annotations.get(id) else {
            return false;
        };
        let mut updated = mark.clone();
        updated.resolved = resolved;
        self.annotations.insert(updated);
        if let Some(comment) = self.comments.iter_mut().find(|comment| comment.nm == nm) {
            comment.resolved = resolved;
        }
        true
    }

    /// Edits the text halves of one Libellus mark in both places the UI shows
    /// them. Geometry and identity are untouched, so this needs no plan commit.
    pub fn set_comment_text(&mut self, nm: &str, author: String, body: String) -> bool {
        let Some(serial) = libellus_core::annot::parse_nm(nm) else {
            return false;
        };
        let id = libellus_core::annot::AnnotationId(serial);
        let Some(mark) = self.annotations.get(id).cloned() else {
            return false;
        };
        let mut updated = mark;
        updated.author = author.clone();
        updated.contents = body.clone();
        self.annotations.insert(updated);
        if let Some(comment) = self.comments.iter_mut().find(|comment| comment.nm == nm) {
            comment.author = author;
            comment.body = body;
        }
        true
    }

    /// What the next save will bake into this tab.
    ///
    /// A batch is visible only at history cursors at or before the current one.
    /// Undo therefore hides a staged watermark without deleting it, and Redo
    /// brings it back, in the same step as the plan change that surrounded it.
    pub fn staged_marks(&self) -> StagedMarks {
        let cursor = self.session.history().cursor();
        let mut staged = StagedMarks::default();
        for (index, batch) in &self.overlay_batches {
            if *index <= cursor {
                staged.extend(batch.clone());
            }
        }
        staged
    }

    /// Number of baked marks waiting for the next save, for the status label.
    pub fn staged_mark_count(&self) -> usize {
        let staged = self.staged_marks();
        staged.backgrounds.len() + staged.overlays.len() + staged.signatures.len()
    }

    /// Stages one dialog submission as one undo step.
    ///
    /// The plan itself is unchanged, but the no-op commit still records a
    /// history cursor. That cursor is the batch's key, so Undo and Redo need no
    /// second stack. A commit after an undo discards the batches on the branch
    /// just abandoned, matching what `History::push` does to plan snapshots.
    pub fn stage_marks(&mut self, batch: StagedMarks) -> Result<(), CoreError> {
        self.session.commit("stage baked marks", |model| Ok(model.clone()))?;
        let cursor = self.session.history().cursor();
        self.overlay_batches.retain(|index, _| *index <= cursor);
        self.overlay_batches
            .entry(cursor)
            .or_default()
            .extend(batch);
        Ok(())
    }

    /// Drops staged marks after a successful write-back.
    ///
    /// A baked mark is part of the file after that write; keeping its spec
    /// would let the next save bake it a second time. Undo cannot remove it,
    /// which is why the dialog warns before staging in the first place.
    pub fn clear_staged_marks(&mut self) {
        self.overlay_batches.clear();
    }

    /// Undo and redo stay here so a caller cannot step the plan without the
    /// cursor that decides which baked marks are visible.
    pub fn undo(&mut self) -> bool {
        self.session.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.session.redo()
    }
}

/// The open documents, in tab order, with one active.
#[derive(Debug, Default)]
pub struct Tabs {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    next_id: u64,
}

impl Tabs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a document as a new tab and makes it active.
    ///
    /// A new tab is always the one the user is looking at: opening a document
    /// behind the current one is a state with no gesture that asks for it.
    pub fn open(&mut self, model: DocumentModel) -> TabId {
        self.open_with_media(model, Vec::new())
    }

    /// Opens a document with the multimedia inventory its source produced.
    ///
    /// The source bytes are only available to the caller that opened the file,
    /// so that caller runs `libellus_core::media::inventory` once and passes the
    /// result here. A tab built from a plan alone has no inventory and says so.
    pub fn open_with_media(&mut self, model: DocumentModel, media: Vec<MediaItem>) -> TabId {
        self.next_id += 1;
        let id = TabId(self.next_id);
        let mut tab = Tab::new(id, model);
        tab.set_media_inventory(media);
        self.tabs.push(tab);
        self.active = Some(id);
        id
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter()
    }

    /// Clears every tab's page selection when the app leaves Organize. A
    /// selection kept in a background tab would still change what Ctrl+R means
    /// when that tab is activated later in Pages mode.
    pub fn clear_all_selections(&mut self) {
        for tab in &mut self.tabs {
            tab.clear_selection();
        }
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn active(&self) -> Option<TabId> {
        self.active
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        match self.active {
            Some(id) => self.get_mut(id),
            None => None,
        }
    }

    /// Makes `id` active. False when no such tab is open.
    pub fn activate(&mut self, id: TabId) -> bool {
        if self.tabs.iter().any(|tab| tab.id == id) {
            self.active = Some(id);
            true
        } else {
            false
        }
    }

    /// Moves the active tab by `step`, wrapping at both ends (`Mod+Tab`).
    ///
    /// A single-tab set is not a no-op by accident: cycling one tab must not
    /// deactivate it, so the wrap lands on the same tab and the return value says
    /// whether the active tab changed.
    pub fn cycle(&mut self, step: isize) -> bool {
        let count = self.tabs.len();
        if count == 0 {
            return false;
        }
        let current = self
            .tabs
            .iter()
            .position(|tab| Some(tab.id) == self.active)
            .unwrap_or(0);
        let next = (current as isize + step).rem_euclid(count as isize) as usize;
        self.active = Some(self.tabs[next].id);
        next != current
    }

    /// Closes one tab. True when a tab was removed.
    ///
    /// Closing the active tab activates its right-hand neighbour, or the new last
    /// tab when it was the rightmost. That is the rule every tabbed editor uses,
    /// and it is the one that keeps the close button under the pointer: activating
    /// the *previous* tab makes a second click close a different document than the
    /// one the user just dismissed. Closing the last tab leaves no active tab at
    /// all, which is what sends the shell back to Home.
    pub fn close(&mut self, id: TabId) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let was_active = self.active == Some(id);
        self.tabs.remove(index);

        if was_active {
            self.active = if self.tabs.is_empty() {
                None
            } else {
                let next = index.min(self.tabs.len() - 1);
                Some(self.tabs[next].id)
            };
        }
        true
    }

    pub fn close_active(&mut self) -> bool {
        match self.active {
            Some(id) => self.close(id),
            None => false,
        }
    }

    /// `(id, title, dirty)` per tab, for a strip that draws while the set is
    /// borrowed mutably elsewhere in the same frame.
    pub fn summaries(&self) -> Vec<(TabId, String, bool)> {
        self.tabs
            .iter()
            .map(|tab| (tab.id, tab.title(), tab.dirty()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libellus_core::geom::PdfRect;
    use libellus_core::media::{MediaItem, MediaKind};
    use libellus_core::ops;
    use libellus_core::plan::identity;
    use libellus_core::source::{SourceKey, SourceRef};

    fn model(name: &str, pages: u32) -> DocumentModel {
        let path = PathBuf::from(name);
        let source = SourceRef::new(SourceKey::of_path(&path), path, pages);
        identity(&[source])
    }

    #[test]
    fn opening_a_document_activates_it() {
        let mut tabs = Tabs::new();
        let first = tabs.open(model("a.pdf", 2));
        let second = tabs.open(model("b.pdf", 3));
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs.active(), Some(second));
        assert_ne!(first, second);
    }

    #[test]
    fn closing_the_active_tab_activates_its_right_hand_neighbour() {
        let mut tabs = Tabs::new();
        let first = tabs.open(model("a.pdf", 1));
        let second = tabs.open(model("b.pdf", 1));
        let third = tabs.open(model("c.pdf", 1));
        assert_eq!(tabs.active(), Some(third));

        assert!(tabs.close(second));
        assert_eq!(
            tabs.active(),
            Some(third),
            "the tab that moved into the closed one's place takes over"
        );

        assert!(tabs.close(third));
        assert_eq!(tabs.active(), Some(first), "the rightmost close falls back left");
    }

    #[test]
    fn closing_the_last_tab_leaves_no_active_tab() {
        let mut tabs = Tabs::new();
        let only = tabs.open(model("a.pdf", 1));
        assert!(tabs.close(only));
        assert!(tabs.is_empty());
        assert_eq!(tabs.active(), None, "no active tab is what sends the shell Home");
        assert!(tabs.active_tab().is_none());
        assert!(!tabs.close(only), "closing a tab that is gone is not an error");
    }

    #[test]
    fn closing_an_inactive_tab_leaves_the_active_one_alone() {
        let mut tabs = Tabs::new();
        let first = tabs.open(model("a.pdf", 1));
        let second = tabs.open(model("b.pdf", 1));
        assert!(tabs.close(first));
        assert_eq!(tabs.active(), Some(second));
    }

    #[test]
    fn cycling_wraps_and_reports_whether_it_moved() {
        let mut tabs = Tabs::new();
        let first = tabs.open(model("a.pdf", 1));
        let second = tabs.open(model("b.pdf", 1));
        assert_eq!(tabs.active(), Some(second));

        assert!(tabs.cycle(1));
        assert_eq!(tabs.active(), Some(first), "forward from the last wraps");
        assert!(tabs.cycle(-1));
        assert_eq!(tabs.active(), Some(second));

        let mut single = Tabs::new();
        single.open(model("a.pdf", 1));
        assert!(!single.cycle(1), "one tab cannot move");
        assert!(single.active().is_some());
    }

    #[test]
    fn each_tab_has_its_own_document_and_its_own_history() {
        let mut tabs = Tabs::new();
        let first = tabs.open(model("a.pdf", 2));
        let second = tabs.open(model("b.pdf", 2));

        let uid = tabs.get(first).unwrap().model().pages[0].uid;
        tabs.get_mut(first)
            .unwrap()
            .session_mut()
            .commit_infallible("rotate", |current| {
                ops::rotate(current, &[uid], Rotation::R90)
            })
            .expect("commit");

        assert_eq!(
            tabs.get(first).unwrap().model().pages[0].rotation,
            Rotation::R90
        );
        assert!(tabs.get(first).unwrap().dirty());
        assert_eq!(
            tabs.get(second).unwrap().model().pages[0].rotation,
            Rotation::R0,
            "a rotation in one tab must not reach another"
        );
        assert!(!tabs.get(second).unwrap().dirty());
        assert!(!tabs.get(second).unwrap().history().can_undo());
    }

    #[test]
    fn a_new_tab_starts_at_the_top_fitted_and_unrotated() {
        let mut tabs = Tabs::new();
        let id = tabs.open(model("a.pdf", 1));
        let tab = tabs.get(id).unwrap();
        assert_eq!(tab.scroll_offset(), 0.0);
        assert_eq!(tab.zoom(), Zoom::FitWidth);
        assert_eq!(tab.view_rotation(), Rotation::R0);
        assert!(tab.origin().is_none());
        assert_eq!(tab.title(), "a");
    }

    #[test]
    fn a_dirty_tab_title_carries_the_marker() {
        let mut tabs = Tabs::new();
        let id = tabs.open(model("a.pdf", 2));
        let uid = tabs.get(id).unwrap().model().pages[0].uid;
        tabs.get_mut(id)
            .unwrap()
            .session_mut()
            .commit_infallible("rotate", |current| {
                ops::rotate(current, &[uid], Rotation::R90)
            })
            .expect("commit");
        assert!(tabs.get(id).unwrap().title().starts_with('*'));
    }

    #[test]
    fn a_tab_keeps_the_core_multimedia_inventory() {
        let item = MediaItem {
            page: 2,
            kind: MediaKind::Screen,
            rect: Some(PdfRect::new(10.0, 20.0, 60.0, 70.0)),
            label: MediaKind::Screen.placeholder(),
        };
        let mut tabs = Tabs::new();
        let id = tabs.open_with_media(model("a.pdf", 2), vec![item.clone()]);
        assert_eq!(tabs.get(id).unwrap().media_inventory(), &[item]);
    }

    #[test]
    fn a_scroll_offset_that_is_not_a_number_is_refused() {
        let mut tabs = Tabs::new();
        let id = tabs.open(model("a.pdf", 1));
        let tab = tabs.get_mut(id).unwrap();
        tab.set_scroll_offset(120.0);
        assert_eq!(tab.scroll_offset(), 120.0);
        tab.set_scroll_offset(f64::NAN);
        assert_eq!(tab.scroll_offset(), 120.0, "a NaN must not poison the layout");
        tab.set_scroll_offset(-5.0);
        assert_eq!(tab.scroll_offset(), 0.0);
    }

    #[test]
    fn selection_keeps_identities_when_the_plan_moves() {
        let mut tabs = Tabs::new();
        let id = tabs.open(model("a.pdf", 5));
        let second = tabs.get(id).unwrap().model().pages[1].uid;
        tabs.get_mut(id).unwrap().select_only(second);

        let moved = {
            let tab = tabs.get(id).unwrap();
            ops::move_pages(tab.model(), &[second], 4)
        };
        tabs.get_mut(id)
            .unwrap()
            .session_mut()
            .commit_infallible("move", |_| moved)
            .expect("move");

        let tab = tabs.get(id).unwrap();
        assert_eq!(tab.selected_uids(), vec![second]);
        assert_eq!(tab.model().pages[4].uid, second);
    }

    #[test]
    fn a_range_selects_the_inclusive_span_in_plan_order() {
        let mut tabs = Tabs::new();
        let id = tabs.open(model("a.pdf", 6));
        let pages: Vec<Uid> = tabs.get(id).unwrap().model().pages.iter().map(|p| p.uid).collect();
        tabs.get_mut(id).unwrap().select_only(pages[1]);
        tabs.get_mut(id).unwrap().select_range(pages[4]);
        assert_eq!(tabs.get(id).unwrap().selected_uids(), pages[1..=4].to_vec());

        tabs.get_mut(id).unwrap().select_range(pages[2]);
        assert_eq!(tabs.get(id).unwrap().selected_uids(), pages[1..=2].to_vec());
    }

    #[test]
    fn pruning_comments_drops_marks_no_longer_in_the_file() {
        let comment = |nm: &str| CommentRecord {
            page: 1,
            nm: nm.to_string(),
            subtype: "Text".to_string(),
            author: String::new(),
            date: String::new(),
            body: String::new(),
            resolved: false,
            editable: true,
        };
        let mut tabs = Tabs::new();
        let id = tabs.open(model("a.pdf", 1));
        let tab = tabs.get_mut(id).unwrap();
        tab.set_comments(vec![comment("libellus:1"), comment("libellus:2")]);
        let live = BTreeSet::from(["libellus:2".to_string()]);
        tab.prune_comments(&live);
        assert_eq!(tab.comments()[0].nm, "libellus:2");
    }

    #[test]
    fn pruning_drops_identities_an_edit_removed() {
        let mut tabs = Tabs::new();
        let id = tabs.open(model("a.pdf", 3));
        let pages: Vec<Uid> = tabs.get(id).unwrap().model().pages.iter().map(|p| p.uid).collect();
        tabs.get_mut(id).unwrap().select_only(pages[1]);
        tabs.get_mut(id).unwrap().toggle_selection(pages[2]);

        let kept = {
            let tab = tabs.get(id).unwrap();
            ops::delete(tab.model(), &[pages[1]]).expect("delete one page")
        };
        tabs.get_mut(id)
            .unwrap()
            .session_mut()
            .commit_infallible("delete", |_| kept)
            .expect("commit");
        tabs.get_mut(id).unwrap().prune_selection();

        assert_eq!(tabs.get(id).unwrap().selected_uids(), vec![pages[2]]);
    }

    #[test]
    fn the_zoom_ladder_steps_and_clamps_at_both_ends() {
        assert_eq!(Zoom::Percent(100).next(), Zoom::Percent(125));
        assert_eq!(Zoom::Percent(100).previous(), Zoom::Percent(75));
        assert_eq!(Zoom::Percent(400).next(), Zoom::Percent(400));
        assert_eq!(Zoom::Percent(25).previous(), Zoom::Percent(25));
        assert_eq!(Zoom::Percent(130).next(), Zoom::Percent(150), "steps to the rung above");
        assert_eq!(Zoom::Percent(130).previous(), Zoom::Percent(125));
        assert_eq!(Zoom::FitWidth.next(), Zoom::Percent(100));
        assert_eq!(Zoom::FitWidth.reset(), Zoom::FitWidth);
        assert_eq!(Zoom::Percent(200).reset(), Zoom::FitWidth);
    }
}
