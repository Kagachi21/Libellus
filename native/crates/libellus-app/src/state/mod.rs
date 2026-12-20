//! The application state, and the one place a command is executed.
//!
//! `AppState` is an aggregate, not a singleton: `app.rs` owns exactly one and
//! passes `&mut` down. There is no global mutable state anywhere in this crate,
//! which is what lets the close rule, the registry predicates and the screen
//! routing be tested without a window.
//!
//! The frame order is the one `native/docs/ARCHITECTURE.md` §2.4 states — input,
//! then state, then paint — and it is enforced by the shape of this type rather
//! than by discipline: `run` is the only way a keystroke changes anything, and it
//! is called before any screen is drawn. A screen that mutated state while
//! painting would need a second `&mut`, and there is only one.
//!
//! Rendering is unavailable in three distinct ways, and the difference matters.
//! `Unbound` means no worker has reported yet, which is the state a window opens
//! in. `Available` means the render worker reported a bound library. `Unavailable`
//! carries the reason and is the only one of the three that shows the startup
//! panel, because showing "the library is missing" before anything has looked for
//! it would be a claim this code cannot support.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use eframe::egui;
use libellus_core::ai::{AiRefusal, LexiconBackend, PageText};
use libellus_core::annot::{self, Annotation, AnnotationId, CommentRecord, InkStroke, Rgb};
use libellus_core::background::{BackgroundFill, BackgroundSpec};
use libellus_core::compress::{CompressPreset, CompressSpec};
use libellus_core::crop::CropRequest;
use libellus_core::format::suggest_range_name;
use libellus_core::geom::{PageTransform, PdfPoint, PdfRect, Rotation};
use libellus_core::message::{Command, Event, RenderUnavailableReason};
use libellus_core::ops;
use libellus_core::preflight::{self, PreflightOptions};
use libellus_core::print::{Marks, NUp, Orientation, PrintJob, SheetSize};
use libellus_core::overlay::{
    self, BatesCounter, BatesSpec, HeaderFooterSpec, ImageStamp, NumberSpec, OverlaySpec,
    PageSelection, Placement, StampKind, TextStamp, WatermarkContent, WatermarkJobSpec,
};
use libellus_core::pdf::atomic::CollisionPolicy;
use libellus_core::pdf::metadata::InfoRead;
use libellus_core::pdf::encrypt::{EncryptionSpec, PermissionSet};
use libellus_core::pdf::save::Materialisation;
use libellus_core::pdf::sanitise::SanitiseSpec;
use libellus_core::pdf::xobject::{InputImage, JpegImage};
use libellus_core::pdf::PdfCtx;
use libellus_core::plan::{
    identity, next_uid, AnnotFootprint, DocumentModel, MetadataDraft, PageEntry, Uid,
};
use libellus_core::sign::QuickSign;
use libellus_core::source::{SourceKey, SourceRef};
use libellus_core::{
    export::job::{ExportFormat, ExportPage, ExportSpec},
    split::parse_ranges, CancelToken, CoreError, ErrorCode, JobKind, SaveMode, SourceStore,
};

use crate::format;
use crate::input::commands::{self, Availability, CommandContext, CommandId};
use crate::state::notifications::{NoticeKind, NotificationCenter};
use crate::state::prefs::Settings;
use crate::state::ui::{
    AssistantOperation, BatchFileResult, DocumentToolsSection, FindHit, MarkCapture, MarkKind,
    Modal, Mode, OverlayKind, ToolKind, UiState, View,
};
use crate::ui::dialogs::crop;
use crate::ui::tabs::{StagedMarks, Tab, TabId, Tabs};

pub mod cloud;
pub mod notifications;
pub mod prefs;
pub mod ui;

/// An empty author field takes the local profile name; a non-empty field is
/// the user's own edit and is left alone.
fn fill_author(current: &mut String, profile_name: &str) {
    if current.trim().is_empty() {
        *current = profile_name.trim().to_string();
    }
}

/// Whether a renderer is behind this window.
#[derive(Debug, Clone, PartialEq)]
pub enum RenderStatus {
    /// No worker has reported anything yet. This is where a window starts, and
    /// where it stays in a build with no render thread.
    Unbound,
    Available,
    Unavailable(RenderUnavailableReason),
}

/// What the shell is showing.
///
/// `StartupError` carries an owned reason rather than a borrow so the routing
/// function can be called while the caller holds `&mut AppState`. The clone happens
/// at most once a frame and only while the panel is up; a `Vec<PathBuf>` of four
/// entries is not worth a borrow-checker workaround at every call site.
#[derive(Debug, Clone, PartialEq)]
pub enum Screen {
    StartupError(RenderUnavailableReason),
    Home,
    Workspace,
}

/// What Escape did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeOutcome {
    /// Nothing was open or selected, so Escape is free for a widget to use.
    Nothing,
    /// A layer was dismissed; focus goes here when there is somewhere to put it.
    Consumed(Option<egui::Id>),
}

/// What running a command did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    Ran,
    /// Refused, with the reason the palette would show.
    Unavailable(Availability),
    /// The window should close.
    Quit,
    /// Enabled, but there was nothing for it to act on. A command that returns
    /// this while its predicate says it is available is a bug, and a test below
    /// says so.
    NothingToDo,
}

/// The one job the shell is showing. Jobs are serial in this build: a second
/// Save while the first is writing would put two writers on one store.
#[derive(Debug, Clone)]
pub struct RunningJob {
    pub id: libellus_core::JobId,
    pub cancel: CancelToken,
    /// `None` for a job that starts outside a tab, such as a merge from Home.
    pub tab: Option<TabId>,
    pub write_back: bool,
}

/// Writer instructions staged by the document-tools dialog.
///
/// None of these changes the page plan, so none belongs in `DocumentModel` or
/// in an undo snapshot. They travel with the next write through
/// `Materialisation`, exactly like crops and baked marks, and are cleared only
/// after a write-back succeeds: a failed write must leave them ready for the
/// next attempt.
#[derive(Debug, Clone, Default)]
pub struct PendingDocumentEdits {
    pub layer_changes: Vec<libellus_core::layers::LayerChange>,
    pub layer_pages: Option<PageSelection>,
    pub bookmarks: Vec<libellus_core::BookmarkEdit>,
    pub links: Vec<libellus_core::LinkSpec>,
    pub field_adds: Vec<libellus_core::form::FieldSpec>,
    pub field_fills: Vec<libellus_core::form::FieldFill>,
    /// FR-104 calculations staged from the Fields section.
    pub calcs: Vec<libellus_core::form::CalcSpec>,
    pub redactions: Vec<libellus_core::RedactionSpec>,
    pub image_redactions: Vec<libellus_core::ImageRedactionSpec>,
    pub signatures: Vec<libellus_core::SignatureSpec>,
    /// FR-93/FR-94 direct text replacements staged from the text edit dialog.
    pub edits: Vec<libellus_core::EditSpec>,
    /// FR-97 image edits staged from the image edit dialog.
    pub image_edits: Vec<libellus_core::ImageEditSpec>,
    /// FR-63 portfolio attachments staged from the attachments dialog.
    pub attachments: Vec<libellus_core::Attachment>,
}

/// Ink width in page points. It is fixed because the Markup dialog offers no
/// width field; a hidden preference would be a second source for the same fact.
const INK_STROKE_WIDTH: f64 = 2.0;

#[derive(Debug, Clone)]
enum MarkGeometry {
    Rect(PdfRect),
    Ink(Vec<PdfPoint>),
}

#[derive(Debug, Clone)]
struct MarkTarget {
    page: u32,
    uid: Uid,
    geometry: MarkGeometry,
}

#[derive(Debug)]
pub struct AppState {
    pub prefs: Settings,
    pub ui: UiState,
    pub tabs: Tabs,
    pub render: RenderStatus,
    /// Pinned source bytes for the open tabs. The render thread pins over the
    /// same root; two opens of one path agree on the key.
    pub sources: SourceStore,
    /// Commands the UI has decided on but has not handed to a worker yet.
    /// `app.rs` is the only drainer, which keeps channel ownership in one place.
    outbox: Vec<Command>,
    /// The path whose `Opened` reply is still expected. The event carries the
    /// path too, so a late reply can be checked rather than trusted.
    pending_open: Option<PathBuf>,
    /// Crops staged in the dialog. They travel with the next save, so a crop
    /// and a page operation are one atomic write rather than two.
    pending_crops: BTreeMap<u32, CropRequest>,
    /// Writer instructions staged by the document-tools dialog. Kept beside
    /// crops for the same reason: staging is not writing.
    pending_edits: PendingDocumentEdits,
    /// Scratch PNGs owned by a queued job. A platform input lives here from the
    /// moment it is captured until the job that read it reports `JobDone`, so a
    /// failed or cancelled job still deletes its own temporary file.
    scratch_pngs: BTreeMap<libellus_core::JobId, PathBuf>,
    pub job: Option<RunningJob>,
    /// The stop handle for the find pass in flight. Cancelling it at the app
    /// boundary is what lets the render thread drop an old query at the next
    /// page boundary instead of finishing every keystroke in the queue.
    search_cancel: Option<CancelToken>,
    /// Per-source passes still expected for the current generation. A document
    /// can mix sources, so one query fans out to several `Command::Search`s.
    search_pending: usize,
    /// The compare job's id. `RunningJob` records the slot but not what it is
    /// for, and a worker failure has no `ComparePrepared` to name the dialog —
    /// without this the failure would land only in the status bar behind it.
    compare_job: Option<libellus_core::JobId>,
    /// An "insert pages from file" request whose `Opened` reply is still
    /// expected. The render worker reads the second file for its page count and
    /// page boxes; this records where its pages go and which tab receives them.
    pending_insert: Option<PendingInsert>,
    /// Total pinned-source bytes of the document a compression job is
    /// compressing. Read again when the job reports its written size, so the
    /// report compares the same document before and after.
    pending_compress: Option<u64>,
    /// Destination of the OCR copy in flight. The render worker sends the
    /// fitted layer specs in `Event::OcrPrepared`; this is the path the job
    /// thread writes them to, and it is cleared when `JobDone` arrives.
    pending_ocr: Option<PathBuf>,
    /// Destination of the PDF/UA copy in flight. The dialog stays open so its
    /// notice can show the write result; this id is cleared when `JobDone` lands.
    pending_ua: Option<PathBuf>,
    /// The batch in flight (FR-70). The app drives it one file at a time; the
    /// rows it has collected live in `ui.batch.results` once the batch ends.
    batch_run: Option<BatchRun>,
    /// The one transport and token store for the window. Neither is serialised.
    pub cloud_runtime: cloud::CloudRuntime,
    /// The authorization attempt whose PKCE verifier and state are held in
    /// memory until the pasted code is redeemed. Never shown in the form.
    pub pending_cloud_auth: Option<cloud::CloudAuth>,
}

/// The batch in flight: which files remain, which one is being processed and
/// what each finished file produced.
#[derive(Debug)]
struct BatchRun {
    id: libellus_core::JobId,
    op: libellus_core::batch::BatchOp,
    inputs: Vec<PathBuf>,
    out_dir: PathBuf,
    /// Index of the next input to send.
    next: usize,
    /// Index of the input currently being prepared or written.
    active: Option<usize>,
    results: Vec<BatchFileResult>,
}

/// One queued insert. `pages` is `None` for every page of the source file;
/// `after` is the plan index the inserted run starts at (the page count for
/// "at the end").
#[derive(Debug)]
struct PendingInsert {
    path: PathBuf,
    pages: Option<Vec<u32>>,
    after: usize,
    tab: TabId,
}

impl AppState {
    pub fn new(prefs: Settings) -> Self {
        let ui = UiState::new(&prefs);
        Self {
            prefs,
            ui,
            tabs: Tabs::new(),
            render: RenderStatus::Unbound,
            sources: SourceStore::new(format::source_cache_dir()),
            outbox: Vec::new(),
            pending_open: None,
            pending_crops: BTreeMap::new(),
            pending_edits: PendingDocumentEdits::default(),
            scratch_pngs: BTreeMap::new(),
            job: None,
            search_cancel: None,
            search_pending: 0,
            compare_job: None,
            pending_insert: None,
            pending_compress: None,
            pending_ocr: None,
            pending_ua: None,
            batch_run: None,
            cloud_runtime: cloud::CloudRuntime::default(),
            pending_cloud_auth: None,
        }
    }

    /// Queues one worker command for `app.rs` to send this frame.
    pub fn queue(&mut self, command: Command) {
        self.outbox.push(command);
    }

    /// Takes every queued command, in the order the user asked for them.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.outbox)
    }

    /// Validates a typed path and queues the open.
    ///
    /// The check here is only about the path: whether the bytes are a readable
    /// PDF is the worker's question, and its answer arrives as `OpenFailed` with
    /// the error code and the sentence to show.
    pub fn queue_open(&mut self, path: &Path) -> Result<(), String> {
        if path.as_os_str().is_empty() {
            return Err("Type the full path to a PDF, or choose a recent file.".to_string());
        }
        if !path.exists() {
            return Err(format!("No file exists at {}.", path.display()));
        }
        if !path.is_file() {
            return Err(format!("{} is a folder, not a PDF.", path.display()));
        }
        self.pending_open = Some(path.to_path_buf());
        self.ui.open_notice = None;
        self.queue(Command::Open {
            path: path.to_path_buf(),
            password: None,
        });
        Ok(())
    }

    /// Stages a crop for the next save. The write path validates the rectangle
    /// against the output page, so this side only records the request.
    pub fn stage_crop(&mut self, pages: &[u32], request: CropRequest) {
        for index in pages {
            self.pending_crops.insert(*index, request);
        }
    }

    pub fn clear_crop(&mut self) {
        self.pending_crops.clear();
    }

    /// Opens the find bar and starts the first pass.
    ///
    /// Opening a bar with an empty query is a valid state: it shows the input
    /// and the next action, and queues nothing until the user types.
    pub fn open_find(&mut self, focus: Option<egui::Id>) {
        if !self.ui.find.open {
            self.ui.find.open = true;
            self.ui.find.return_focus = focus;
            self.ui.find.focus_pending = true;
        }
        self.queue_search();
    }

    /// Closes the find bar, stops its pass and returns focus to its invoker.
    pub fn close_find(&mut self) -> Option<egui::Id> {
        self.ui.find.open = false;
        self.drop_find_results();
        self.ui.find.return_focus.take()
    }

    /// Cancels the current pass and invalidates every reply still in flight.
    fn drop_find_results(&mut self) {
        if let Some(token) = self.search_cancel.take() {
            token.cancel();
        }
        self.ui.find.generation = self.ui.find.generation.wrapping_add(1);
        self.search_pending = 0;
        self.ui.find.hits.clear();
        self.ui.find.current = 0;
        self.ui.find.scanning = false;
        self.ui.find.status.clear();
    }

    /// Queues one search command per source in the active plan.
    ///
    /// `Command::Search` addresses one pinned source, because text extraction
    /// goes through one pdfium document at a time. Grouping here means a plan
    /// that joins three files still gets one ordered result list: results are
    /// appended as pages arrive, and the generation filters stale ones out.
    pub fn queue_search(&mut self) {
        self.drop_find_results();
        if !self.ui.find.open {
            return;
        }
        let text = self.ui.find.query.trim().to_string();
        if text.is_empty() {
            return;
        }

        let mut groups: Vec<(SourceKey, Vec<u32>)> = Vec::new();
        if let Some(tab) = self.active_tab() {
            for (index, page) in tab.model().pages.iter().enumerate() {
                let existing = groups
                    .iter()
                    .position(|(key, _)| key == &page.source_key);
                match existing {
                    Some(slot) => groups[slot].1.push(index as u32),
                    None => groups.push((page.source_key.clone(), vec![index as u32])),
                }
            }
        }
        if groups.is_empty() {
            self.ui.find.status = "Open a document before searching.".to_string();
            return;
        }

        let generation = self.ui.find.generation;
        let case_sensitive = self.ui.find.case_sensitive;
        let cancel = CancelToken::new();
        self.search_cancel = Some(cancel.clone());
        self.search_pending = groups.len();
        self.ui.find.scanning = true;
        self.ui.find.status = format!("Searching for {text}...");
        for (key, pages) in groups {
            self.queue(Command::Search {
                key,
                pages,
                query: text.clone(),
                case_sensitive,
                generation,
                cancel: cancel.clone(),
            });
        }
    }

    /// Drops UI state that belongs to the page being viewed right now.
    ///
    /// A drag and an inline comment edit carry page or mark identities from the
    /// active tab. Keeping either across a tab switch would let the next frame
    /// apply it to a document that has the same serials but different marks.
    pub fn clear_transient_ui(&mut self) {
        self.ui.comment_edit_nm = None;
        self.ui.mark_capture = MarkCapture::default();
        self.ui.annotate_drawing = false;
        // Find results name source page indices from the previous tab. Keeping
        // them would highlight the wrong page after a tab switch, so the bar
        // starts again on the document that is now active.
        self.drop_find_results();
        if self.ui.find.open {
            self.queue_search();
        }
    }

    pub fn activate_tab(&mut self, id: TabId) {
        self.tabs.activate(id);
        self.clear_transient_ui();
    }

    pub fn close_tab(&mut self, id: TabId) {
        self.tabs.close(id);
        self.clear_transient_ui();
        if self.tabs.is_empty() && self.ui.find.open {
            let _ = self.close_find();
        }
    }

    /// How many output pages have a crop waiting for the next save.
    pub fn staged_crop_count(&self) -> usize {
        self.pending_crops.len()
    }

    /// Prepares the Save dialog.
    ///
    /// Save with no origin behaves as Save a copy, which is the honest answer
    /// for a document built by a tool: there is no file this save could write
    /// back to. A copy seed gets a `_copy` name so the first Enter cannot
    /// overwrite the original.
    pub fn open_save(&mut self, copy: bool, focus: Option<egui::Id>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let is_copy = copy || tab.origin().is_none();
        let destination = match tab.origin() {
            Some(origin) if is_copy => copy_destination(origin),
            Some(origin) => origin.to_path_buf(),
            None => {
                let directory = self
                    .prefs
                    .last_save_dir
                    .clone()
                    .or_else(|| self.prefs.last_open_dir.clone())
                    .unwrap_or_default();
                directory.join(format!("{}.pdf", tab.model().display_title()))
            }
        };
        self.ui.save_path = destination.to_string_lossy().into_owned();
        self.ui.save_copy = is_copy;
        self.ui.save_policy = if is_copy {
            CollisionPolicy::KeepBoth
        } else {
            CollisionPolicy::Replace
        };
        self.ui.save_notice = None;
        self.ui.open_modal(Modal::Save, focus);
    }

    /// Prepares the Crop dialog with an empty margin form.
    ///
    /// No values are seeded from `PageBox`: it carries a size, not the media
    /// box's origin, and a guessed origin would crop the wrong rectangle. The
    /// margins are resolved against the real page in `CropRequest::resolve`.
    pub fn open_crop(&mut self, focus: Option<egui::Id>) {
        self.ui.crop_pages.clear();
        self.ui.crop_left.clear();
        self.ui.crop_top.clear();
        self.ui.crop_right.clear();
        self.ui.crop_bottom.clear();
        self.ui.crop_reset = false;
        self.ui.crop_notice = None;
        self.ui.open_modal(Modal::Crop, focus);
    }

    /// Prepares the Markup dialog with the selected output pages, or page 1.
    ///
    /// The page field is 1-based like the Crop dialog. Leaving it blank in the
    /// form is a validation error, not "every page": a mark added to a hundred
    /// pages by one Enter is not a mistake a user can easily undo.
    pub fn open_annotate(&mut self, focus: Option<egui::Id>) {
        let pages = self
            .active_tab()
            .map(|tab| {
                tab.selected_uids()
                    .iter()
                    .filter_map(|uid| tab.model().index_of(*uid))
                    .map(|index| (index + 1).to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.ui.annotate_pages = if pages.is_empty() {
            "1".to_string()
        } else {
            pages.join(",")
        };
        self.ui.annotate_notice = None;
        fill_author(&mut self.ui.annotate_author, &self.prefs.profile_name);
        self.ui.open_modal(Modal::Annotate, focus);
    }

    /// Prepares the one overlay dialog.
    ///
    /// A page selection seeds the page field; an empty selection means every
    /// page, which is the ordinary answer for a watermark and the one a reader
    /// expects for a header or footer. The rest of the form is kept between
    /// openings so a correction does not start from blank fields.
    pub fn open_overlay(&mut self, focus: Option<egui::Id>) {
        let pages = self
            .active_tab()
            .map(|tab| {
                tab.selected_uids()
                    .iter()
                    .filter_map(|uid| tab.model().index_of(*uid))
                    .map(|index| (index + 1).to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.ui.overlay.pages = pages.join(",");
        self.ui.overlay.notice = None;
        fill_author(&mut self.ui.overlay.sign_name, &self.prefs.profile_name);
        self.ui.open_modal(Modal::Overlay, focus);
    }

    /// Switches the studio sidebar's view.
    pub fn show_view(&mut self, view: View) {
        self.ui.studio.view = view;
        self.ui.studio.toast = None;
    }

    /// Opens the overlay dialog with one kind preselected.
    pub fn open_overlay_kind(&mut self, kind: OverlayKind) {
        self.ui.overlay.kind = kind;
        self.ui.overlay.font_size = kind.default_font_size().to_string();
        self.open_overlay(None);
    }

    /// Opens the direct text edit dialog (FR-93) and loads page 1's blocks.
    pub fn open_text_edit(&mut self, focus: Option<egui::Id>) {
        self.ui.text_edit.notice = None;
        self.ui.open_modal(Modal::EditText, focus);
        self.load_text_edit_page();
    }

    /// Loads the FR-92 paragraph blocks for the page typed in the dialog.
    ///
    /// The layout is built from the text the render worker extracted for that
    /// source page. When the tab has no text for the page yet, one extraction
    /// is queued and the dialog waits for `TextExtracted`; the app never
    /// clusters glyphs into blocks on its own.
    pub fn load_text_edit_page(&mut self) {
        if self.active_tab().is_none() {
            self.ui.text_edit.blocks.clear();
            self.ui.text_edit.selected = None;
            self.ui.text_edit.loading = false;
            self.ui.text_edit.notice = Some("Open a document first.".to_string());
            return;
        }
        let page_number = match self.ui.text_edit.page.trim().parse::<u32>() {
            Ok(value) if value >= 1 => value,
            _ => {
                self.ui.text_edit.blocks.clear();
                self.ui.text_edit.selected = None;
                self.ui.text_edit.loading = false;
                self.ui.text_edit.notice =
                    Some("Page must be a whole number starting at 1.".to_string());
                return;
            }
        };
        let loaded = {
            let tab = self.active_tab().expect("checked above");
            let page_count = tab.model().page_count();
            match tab
                .model()
                .pages
                .get(page_number.saturating_sub(1) as usize)
            {
                None => Err(format!(
                    "Page {page_number} does not exist; this document has {page_count} page(s)."
                )),
                Some(entry) => {
                    let source_index = entry.source_index;
                    let key = entry.source_key.clone();
                    let cached = tab.text(source_index).to_vec();
                    Ok((source_index, key, cached))
                }
            }
        };
        let (source_index, key, cached) = match loaded {
            Ok(value) => value,
            Err(message) => {
                self.ui.text_edit.blocks.clear();
                self.ui.text_edit.selected = None;
                self.ui.text_edit.loading = false;
                self.ui.text_edit.notice = Some(message);
                return;
            }
        };
        self.ui.text_edit.source_index = Some(source_index);
        self.ui.text_edit.notice = None;
        if cached.is_empty() {
            self.ui.text_edit.blocks.clear();
            self.ui.text_edit.selected = None;
            self.ui.text_edit.loading = true;
            let generation = self
                .active_tab_mut()
                .map(|tab| tab.next_text_generation())
                .unwrap_or(0);
            self.queue(Command::ExtractText {
                key,
                index: source_index,
                generation,
            });
            return;
        }
        self.apply_text_edit_blocks(&cached);
    }

    /// Turns extracted lines into the paragraph list the dialog shows.
    fn apply_text_edit_blocks(&mut self, lines: &[libellus_core::TextLine]) {
        match libellus_core::layout::blocks(lines) {
            Ok(blocks) => {
                if self
                    .ui
                    .text_edit
                    .selected
                    .is_some_and(|index| index >= blocks.len())
                {
                    self.ui.text_edit.selected = None;
                }
                if blocks.is_empty() {
                    self.ui.text_edit.notice = Some(
                        "No selectable text was found on this page. If it is a scan, make it searchable (OCR) first."
                            .to_string(),
                    );
                }
                self.ui.text_edit.blocks = blocks;
                self.ui.text_edit.loading = false;
            }
            Err(error) => {
                self.ui.text_edit.blocks.clear();
                self.ui.text_edit.selected = None;
                self.ui.text_edit.loading = false;
                self.ui.text_edit.notice = Some(error.user_message());
            }
        }
    }

    /// Chooses one block and seeds the fields from its current text and size.
    pub fn select_text_edit_block(&mut self, index: usize) {
        let Some(block) = self.ui.text_edit.blocks.get(index).cloned() else {
            return;
        };
        let size = block.font.size_pt;
        let size_text = if (size - size.round()).abs() < 0.005 {
            format!("{}", size.round())
        } else {
            format!("{size:.2}")
        };
        self.ui.text_edit.selected = Some(index);
        self.ui.text_edit.text = block.text.clone();
        self.ui.text_edit.font_size = size_text;
        self.ui.text_edit.notice = None;
    }

    /// Stages one block replacement for the next Save.
    ///
    /// Every value is validated here, before anything is staged: a half-typed
    /// size or a malformed colour comes back as a sentence for the dialog, and
    /// a refusal leaves the staged list untouched.
    pub fn stage_text_edit(&mut self) -> Result<(), String> {
        let Some(tab) = self.active_tab() else {
            return Err("Open a document first.".to_string());
        };
        let page_number = self
            .ui
            .text_edit
            .page
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|value| *value >= 1)
            .ok_or_else(|| "Page must be a whole number starting at 1.".to_string())?;
        if page_number as usize > tab.model().page_count() {
            return Err(format!(
                "Page {page_number} does not exist; this document has {} page(s).",
                tab.model().page_count()
            ));
        }
        let selected = self
            .ui
            .text_edit
            .selected
            .ok_or_else(|| "Choose a text block to replace.".to_string())?;
        let block = self
            .ui
            .text_edit
            .blocks
            .get(selected)
            .cloned()
            .ok_or_else(|| "The chosen block is not on this page. Load the page again.".to_string())?;

        let font_size = match self.ui.text_edit.font_size.trim() {
            "" => None,
            text => {
                let value = text
                    .parse::<f64>()
                    .map_err(|_| "Font size must be a number of points.".to_string())?;
                if !value.is_finite() || value <= 0.0 || value > 1000.0 {
                    return Err("Font size must be between 0 and 1000 points.".to_string());
                }
                Some(value)
            }
        };
        let fill = match self.ui.text_edit.colour.trim() {
            "" => None,
            text => Some(
                Rgb::parse_hex(text)
                    .ok_or_else(|| "Colour must be #RRGGBB, for example #1F2937.".to_string())?,
            ),
        };
        let face_name = self.ui.text_edit.font_name.trim().to_string();
        let face_path = self.ui.text_edit.font_path.trim().to_string();
        let font_face = match (face_name.is_empty(), face_path.is_empty()) {
            (true, true) => None,
            (false, false) => {
                let path = PathBuf::from(&face_path);
                if !path.is_file() {
                    return Err(format!(
                        "{} is not a font file. Supply a TrueType (.ttf) file.",
                        path.display()
                    ));
                }
                Some(libellus_core::FontFace {
                    name: face_name,
                    path,
                })
            }
            _ => {
                return Err(
                    "A custom font needs both a face name and a TrueType file.".to_string(),
                )
            }
        };

        let spec = libellus_core::EditSpec {
            page: page_number,
            block: block.index.saturating_add(1),
            text: self.ui.text_edit.text.clone(),
            block_model: block,
            font_face,
            font_size,
            fill,
            align: self.ui.text_edit.align,
        };
        self.pending_edits.edits.push(spec);
        self.ui.text_edit.notice = Some(
            "Text edit staged for the next Save. The block is not changed until then."
                .to_string(),
        );
        Ok(())
    }

    /// Opens document tools at one section.
    pub fn open_document_tools_section(&mut self, section: DocumentToolsSection) {
        self.ui.document_tools.section = section;
        self.open_document_tools(None);
    }

    /// Flips between the light and dark themes from the topbar button.
    pub fn toggle_theme(&mut self) {
        let dark = crate::theme::is_dark(self.prefs.theme);
        self.prefs.theme = if dark {
            crate::state::prefs::ThemeChoice::Light
        } else {
            crate::state::prefs::ThemeChoice::Dark
        };
    }

    /// Records a notification and makes it the current status line.
    ///
    /// The one writer for both: the bell's list and the status line cannot
    /// disagree because every message goes through here. A refusal is `Info`,
    /// a finished job is `Success`, a failure is `Error`.
    pub fn notify(&mut self, kind: NoticeKind, message: impl Into<String>) {
        let message = message.into();
        if message.trim().is_empty() {
            return;
        }
        self.ui
            .notifications
            .push(kind, message.clone(), crate::format::now_ms());
        self.ui.notice = Some(message);
    }

    /// Opens the notification centre and marks every entry read.
    pub fn open_notifications(&mut self, focus: Option<egui::Id>) {
        self.ui.notifications.mark_all_read();
        self.ui.open_modal(Modal::Notifications, focus);
    }

    /// Opens a recent file, or reports why it cannot be opened.
    pub fn open_path(&mut self, path: &Path) {
        if let Err(notice) = self.queue_open(path) {
            self.notify(NoticeKind::Error, notice.clone());
            self.ui.studio.toast = Some(notice);
        }
    }

    fn tool_default_dir(&self) -> PathBuf {
        self.prefs
            .last_save_dir
            .clone()
            .or_else(|| self.prefs.last_open_dir.clone())
            .or_else(|| {
                self.active_tab()
                    .and_then(|tab| tab.origin())
                    .and_then(|path| path.parent())
                    .map(Path::to_path_buf)
            })
            .unwrap_or_default()
    }

    fn output_stem(&self) -> String {
        let raw = self
            .active_tab()
            .map(|tab| tab.model().display_title())
            .unwrap_or_else(|| "document".to_string());
        raw.chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                    character
                } else {
                    '_'
                }
            })
            .collect()
    }

    fn tool_output_path(&self, suffix: &str) -> PathBuf {
        self.tool_default_dir()
            .join(format!("{}_{suffix}.pdf", self.output_stem()))
    }

    fn validate_output_path(path: &Path, label: &str) -> Result<(), String> {
        if path.as_os_str().is_empty() {
            return Err(format!("Type the {label} path."));
        }
        if path.is_dir() {
            return Err(format!("{} is a folder, not a PDF path.", path.display()));
        }
        let Some(parent) = path.parent() else {
            return Err("Choose a destination inside an existing folder.".to_string());
        };
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(format!("The folder {} does not exist.", parent.display()));
        }
        Ok(())
    }

    /// One DPI shared by the file, capture, clipboard and scanner routes.
    ///
    /// The range comes from core, so a form cannot accept a DPI the writer
    /// would refuse later. The same sentence is used by every route because the
    /// answer to a bad number does not depend on where the pixels came from.
    fn parse_dpi(text: &str) -> Result<u16, String> {
        let message = format!(
            "DPI must be a whole number between {} and {}.",
            libellus_core::limits::EXPORT_DPI_MIN,
            libellus_core::limits::EXPORT_DPI_MAX
        );
        let dpi = text.trim().parse::<u16>().map_err(|_| message.clone())?;
        if !(libellus_core::limits::EXPORT_DPI_MIN..=libellus_core::limits::EXPORT_DPI_MAX)
            .contains(&dpi)
        {
            return Err(message);
        }
        Ok(dpi)
    }

    /// Opens the Tools dialog at `kind`.
    ///
    /// Merge can start from Home. The other tools seed their destination from
    /// the active tab; if no tab is open the path fields stay empty and the Run
    /// button says why they cannot proceed.
    pub fn open_tools(&mut self, kind: ToolKind, focus: Option<egui::Id>) {
        let merge_output = if self.ui.tools.merge_output.is_empty() {
            Some(self.tool_output_path("merged").to_string_lossy().into_owned())
        } else {
            None
        };
        let split_dir = if self.ui.tools.split_dir.is_empty() {
            Some(self.tool_default_dir().to_string_lossy().into_owned())
        } else {
            None
        };
        let compress_output = if self.ui.tools.compress_output.is_empty() {
            Some(
                self.tool_output_path("compressed")
                    .to_string_lossy()
                    .into_owned(),
            )
        } else {
            None
        };

        let mut metadata_values: Option<([String; 5], String)> = None;
        let mut metadata_output = None;
        let mut sanitise_output = None;
        if matches!(kind, ToolKind::Metadata | ToolKind::Sanitise) {
            let source = self
                .active_tab()
                .and_then(|tab| tab.source_info().cloned())
                .unwrap_or_default();
            let draft = self
                .active_tab()
                .map(|tab| tab.model().metadata.clone())
                .unwrap_or_default();
            let keyword_text = if source.keywords.is_empty() {
                draft.keywords_joined()
            } else {
                source.keywords.join(", ")
            };
            let values = [
                source.title.clone().or_else(|| draft.title.clone()).unwrap_or_default(),
                source.author.clone().or_else(|| draft.author.clone()).unwrap_or_default(),
                source.subject.clone().or_else(|| draft.subject.clone()).unwrap_or_default(),
                keyword_text,
                source.creator.clone().or_else(|| draft.creator.clone()).unwrap_or_default(),
            ];
            metadata_values = Some((values, source.producer.unwrap_or_default()));
            if self.ui.tools.metadata_output.is_empty() {
                metadata_output = Some(
                    self.tool_output_path("metadata")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            if self.ui.tools.sanitise_output.is_empty() {
                sanitise_output = Some(
                    self.tool_output_path("sanitised")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }

        let tools = &mut self.ui.tools;
        tools.kind = kind;
        tools.notice = None;
        if let Some(path) = merge_output {
            tools.merge_output = path;
        }
        if let Some(path) = split_dir {
            tools.split_dir = path;
        }
        if let Some(path) = compress_output {
            tools.compress_output = path;
        }
        if let Some((values, producer)) = metadata_values {
            tools.metadata_original = values.clone();
            tools.metadata_value = values;
            tools.metadata_producer = producer;
        }
        if let Some(path) = metadata_output {
            tools.metadata_output = path;
        }
        if let Some(path) = sanitise_output {
            tools.sanitise_output = path;
        }
        self.ui.open_modal(Modal::Tools, focus);
    }

    /// Prepares the image import dialog. The output name is seeded once so an
    /// Enter on a fresh form does not target the source PDF.
    pub fn open_import(&mut self, focus: Option<egui::Id>) {
        if self.ui.import.output.is_empty() {
            self.ui.import.output = self
                .tool_default_dir()
                .join(format!("{}_from-image.pdf", self.output_stem()))
                .to_string_lossy()
                .into_owned();
        }
        self.ui.import.notice = None;
        self.ui.open_modal(Modal::Import, focus);
    }

    /// Prepares the Office → PDF dialog (FR-109).
    ///
    /// The converter path comes from `import.converter` when the form has none,
    /// and the output name follows the input until the user edits it.
    pub fn open_office(
        &mut self,
        focus: Option<egui::Id>,
        expected: Option<libellus_core::OfficeFormat>,
    ) {
        self.ui.office.expected = expected;
        if self.ui.office.converter.trim().is_empty() {
            if let Some(path) = &self.prefs.import_converter {
                self.ui.office.converter = path.to_string_lossy().into_owned();
            }
        }
        if self.ui.office.output.trim().is_empty() || !self.ui.office.output_edited {
            self.ui.office.output = Self::suggest_office_output(&self.ui.office.input);
        }
        self.ui.office.notice = None;
        self.ui.open_modal(Modal::Office, focus);
    }

    /// The PDF path offered beside an Office input path: the same folder and
    /// stem with a `.pdf` extension. An empty input suggests nothing.
    pub fn suggest_office_output(input: &str) -> String {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        Path::new(trimmed)
            .with_extension("pdf")
            .to_string_lossy()
            .into_owned()
    }

    /// Queues one Office file through the user's converter (FR-109).
    ///
    /// Every refusal happens here, before a job exists: an unsupported or
    /// non-Office extension, a missing converter binary and a bad output path
    /// all come back as sentences for the dialog, and none of them leaves an
    /// empty job slot behind. The converter that passed validation is saved to
    /// `import.converter` so the next run starts with it.
    pub fn queue_office_import(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let input = PathBuf::from(self.ui.office.input.trim());
        if input.as_os_str().is_empty() {
            return Err("Type the path to a DOCX, XLSX or PPTX file.".to_string());
        }
        if !input.is_file() {
            return Err(format!(
                "{} is not a file that can be imported.",
                input.display()
            ));
        }
        let format = libellus_core::OfficeFormat::from_path(&input)
            .map_err(|refusal| refusal.message())?;
        if let Some(expected) = self.ui.office.expected {
            if expected != format {
                return Err(format!(
                    "{} is a {}. This route converts a {}; use the Office -> PDF dialog for the other format.",
                    input.display(),
                    format.label(),
                    expected.label()
                ));
            }
        }
        let converter_text = self.ui.office.converter.trim().to_string();
        let converter = libellus_core::ConverterSpec::new(Path::new(&converter_text))
            .map_err(|error| format!("{}: {}", format.label(), error.message))?;
        let output = PathBuf::from(self.ui.office.output.trim());
        Self::validate_output_path(&output, "output")?;
        let policy = if self.ui.office.keep_both {
            CollisionPolicy::KeepBoth
        } else {
            CollisionPolicy::Replace
        };
        let converter_program = converter.program().to_path_buf();
        self.prefs.import_converter = Some(converter_program.clone());
        self.queue_tool_job(
            None,
            JobKind::OfficeToPdf {
                input,
                format,
                converter: converter_program,
                output,
                policy,
                work_root: format::source_cache_dir().join("office-import"),
            },
        )?;
        self.ui.office.notice = None;
        Ok(())
    }

    /// Queues one saved image through `images_to_pdf`.
    ///
    /// The dialog decodes nothing: reading PNG bytes, choosing the codec and
    /// building the page all belong to the core entry point screenshot and
    /// scanner import use.
    pub fn queue_image_import(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let input = PathBuf::from(self.ui.import.input.trim());
        if input.as_os_str().is_empty() {
            return Err("Type the path to a saved PNG image.".to_string());
        }
        if !input.is_file() {
            return Err(format!("{} is not a file that can be imported.", input.display()));
        }
        let output = PathBuf::from(self.ui.import.output.trim());
        Self::validate_output_path(&output, "output")?;
        let dpi = Self::parse_dpi(&self.ui.import.dpi)?;
        let policy = if self.ui.import.keep_both {
            CollisionPolicy::KeepBoth
        } else {
            CollisionPolicy::Replace
        };
        self.queue_tool_job(
            None,
            JobKind::ImagesToPdf {
                input,
                output,
                dpi,
                policy,
                cache_root: format::source_cache_dir(),
                cleanup: libellus_core::ScanCleanup::NONE,
            },
        )
    }

    /// Opens the capture dialog with a fresh output name.
    ///
    /// A capture is a new document, so it never writes back to an open tab. The
    /// output starts empty: a name guessed from the active document could be
    /// mistaken for a page being added to that document.
    pub fn open_capture(&mut self, focus: Option<egui::Id>) {
        self.ui.capture.notice = None;
        self.ui.open_modal(Modal::Capture, focus);
    }

    /// Captures the screen to a scratch PNG and queues it through `ImagesToPdf`.
    ///
    /// The OS utility runs here, before a job exists: a capture that cannot be
    /// made must leave no empty job slot behind. Once the PNG exists, the job
    /// owns it and `JobDone` deletes it.
    pub fn queue_capture(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let output = PathBuf::from(self.ui.capture.output.trim());
        Self::validate_output_path(&output, "output")?;
        let dpi = Self::parse_dpi(&self.ui.capture.dpi)?;
        let scratch = libellus_core::scratch_png("capture");
        libellus_core::capture_to_png(&scratch).map_err(|error| error.user_message())?;
        self.queue_platform_image(
            scratch,
            output,
            dpi,
            CollisionPolicy::KeepBoth,
            libellus_core::ScanCleanup::NONE,
        )?;
        self.ui.capture.notice = None;
        Ok(())
    }

    /// Copies an image from the clipboard to a scratch PNG and queues it.
    ///
    /// Uses the import dialog's output and DPI so the two image routes do not
    /// keep separate copies of the same settings. An empty clipboard is a form
    /// error with the reason from core, not an empty document.
    pub fn queue_clipboard_import(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let output = PathBuf::from(self.ui.import.output.trim());
        Self::validate_output_path(&output, "output")?;
        let dpi = Self::parse_dpi(&self.ui.import.dpi)?;
        let scratch = libellus_core::scratch_png("clipboard");
        libellus_core::clipboard_image_to_png(&scratch).map_err(|error| error.user_message())?;
        let policy = if self.ui.import.keep_both {
            CollisionPolicy::KeepBoth
        } else {
            CollisionPolicy::Replace
        };
        self.queue_platform_image(
            scratch,
            output,
            dpi,
            policy,
            libellus_core::ScanCleanup::NONE,
        )?;
        self.ui.import.notice = None;
        Ok(())
    }

    /// Opens the scanner dialog and refreshes its device list.
    pub fn open_scan(&mut self, focus: Option<egui::Id>) {
        self.ui.scan.output = if self.ui.scan.output.trim().is_empty() {
            self.tool_output_path("scan").to_string_lossy().into_owned()
        } else {
            self.ui.scan.output.clone()
        };
        self.refresh_scanners();
        self.ui.open_modal(Modal::Scan, focus);
    }

    /// Asks core for the platform's scanner list.
    ///
    /// A refusal is shown in the dialog with its own sentence. The previous
    /// list stays visible so the user can see what the last successful refresh
    /// found, rather than an empty picker that claims the machine has none.
    pub fn refresh_scanners(&mut self) {
        match libellus_core::list_scanners() {
            Ok(devices) => {
                if self.ui.scan.device.trim().is_empty() {
                    // The first device is a visible selection in the combo box,
                    // not a hidden default the user could mistake for a choice.
                    if let Some(device) = devices.first() {
                        self.ui.scan.device = device.id.clone();
                    }
                }
                self.ui.scan.devices = devices;
                self.ui.scan.notice = None;
            }
            Err(error) => {
                self.ui.scan.notice = Some(error.user_message());
            }
        }
    }

    /// Scans one page to a scratch PNG and queues it through `ImagesToPdf`.
    pub fn queue_scan(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let device = self.ui.scan.device.trim();
        if device.is_empty() {
            return Err("Choose a scanner from the list, or refresh the list.".to_string());
        }
        let output = PathBuf::from(self.ui.scan.output.trim());
        Self::validate_output_path(&output, "output")?;
        let dpi = Self::parse_dpi(&self.ui.scan.dpi)?;
        let scratch = libellus_core::scratch_png("scan");
        libellus_core::scan_page_png(device, dpi, &scratch)
            .map_err(|error| error.user_message())?;
        let policy = if self.ui.scan.keep_both {
            CollisionPolicy::KeepBoth
        } else {
            CollisionPolicy::Replace
        };
        let cleanup = self.ui.scan.cleanup();
        self.queue_platform_image(scratch, output, dpi, policy, cleanup)?;
        self.ui.scan.notice = None;
        Ok(())
    }

    /// Queues one scratch PNG through the one images-to-PDF job.
    ///
    /// `queue_tool_job` owns job allocation; this records the PNG beside the
    /// job id it just allocated so cleanup has one owner. A file the user chose
    /// is never recorded here and is never deleted by the app.
    fn queue_platform_image(
        &mut self,
        scratch: PathBuf,
        output: PathBuf,
        dpi: u16,
        policy: CollisionPolicy,
        cleanup: libellus_core::ScanCleanup,
    ) -> Result<(), String> {
        self.queue_tool_job(
            None,
            JobKind::ImagesToPdf {
                input: scratch.clone(),
                output,
                dpi,
                policy,
                cache_root: format::source_cache_dir(),
                cleanup,
            },
        )?;
        if let Some(job) = self.job.as_ref() {
            self.scratch_pngs.insert(job.id, scratch);
        }
        Ok(())
    }

    /// Prepares the export dialog at `format`.
    ///
    /// A page selection seeds the range; an empty selection means every page.
    /// The output keeps a path the user typed unless it still names the format
    /// the dialog was opened with before.
    pub fn open_export(&mut self, format: ExportFormat, focus: Option<egui::Id>) {
        let pages = self
            .active_tab()
            .map(|tab| {
                tab.selected_uids()
                    .iter()
                    .filter_map(|uid| tab.model().index_of(*uid))
                    .map(|index| (index + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        let previous = ExportFormat::parse(&self.ui.export.format).map(|format| format.extension());
        let next = format.extension();
        let replace_output = self.ui.export.output.is_empty()
            || previous
                .map(|old| self.ui.export.output.ends_with(&format!(".{old}")))
                .unwrap_or(false);
        let destination = if replace_output {
            Some(self.export_destination(format))
        } else {
            None
        };
        let form = &mut self.ui.export;
        form.format = next.to_string();
        form.pages = pages;
        form.notice = None;
        if let Some(path) = destination {
            form.output = path;
        }
        self.ui.open_modal(Modal::Export, focus);
    }

    /// Prepares the Print dialog with the current selection and a copy name.
    ///
    /// Print always writes a new file: imposing replaces the page tree, so a
    /// write-back would silently turn the user's editable document into sheets.
    pub fn open_print(&mut self, focus: Option<egui::Id>) {
        let pages = self
            .active_tab()
            .map(|tab| {
                tab.selected_uids()
                    .iter()
                    .filter_map(|uid| tab.model().index_of(*uid))
                    .map(|index| (index + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        if self.ui.print.pages.trim().is_empty() {
            self.ui.print.pages = pages;
        }
        if self.ui.print.output.trim().is_empty() {
            self.ui.print.output = self.tool_output_path("print").to_string_lossy().into_owned();
        }
        self.ui.print.notice = None;
        self.ui.open_modal(Modal::Print, focus);
    }

    /// Prepares the read-only preflight dialog.
    pub fn open_preflight(&mut self, focus: Option<egui::Id>) {
        self.ui.preflight.notice = None;
        self.ui.open_modal(Modal::Preflight, focus);
    }

    /// Prepares the two-file Compare dialog.
    pub fn open_compare(&mut self, focus: Option<egui::Id>) {
        if self.ui.compare.first.trim().is_empty() {
            if let Some(origin) = self.active_tab().and_then(|tab| tab.origin()) {
                self.ui.compare.first = origin.to_string_lossy().into_owned();
            }
        }
        self.ui.compare.notice = None;
        self.ui.open_modal(Modal::Compare, focus);
    }

    /// Queues one comparison on the render worker.
    ///
    /// Both paths are checked here so a typo is a form error, not a worker
    /// failure. The worker reads the bytes and owns pdfium; this method only
    /// allocates the job identity the result will answer to.
    pub fn run_compare(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let first = PathBuf::from(self.ui.compare.first.trim());
        let second = PathBuf::from(self.ui.compare.second.trim());
        if first.as_os_str().is_empty() || second.as_os_str().is_empty() {
            return Err("Choose two PDF files to compare.".to_string());
        }
        for path in [&first, &second] {
            if !path.is_file() {
                return Err(format!("{} is not a file that can be compared.", path.display()));
            }
        }

        let id = libellus_core::JobId::next();
        let cancel = CancelToken::new();
        self.job = Some(RunningJob {
            id,
            cancel: cancel.clone(),
            tab: None,
            write_back: false,
        });
        self.ui.compare.notice = None;
        self.ui.compare.report.clear();
        self.compare_job = Some(id);
        self.queue(Command::Compare {
            id,
            first,
            second,
            cancel,
        });
        Ok(())
    }

    /// Queues one imposed copy through the single write path.
    ///
    /// The dialog resolves every core enum before a job exists, so a bad grid or
    /// page range leaves the document and the job slot untouched.
    /// Builds the print job the form describes, with the 0-based selected
    /// page indices. The preview and the write both call this, so a preview
    /// cannot show a different job from the one that would be written.
    fn print_job_from_form(&self) -> Result<(PrintJob, Vec<u32>), String> {
        let form = &self.ui.print;
        let sheet = SheetSize::parse(&form.sheet)
            .ok_or_else(|| "Choose A4, Letter or A3.".to_string())?;
        let orientation = Orientation::parse(&form.orientation)
            .ok_or_else(|| "Choose portrait or landscape.".to_string())?;
        let nup = NUp::parse(&form.nup)
            .ok_or_else(|| "N-up must be columns x rows, from 1x1 to 4x4.".to_string())?;
        let marks = Marks::parse(&form.marks)
            .ok_or_else(|| "Choose no marks or crop marks.".to_string())?;
        let tab = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?;
        let page_count = tab.model().page_count() as u32;
        let indices = if form.pages.trim().is_empty() {
            (0..page_count).collect::<Vec<u32>>()
        } else {
            crop::parse_pages(&form.pages, page_count)?
        };
        if indices.is_empty() {
            return Err("Choose at least one page to print.".to_string());
        }
        let job = PrintJob {
            sheet,
            orientation,
            nup,
            booklet: form.booklet,
            marks,
            pages: PageSelection::Indices(indices.iter().copied().collect()),
        };
        Ok((job, indices))
    }

    /// The imposition plan the current form would write, for the preview.
    ///
    /// Read-only: nothing is parsed from a PDF and nothing is written. The
    /// order comes from `print::plan`, the same booklet and grid rules
    /// `impose` applies.
    pub fn print_plan(&self) -> Result<libellus_core::print::PrintPlan, String> {
        let (job, indices) = self.print_job_from_form()?;
        let selected: Vec<u32> = indices
            .iter()
            .map(|index| index.saturating_add(1))
            .collect();
        Ok(libellus_core::print::plan(&selected, &job))
    }

    pub fn queue_print(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let destination = PathBuf::from(self.ui.print.output.trim());
        Self::validate_output_path(&destination, "output")?;
        let (job, _indices) = self.print_job_from_form()?;

        let prepared = {
            let tab = self
                .active_tab()
                .ok_or_else(|| "Open a document first.".to_string())?;
            let mut materialisation = Self::tab_materialisation(tab, &self.pending_crops, &self.pending_edits);
            materialisation.print = Some(job);
            (Box::new(tab.model().clone()), Box::new(materialisation), tab.id())
        };
        let (model, materialisation, tab_id) = prepared;
        self.queue_tool_job(
            Some(tab_id),
            JobKind::SaveWith {
                dest: destination,
                policy: CollisionPolicy::KeepBoth,
                mode: SaveMode::Copy,
                model,
                store: self.sources.clone(),
                materialisation,
            },
        )
    }

    /// Runs the offset profile over every pinned source in the active plan.
    ///
    /// The CLI and this dialog call the same core entry point with the same
    /// options. The report is assembled here only as lines for the dialog; core
    /// still owns the checks, the severity and the limitation sentence.
    pub fn run_preflight(&mut self) -> Result<(), String> {
        let profile = self.ui.preflight.profile.trim().to_string();
        let min_dpi = if self.ui.preflight.min_dpi.trim().is_empty() {
            None
        } else {
            Some(
                self.ui
                    .preflight
                    .min_dpi
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| "Minimum DPI must be a whole number.".to_string())?,
            )
        };
        let options = PreflightOptions { min_dpi };

        let mut lines = Vec::new();
        let mut checked = 0u32;
        {
            let tab = self
                .active_tab()
                .ok_or_else(|| "Open a document first.".to_string())?;
            if tab.model().sources.is_empty() {
                return Err("This document has no source to preflight.".to_string());
            }
            for source in &tab.model().sources {
                let bytes = self
                    .sources
                    .read_bytes(&source.key)
                    .map_err(|error| error.user_message())?;
                let ctx = PdfCtx::from_bytes(&bytes, None).map_err(|error| error.user_message())?;
                let report =
                    preflight::run_with_options(&ctx.doc, &ctx.pages, &profile, &options)
                        .map_err(|error| error.user_message())?;
                checked = checked.saturating_add(report.pages_checked);
                lines.push(format!("{} — {}", source.path.display(), report.profile));
                for finding in report.findings {
                    let page = finding
                        .page
                        .map(|page| format!("page {}", page + 1))
                        .unwrap_or_else(|| "document".to_string());
                    lines.push(format!(
                        "{}  {}  {}: {}",
                        page,
                        finding.severity.as_str(),
                        finding.check,
                        finding.message
                    ));
                    if let Some(detail) = finding.detail {
                        lines.push(format!("      {detail}"));
                    }
                }
                for unavailable in report.unavailable {
                    lines.push(format!(
                        "unavailable  {}: {}",
                        unavailable.check, unavailable.reason
                    ));
                }
            }
        }
        self.ui.preflight.report = format!(
            "Profile: {profile}\nPages checked: {checked}\n\n{}",
            lines.join("\n")
        );
        Ok(())
    }

    /// Opens the local assistant and loads the pack it can see.
    pub fn open_assistant(&mut self, focus: Option<egui::Id>) {
        self.ui.assistant.notice = None;
        if let Err(reason) = self.refresh_assistant_pack() {
            self.ui.assistant.notice = Some(reason);
        }
        self.ui.open_modal(Modal::Assistant, focus);
    }

    /// Opens the read-only connector and service-client surface.
    pub fn open_connections(&mut self, focus: Option<egui::Id>) {
        let kind = cloud::parse_provider(&self.ui.cloud.provider)
            .unwrap_or(libellus_net::ProviderKind::GoogleDrive);
        self.select_cloud_provider(kind);
        self.ui.cloud.notice = None;
        self.ui.open_modal(Modal::Connections, focus);
    }

    /// Reloads the pack's language list from disk.
    ///
    /// Only the pack manifest supplies targets. A build without a pack says so
    /// and names the paths it searched rather than showing a guessed list.
    pub fn refresh_assistant_pack(&mut self) -> Result<(), String> {
        let pack = self.assistant_pack()?;
        let mut seen = BTreeSet::new();
        let languages: Vec<String> = pack
            .languages()
            .iter()
            .map(|pair| pair.target.clone())
            .filter(|target| seen.insert(target.clone()))
            .collect();
        let assistant = &mut self.ui.assistant;
        assistant.loaded_pack = pack.display_name();
        assistant.languages = languages.clone();
        if assistant.target.trim().is_empty() {
            assistant.target = languages.first().cloned().unwrap_or_default();
        }
        Ok(())
    }

    /// Resolves the typed pack directory, or the default roots when blank.
    fn assistant_pack(&self) -> Result<libellus_core::ModelPack, String> {
        let typed = self.ui.assistant.pack_dir.trim();
        let roots = if typed.is_empty() {
            libellus_core::ai::pack::default_roots()
        } else {
            vec![PathBuf::from(typed)]
        };
        libellus_core::ai::pack::discover(&roots).map_err(Self::assistant_error)
    }

    /// Turns a core refusal into a message with the one action that fixes it.
    fn assistant_error(error: AiRefusal) -> String {
        let message = error.message();
        match error {
            AiRefusal::ModelMissing { .. } => {
                format!("{message} Import a pack directory, then type its path above.")
            }
            AiRefusal::NoText => format!(
                "{message} Choose Select text, wait for the pages to finish, then reopen the assistant."
            ),
            AiRefusal::BackendNotLinked { .. } => {
                format!("{message} Use a pack that names a lexicon file.")
            }
            _ => message,
        }
    }

    /// Extracted text in output page order, cited by output page number.
    fn assistant_pages(&self) -> Result<Vec<PageText>, String> {
        let tab = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?;
        let mut pages = Vec::with_capacity(tab.model().pages.len());
        for (index, entry) in tab.model().pages.iter().enumerate() {
            let text = tab
                .text(entry.source_index)
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            pages.push(PageText {
                page: index as u32 + 1,
                text,
            });
        }
        Ok(pages)
    }

    /// Runs one local assistant operation and returns its report as text.
    ///
    /// The dialog never calls a service. Every report names the pack, the
    /// limitation and the pages it used, so an extractive answer is not
    /// mistaken for a generated one.
    pub fn run_assistant(&mut self) -> Result<String, String> {
        let form = self.ui.assistant.clone();
        let pack = self.assistant_pack()?;
        let pages = self.assistant_pages()?;
        let cited = |pages: &[u32]| {
            pages
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        };

        match form.operation {
            AssistantOperation::Summary => {
                let limit = form
                    .summary_limit
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| "Summary length must be a whole number.".to_string())?;
                if limit == 0 {
                    return Err("Summary length must be at least one sentence.".to_string());
                }
                let report = libellus_core::summarize_document(&pack, &pages, limit)
                    .map_err(Self::assistant_error)?;
                Ok(format!(
                    "Pack: {}\nMethod: {}\nCited pages: {}\n\n{}\n{}",
                    report.pack,
                    report.method,
                    cited(&report.citations),
                    report.cited_text(),
                    report.limitation
                ))
            }
            AssistantOperation::Ask => {
                let question = form.question.trim();
                if question.is_empty() {
                    return Err("Type a question about the open document.".to_string());
                }
                let report = libellus_core::ask_document(&pack, &pages, question)
                    .map_err(Self::assistant_error)?;
                Ok(format!(
                    "Pack: {}\nQuestion: {}\nCited pages: {}\n\n{}\n{}",
                    report.pack,
                    report.question,
                    cited(&report.citations),
                    report.answer,
                    report.limitation
                ))
            }
            AssistantOperation::Translate => {
                let target = form.target.trim();
                if target.is_empty() {
                    return Err("Load a pack, then choose one of its target languages.".to_string());
                }
                let backend = LexiconBackend::from_pack(&pack).map_err(Self::assistant_error)?;
                let report = libellus_core::translate_document(&pack, target, &pages, &backend)
                    .map_err(Self::assistant_error)?;
                Ok(format!(
                    "Pack: {}\nPair: {}\nCited pages: {}\n\n{}\n{}",
                    report.pack,
                    report.pair,
                    cited(&report.citations),
                    report.cited_text(),
                    report.limitation
                ))
            }
        }
    }

    /// Opens document tools and reads the inventory for the current section.
    pub fn open_document_tools(&mut self, focus: Option<egui::Id>) {
        self.ui.document_tools.notice = None;
        fill_author(&mut self.ui.document_tools.sign_name, &self.prefs.profile_name);
        let _ = self.refresh_document_tools();
        self.ui.open_modal(Modal::DocumentTools, focus);
    }

    /// Reads the Windows certificate store for the Security panel.
    ///
    /// Certificates with a private key come first, then alphabetically by
    /// subject. A store that cannot be read is kept as its reason so the panel
    /// says why instead of showing an empty list.
    pub fn refresh_security_certs(&mut self) {
        let result = libellus_certstore::list_certificates().map(|mut certificates| {
            certificates.sort_by(|left, right| {
                right
                    .has_private_key
                    .cmp(&left.has_private_key)
                    .then_with(|| {
                        left.subject
                            .to_lowercase()
                            .cmp(&right.subject.to_lowercase())
                    })
                    .then_with(|| left.store.cmp(&right.store))
            });
            certificates
        });
        self.ui.studio.security_certs = Some(result);
    }

    /// Reads layers, bookmarks or fields from the first pinned source.
    ///
    /// The written document is a graft of every source in the plan, so a
    /// multi-source plan cannot be inspected by opening one source. The dialog
    /// states that limit; staged edits still name **output** pages and the
    /// write path applies them to the grafted document. Nothing here binds a
    /// renderer: every check reads the page tree and dictionaries through core.
    pub fn refresh_document_tools(&mut self) -> Result<(), String> {
        let section = self.ui.document_tools.section;
        self.ui.document_tools.fields.clear();
        let Some(tab) = self.active_tab() else {
            self.ui.document_tools.inventory = "Open a document first.".to_string();
            return Err("Open a document first.".to_string());
        };
        let Some(source) = tab.model().sources.first() else {
            self.ui.document_tools.inventory = "This document has no source to inspect.".to_string();
            return Err("This document has no source to inspect.".to_string());
        };
        let mixed = tab.model().sources.len() > 1;
        let bytes = self
            .sources
            .read_bytes(&source.key)
            .map_err(|error| error.user_message())?;
        let ctx = PdfCtx::from_bytes(&bytes, None).map_err(|error| error.user_message())?;

        let mut lines = vec![format!("Source: {}", source.path.display())];
        let mut read_fields: Vec<libellus_core::FieldInfo> = Vec::new();
        if mixed {
            lines.push(
                "This document mixes sources. This inventory names the first source only; staged edits use output page numbers."
                    .to_string(),
            );
        }
        match section {
            DocumentToolsSection::Layers => {
                let layers = libellus_core::layers::list(&ctx.doc);
                if layers.is_empty() {
                    lines.push("No optional-content groups were found.".to_string());
                }
                for layer in layers {
                    lines.push(format!(
                        "{} — {}",
                        layer.name,
                        if layer.visible { "visible" } else { "hidden" }
                    ));
                }
                lines.push("Type one exact name above, then choose Show or Hide.".to_string());
            }
            DocumentToolsSection::Bookmarks => {
                let tree = libellus_core::pdf::outline::read(&ctx.doc, &ctx.pages);
                if tree.is_empty() {
                    lines.push("No bookmarks were found.".to_string());
                }
                flatten_outline(&tree, 0, &mut lines);
                lines.push(libellus_core::OUTLINE_LIMITATION.to_string());
            }
            DocumentToolsSection::Links => {
                lines.push(libellus_core::LINK_LIMITATION.to_string());
            }
            DocumentToolsSection::Fields => {
                let fields = libellus_core::inspect_fields(&ctx.doc, &ctx.pages);
                if fields.is_empty() {
                    lines.push("No form fields were found.".to_string());
                }
                for field in &fields {
                    lines.push(format!(
                        "page {}  {}  {}  value: {}",
                        field.page, field.name, field.kind, field.value
                    ));
                }
                read_fields = fields;
                lines.push(libellus_core::FORM_LIMITATION.to_string());
            }
            DocumentToolsSection::Redact => {
                lines.push(libellus_core::REDACTION_LIMITATION.to_string());
                lines.push(libellus_core::IMAGE_REDACTION_LIMITATION.to_string());
            }
            DocumentToolsSection::Sign => {
                lines.push(libellus_core::SIGNATURE_LIMITATION.to_string());
            }
        }
        self.ui.document_tools.inventory = lines.join("\n");
        self.ui.document_tools.fields = read_fields;
        Ok(())
    }

    /// Stages one layer's default state for the next Save.
    pub fn stage_layer(&mut self, visible: bool) -> Result<(), String> {
        let name = self.ui.document_tools.layer_name.trim().to_string();
        if name.is_empty() {
            return Err("Type the exact layer name to change.".to_string());
        }
        let typed = self.ui.document_tools.layer_pages.trim();
        let pages = if typed.is_empty() || typed.eq_ignore_ascii_case("all") {
            None
        } else {
            let count = self
                .active_tab()
                .map(|tab| tab.model().page_count() as u32)
                .ok_or_else(|| "Open a document first.".to_string())?;
            Some(PageSelection::Indices(
                crop::parse_pages(typed, count)?.into_iter().collect(),
            ))
        };
        // One page selection applies to all staged layer changes, so a second
        // stage with different pages replaces the first selection rather than
        // leaving two contradictory answers in one materialisation.
        self.pending_edits.layer_pages = pages;
        self.pending_edits
            .layer_changes
            .push(libellus_core::layers::LayerChange { name, visible });
        self.ui.document_tools.notice = Some(format!(
            "{} staged for the next Save. Layer changes are not written until then.",
            if visible { "Showing" } else { "Hiding" }
        ));
        Ok(())
    }

    /// Stages one bookmark addition. The page is an output page, 1-based.
    pub fn stage_bookmark_add(&mut self) -> Result<(), String> {
        let form = &self.ui.document_tools;
        let title = form.bookmark_title.trim().to_string();
        if title.is_empty() {
            return Err("Type the exact bookmark title to add.".to_string());
        }
        let page = tools_page("Page", &form.bookmark_page)?;
        let parent = form.bookmark_parent.trim();
        let parent = if parent.is_empty() {
            None
        } else {
            Some(parent.to_string())
        };
        self.pending_edits
            .bookmarks
            .push(libellus_core::BookmarkEdit::Add {
                title,
                page,
                parent,
            });
        self.ui.document_tools.notice = Some("Bookmark staged for the next Save.".to_string());
        Ok(())
    }

    /// Stages the removal of every bookmark with this exact title.
    pub fn stage_bookmark_remove(&mut self) -> Result<(), String> {
        let title = self.ui.document_tools.bookmark_title.trim().to_string();
        if title.is_empty() {
            return Err("Type the exact bookmark title to remove.".to_string());
        }
        self.pending_edits
            .bookmarks
            .push(libellus_core::BookmarkEdit::Remove { title });
        self.ui.document_tools.notice = Some("Bookmark removal staged for the next Save.".to_string());
        Ok(())
    }

    /// Stages one link annotation in unrotated output-page space.
    pub fn stage_link(&mut self) -> Result<(), String> {
        let form = &self.ui.document_tools;
        let page = tools_page("Page", &form.link_page)?;
        let rect = tools_rect(&form.link_rect)?;
        let kind = form.link_target_kind.trim().to_ascii_lowercase();
        let target = match kind.as_str() {
            "page" => libellus_core::LinkTarget::Page(tools_page(
                "Target page",
                &form.link_target,
            )?),
            "uri" => {
                let uri = form.link_target.trim().to_string();
                if uri.is_empty() {
                    return Err("Type the URI this link should open.".to_string());
                }
                libellus_core::LinkTarget::Uri(uri)
            }
            _ => return Err("The target must be a page or a URI.".to_string()),
        };
        self.pending_edits
            .links
            .push(libellus_core::LinkSpec { page, rect, target });
        self.ui.document_tools.notice = Some("Link staged for the next Save.".to_string());
        Ok(())
    }

    /// Stages one new form field. Values stay strings until the writer accepts
    /// them, so a partially typed dropdown list is not a field definition.
    pub fn stage_field_add(&mut self) -> Result<(), String> {
        let form = &self.ui.document_tools;
        let name = form.field_name.trim().to_string();
        if name.is_empty() {
            return Err("Give the field a name.".to_string());
        }
        let kind = libellus_core::FieldKind::parse(&form.field_kind).ok_or_else(|| {
            "Field kind must be text, checkbox, dropdown, radio or pushbutton.".to_string()
        })?;
        let page = tools_page("Page", &form.field_page)?;
        let rect = tools_rect(&form.field_rect)?;
        let required = form.field_required;
        let max_length = match form.field_max_length.trim() {
            "" => None,
            text => {
                let value = text.parse::<u32>().map_err(|_| {
                    "Maximum length must be a whole number of characters.".to_string()
                })?;
                if value == 0 {
                    return Err("Maximum length must be at least 1 character.".to_string());
                }
                Some(value)
            }
        };
        if max_length.is_some() && kind != libellus_core::FieldKind::Text {
            return Err("A maximum length applies only to text fields.".to_string());
        }
        if required && kind == libellus_core::FieldKind::PushButton {
            return Err("A push button submits the form; it cannot be required.".to_string());
        }
        let options = form
            .field_options
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect();
        let value = if form.field_value.trim().is_empty() {
            None
        } else {
            Some(form.field_value.trim().to_string())
        };
        if kind == libellus_core::FieldKind::Radio && value.is_none() {
            return Err(
                "A radio button needs a value: the option this button selects in its group."
                    .to_string(),
            );
        }
        let submit_url = if kind == libellus_core::FieldKind::PushButton {
            let url = form.field_submit_url.trim().to_string();
            if url.is_empty() {
                return Err(
                    "A push button needs a submit URL (http:// or https://).".to_string(),
                );
            }
            Some(url)
        } else {
            None
        };
        self.pending_edits
            .field_adds
            .push(libellus_core::FieldSpec {
                page,
                name,
                kind,
                rect,
                value,
                options,
                // Core derives a size from the rectangle when this is zero;
                // a hidden field here would be a second, stale copy of that rule.
                font_size: 0.0,
                submit_url,
                required,
                max_length,
            });
        self.ui.document_tools.notice = Some("Field staged for the next Save.".to_string());
        Ok(())
    }

    /// Stages one value for an existing field, matched by its exact name.
    pub fn stage_field_fill(&mut self) -> Result<(), String> {
        let form = &self.ui.document_tools;
        let name = form.field_name.trim().to_string();
        if name.is_empty() {
            return Err("Type the exact name of the field to fill.".to_string());
        }
        self.pending_edits
            .field_fills
            .push(libellus_core::FieldFill {
                name,
                value: form.field_value.clone(),
            });
        self.ui.document_tools.notice = Some("Field value staged for the next Save.".to_string());
        Ok(())
    }

    /// Stages one FR-104 calculation for the next Save.
    ///
    /// The notation is parsed and evaluated now against the fields the last
    /// inventory read and the fields staged for this Save, so a typo, an
    /// unknown field or a division by zero is a sentence in the dialog instead
    /// of a refused write. Core evaluates the notation again at Save and writes
    /// the value plus a generated `/AA /C` action.
    pub fn stage_calculation(&mut self) -> Result<(), String> {
        if self.ui.document_tools.fields.is_empty() {
            let _ = self.refresh_document_tools();
        }
        let notation = self.ui.document_tools.calc_notation.trim().to_string();
        if notation.is_empty() {
            return Err("Type a calculation as target=expression, such as total=A+B.".to_string());
        }
        let (target, expr) = libellus_core::form::parse_assignment(&notation)
            .map_err(|error| error.user_message())?;
        let values = self.known_field_values();
        if !values.contains_key(&target) {
            return Err(format!(
                "The calculation writes `{target}`, which is neither a field in this file nor a field staged for this Save."
            ));
        }
        let computed = libellus_core::form::calc::evaluate(&expr, &values)
            .map_err(|error| error.user_message())?;
        self.pending_edits
            .calcs
            .push(libellus_core::form::CalcSpec { notation });
        self.ui.document_tools.notice = Some(format!(
            "Calculation staged for the next Save: `{target}` is {} now. Nothing is calculated until then.",
            libellus_core::form::format_calc_value(computed)
        ));
        Ok(())
    }

    /// Field values a calculation is checked against: the fields read from the
    /// source, then staged field additions, then staged fills.
    fn known_field_values(&self) -> BTreeMap<String, String> {
        let mut values: BTreeMap<String, String> = self
            .ui
            .document_tools
            .fields
            .iter()
            .map(|field| (field.name.clone(), field.value.clone()))
            .collect();
        for spec in &self.pending_edits.field_adds {
            let initial = match spec.kind {
                libellus_core::FieldKind::Text => spec.value.clone().unwrap_or_default(),
                libellus_core::FieldKind::Dropdown => spec
                    .value
                    .clone()
                    .or_else(|| spec.options.first().cloned())
                    .unwrap_or_default(),
                libellus_core::FieldKind::Checkbox => {
                    match libellus_core::form::parse_checkbox_value(
                        &spec.name,
                        spec.value.as_deref().unwrap_or(""),
                    ) {
                        Ok(true) => "Yes".to_string(),
                        Ok(false) => "Off".to_string(),
                        Err(_) => spec.value.clone().unwrap_or_default(),
                    }
                }
                libellus_core::FieldKind::Radio | libellus_core::FieldKind::PushButton => {
                    String::new()
                }
            };
            values.insert(spec.name.clone(), initial);
        }
        for fill in &self.pending_edits.field_fills {
            values.insert(fill.name.clone(), fill.value.clone());
        }
        values
    }

    /// How many calculations are waiting for the next Save.
    pub fn staged_calculation_count(&self) -> usize {
        self.pending_edits.calcs.len()
    }

    /// The staged calculations in the order they will run.
    pub fn staged_calculations(&self) -> &[libellus_core::form::CalcSpec] {
        &self.pending_edits.calcs
    }

    /// Drops every staged calculation without touching the document.
    pub fn clear_staged_calculations(&mut self) {
        self.pending_edits.calcs.clear();
    }

    /// Runs FR-103 form-area detection over the document's output pages.
    ///
    /// Detection reads the paragraph model core builds from the page text the
    /// render worker extracted. A page with no cached text queues one
    /// extraction, and detection finishes when `TextExtracted` delivers every
    /// missing page. Nothing is staged: candidates stay suggestions until the
    /// user chooses them.
    pub fn detect_form_fields(&mut self) {
        if self.active_tab().is_none() {
            self.ui.document_tools.notice = Some("Open a document first.".to_string());
            return;
        }
        let missing = {
            let tab = self.active_tab().expect("checked above");
            let mut missing: Vec<(SourceKey, u32)> = Vec::new();
            for entry in &tab.model().pages {
                let pair = (entry.source_key.clone(), entry.source_index);
                if tab.text(entry.source_index).is_empty() && !missing.contains(&pair) {
                    missing.push(pair);
                }
            }
            missing
        };
        {
            let form = &mut self.ui.document_tools;
            form.notice = None;
            form.detect_candidates.clear();
            form.detect_selected.clear();
            form.detect_loading = false;
            form.detect_generation = None;
            form.detect_waiting.clear();
        }
        if missing.is_empty() {
            self.finish_form_detection();
            return;
        }
        let generation = self
            .active_tab_mut()
            .map(|tab| tab.next_text_generation())
            .unwrap_or(0);
        {
            let form = &mut self.ui.document_tools;
            form.detect_loading = true;
            form.detect_generation = Some(generation);
            form.detect_waiting = missing.clone();
        }
        for (key, index) in missing {
            self.queue(Command::ExtractText {
                key,
                index,
                generation,
            });
        }
    }

    /// Builds one layout per page that has text and asks core to detect.
    fn finish_form_detection(&mut self) {
        let computed = {
            let Some(tab) = self.active_tab() else {
                return;
            };
            let mut layouts = Vec::new();
            let mut widths = Vec::new();
            let mut refusal: Option<String> = None;
            for (position, entry) in tab.model().pages.iter().enumerate() {
                let lines = tab.text(entry.source_index);
                if lines.is_empty() {
                    continue;
                }
                let blocks = match libellus_core::layout::blocks(lines) {
                    Ok(blocks) => blocks,
                    Err(error) => {
                        refusal = Some(error.user_message());
                        break;
                    }
                };
                let width = tab
                    .page_box(&entry.source_key, entry.source_index)
                    .map(|box_| box_.width_pt)
                    .unwrap_or(0.0);
                layouts.push(libellus_core::layout::PageLayout {
                    page: position as u32 + 1,
                    blocks,
                });
                widths.push(width);
            }
            match refusal {
                Some(message) => Err(message),
                None => {
                    let candidates = libellus_core::detect_fields(&layouts, &widths);
                    Ok((layouts.len(), candidates))
                }
            }
        };
        let form = &mut self.ui.document_tools;
        form.detect_loading = false;
        form.detect_generation = None;
        form.detect_waiting.clear();
        match computed {
            Ok((pages, candidates)) => {
                let count = candidates.len();
                form.notice = Some(if count == 0 {
                    "No form field candidates were found. Detection proposes a box only beside a label that ends with a colon, and a checkbox only for a lone square marker.".to_string()
                } else {
                    format!(
                        "Detected {count} field candidate{} across {pages} page(s). Choose the ones to create; nothing is staged yet.",
                        if count == 1 { "" } else { "s" }
                    )
                });
                form.detect_candidates = candidates;
            }
            Err(message) => {
                form.detect_candidates.clear();
                form.notice = Some(message);
            }
        }
    }

    /// Chooses or unchoses one detected candidate.
    pub fn toggle_detected_field(&mut self, id: u32) {
        let form = &mut self.ui.document_tools;
        if !form.detect_selected.insert(id) {
            form.detect_selected.remove(&id);
        }
    }

    /// Turns the chosen candidates into staged fields for the next Save.
    ///
    /// Names come from core's one label-to-name rule and are made unique
    /// against fields already staged, so two candidates with the same label
    /// become `name` and `name_2` rather than overwriting each other.
    pub fn stage_detected_fields(&mut self) -> Result<(), String> {
        if self.ui.document_tools.detect_loading {
            return Err("Detection is still reading the page text.".to_string());
        }
        let form = &self.ui.document_tools;
        if form.detect_selected.is_empty() {
            return Err("Choose at least one detected candidate to create a field.".to_string());
        }
        let chosen: Vec<libellus_core::FieldCandidate> = form
            .detect_candidates
            .iter()
            .filter(|candidate| form.detect_selected.contains(&candidate.id))
            .cloned()
            .collect();
        if chosen.is_empty() {
            return Err("The chosen candidates are not in the current list. Detect again.".to_string());
        }
        let mut used: BTreeSet<String> = self
            .pending_edits
            .field_adds
            .iter()
            .map(|field| field.name.clone())
            .collect();
        let mut specs = Vec::with_capacity(chosen.len());
        for candidate in &chosen {
            let base = libellus_core::field_name_from_label(&candidate.label);
            let mut name = base.clone();
            let mut suffix = 2u32;
            while !used.insert(name.clone()) {
                name = format!("{base}_{suffix}");
                suffix = suffix.saturating_add(1);
            }
            let kind = if candidate.proposed_type == "checkbox" {
                libellus_core::FieldKind::Checkbox
            } else {
                libellus_core::FieldKind::Text
            };
            specs.push(libellus_core::FieldSpec {
                page: candidate.page,
                name,
                kind,
                rect: candidate.box_,
                value: None,
                options: Vec::new(),
                // Zero lets core derive the size from the rectangle.
                font_size: 0.0,
                submit_url: None,
                required: false,
                max_length: None,
            });
        }
        let count = specs.len();
        self.pending_edits.field_adds.extend(specs);
        self.ui.document_tools.detect_selected.clear();
        self.ui.document_tools.notice = Some(format!(
            "{count} field{} staged for the next Save. Fields are not created until then.",
            if count == 1 { "" } else { "s" }
        ));
        Ok(())
    }

    /// Stages a text or image-pixel redaction. Both refuse the whole write if
    /// the region cannot be proved clear, so staging only records the region.
    pub fn stage_redaction(&mut self) -> Result<(), String> {
        let form = &self.ui.document_tools;
        let page = tools_page("Page", &form.redact_page)?;
        let rect = tools_rect(&form.redact_rect)?;
        if form.redact_images {
            self.pending_edits
                .image_redactions
                .push(libellus_core::ImageRedactionSpec { page, rect });
        } else {
            self.pending_edits
                .redactions
                .push(libellus_core::RedactionSpec { page, rect });
        }
        self.ui.document_tools.notice =
            Some("Redaction staged for the next Save. It removes content, not just paint.".to_string());
        Ok(())
    }

    /// Stages one certificate signature, opening the PKCS#12 file here so a
    /// bad certificate is a form error rather than a failure during the write.
    /// Reads the certificates in the Windows Personal stores into the form.
    /// A store the user may not open is skipped by the crate; a non-Windows
    /// build reports that the store does not exist rather than pretending it
    /// is empty.
    pub fn refresh_store_certificates(&mut self) {
        match libellus_certstore::list_certificates() {
            Ok(mut certificates) => {
                certificates.sort_by(|left, right| {
                    right
                        .has_private_key
                        .cmp(&left.has_private_key)
                        .then_with(|| {
                            left.subject
                                .to_lowercase()
                                .cmp(&right.subject.to_lowercase())
                        })
                        .then_with(|| left.store.cmp(&right.store))
                });
                let current = self.ui.document_tools.sign_store_thumbprint.clone();
                if !certificates
                    .iter()
                    .any(|certificate| certificate.thumbprint == current)
                {
                    self.ui.document_tools.sign_store_thumbprint = certificates
                        .iter()
                        .find(|certificate| certificate.has_private_key)
                        .map(|certificate| certificate.thumbprint.clone())
                        .unwrap_or_default();
                }
                let usable = certificates
                    .iter()
                    .filter(|certificate| certificate.has_private_key)
                    .count();
                self.ui.document_tools.notice = Some(format!(
                    "{usable} certificate{} with a private key in the Windows Personal stores ({} listed).",
                    if usable == 1 { "" } else { "s" },
                    certificates.len()
                ));
                self.ui.document_tools.sign_store_certs = certificates;
            }
            Err(reason) => {
                self.ui.document_tools.sign_store_certs.clear();
                self.ui.document_tools.notice = Some(reason);
            }
        }
    }

    pub fn stage_signature(&mut self) -> Result<(), String> {
        if !self.pending_edits.signatures.is_empty() {
            return Err("One certificate signature per save. Save this one before staging another.".to_string());
        }
        let form = &self.ui.document_tools;
        let from_store = form.sign_source.trim().eq_ignore_ascii_case("store");
        let field_name = form.sign_field.trim().to_string();
        if field_name.is_empty() {
            return Err("Type the signature field name.".to_string());
        }
        let layout = libellus_core::SignatureLayout {
            page: tools_page("Page", &form.sign_page)?,
            rect: tools_rect(&form.sign_rect)?,
            field_name,
            reason: optional_field(&form.sign_reason),
            location: optional_field(&form.sign_location),
            date: form.sign_date.trim().to_string(),
            name: form.sign_name.trim().to_string(),
        };
        let (spec, clear_password) = if from_store {
            let thumbprint = form.sign_store_thumbprint.trim().to_string();
            if thumbprint.is_empty() {
                return Err(
                    "Choose a certificate from the Windows certificate store.".to_string(),
                );
            }
            let signer = libellus_certstore::signer(&thumbprint)
                .map_err(|reason| format!("The certificate could not be used: {reason}"))?;
            (libellus_core::spec_from_signer(layout, signer), false)
        } else {
            let certificate = PathBuf::from(form.sign_cert.trim());
            if certificate.as_os_str().is_empty() {
                return Err("Choose the PKCS#12 certificate file.".to_string());
            }
            if !certificate.is_file() {
                return Err(format!("{} is not a certificate file.", certificate.display()));
            }
            let bytes = fs::read(&certificate)
                .map_err(|error| format!("The certificate could not be read: {error}"))?;
            let spec = libellus_core::spec_from_pkcs12(layout, &bytes, &form.sign_password)
                .map_err(|error| error.user_message())?;
            (spec, true)
        };
        self.pending_edits.signatures.push(spec);
        if clear_password {
            self.ui.document_tools.sign_password.clear();
        }
        self.ui.document_tools.notice =
            Some("Certificate signature staged for the next Save.".to_string());
        Ok(())
    }

    /// How many writer instructions the document-tools dialog has staged.
    pub fn staged_document_edit_count(&self) -> usize {
        let edits = &self.pending_edits;
        edits.layer_changes.len()
            + edits.bookmarks.len()
            + edits.links.len()
            + edits.field_adds.len()
            + edits.field_fills.len()
            + edits.calcs.len()
            + edits.redactions.len()
            + edits.image_redactions.len()
            + edits.signatures.len()
            + edits.edits.len()
            + edits.image_edits.len()
            + edits.attachments.len()
    }

    /// How many attachments are waiting for the next Save.
    pub fn staged_attachment_count(&self) -> usize {
        self.pending_edits.attachments.len()
    }

    /// Drops every staged attachment without touching the document.
    pub fn clear_staged_attachments(&mut self) {
        self.pending_edits.attachments.clear();
    }

    /// Opens the portfolio attachments dialog (FR-63) and lists the file's own.
    pub fn open_attachments(&mut self, focus: Option<egui::Id>) {
        self.ui.attachments.notice = None;
        self.ui.open_modal(Modal::Attachments, focus);
        let _ = self.refresh_attachments();
    }

    /// Reads the attachments already stored in the first pinned source.
    pub fn refresh_attachments(&mut self) -> Result<(), String> {
        if self.active_tab().is_none() {
            self.ui.attachments.items.clear();
            self.ui.attachments.selected = None;
            let reason = "Open a document first.".to_string();
            self.ui.attachments.notice = Some(reason.clone());
            return Err(reason);
        }
        let gathered = {
            let tab = self.active_tab().expect("checked above");
            match tab.model().sources.first() {
                None => Err("This document has no source to inspect.".to_string()),
                Some(source) => Ok((source.key.clone(), tab.model().sources.len() > 1)),
            }
        };
        let (key, mixed) = match gathered {
            Ok(value) => value,
            Err(reason) => {
                self.ui.attachments.items.clear();
                self.ui.attachments.selected = None;
                self.ui.attachments.notice = Some(reason.clone());
                return Err(reason);
            }
        };
        let bytes = match self.sources.read_bytes(&key) {
            Ok(bytes) => bytes,
            Err(error) => {
                let reason = error.user_message();
                self.ui.attachments.items.clear();
                self.ui.attachments.selected = None;
                self.ui.attachments.notice = Some(reason.clone());
                return Err(reason);
            }
        };
        let ctx = match PdfCtx::from_bytes(&bytes, None) {
            Ok(ctx) => ctx,
            Err(error) => {
                let reason = error.user_message();
                self.ui.attachments.items.clear();
                self.ui.attachments.selected = None;
                self.ui.attachments.notice = Some(reason.clone());
                return Err(reason);
            }
        };
        let items = libellus_core::import::list_attachments(&ctx.doc);
        if self
            .ui
            .attachments
            .selected
            .is_some_and(|index| index >= items.len())
        {
            self.ui.attachments.selected = None;
        }
        self.ui.attachments.items = items;
        self.ui.attachments.notice = if mixed {
            Some(
                "This document mixes sources. This list names the first source only; staged additions are written on the next Save."
                    .to_string(),
            )
        } else {
            None
        };
        Ok(())
    }

    /// The file name offered as an attachment name for `path`.
    pub fn suggest_attachment_name(path: &str) -> String {
        Path::new(path.trim())
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Chooses one listed attachment and fills the extraction fields.
    pub fn select_attachment(&mut self, index: usize) {
        let Some(item) = self.ui.attachments.items.get(index).cloned() else {
            return;
        };
        self.ui.attachments.selected = Some(index);
        self.ui.attachments.name = item.name.clone();
        self.ui.attachments.extract_path = self
            .tool_default_dir()
            .join(&item.name)
            .to_string_lossy()
            .into_owned();
        self.ui.attachments.notice = None;
    }

    /// Stages one file to attach on the next Save.
    ///
    /// The bytes are read now so a missing or unreadable file is refused in the
    /// dialog rather than at Save. A name already in the file or already staged
    /// is refused: replacing an attachment silently would change a file the
    /// user attached without saying so.
    pub fn stage_attachment(&mut self) -> Result<(), String> {
        let path_text = self.ui.attachments.add_path.trim().to_string();
        let path = PathBuf::from(&path_text);
        if path_text.is_empty() {
            return Err("Type the path of the file to attach.".to_string());
        }
        if !path.is_file() {
            return Err(format!("{} is not a file that can be attached.", path.display()));
        }
        let name = if self.ui.attachments.add_name.trim().is_empty() {
            Self::suggest_attachment_name(&path_text)
        } else {
            self.ui.attachments.add_name.trim().to_string()
        };
        if name.is_empty() {
            return Err(format!(
                "{} has no file name to use as the attachment name.",
                path.display()
            ));
        }
        if self
            .ui
            .attachments
            .items
            .iter()
            .any(|item| item.name == name)
            || self
                .pending_edits
                .attachments
                .iter()
                .any(|item| item.name == name)
        {
            return Err(format!(
                "This document already has an attachment named `{name}`."
            ));
        }
        let bytes = fs::read(&path)
            .map_err(|error| format!("The file could not be read: {error}"))?;
        let size = bytes.len();
        self.pending_edits
            .attachments
            .push(libellus_core::Attachment { name: name.clone(), bytes });
        self.ui.attachments.notice =
            Some(format!("`{name}` ({size} bytes) staged for the next Save."));
        Ok(())
    }

    /// Extracts one attachment to the typed destination path.
    ///
    /// The bytes are decoded from the pinned source and written through the
    /// atomic byte writer with `KeepBoth`, so an existing file is never
    /// overwritten silently and the notice names the path that was actually
    /// written.
    pub fn extract_attachment_to(&mut self) -> Result<String, String> {
        if self.active_tab().is_none() {
            return Err("Open a document first.".to_string());
        }
        let name = self.ui.attachments.name.trim().to_string();
        if name.is_empty() {
            return Err("Choose an attachment to extract, or type its exact name.".to_string());
        }
        let dest_text = self.ui.attachments.extract_path.trim().to_string();
        let dest = PathBuf::from(&dest_text);
        if dest_text.is_empty() {
            return Err("Type the destination path for the extracted file.".to_string());
        }
        if dest.is_dir() {
            return Err(format!("{} is a folder, not a file path.", dest.display()));
        }
        let Some(parent) = dest.parent() else {
            return Err("Choose a destination inside an existing folder.".to_string());
        };
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(format!("The folder {} does not exist.", parent.display()));
        }
        let key = {
            let tab = self.active_tab().expect("checked above");
            let Some(source) = tab.model().sources.first() else {
                return Err("This document has no source to read.".to_string());
            };
            source.key.clone()
        };
        let bytes = self
            .sources
            .read_bytes(&key)
            .map_err(|error| error.user_message())?;
        let ctx = PdfCtx::from_bytes(&bytes, None).map_err(|error| error.user_message())?;
        let extracted = libellus_core::import::extract_attachment(&ctx.doc, &name)
            .map_err(|error| error.user_message())?;
        let written = libellus_core::pdf::atomic::write(
            &dest,
            &extracted,
            CollisionPolicy::KeepBoth,
        )
        .map_err(|error| error.user_message())?
        .ok_or_else(|| "No output path was resolved for the extracted attachment.".to_string())?;
        let path = written.path.to_string_lossy().into_owned();
        self.ui.attachments.notice = Some(format!(
            "Extracted `{name}` ({} bytes) to {path}.",
            extracted.len()
        ));
        Ok(path)
    }

    /// How many direct text replacements are waiting for the next Save.
    pub fn staged_text_edit_count(&self) -> usize {
        self.pending_edits.edits.len()
    }

    /// How many image edits are waiting for the next Save.
    pub fn staged_image_edit_count(&self) -> usize {
        self.pending_edits.image_edits.len()
    }

    /// Drops every staged text replacement without touching the document.
    pub fn clear_staged_text_edits(&mut self) {
        self.pending_edits.edits.clear();
    }

    /// Drops every staged image edit without touching the document.
    pub fn clear_staged_image_edits(&mut self) {
        self.pending_edits.image_edits.clear();
    }

    /// Opens the image edit dialog (FR-97) and reads page 1's image inventory.
    pub fn open_image_edit(&mut self, focus: Option<egui::Id>) {
        self.ui.image_edit.notice = None;
        self.ui.open_modal(Modal::ImageEdit, focus);
        let _ = self.refresh_image_edit();
    }

    /// Reads the image XObjects on the typed output page.
    ///
    /// The inventory comes from the first pinned source through core's one
    /// `image_inventory` scan. A multi-source plan cannot be inspected by
    /// opening one source; the dialog states that limit and staged edits still
    /// name output pages.
    pub fn refresh_image_edit(&mut self) -> Result<(), String> {
        if self.active_tab().is_none() {
            self.ui.image_edit.images.clear();
            self.ui.image_edit.selected = None;
            let reason = "Open a document first.".to_string();
            self.ui.image_edit.notice = Some(reason.clone());
            return Err(reason);
        }
        let page_number = match self.ui.image_edit.page.trim().parse::<u32>() {
            Ok(value) if value >= 1 => value,
            _ => {
                self.ui.image_edit.images.clear();
                self.ui.image_edit.selected = None;
                let reason = "Page must be a whole number starting at 1.".to_string();
                self.ui.image_edit.notice = Some(reason.clone());
                return Err(reason);
            }
        };
        let gathered = {
            let tab = self.active_tab().expect("checked above");
            let page_count = tab.model().page_count() as u32;
            match tab.model().sources.first() {
                None => Err("This document has no source to inspect.".to_string()),
                Some(source) if page_number > page_count => Err(format!(
                    "Page {page_number} does not exist; this document has {page_count} page(s)."
                )),
                Some(source) => Ok((source.key.clone(), tab.model().sources.len() > 1)),
            }
        };
        let (key, mixed) = match gathered {
            Ok(value) => value,
            Err(reason) => {
                self.ui.image_edit.images.clear();
                self.ui.image_edit.selected = None;
                self.ui.image_edit.notice = Some(reason.clone());
                return Err(reason);
            }
        };
        let bytes = match self.sources.read_bytes(&key) {
            Ok(bytes) => bytes,
            Err(error) => {
                let reason = error.user_message();
                self.ui.image_edit.images.clear();
                self.ui.image_edit.selected = None;
                self.ui.image_edit.notice = Some(reason.clone());
                return Err(reason);
            }
        };
        let ctx = match PdfCtx::from_bytes(&bytes, None) {
            Ok(ctx) => ctx,
            Err(error) => {
                let reason = error.user_message();
                self.ui.image_edit.images.clear();
                self.ui.image_edit.selected = None;
                self.ui.image_edit.notice = Some(reason.clone());
                return Err(reason);
            }
        };
        let mut items = libellus_core::image_inventory(&ctx.doc, &ctx.pages);
        items.retain(|item| item.page == page_number);
        self.ui.image_edit.images = items;
        self.ui.image_edit.selected = None;
        self.ui.image_edit.notice = if mixed {
            Some(
                "This document mixes sources. This list names the first source only; staged edits use output page numbers."
                    .to_string(),
            )
        } else if self.ui.image_edit.images.is_empty() {
            Some("No image XObjects were found on this page.".to_string())
        } else {
            None
        };
        Ok(())
    }

    /// Chooses one listed image and fills its resource name.
    pub fn select_image_edit(&mut self, index: usize) {
        let Some(item) = self.ui.image_edit.images.get(index).cloned() else {
            return;
        };
        self.ui.image_edit.selected = Some(index);
        self.ui.image_edit.name = item.name;
        self.ui.image_edit.notice = None;
    }

    /// Stages one image edit for the next Save.
    ///
    /// Every field is parsed here and at least one operation is required. A
    /// replacement file is decoded once to refuse a bad image before it is
    /// staged; a refusal leaves the staged list untouched.
    pub fn stage_image_edit(&mut self) -> Result<(), String> {
        let Some(tab) = self.active_tab() else {
            return Err("Open a document first.".to_string());
        };
        let page_count = tab.model().page_count();
        let page_number = self
            .ui
            .image_edit
            .page
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|value| *value >= 1)
            .ok_or_else(|| "Page must be a whole number starting at 1.".to_string())?;
        if page_number as usize > page_count {
            return Err(format!(
                "Page {page_number} does not exist; this document has {page_count} page(s)."
            ));
        }
        let name = self
            .ui
            .image_edit
            .name
            .trim()
            .trim_start_matches('/')
            .to_string();
        if name.is_empty() {
            return Err(
                "Type the image resource name, or load the page and choose one.".to_string(),
            );
        }

        let replace = match self.ui.image_edit.replace_path.trim() {
            "" => None,
            text => {
                let path = PathBuf::from(text);
                if !path.is_file() {
                    return Err(format!(
                        "{} is not an image file. Supply a PNG or JPEG file.",
                        path.display()
                    ));
                }
                let bytes = fs::read(&path)
                    .map_err(|error| format!("The image could not be read: {error}"))?;
                InputImage::from_bytes(bytes.clone())
                    .map_err(|error| error.user_message())?;
                Some(bytes)
            }
        };
        let crop = match self.ui.image_edit.crop.trim() {
            "" => None,
            text => Some(parse_quad(text, "Crop")?),
        };
        let rotate = match self.ui.image_edit.rotate.trim() {
            "" => None,
            text => {
                let degrees = text
                    .parse::<i32>()
                    .map_err(|_| "Rotation must be a whole number of degrees.".to_string())?;
                if degrees % 90 != 0 {
                    return Err("Rotation must be a multiple of 90 degrees.".to_string());
                }
                if degrees % 360 == 0 {
                    None
                } else {
                    Some(degrees)
                }
            }
        };
        let resize = match self.ui.image_edit.resize.trim() {
            "" => None,
            text => {
                let [width, height] = parse_pair(text, "Resize")?;
                if width <= 0.0 || height <= 0.0 {
                    return Err(
                        "Resize needs a positive width and height in points.".to_string(),
                    );
                }
                Some([width, height])
            }
        };
        let opacity = match self.ui.image_edit.opacity.trim() {
            "" => None,
            text => {
                let percent = text
                    .parse::<f64>()
                    .map_err(|_| "Opacity must be a number from 0 to 100.".to_string())?;
                if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
                    return Err("Opacity must be a number from 0 to 100.".to_string());
                }
                Some(percent / 100.0)
            }
        };
        if replace.is_none()
            && crop.is_none()
            && rotate.is_none()
            && resize.is_none()
            && opacity.is_none()
        {
            return Err(
                "Give at least one operation: replace, crop, rotate, resize or opacity."
                    .to_string(),
            );
        }

        let spec = libellus_core::ImageEditSpec {
            page: page_number,
            name,
            replace,
            crop,
            rotate,
            resize,
            opacity,
        };
        self.pending_edits.image_edits.push(spec);
        self.ui.image_edit.notice = Some(
            "Image edit staged for the next Save. The image is not changed until then."
                .to_string(),
        );
        Ok(())
    }

    fn export_destination(&self, format: ExportFormat) -> String {
        let directory = self.tool_default_dir();
        let stem = self.output_stem();
        let path = if format.is_per_page() {
            directory.join(format!("{stem}_images"))
        } else {
            directory.join(format!("{stem}_export.{}", format.extension()))
        };
        path.to_string_lossy().into_owned()
    }

    /// Queues one export through the render worker.
    ///
    /// The dialog never constructs a renderer and never writes a file. It builds
    /// one `ExportSpec`; the render worker extracts or rasterises and encodes,
    /// then the job worker writes the prepared bytes through the one atomic byte
    /// writer.
    pub fn queue_export(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let format = ExportFormat::parse(&self.ui.export.format).ok_or_else(|| {
            "Choose txt, md, rtf, html, png, jpg, tiff, docx, xlsx or pptx.".to_string()
        })?;
        let destination = PathBuf::from(self.ui.export.output.trim());
        if format.is_per_page() {
            if destination.as_os_str().is_empty() {
                return Err("Type the folder for the exported images.".to_string());
            }
            if destination.is_file() {
                return Err(format!(
                    "{} is a file, not a folder for the exported images.",
                    destination.display()
                ));
            }
        } else {
            Self::validate_output_path(&destination, "output")?;
        }

        let dpi_message = format!(
            "DPI must be a whole number between {} and {}.",
            libellus_core::limits::EXPORT_DPI_MIN,
            libellus_core::limits::EXPORT_DPI_MAX
        );
        let dpi = self
            .ui
            .export
            .dpi
            .trim()
            .parse::<u16>()
            .map_err(|_| dpi_message)?;
        let jpeg_quality = self
            .ui
            .export
            .jpeg_quality
            .trim()
            .parse::<u8>()
            .map_err(|_| "JPEG quality must be a whole number from 1 to 100.".to_string())?;
        let pages_text = self.ui.export.pages.clone();

        let (pages, stem) = {
            let tab = self
                .active_tab()
                .ok_or_else(|| "Open a document first.".to_string())?;
            let indices = crop::parse_pages(&pages_text, tab.model().page_count() as u32)?;
            let mut pages = Vec::with_capacity(indices.len());
            for index in indices {
                let entry = tab.model().pages.get(index as usize).ok_or_else(|| {
                    format!("Page {} is no longer in this document.", index + 1)
                })?;
                pages.push(ExportPage::new(
                    entry.source_key.clone(),
                    entry.source_index,
                    entry.rotation,
                ));
            }
            (pages, self.output_stem())
        };
        let spec = ExportSpec {
            format,
            destination,
            stem,
            pages,
            dpi,
            jpeg_quality,
            policy: CollisionPolicy::KeepBoth,
        };
        spec.validate().map_err(|error| error.user_message())?;

        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let id = libellus_core::JobId::next();
        let cancel = CancelToken::new();
        self.job = Some(RunningJob {
            id,
            cancel: cancel.clone(),
            tab: self.active_tab().map(|tab| tab.id()),
            write_back: false,
        });
        self.ui.export.notice = None;
        self.queue(Command::Export { id, spec, cancel });
        Ok(())
    }

    /// Prepares the Batch dialog (FR-70).
    ///
    /// The output folder follows the last folder used until the user edits it.
    /// Opening the dialog while a batch runs keeps the rows that batch has
    /// produced so far.
    pub fn open_batch(&mut self, focus: Option<egui::Id>) {
        if self.ui.batch.out_dir.trim().is_empty() {
            let dir = self.tool_default_dir().join("batch");
            self.ui.batch.out_dir = dir.to_string_lossy().into_owned();
        }
        if !self.ui.batch.running {
            self.ui.batch.results.clear();
            self.ui.batch.summary = None;
        }
        self.ui.batch.notice = None;
        self.ui.open_modal(Modal::Batch, focus);
    }

    /// Prepares the OCR dialog (FR-15…FR-19, FR-108).
    ///
    /// The output copy defaults to `<stem>-searchable.pdf` beside the last
    /// folder used, the language list to `en` and the DPI to the core default.
    /// The pack folder is seeded from the imported model directory when the
    /// user has set one; otherwise the dialog leaves it blank so the worker
    /// searches the default roots.
    pub fn open_ocr(&mut self, focus: Option<egui::Id>) {
        if self.ui.ocr.output.trim().is_empty() {
            let stem = self.output_stem();
            let path = self.tool_default_dir().join(format!("{stem}-searchable.pdf"));
            self.ui.ocr.output = path.to_string_lossy().into_owned();
        }
        if self.ui.ocr.languages.trim().is_empty() {
            self.ui.ocr.languages = "en".to_string();
        }
        if self.ui.ocr.dpi.trim().is_empty() {
            self.ui.ocr.dpi = libellus_core::limits::DEFAULT_OCR_DPI.to_string();
        }
        if self.ui.ocr.pack_root.trim().is_empty() {
            if let Some(dir) = &self.prefs.ocr_model_dir {
                self.ui.ocr.pack_root = dir.to_string_lossy().into_owned();
            }
        }
        if self.ui.ocr.font_name.trim().is_empty() {
            self.ui.ocr.font_name = "OCR".to_string();
        }
        self.ui.ocr.notice = None;
        self.ui.open_modal(Modal::Ocr, focus);
    }

    /// Validates the OCR form and queues the render worker's recognition pass.
    ///
    /// Nothing is written here. The render worker loads the local packs before
    /// reading any pixel and returns fitted layer specs in
    /// `Event::OcrPrepared`; the app then forwards them to the job thread as a
    /// `SaveWith` copy, so the one write path still writes the file. A blank
    /// page list is sent as `only_without_text`, which the worker resolves
    /// against the pages' current text layers.
    pub fn queue_ocr(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let destination = PathBuf::from(self.ui.ocr.output.trim());
        Self::validate_output_path(&destination, "output")?;
        let dpi_message = format!(
            "DPI must be a whole number between {} and {}.",
            libellus_core::limits::OCR_DPI_MIN,
            libellus_core::limits::OCR_DPI_MAX
        );
        let dpi = self
            .ui
            .ocr
            .dpi
            .trim()
            .parse::<u16>()
            .map_err(|_| dpi_message.clone())?;
        if !(libellus_core::limits::OCR_DPI_MIN..=libellus_core::limits::OCR_DPI_MAX).contains(&dpi) {
            return Err(dpi_message);
        }
        let languages: Vec<String> = self
            .ui
            .ocr
            .languages
            .split(|character: char| character == ',' || character.is_whitespace())
            .map(|part| part.trim().to_ascii_lowercase())
            .filter(|part| !part.is_empty())
            .collect();
        if languages.is_empty() {
            return Err("Name at least one language code, such as en or id.".to_string());
        }
        let face_name = self.ui.ocr.font_name.trim();
        if face_name.is_empty() {
            return Err("Name the substitute face written into /BaseFont.".to_string());
        }
        let face_path = PathBuf::from(self.ui.ocr.font_path.trim());
        if face_path.as_os_str().is_empty() {
            return Err("Choose a TrueType face file for the invisible text layer.".to_string());
        }
        if !face_path.is_file() {
            return Err(format!(
                "The face file {} does not exist. Choose a TrueType file.",
                face_path.display()
            ));
        }
        let pack_root = {
            let typed = self.ui.ocr.pack_root.trim();
            if typed.is_empty() {
                None
            } else {
                Some(PathBuf::from(typed))
            }
        };
        let pages_text = self.ui.ocr.pages.clone();
        let only_without_text = pages_text.trim().is_empty();
        let (pages, tab_id) = {
            let tab = self
                .active_tab()
                .ok_or_else(|| "Open a document first.".to_string())?;
            let indices = crop::parse_pages(&pages_text, tab.model().page_count() as u32)?;
            let mut pages = Vec::with_capacity(indices.len());
            for index in indices {
                let entry = tab.model().pages.get(index as usize).ok_or_else(|| {
                    format!("Page {} is no longer in this document.", index + 1)
                })?;
                pages.push(libellus_core::message::OcrPageRequest {
                    key: entry.source_key.clone(),
                    index: entry.source_index,
                    rotation: entry.rotation,
                    page: index + 1,
                });
            }
            (pages, tab.id())
        };
        let face = libellus_core::font_subset::FontFace {
            name: face_name.to_string(),
            path: face_path,
        };
        let id = libellus_core::JobId::next();
        let cancel = CancelToken::new();
        self.job = Some(RunningJob {
            id,
            cancel: cancel.clone(),
            tab: Some(tab_id),
            write_back: false,
        });
        self.pending_ocr = Some(destination);
        self.ui.ocr.notice = None;
        self.ui.ocr.status = None;
        self.ui.ocr.running = true;
        self.queue(Command::OcrPrepare {
            id,
            pages,
            only_without_text,
            dpi,
            languages,
            pack_root,
            face,
            show_layer: self.ui.ocr.show_layer,
            cancel,
        });
        Ok(())
    }

    /// Opens the PDF/UA dialog with a fresh copy name and the document's title.
    pub fn open_ua(&mut self, focus: Option<egui::Id>) {
        if self.ui.ua.output.trim().is_empty() {
            let stem = self.output_stem();
            let path = self.tool_default_dir().join(format!("{stem}-accessible.pdf"));
            self.ui.ua.output = path.to_string_lossy().into_owned();
        }
        if self.ui.ua.title.trim().is_empty() {
            self.ui.ua.title = self
                .active_tab()
                .and_then(|tab| tab.model().metadata.title.clone())
                .unwrap_or_default();
        }
        if self.ui.ua.language.trim().is_empty() {
            self.ui.ua.language = "en".to_string();
        }
        self.ui.ua.notice = None;
        self.ui.ua.running = false;
        self.ui.open_modal(Modal::Ua, focus);
    }

    /// Queues one tagged copy through the single write path.
    ///
    /// The form owns no PDF work: it validates the language, page list and
    /// destination, then hands a `UaSpec` to `SaveWith` in copy mode. The plan
    /// still points at the source, so tagging a copy can never change the
    /// document the user has open.
    pub fn queue_ua(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let language = self.ui.ua.language.trim().to_string();
        if language.is_empty() {
            return Err("Name a document language such as en or id.".to_string());
        }
        let destination = PathBuf::from(self.ui.ua.output.trim());
        Self::validate_output_path(&destination, "output")?;
        let (pages, tab_id, model) = {
            let tab = self
                .active_tab()
                .ok_or_else(|| "Open a document first.".to_string())?;
            let indices = crop::parse_pages(&self.ui.ua.pages, tab.model().page_count() as u32)?;
            let pages = indices.into_iter().map(|index| index + 1).collect();
            (pages, tab.id(), Box::new(tab.model().clone()))
        };
        let title = {
            let text = self.ui.ua.title.trim();
            if text.is_empty() {
                None
            } else {
                Some(text.to_string())
            }
        };
        let alts: Vec<String> = self
            .ui
            .ua
            .alts
            .lines()
            .map(|line| line.trim().to_string())
            .collect();
        let spec = libellus_core::UaSpec {
            language,
            title,
            pages,
            alts,
        };
        let materialisation = {
            let tab = self
                .tabs
                .get(tab_id)
                .ok_or_else(|| "The document closed while the form was open.".to_string())?;
            let mut materialisation =
                Self::tab_materialisation(tab, &self.pending_crops, &self.pending_edits);
            materialisation.ua = Some(spec);
            materialisation
        };
        let policy = if self.ui.ua.keep_both {
            CollisionPolicy::KeepBoth
        } else {
            CollisionPolicy::Replace
        };
        let id = libellus_core::JobId::next();
        let cancel = CancelToken::new();
        self.job = Some(RunningJob {
            id,
            cancel: cancel.clone(),
            tab: Some(tab_id),
            write_back: false,
        });
        self.pending_ua = Some(destination.clone());
        self.ui.ua.running = true;
        self.ui.ua.notice = None;
        self.queue(Command::Run {
            id,
            job: JobKind::SaveWith {
                dest: destination,
                policy,
                mode: libellus_core::SaveMode::Copy,
                model,
                store: self.sources.clone(),
                materialisation: Box::new(materialisation),
            },
            cancel,
        });
        Ok(())
    }

    /// Appends the origin path of every open document to the batch's file list.
    ///
    /// Returns how many paths were added. A tab with no file on disk (a new
    /// document, an extracted subset) has nothing to batch and is skipped, and
    /// a path already listed is not added twice.
    pub fn add_open_documents_to_batch(&mut self) -> usize {
        let origins: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|tab| tab.origin())
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let mut existing: BTreeSet<String> = self
            .ui
            .batch
            .inputs
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect();
        let mut added = 0;
        for origin in origins {
            if existing.insert(origin.clone()) {
                let inputs = &mut self.ui.batch.inputs;
                if !inputs.is_empty() && !inputs.ends_with('\n') {
                    inputs.push('\n');
                }
                inputs.push_str(&origin);
                added += 1;
            }
        }
        added
    }

    /// Queues the batch described by the Batch dialog (FR-70).
    ///
    /// Every refusal happens here, before a job exists. Input paths are not
    /// checked against the filesystem: a missing or unreadable file is a
    /// per-file result, which is exactly what a batch promises — one bad file
    /// does not stop the rest.
    pub fn queue_batch(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let inputs: Vec<PathBuf> = self
            .ui
            .batch
            .inputs
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .collect();
        if inputs.is_empty() {
            return Err("Add at least one PDF path, one per line.".to_string());
        }
        let out_dir = PathBuf::from(self.ui.batch.out_dir.trim());
        if out_dir.as_os_str().is_empty() {
            return Err("Type the output folder for the batch.".to_string());
        }
        if out_dir.is_file() {
            return Err(format!(
                "{} is a file, not a folder for the batch output.",
                out_dir.display()
            ));
        }
        let op = match self
            .ui
            .batch
            .operation
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "convert" => {
                let format = ExportFormat::parse(&self.ui.batch.format)
                    .ok_or_else(|| "Choose docx, xlsx, tiff or pptx.".to_string())?;
                let dpi = Self::parse_dpi(&self.ui.batch.dpi)?;
                libellus_core::batch::BatchOp::convert(format, dpi)?
            }
            "compress" => {
                let preset = CompressPreset::parse(&self.ui.batch.preset)
                    .ok_or_else(|| "Choose web, print or archive.".to_string())?;
                let quality_text = self.ui.batch.quality.trim();
                let image_quality = if quality_text.is_empty() {
                    None
                } else {
                    let quality = quality_text.parse::<u8>().map_err(|_| {
                        "Image quality must be a whole number from 1 to 100.".to_string()
                    })?;
                    Some(quality)
                };
                libellus_core::batch::BatchOp::compress(CompressSpec {
                    preset,
                    image_quality,
                })?
            }
            _ => return Err("Choose convert or compress.".to_string()),
        };

        let id = libellus_core::JobId::next();
        let cancel = CancelToken::new();
        self.job = Some(RunningJob {
            id,
            cancel,
            tab: None,
            write_back: false,
        });
        self.batch_run = Some(BatchRun {
            id,
            op,
            inputs,
            out_dir,
            next: 0,
            active: None,
            results: Vec::new(),
        });
        self.ui.batch.results.clear();
        self.ui.batch.summary = None;
        self.ui.batch.notice = None;
        self.ui.batch.running = true;
        self.advance_batch();
        Ok(())
    }

    /// Sends the next batch file, or ends the batch when the queue is done or
    /// the cancel token is set.
    ///
    /// Convert is prepared on the render thread (pdfium owns the document) and
    /// written by the job thread; compress is a job-thread write. Either way the
    /// next file is not sent until this one reports back, so cancel stops at a
    /// file boundary and a failed file never takes the rest of the queue down.
    fn advance_batch(&mut self) {
        let Some(run) = self.batch_run.as_ref() else {
            return;
        };
        let Some(running) = self.job.as_ref() else {
            return;
        };
        let cancel = running.cancel.clone();
        let id = run.id;
        if cancel.is_cancelled() || run.next >= run.inputs.len() {
            self.finish_batch();
            return;
        }
        let index = run.next;
        let input = run.inputs[index].clone();
        let op = run.op;
        let out_dir = run.out_dir.clone();
        if let Some(run) = self.batch_run.as_mut() {
            run.next += 1;
            run.active = Some(index);
        }
        match op {
            libellus_core::batch::BatchOp::Convert { format, dpi } => {
                self.queue(Command::BatchConvert {
                    id,
                    index: index as u32,
                    input,
                    format,
                    dpi,
                    out_dir,
                    cancel,
                });
            }
            libellus_core::batch::BatchOp::Compress { spec } => {
                let dest = out_dir.join(libellus_core::batch::output_name(&input, op.extension()));
                self.queue(Command::Run {
                    id,
                    job: JobKind::BatchCompress { input, dest, spec },
                    cancel,
                });
            }
        }
    }

    /// Ends the batch in flight and reports its summary.
    fn finish_batch(&mut self) {
        let Some(run) = self.batch_run.take() else {
            return;
        };
        let cancelled = self
            .job
            .as_ref()
            .map(|running| running.cancel.is_cancelled())
            .unwrap_or(false);
        self.job = None;
        self.ui.progress = None;
        let total = run.inputs.len();
        let succeeded = run.results.iter().filter(|result| result.ok).count();
        let failed = run.results.len().saturating_sub(succeeded);
        let summary = if cancelled {
            format!(
                "Batch cancelled: {} of {total} file(s) processed. Files already written were left in place.",
                run.results.len()
            )
        } else if failed == 0 {
            format!(
                "Batch finished: {succeeded} of {total} file(s) written to {}.",
                run.out_dir.display()
            )
        } else {
            format!(
                "Batch finished: {succeeded} of {total} file(s) succeeded, {failed} failed. Every input has a row in the Batch dialog."
            )
        };
        self.ui.batch.running = false;
        self.ui.batch.results = run.results;
        self.ui.batch.summary = Some(summary.clone());
        let kind = if cancelled || failed > 0 {
            NoticeKind::Info
        } else {
            NoticeKind::Success
        };
        self.notify(kind, summary);
    }

    /// Records the file that just finished and asks for the next one.
    ///
    /// A file that completed is recorded even if cancel arrived while it was
    /// writing — the output exists. A file that failed because the batch was
    /// cancelled is not recorded as a failure; it simply never ran to completion.
    fn finish_batch_file(
        &mut self,
        ok: bool,
        code: Option<ErrorCode>,
        message: Option<String>,
        payload: Option<libellus_core::JobPayload>,
    ) {
        let cancelled = self
            .job
            .as_ref()
            .map(|running| running.cancel.is_cancelled())
            .unwrap_or(false)
            || code == Some(ErrorCode::Cancelled);
        if let Some(run) = self.batch_run.as_mut() {
            let index = run.active.take();
            if let Some(index) = index {
                if let Some(input) = run.inputs.get(index).cloned() {
                    if ok {
                        let output = payload.and_then(|payload| payload.path);
                        let message = message.unwrap_or_else(|| "Finished.".to_string());
                        run.results.push(BatchFileResult {
                            input,
                            ok: true,
                            output,
                            message,
                        });
                    } else if !cancelled {
                        let message = message.unwrap_or_else(|| {
                            "The file could not be processed.".to_string()
                        });
                        run.results.push(BatchFileResult {
                            input,
                            ok: false,
                            output: None,
                            message,
                        });
                    }
                }
            }
        }
        if cancelled {
            self.finish_batch();
        } else {
            self.advance_batch();
        }
    }

    fn queue_tool_job(&mut self, tab: Option<TabId>, job: JobKind) -> Result<(), String> {
        if self.job.is_some() {
            return Err("A job is already running. Wait for it to finish.".to_string());
        }
        let id = libellus_core::JobId::next();
        let cancel = CancelToken::new();
        self.job = Some(RunningJob {
            id,
            cancel: cancel.clone(),
            tab,
            write_back: false,
        });
        self.ui.tools.notice = None;
        self.queue(Command::Run { id, cancel, job });
        Ok(())
    }

    /// Builds one merged plan from the paths typed in the Tools dialog.
    ///
    /// Every input is pinned and parsed before a job is queued, so an unreadable
    /// fourth file leaves no output behind. Pages are appended per input, not per
    /// distinct source, so merging one file with itself doubles its pages.
    pub fn queue_merge(&mut self) -> Result<(), String> {
        let inputs = self.ui.tools.merge_inputs.clone();
        let paths: Vec<PathBuf> = inputs
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .collect();
        if paths.is_empty() {
            return Err("Type at least one PDF path, one per line.".to_string());
        }
        for path in &paths {
            if !path.is_file() {
                return Err(format!("{} is not a file that can be merged.", path.display()));
            }
        }
        let destination = PathBuf::from(self.ui.tools.merge_output.trim());
        Self::validate_output_path(&destination, "output")?;

        let mut sources: Vec<SourceRef> = Vec::new();
        let mut pages: Vec<PageEntry> = Vec::new();
        let mut title = String::new();
        for path in &paths {
            let opened = self.sources.open(path).map_err(|error| error.user_message())?;
            let bytes = self
                .sources
                .read_bytes(&opened.key)
                .map_err(|error| error.user_message())?;
            let parsed = PdfCtx::from_bytes(&bytes, None).map_err(|error| error.user_message())?;
            let count = u32::try_from(parsed.page_count())
                .map_err(|_| "That file has more pages than a plan can index.".to_string())?;
            let mut source = self
                .sources
                .source_ref(&opened.key, count, &parsed.version.to_string())
                .ok_or_else(|| "The file could not be pinned for editing.".to_string())?;
            source.path = path.clone();
            if sources.is_empty() {
                title = source.stem();
            }
            if !sources.iter().any(|known| known.key == source.key) {
                sources.push(source.clone());
            }
            for index in 0..count {
                pages.push(PageEntry::new(
                    next_uid(),
                    source.key.clone(),
                    index,
                    Rotation::R0,
                ));
            }
        }
        if pages.is_empty() {
            return Err("None of the chosen files has a page to merge.".to_string());
        }

        let model = DocumentModel {
            id: format!("app-merge-{}", format::now_ms()),
            title,
            sources,
            pages,
            metadata: MetadataDraft::default(),
            ..DocumentModel::default()
        };
        self.queue_tool_job(
            None,
            JobKind::SaveWith {
                dest: destination,
                policy: CollisionPolicy::KeepBoth,
                mode: SaveMode::Copy,
                model: Box::new(model),
                store: self.sources.clone(),
                materialisation: Box::new(Materialisation::default()),
            },
        )
    }

    /// Queues one output file per ascending, non-overlapping page range.
    pub fn queue_split(&mut self) -> Result<(), String> {
        let tab = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?;
        let page_count = tab.model().page_count() as u32;
        let ranges = parse_ranges(&self.ui.tools.split_ranges, page_count)
            .map_err(|error| error.user_message())?;
        let dir = PathBuf::from(self.ui.tools.split_dir.trim());
        if dir.as_os_str().is_empty() {
            return Err("Type the folder for the split files.".to_string());
        }
        if dir.is_file() {
            return Err(format!("{} is a file, not a folder.", dir.display()));
        }
        let stem = tab
            .model()
            .sources
            .first()
            .map(|source| source.stem())
            .unwrap_or_else(|| "pages".to_string());
        let segments: Vec<libellus_core::Segment> = ranges
            .iter()
            .map(|range| {
                libellus_core::Segment::new(
                    range.first,
                    range.last,
                    suggest_range_name(&stem, range.first, range.last),
                )
            })
            .collect();
        let model = Box::new(tab.model().clone());
        self.queue_tool_job(
            Some(tab.id()),
            JobKind::SplitToDir {
                dir,
                segments,
                model,
            },
        )
    }

    /// Queues a copy written through the compression pass.
    pub fn queue_compress(&mut self) -> Result<(), String> {
        self.ui.tools.compress_report = None;
        let tab = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?;
        let preset = CompressPreset::parse(&self.ui.tools.compress_preset)
            .ok_or_else(|| "Choose web, print or archive.".to_string())?;
        let quality_text = self.ui.tools.compress_quality.trim();
        let image_quality = if quality_text.is_empty() {
            None
        } else {
            let quality = quality_text
                .parse::<u8>()
                .map_err(|_| "Image quality must be a whole number from 1 to 100.".to_string())?;
            Some(quality)
        };
        let spec = CompressSpec {
            preset,
            image_quality,
        };
        spec.validate().map_err(|error| error.user_message())?;
        let destination = PathBuf::from(self.ui.tools.compress_output.trim());
        Self::validate_output_path(&destination, "output")?;
        let model = Box::new(tab.model().clone());
        let mut before = 0u64;
        let mut seen = BTreeSet::new();
        for source in &model.sources {
            if seen.insert(source.key.as_str().to_string()) {
                if let Ok(bytes) = self.sources.read_bytes(&source.key) {
                    before = before.saturating_add(bytes.len() as u64);
                }
            }
        }
        let mut materialisation = Self::tab_materialisation(tab, &self.pending_crops, &self.pending_edits);
        materialisation.compress = Some(spec);
        let queued = self.queue_tool_job(
            Some(tab.id()),
            JobKind::SaveWith {
                dest: destination,
                policy: CollisionPolicy::KeepBoth,
                mode: SaveMode::Copy,
                model,
                store: self.sources.clone(),
                materialisation: Box::new(materialisation),
            },
        );
        if queued.is_ok() {
            self.pending_compress = Some(before);
        }
        queued
    }

    /// Commits the metadata draft to the plan, then queues a copy that writes it.
    ///
    /// Untouched fields stay `None`, which `metadata::apply` reads as "keep the
    /// source value". A field the user cleared is `Some(String::new())`, which is
    /// the only way to ask for an empty value.
    pub fn queue_metadata(&mut self) -> Result<(), String> {
        let tab = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?;
        let original = self.ui.tools.metadata_original.clone();
        let value = self.ui.tools.metadata_value.clone();
        let changed = |index: usize| value[index] != original[index];
        let field = |index: usize| -> Option<String> {
            if changed(index) {
                Some(value[index].clone())
            } else {
                None
            }
        };
        let keywords = if changed(3) {
            Some(
                value[3]
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect(),
            )
        } else {
            None
        };
        let draft = MetadataDraft {
            title: field(0),
            author: field(1),
            subject: field(2),
            keywords,
            creator: field(4),
        };
        if draft.is_empty() {
            return Err("Change at least one metadata field before queuing the edit.".to_string());
        }
        let destination = PathBuf::from(self.ui.tools.metadata_output.trim());
        Self::validate_output_path(&destination, "output")?;

        let model = {
            let tab = self
                .active_tab()
                .ok_or_else(|| "Open a document first.".to_string())?;
            let mut model = tab.model().clone();
            model.metadata = draft;
            model
        };
        self.active_tab_mut()
            .ok_or_else(|| "Open a document first.".to_string())?
            .session_mut()
            .commit("edit metadata", |_| Ok(model))
            .map_err(|error| error.user_message())?;

        let tab = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?;
        let model = Box::new(tab.model().clone());
        let materialisation = Self::tab_materialisation(tab, &self.pending_crops, &self.pending_edits);
        self.queue_tool_job(
            Some(tab.id()),
            JobKind::SaveWith {
                dest: destination,
                policy: CollisionPolicy::KeepBoth,
                mode: SaveMode::Copy,
                model,
                store: self.sources.clone(),
                materialisation: Box::new(materialisation),
            },
        )
    }

    /// Queues a copy with the selected sanitising hazards removed.
    pub fn queue_sanitise(&mut self) -> Result<(), String> {
        let tools = &self.ui.tools;
        let spec = SanitiseSpec {
            metadata: tools.sanitise_metadata,
            scripts: tools.sanitise_scripts,
            hidden_layers: tools.sanitise_hidden_layers,
            embedded_files: tools.sanitise_embedded_files,
        };
        if !spec.any() {
            return Err("Select at least one hazard to remove.".to_string());
        }
        let destination = PathBuf::from(tools.sanitise_output.trim());
        Self::validate_output_path(&destination, "output")?;
        let tab = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?;
        let model = Box::new(tab.model().clone());
        let mut materialisation = Self::tab_materialisation(tab, &self.pending_crops, &self.pending_edits);
        materialisation.sanitise = Some(spec);
        self.queue_tool_job(
            Some(tab.id()),
            JobKind::SaveWith {
                dest: destination,
                policy: CollisionPolicy::KeepBoth,
                mode: SaveMode::Copy,
                model,
                store: self.sources.clone(),
                materialisation: Box::new(materialisation),
            },
        )
    }

    /// Retries the pending encrypted open with the password typed in the dialog.
    pub fn submit_password(&mut self) -> Result<(), String> {
        let path = PathBuf::from(self.ui.password.path.trim());
        if path.as_os_str().is_empty() {
            return Err("Open the file again.".to_string());
        }
        if !path.exists() {
            return Err(format!("No file exists at {}.", path.display()));
        }
        let password = self.ui.password.password.clone();
        if password.is_empty() {
            return Err("Type the document's password.".to_string());
        }
        self.pending_open = Some(path.clone());
        self.ui.password.notice = None;
        self.queue(Command::Open {
            path,
            password: Some(password),
        });
        Ok(())
    }

    /// Opens the New document dialog, seeding the output path when it is empty.
    pub fn open_new_doc(&mut self, focus: Option<egui::Id>) {
        if self.ui.new_doc.output.trim().is_empty() {
            self.ui.new_doc.output = self
                .tool_default_dir()
                .join("new-document.pdf")
                .to_string_lossy()
                .to_string();
        }
        self.ui.new_doc.notice = None;
        self.ui.open_modal(Modal::NewDoc, focus);
    }

    /// Creates a blank document through the single write path, then opens it.
    pub fn queue_new_doc(&mut self) -> Result<(), String> {
        let form = &self.ui.new_doc;
        let pages: u32 = form
            .pages
            .trim()
            .parse()
            .map_err(|_| "Type the number of pages as a whole number.".to_string())?;
        let size = libellus_core::import::PAGE_SIZES
            .get(form.size)
            .copied()
            .ok_or_else(|| "Choose one of the standard page sizes.".to_string())?;
        let destination = PathBuf::from(form.output.trim());
        Self::validate_output_path(&destination, "output")?;
        let spec = libellus_core::import::BlankSpec { pages, size };
        let written = libellus_core::import::blank_pdf(
            &spec,
            &destination,
            CollisionPolicy::KeepBoth,
            self.sources.root(),
        )
        .map_err(|error| error.user_message())?;
        let Some(written) = written else {
            return Err("The destination already exists and was left alone.".to_string());
        };
        self.open_path(&written.path);
        self.show_view(View::Editor);
        Ok(())
    }

    /// Opens the Protect dialog, seeding the output path when it is empty.
    pub fn open_protect(&mut self, focus: Option<egui::Id>) {
        if self.tabs.is_empty() {
            self.notify(NoticeKind::Info, "Open a document first.");
            return;
        }
        if self.ui.protect.output.trim().is_empty() {
            self.ui.protect.output = self
                .tool_output_path("protected")
                .to_string_lossy()
                .to_string();
        }
        self.ui.protect.notice = None;
        self.ui.open_modal(Modal::Protect, focus);
    }

    /// Queues an encrypted copy: AES-256 with an open password and/or a
    /// restricted permission set, written through the shared save job.
    pub fn queue_protect(&mut self) -> Result<(), String> {
        let form = &self.ui.protect;
        let permissions = PermissionSet {
            print: form.allow_print,
            copy: form.allow_copy,
            edit: form.allow_edit,
            annotate: form.allow_annotate,
        };
        if form.password.is_empty() && permissions == PermissionSet::all() {
            return Err(
                "Enter an open password or turn off at least one permission.".to_string(),
            );
        }
        let destination = PathBuf::from(form.output.trim());
        Self::validate_output_path(&destination, "output")?;
        let owner_password = {
            let owner = form.owner_password.trim();
            if owner.is_empty() {
                None
            } else {
                Some(owner.to_string())
            }
        };
        let spec = EncryptionSpec {
            user_password: form.password.clone(),
            owner_password,
            permissions,
        };
        let tab = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?;
        let model = Box::new(tab.model().clone());
        let mut materialisation =
            Self::tab_materialisation(tab, &self.pending_crops, &self.pending_edits);
        materialisation.encryption = Some(spec);
        self.queue_tool_job(
            Some(tab.id()),
            JobKind::SaveWith {
                dest: destination,
                policy: CollisionPolicy::KeepBoth,
                mode: SaveMode::Copy,
                model,
                store: self.sources.clone(),
                materialisation: Box::new(materialisation),
            },
        )
    }

    /// Leaves the Markup dialog with the page canvas ready for a drag.
    ///
    /// Reading mode is set here so a drawing started from the Comments panel
    /// still shows the drawing inspector, not the comment list that launched it.
    pub fn start_markup_drawing(&mut self) {
        self.ui.annotate_drawing = true;
        self.ui.mark_capture = MarkCapture::default();
        self.ui.annotate_notice = None;
        self.ui.mode = Mode::Pages;
    }

    /// Stages one baked-mark request for the next Save.
    ///
    /// The dialog never writes a PDF. It builds core overlay, background and
    /// signature specs, then records them at the current history cursor, so
    /// one submission is one undo step. The write path stays the only writer.
    pub fn stage_overlay(&mut self) -> Result<usize, String> {
        let page_count = self
            .active_tab()
            .map(|tab| tab.model().page_count() as u32)
            .ok_or_else(|| "Open a document first.".to_string())?;
        let pages = crop::parse_pages(&self.ui.overlay.pages, page_count)?;
        let indices: BTreeSet<u32> = pages.iter().copied().collect();
        let highest_page = pages.iter().max().map(|index| index + 1).unwrap_or(page_count);

        let anchor_text = self.ui.overlay.anchor.clone();
        let anchor = overlay::parse_anchor(&anchor_text)
            .ok_or_else(|| "`{}` is not one of the nine anchors.".replace("{}", &anchor_text))?;
        let opacity_percent = overlay_number("Opacity", &self.ui.overlay.opacity)?;
        if !(0.0..=100.0).contains(&opacity_percent) {
            return Err("Opacity must be between 0 and 100 percent.".to_string());
        }
        let opacity = opacity_percent / 100.0;
        let font_size = overlay_number("Font size", &self.ui.overlay.font_size)?;

        let mut date = self.ui.overlay.date.trim().to_string();
        let wants_date = self.ui.overlay.kind == OverlayKind::Stamp
            || (self.ui.overlay.kind == OverlayKind::HeaderFooter
                && slots_use_date(&self.ui.overlay.header, &self.ui.overlay.footer))
            || (self.ui.overlay.kind == OverlayKind::PageNumber
                && self.ui.overlay.page_format.contains("{date}"));
        if date.is_empty() && wants_date {
            date = format::today_iso();
            self.ui.overlay.date = date.clone();
        }

        let mut batch = StagedMarks {
            date,
            ..StagedMarks::default()
        };
        let mut staged = 0usize;

        match self.ui.overlay.kind {
            OverlayKind::Text
            | OverlayKind::Stamp
            | OverlayKind::Image
            | OverlayKind::HeaderFooter
            | OverlayKind::Bates => {
                let content = self.watermark_content()?;
                let mut counter = match &content {
                    WatermarkContent::Bates { start_at, .. } => {
                        Some(BatesCounter::new(*start_at))
                    }
                    _ => None,
                };
                let job = WatermarkJobSpec {
                    content,
                    anchor: anchor_text.clone(),
                    opacity: opacity_percent,
                    font_size,
                    pages: if self.ui.overlay.pages.trim().is_empty() {
                        None
                    } else {
                        Some(self.ui.overlay.pages.clone())
                    },
                    date: if batch.date.is_empty() {
                        None
                    } else {
                        Some(batch.date.clone())
                    },
                };
                job.validate()?;
                let spec = Self::overlay_for_job(&job, &indices, &batch.date, counter.as_ref())?;
                batch.overlays.push(spec);
                staged += 1;
                if let Some(counter) = counter.as_mut() {
                    counter.advance_past(highest_page);
                    self.ui.overlay.bates_start = counter.next().to_string();
                }
            }
            OverlayKind::PageNumber => {
                overlay::template::format(
                    &self.ui.overlay.page_format,
                    1,
                    page_count,
                    &batch.date,
                )
                .map_err(|error| error.user_message())?;
                let mut number = NumberSpec::new(self.ui.overlay.page_format.clone());
                number.prefix = self.ui.overlay.page_prefix.clone();
                number.suffix = self.ui.overlay.page_suffix.clone();
                number.start_at = overlay_u32("Starting page", &self.ui.overlay.page_start)?;
                number.skip_first = self.ui.overlay.page_skip_first;
                number.font_size = font_size;
                number.colour = Rgb::grey(60);
                let mut spec = OverlaySpec::number(number, Placement::new(anchor), opacity);
                spec.pages = PageSelection::Indices(indices.clone());
                batch.overlays.push(spec);
                staged += 1;
            }
            OverlayKind::Background => {
                let fill = if self.ui.overlay.background_colour.trim().is_empty() {
                    let path = self.ui.overlay.background_image.trim();
                    if path.is_empty() {
                        return Err(
                            "Choose a background colour, or type the path to a JPEG image."
                                .to_string(),
                        );
                    }
                    let bytes = fs::read(path)
                        .map_err(|error| format!("The background image could not be read: {error}"))?;
                    let image = JpegImage::from_bytes(bytes).map_err(|error| error.user_message())?;
                    BackgroundFill::Jpeg(image)
                } else {
                    let colour = Rgb::parse_hex(&self.ui.overlay.background_colour).ok_or_else(|| {
                        "Background colour must be six hexadecimal digits, such as #FFF8E1."
                            .to_string()
                    })?;
                    BackgroundFill::Colour(colour)
                };
                batch.backgrounds.push(BackgroundSpec::new(
                    fill,
                    PageSelection::Indices(indices.clone()),
                ));
                staged += 1;
            }
            OverlayKind::QuickSign => {
                let name = self.ui.overlay.sign_name.trim().to_string();
                if name.is_empty() {
                    return Err("Type the name to print under the signature.".to_string());
                }
                if batch.date.is_empty() {
                    batch.date = format::today_iso();
                    self.ui.overlay.date = batch.date.clone();
                }
                let image = read_input_image(&self.ui.overlay.sign_image)?;
                let width_mm =
                    overlay_number("Signature width", &self.ui.overlay.sign_width_mm)?;
                let height_mm =
                    overlay_number("Signature height", &self.ui.overlay.sign_height_mm)?;
                if width_mm <= 0.0 || height_mm <= 0.0 {
                    return Err("Signature width and height must be positive millimetres.".to_string());
                }
                let mut sign = QuickSign::new(
                    name,
                    batch.date.clone(),
                    image,
                    Placement::new(anchor),
                    overlay::mm_to_pt(width_mm),
                    overlay::mm_to_pt(height_mm),
                );
                sign.pages = PageSelection::Indices(indices.clone());
                batch.signatures.push(sign);
                staged += 1;
            }
        }

        if batch.is_empty() {
            return Err("Choose the mark to stage.".to_string());
        }
        self.active_tab_mut()
            .ok_or_else(|| "Open a document first.".to_string())?
            .stage_marks(batch)
            .map_err(|error| error.user_message())?;
        self.ui.overlay.notice = None;
        Ok(staged)
    }

    fn watermark_content(&self) -> Result<WatermarkContent, String> {
        let form = &self.ui.overlay;
        match form.kind {
            OverlayKind::Text => Ok(WatermarkContent::Text(form.text.clone())),
            OverlayKind::Stamp => {
                let kind = form.stamp_kind.trim().to_string();
                let custom = if StampKind::parse(&kind) == Some(StampKind::Custom) {
                    Some(form.stamp_text.clone())
                } else {
                    None
                };
                Ok(WatermarkContent::Stamp { kind, text: custom })
            }
            OverlayKind::Image => Ok(WatermarkContent::Image {
                file: PathBuf::from(form.image_path.trim()),
                width_mm: optional_number("Image width", &form.image_width_mm)?,
                height_mm: optional_number("Image height", &form.image_height_mm)?,
            }),
            OverlayKind::HeaderFooter => Ok(WatermarkContent::HeaderFooter {
                header: slots(&form.header),
                footer: slots(&form.footer),
                margin_mm: overlay_number("Margin", &form.margin_mm)?,
            }),
            OverlayKind::Bates => Ok(WatermarkContent::Bates {
                prefix: form.bates_prefix.clone(),
                suffix: form.bates_suffix.clone(),
                width: overlay_u8("Bates width", &form.bates_width)?,
                start_at: overlay_u32("Bates start", &form.bates_start)?,
            }),
            _ => Err("This kind does not use a watermark job.".to_string()),
        }
    }

    /// Builds one core overlay from the shared job, the same way the CLI's
    /// resolver does. Both call sites feed [`overlay::render`]; neither writes a
    /// stream of its own.
    fn overlay_for_job(
        job: &WatermarkJobSpec,
        indices: &BTreeSet<u32>,
        date: &str,
        bates: Option<&BatesCounter>,
    ) -> Result<OverlaySpec, String> {
        let anchor = overlay::parse_anchor(&job.anchor)
            .ok_or_else(|| format!("`{}` is not one of the nine anchors.", job.anchor))?;
        let opacity = job.opacity / 100.0;
        let mut selected = |spec: OverlaySpec| -> OverlaySpec {
            let mut spec = spec;
            spec.pages = PageSelection::Indices(indices.clone());
            spec
        };

        match &job.content {
            WatermarkContent::Text(text) => {
                let mut stamp = TextStamp::new(text.clone());
                stamp.font_size = job.font_size;
                stamp.colour = Rgb::grey(128);
                Ok(selected(OverlaySpec::text(
                    stamp,
                    Placement::new(anchor),
                    opacity,
                )))
            }
            WatermarkContent::Stamp { kind, text } => {
                let parsed = StampKind::parse(kind).ok_or_else(|| {
                    format!("`{kind}` is not a stamp. Use approved, draft or custom.")
                })?;
                let body = overlay::stamp::format_stamp(parsed, text.as_deref(), date)
                    .map_err(|error| error.user_message())?;
                let mut stamp = TextStamp::new(body);
                stamp.font_size = job.font_size;
                stamp.colour = Rgb::grey(128);
                Ok(selected(OverlaySpec::text(
                    stamp,
                    Placement::new(anchor),
                    opacity,
                )))
            }
            WatermarkContent::Image {
                file,
                width_mm,
                height_mm,
            } => {
                let image = read_input_image(&file.to_string_lossy())?;
                let (w_px, h_px) = (f64::from(image.width()), f64::from(image.height()));
                if w_px <= 0.0 || h_px <= 0.0 {
                    return Err("The image stamp has no usable pixels.".to_string());
                }
                let (width_pt, height_pt) = match (width_mm, height_mm) {
                    (Some(w), Some(h)) => (overlay::mm_to_pt(*w), overlay::mm_to_pt(*h)),
                    (Some(w), None) => {
                        let width_pt = overlay::mm_to_pt(*w);
                        (width_pt, width_pt * h_px / w_px)
                    }
                    (None, Some(h)) => {
                        let height_pt = overlay::mm_to_pt(*h);
                        (height_pt * w_px / h_px, height_pt)
                    }
                    (None, None) => (w_px, h_px),
                };
                Ok(selected(OverlaySpec::image(
                    ImageStamp::with_image(width_pt, height_pt, image),
                    Placement::new(anchor),
                    opacity,
                )))
            }
            WatermarkContent::HeaderFooter {
                header,
                footer,
                margin_mm,
            } => {
                let mut block = HeaderFooterSpec::new();
                block.header = header.clone();
                block.footer = footer.clone();
                block.font_size = job.font_size;
                block.colour = Rgb::grey(60);
                block.margin_mm = *margin_mm;
                Ok(selected(OverlaySpec::header_footer(block, opacity)))
            }
            WatermarkContent::Bates {
                prefix,
                suffix,
                width,
                start_at,
            } => {
                let mut spec = BatesSpec::new(prefix.clone(), *width, *start_at)
                    .map_err(|reason| reason.to_string())?;
                spec.suffix = suffix.clone();
                spec.font_size = job.font_size;
                let number = match bates {
                    Some(counter) => counter.number_spec(&spec),
                    None => spec.number_spec(),
                };
                Ok(selected(OverlaySpec::number(
                    number,
                    Placement::new(anchor),
                    opacity,
                )))
            }
        }
    }

    /// Stages one markup request as a plan edit plus a side-store mark.
    ///
    /// The footprint goes through `Session::commit`, so one dialog submission is
    /// one undo step. The full mark stays in `AnnotationStore`; `queue_save`
    /// materialises it through the same writer every save uses. Each page gets
    /// its own serial because a centred mark can have a different rectangle on
    /// each page, and the writer refuses a mark whose two rectangles disagree.
    pub fn stage_annotation(&mut self) -> Result<usize, String> {
        let page_count = self
            .active_tab()
            .map(|tab| tab.model().page_count() as u32)
            .ok_or_else(|| "Open a document first.".to_string())?;
        if self.ui.annotate_pages.trim().is_empty() {
            return Err("Type at least one page number.".to_string());
        }
        let pages = crop::parse_pages(&self.ui.annotate_pages, page_count)?;

        let number = |name: &str, text: &str| -> Result<f64, String> {
            let value = text
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("{name} must be a number of points."))?;
            if !value.is_finite() {
                return Err(format!("{name} must be a finite number."));
            }
            Ok(value)
        };
        let left = number("Left", &self.ui.annotate_rect[0])?;
        let bottom = number("Bottom", &self.ui.annotate_rect[1])?;
        let right = number("Right", &self.ui.annotate_rect[2])?;
        let top = number("Top", &self.ui.annotate_rect[3])?;
        if right <= left || top <= bottom {
            return Err("Right must be above Left and Top must be above Bottom.".to_string());
        }
        let base = PdfRect::new(left, bottom, right, top);
        let centre = self.ui.annotate_centre;

        let targets = {
            let tab = self
                .active_tab()
                .ok_or_else(|| "Open a document first.".to_string())?;
            let mut targets = Vec::with_capacity(pages.len());
            for index in pages {
                let entry = tab
                    .model()
                    .pages
                    .get(index as usize)
                    .ok_or_else(|| format!("Page {} is no longer in this document.", index + 1))?;
                let rect = if centre {
                    let Some(page_box) = tab.page_box(&entry.source_key, entry.source_index) else {
                        return Err(format!(
                            "Page {} has no geometry yet. Wait for the page to draw, or type a rectangle.",
                            index + 1
                        ));
                    };
                    if page_box.width_pt <= 0.0 || page_box.height_pt <= 0.0 {
                        return Err(format!(
                            "Page {} has no usable geometry. Type a rectangle instead.",
                            index + 1
                        ));
                    }
                    let width = base.width().min(page_box.width_pt * 0.8);
                    let height = base.height().min(page_box.height_pt * 0.8);
                    PdfRect::new(
                        (page_box.width_pt - width) / 2.0,
                        (page_box.height_pt - height) / 2.0,
                        (page_box.width_pt + width) / 2.0,
                        (page_box.height_pt + height) / 2.0,
                    )
                } else {
                    base
                };
                targets.push(MarkTarget {
                    page: index,
                    uid: entry.uid,
                    geometry: MarkGeometry::Rect(rect),
                });
            }
            targets
        };

        self.stage_mark_targets("add markup", targets)
    }

    /// Records one display point for the drag on one page.
    ///
    /// The pointer is in widget points; `PageTransform` owns every further
    /// conversion. Scaling from the painted rectangle into that display frame
    /// happens here once, so the writer never sees a screen coordinate.
    pub fn capture_mark_point(
        &mut self,
        uid: Uid,
        area: egui::Rect,
        transform: PageTransform,
        pointer: egui::Pos2,
    ) {
        let (display_w, display_h) = transform.display_size();
        let width = area.width().max(1.0);
        let height = area.height().max(1.0);
        let u = (((pointer.x - area.min.x) / width) as f64 * display_w)
            .clamp(0.0, display_w) as f32;
        let v = (((pointer.y - area.min.y) / height) as f64 * display_h)
            .clamp(0.0, display_h) as f32;

        if self.ui.mark_capture.uid_raw != uid.raw() {
            self.ui.mark_capture = MarkCapture {
                uid_raw: uid.raw(),
                points: Vec::new(),
            };
        }
        if self.ui.mark_capture.points.last() != Some(&(u, v)) {
            self.ui.mark_capture.points.push((u, v));
        }
    }

    /// Turns the finished drag into one staged mark.
    ///
    /// A rectangle mark uses `rect_to_pdf`, which maps all four corners because a
    /// rotation does not keep a rectangle axis-aligned. Ink maps each point in
    /// order and keeps the order in the stroke; reversing it would change the
    /// written `/InkList`.
    pub fn finish_mark_capture(&mut self, transform: PageTransform) -> Result<(), String> {
        let capture = std::mem::take(&mut self.ui.mark_capture);
        if capture.points.len() < 2 {
            return Err("Drag across the page to place a mark.".to_string());
        }
        let uid = Uid::from_raw(capture.uid_raw);
        let index = self
            .active_tab()
            .and_then(|tab| tab.model().index_of(uid))
            .ok_or_else(|| "That page is no longer in this document.".to_string())?
            as u32;

        let geometry = if self.ui.annotate_kind == MarkKind::Ink {
            let points = capture
                .points
                .iter()
                .map(|(u, v)| transform.to_pdf(*u as f64, *v as f64))
                .collect::<Vec<_>>();
            MarkGeometry::Ink(points)
        } else {
            let first = capture.points.first().expect("the length was checked");
            let last = capture.points.last().expect("the length was checked");
            MarkGeometry::Rect(transform.rect_to_pdf(
                first.0 as f64,
                first.1 as f64,
                last.0 as f64,
                last.1 as f64,
            ))
        };

        self.stage_mark_targets(
            "draw markup",
            vec![MarkTarget {
                page: index,
                uid,
                geometry,
            }],
        )?;
        self.notify(NoticeKind::Info, "Markup staged. Save writes the markup.");
        Ok(())
    }

    /// Commits one set of marks, whether the geometry came from the form or from
    /// a drag. Both routes share validation and serial allocation, so a mark
    /// cannot have one set of rules on one surface and another on the other.
    fn stage_mark_targets(&mut self, label: &str, targets: Vec<MarkTarget>) -> Result<usize, String> {
        if targets.is_empty() {
            return Err("Choose at least one page.".to_string());
        }
        let colour = Rgb::parse_hex(&self.ui.annotate_colour)
            .ok_or_else(|| "Colour must be six hexadecimal digits, such as #FFE25C.".to_string())?;
        let opacity = self
            .ui
            .annotate_opacity
            .trim()
            .parse::<f64>()
            .map_err(|_| "Opacity must be a number between 0 and 1.".to_string())?;
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err("Opacity must be between 0 and 1.".to_string());
        }
        let kind = self.ui.annotate_kind;
        let author = self.ui.annotate_author.trim().to_string();
        let contents = self.ui.annotate_contents.clone();

        let (mut model, first_serial) = {
            let tab = self
                .active_tab()
                .ok_or_else(|| "Open a document first.".to_string())?;
            (tab.model().clone(), tab.next_annotation_id().0)
        };

        let count = targets.len();
        let mut serial = first_serial;
        let mut marks = Vec::with_capacity(count);
        let mut comments = Vec::with_capacity(count);
        for target in targets {
            let id = AnnotationId(serial);
            serial = serial.saturating_add(1);
            let mut mark = match target.geometry {
                MarkGeometry::Rect(rect) => rect_mark(id, kind, rect, colour)?,
                MarkGeometry::Ink(points) => Annotation::ink(
                    id,
                    vec![InkStroke::new(points, INK_STROKE_WIDTH)],
                )
                .map_err(|error| error.user_message())?,
            };
            mark.colour = colour;
            mark.opacity = opacity;
            mark.author = author.clone();
            mark.contents = contents.clone();
            mark.validate().map_err(|error| error.user_message())?;

            model.annots.entry(target.uid).or_default().push(AnnotFootprint {
                id: mark.id.nm(),
                rect: mark.rect,
            });
            comments.push(CommentRecord {
                page: target.page + 1,
                nm: mark.id.nm(),
                subtype: mark.subtype().to_string(),
                author: mark.author.clone(),
                date: mark.created.clone(),
                body: mark.contents.clone(),
                resolved: false,
                editable: true,
            });
            marks.push(mark);
        }

        let tab = self
            .active_tab_mut()
            .ok_or_else(|| "Open a document first.".to_string())?;
        tab.session_mut()
            .commit(label, |_| Ok(model))
            .map_err(|error| error.user_message())?;
        for mark in marks {
            tab.insert_annotation(mark);
        }
        for comment in comments {
            tab.add_comment(comment);
        }
        self.ui.annotate_notice = None;
        Ok(count)
    }

    /// Flips one Libellus comment between open and resolved.
    pub fn toggle_comment_resolved(&mut self, nm: &str) -> bool {
        let resolved = self
            .active_tab()
            .and_then(|tab| tab.comments().iter().find(|comment| comment.nm == nm))
            .map(|comment| comment.resolved)
            .unwrap_or(false);
        match self.active_tab_mut() {
            Some(tab) => tab.set_comment_resolved(nm, !resolved),
            None => false,
        }
    }

    /// Edits a Libellus comment's author and text in the mark and the row.
    ///
    /// This changes no page geometry, so it is not a plan edit and does not add
    /// an undo step. Undo already covers placement, deletion and page structure;
    /// a text correction that could not be undone would be a different rule from
    /// the one markup uses.
    pub fn edit_annotation_text(
        &mut self,
        nm: &str,
        author: String,
        body: String,
    ) -> Result<(), String> {
        if annot::parse_nm(nm).is_none() {
            return Err("Only Libellus comments can be edited here.".to_string());
        }
        let tab = self
            .active_tab_mut()
            .ok_or_else(|| "Open a document first.".to_string())?;
        if !tab.set_comment_text(nm, author, body) {
            return Err("That comment is no longer in this document.".to_string());
        }
        Ok(())
    }

    /// Removes a mark from the plan. The mark stays in the side store until a
    /// write so undo can put its footprint back; the save path derives removals
    /// from the difference between the store and the plan.
    pub fn delete_annotation(&mut self, nm: &str) -> Result<(), String> {
        if annot::parse_nm(nm).is_none() {
            return Err("Only Libellus marks can be deleted here.".to_string());
        }
        let mut model = self
            .active_tab()
            .ok_or_else(|| "Open a document first.".to_string())?
            .model()
            .clone();
        let mut found = false;
        for list in model.annots.values_mut() {
            let before = list.len();
            list.retain(|footprint| footprint.id != nm);
            found |= list.len() != before;
        }
        if !found {
            return Err("That mark is no longer on a page in this document.".to_string());
        }
        model.annots.retain(|_, list| !list.is_empty());
        self.active_tab_mut()
            .ok_or_else(|| "Open a document first.".to_string())?
            .session_mut()
            .commit("delete markup", |_| Ok(model))
            .map_err(|error| error.user_message())?;
        Ok(())
    }

    /// True when a stored mark has no footprint in the current plan, so the next
    /// save will remove it from the written file.
    pub fn annotation_pending_removal(&self, nm: &str) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        let Some(serial) = annot::parse_nm(nm) else {
            return false;
        };
        tab.annotations().get(AnnotationId(serial)).is_some()
            && !tab
                .model()
                .annots
                .values()
                .flatten()
                .any(|footprint| footprint.id == nm)
    }

    /// Collects the side inputs a tab has staged for the next write.
    ///
    /// Save and the four document tools both call this, so a staged crop,
    /// watermark or markup cannot appear in one output and vanish from the
    /// other. The file tools add their own compression or sanitise spec after
    /// this helper returns.
    fn tab_materialisation(
        tab: &Tab,
        crops: &BTreeMap<u32, CropRequest>,
        edits: &PendingDocumentEdits,
    ) -> Materialisation {
        let live_nms: BTreeSet<String> = tab
            .model()
            .annots
            .values()
            .flatten()
            .map(|footprint| footprint.id.clone())
            .collect();
        let removed_annots = tab
            .annotations()
            .iter()
            .filter(|mark| !live_nms.contains(&mark.id.nm()))
            .map(|mark| mark.id)
            .collect();
        let staged = tab.staged_marks();
        Materialisation {
            annotations: tab.annotations().clone(),
            removed_annots,
            backgrounds: staged.backgrounds,
            overlays: staged.overlays,
            signatures: staged.signatures,
            date: staged.date,
            crops: crops.clone(),
            layers: libellus_core::layers::LayerMaterialisation {
                changes: edits.layer_changes.clone(),
                pages: edits.layer_pages.clone(),
            },
            bookmark_edits: edits.bookmarks.clone(),
            links: edits.links.clone(),
            form_adds: edits.field_adds.clone(),
            form_fills: edits.field_fills.clone(),
            form_calcs: edits.calcs.clone(),
            redactions: edits.redactions.clone(),
            image_redactions: edits.image_redactions.clone(),
            certificate_signatures: edits.signatures.clone(),
            edits: edits.edits.clone(),
            image_edits: edits.image_edits.clone(),
            attachments: edits.attachments.clone(),
            ..Materialisation::default()
        }
    }

    /// Queues one save through the single write path.
    ///
    /// The dialog owns the destination and the collision choice; the mode owns
    /// the origin rule. A write-back keeps the tab's origin, a copy does not,
    /// confusing the two is how "Save a copy" silently retargets later saves.
    /// Staged crops are cloned, not moved: a failed write must leave them ready
    /// for the next attempt, so only `JobDone` clears them.
    pub fn queue_save(&mut self, path: &Path, policy: CollisionPolicy, copy: bool) -> Result<(), String> {
        if path.as_os_str().is_empty() {
            return Err("Type a destination path.".to_string());
        }
        if path.is_dir() {
            return Err(format!("{} is a folder, not a PDF path.", path.display()));
        }
        let Some(parent) = path.parent() else {
            return Err("Choose a destination inside an existing folder.".to_string());
        };
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(format!("The folder {} does not exist.", parent.display()));
        }
        if self.job.is_some() {
            return Err("A save is already running. Wait for it to finish.".to_string());
        }

        let Some(tab) = self.active_tab() else {
            return Err("Open a document first.".to_string());
        };
        let tab_id = tab.id();
        let model = Box::new(tab.model().clone());
        let write_back = !copy;
        let mode = if copy { SaveMode::Copy } else { SaveMode::WriteBack };
        let materialisation = Self::tab_materialisation(tab, &self.pending_crops, &self.pending_edits);
        let id = libellus_core::JobId::next();
        let cancel = CancelToken::new();
        self.job = Some(RunningJob {
            id,
            cancel: cancel.clone(),
            tab: Some(tab_id),
            write_back,
        });
        self.ui.save_notice = None;
        self.queue(Command::Run {
            id,
            cancel,
            job: JobKind::SaveWith {
                dest: path.to_path_buf(),
                policy,
                mode,
                model,
                store: self.sources.clone(),
                materialisation: Box::new(materialisation),
            },
        });
        Ok(())
    }

    /// Cancels the visible job. The token is the stop mechanism; the command
    /// exists so the worker has a chance to report `JobDone(cancelled)` rather
    /// than leaving a slot with no terminal event.
    pub fn cancel_job(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.cancel();
            self.queue(Command::Cancel { job: job.id });
        }
    }

    /// Requests the first source page's text and switches to the panel.
    pub fn request_text(&mut self) {
        self.request_text_page(0);
    }

    /// Requests one source page's text. The index is a source index, which is
    /// what the renderer addresses; the plan may place that source page at a
    /// different position after Organize.
    pub fn request_text_page(&mut self, index: u32) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let page = tab
            .model()
            .pages
            .iter()
            .find(|page| page.source_index == index)
            .or_else(|| tab.model().pages.first());
        let Some(page) = page else {
            return;
        };
        let key = page.source_key.clone();
        let source_index = page.source_index;
        let generation = tab.next_text_generation();
        tab.set_text_page(source_index);
        self.ui.mode = crate::state::ui::Mode::Text;
        self.queue(Command::ExtractText {
            key,
            index: source_index,
            generation,
        });
    }

    /// The screen the shell draws.
    ///
    /// The startup panel comes first and has no exception: when the renderer is
    /// unusable, no tab, palette or dialog is reachable, because every one of them
    /// would be a surface that cannot show a page. That is `native/docs/ADR.md`
    /// ADR-14's requirement, and `native/docs/PLAN.md` T-33 acceptance 2 states it
    /// as "the only screen reachable".
    pub fn screen(&self) -> Screen {
        if let RenderStatus::Unavailable(reason) = &self.render {
            return Screen::StartupError(reason.clone());
        }
        if self.tabs.is_empty() {
            Screen::Home
        } else {
            Screen::Workspace
        }
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.active_tab()
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.active_tab_mut()
    }

    /// What the registry is asked about the current moment.
    ///
    /// One field is still a constant and says so: no document has had its
    /// permissions read yet, so `document_editable` is true for any open tab and
    /// `permissions` allows everything. Page selection is real state now and is
    /// read from the active tab, so a command's availability follows what the
    /// user actually selected.
    pub fn command_context(&self) -> CommandContext {
        match self.tabs.active_tab() {
            Some(tab) => CommandContext {
                document_open: true,
                has_page_selection: tab.has_selection(),
                document_editable: true,
                can_undo: tab.session().can_undo(),
                can_redo: tab.session().can_redo(),
                dirty: tab.dirty(),
                permissions: libellus_core::pdf::encrypt::PermissionSet::all(),
            },
            None => CommandContext::default(),
        }
    }

    /// Drops selected identities that an edit or undo removed from the plan.
    pub fn prune_selection(&mut self) {
        if let Some(tab) = self.tabs.active_tab_mut() {
            tab.prune_selection();
        }
    }

    /// Returns from Organize to reading and clears the page selection.
    fn leave_organize(&mut self) {
        self.ui.mode = Mode::Pages;
        self.tabs.clear_all_selections();
    }

    /// Applies one worker event.
    ///
    /// Two events can mean "there is no renderer", and they arrive on different
    /// paths. `RenderUnavailable` is the designed one (ADR-14: a failed bind reports
    /// itself this way before any document exists) and carries the reason the panel
    /// needs. `OpenFailed` with `PdfiumMissing` is the same fact discovered later,
    /// on the first open, and it is mapped to `Other` because the message is already
    /// phrased for a person even though the searched paths are lost — a panel with
    /// the cause and no paths is worse than the designed one and better than a
    /// canvas that silently draws nothing.
    ///
    /// `OcrModelMissing` is **not** routed here. `native/docs/ARCHITECTURE.md` §10
    /// gives that code an inline message in the OCR dialog, and blanking the window
    /// for a missing language pack would take away a working PDF editor over a
    /// feature the user may not have asked for. `native/docs/PLAN.md` T-33
    /// acceptance 2 names both codes; this is the one place that reading is narrowed,
    /// and it is recorded rather than quietly taken.
    pub fn apply_event(&mut self, event: Event) {
        match event {
            Event::RenderUnavailable { reason } => {
                self.drop_find_results();
                self.render = RenderStatus::Unavailable(reason);
            }
            Event::Opened { key, path, info } => self.on_opened(key, path, info),
            Event::OpenFailed {
                code: ErrorCode::PdfiumMissing,
                message,
                ..
            } => {
                self.pending_open = None;
                self.pending_insert = None;
                self.render = RenderStatus::Unavailable(RenderUnavailableReason::Other(message));
            }
            Event::OpenFailed { code, message, .. } => {
                if self.pending_insert.take().is_some() {
                    self.ui.insert_pages.notice = Some(message);
                } else if matches!(code, ErrorCode::NeedsPassword | ErrorCode::WrongPassword) {
                    match self.pending_open.take() {
                        Some(path) => {
                            self.ui.password.path = path.to_string_lossy().to_string();
                            self.ui.password.password.clear();
                            self.ui.password.notice = if code == ErrorCode::WrongPassword {
                                Some(message)
                            } else {
                                None
                            };
                            self.ui.open_modal(Modal::Password, None);
                        }
                        None => self.notify(NoticeKind::Error, message),
                    }
                } else {
                    self.pending_open = None;
                    self.notify(NoticeKind::Error, message);
                }
            }
            Event::TextExtracted {
                key,
                index,
                generation,
                lines,
            } => {
                let mut applied = false;
                let waiting_for = if self.ui.modal == Some(Modal::EditText)
                    && self.ui.text_edit.loading
                {
                    self.ui.text_edit.source_index
                } else {
                    None
                };
                let mut edit_lines: Option<Vec<libellus_core::TextLine>> = None;
                if let Some(tab) = self.active_tab_mut() {
                    let names_source = tab
                        .model()
                        .pages
                        .iter()
                        .any(|page| page.source_key == key);
                    if names_source && generation == tab.text_generation() {
                        if waiting_for == Some(index) {
                            edit_lines = Some(lines.clone());
                        }
                        tab.set_text(index, lines);
                        applied = true;
                    }
                }
                if let Some(lines) = edit_lines {
                    self.apply_text_edit_blocks(&lines);
                }
                if applied {
                    let ready = if self.ui.document_tools.detect_loading
                        && self.ui.document_tools.detect_generation == Some(generation)
                    {
                        let waiting = &mut self.ui.document_tools.detect_waiting;
                        if let Some(position) = waiting
                            .iter()
                            .position(|(other_key, other_index)| {
                                *other_key == key && *other_index == index
                            })
                        {
                            waiting.remove(position);
                            Some(waiting.is_empty())
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if ready == Some(true) {
                        self.finish_form_detection();
                    }
                } else if self.ui.document_tools.detect_generation == Some(generation) {
                    let form = &mut self.ui.document_tools;
                    form.detect_loading = false;
                    form.detect_generation = None;
                    form.detect_waiting.clear();
                    form.notice =
                        Some("The page changed while detecting. Run Detect fields again.".to_string());
                }
                if !applied {
                    self.notify(
                        NoticeKind::Info,
                        "Text from an older page arrived after the page changed.",
                    );
                }
            }
            Event::SearchHits {
                generation,
                index,
                hits,
            } => {
                if !self.ui.find.open || generation != self.ui.find.generation {
                    return;
                }
                for hit in hits {
                    self.ui.find.hits.push(FindHit {
                        page: index,
                        rect: hit.rect,
                        snippet: hit.snippet,
                    });
                }
                let count = self.ui.find.hits.len();
                self.ui.find.status = format!(
                    "{count} result{} so far",
                    if count == 1 { "" } else { "s" }
                );
            }
            Event::SearchDone {
                generation,
                scanned: _,
                cancelled,
            } => {
                if !self.ui.find.open || generation != self.ui.find.generation {
                    return;
                }
                self.search_pending = self.search_pending.saturating_sub(1);
                if self.search_pending > 0 {
                    return;
                }
                self.ui.find.scanning = false;
                self.search_cancel = None;
                let count = self.ui.find.hits.len();
                self.ui.find.current = self.ui.find.current.min(count.saturating_sub(1));
                self.ui.find.status = if cancelled {
                    format!("Search stopped. {count} result{} shown.", if count == 1 { "" } else { "s" })
                } else if count == 0 {
                    format!(
                        "No page contains \"{}\". Check the spelling or turn off Match case.",
                        self.ui.find.query
                    )
                } else {
                    format!(
                        "{count} result{} in this document. Use the arrows or Enter to move between them.",
                        if count == 1 { "" } else { "s" }
                    )
                };
            }
            Event::ComparePrepared { job, report } => {
                if self.compare_job != Some(job) {
                    return;
                }
                // The worker sends `JobDone` immediately after this event. Leave
                // the job slot alone so that terminal event is not dropped; only
                // the dialog's text is filled here.
                self.ui.compare.report = render_compare_report(&report);
            }
            Event::ExportPrepared {
                job,
                files,
                pages: _,
                note,
            } => {
                let Some(running) = self.job.as_ref().filter(|running| running.id == job) else {
                    return;
                };
                let cancel = running.cancel.clone();
                self.queue(Command::Run {
                    id: job,
                    job: JobKind::WriteExport { files, note },
                    cancel,
                });
            }
            Event::BatchPrepared {
                job,
                index,
                files,
                note,
            } => {
                let expected = self
                    .batch_run
                    .as_ref()
                    .filter(|run| run.id == job)
                    .map(|run| run.active == Some(index as usize))
                    .unwrap_or(false);
                if !expected {
                    return;
                }
                let Some(cancel) = self
                    .job
                    .as_ref()
                    .filter(|running| running.id == job)
                    .map(|running| running.cancel.clone())
                else {
                    return;
                };
                // The render worker prepared the bytes; the job worker writes
                // them through the one atomic byte writer. Its `JobDone` is what
                // records this row and asks for the next file.
                self.queue(Command::Run {
                    id: job,
                    job: JobKind::WriteExport { files, note },
                    cancel,
                });
            }
            Event::BatchFailed {
                job,
                index,
                message,
            } => {
                let expected = self
                    .batch_run
                    .as_ref()
                    .filter(|run| run.id == job)
                    .map(|run| run.active == Some(index as usize))
                    .unwrap_or(false);
                if !expected {
                    return;
                }
                let cancelled = self
                    .job
                    .as_ref()
                    .map(|running| running.cancel.is_cancelled())
                    .unwrap_or(false);
                let input = self
                    .batch_run
                    .as_ref()
                    .and_then(|run| run.inputs.get(index as usize).cloned())
                    .unwrap_or_default();
                if let Some(run) = self.batch_run.as_mut() {
                    run.active = None;
                    if !cancelled {
                        run.results.push(BatchFileResult {
                            input,
                            ok: false,
                            output: None,
                            message,
                        });
                    }
                }
                if cancelled {
                    self.finish_batch();
                } else {
                    self.advance_batch();
                }
            }
            Event::OcrPrepared {
                job,
                specs,
                pages,
                cancelled,
                note,
            } => {
                let Some(running) = self.job.as_ref().filter(|running| running.id == job) else {
                    return;
                };
                let cancel = running.cancel.clone();
                let tab_id = running.tab;
                let Some(destination) = self.pending_ocr.clone() else {
                    return;
                };
                let Some(tab) = tab_id.and_then(|id| self.tabs.get(id)) else {
                    return;
                };
                // The render worker produced the fitted layer specs; the job
                // worker writes them through the single write path as a copy.
                // The copy carries the staged crops and edits like any save.
                let mut materialisation =
                    Self::tab_materialisation(tab, &self.pending_crops, &self.pending_edits);
                materialisation.ocr_layers = specs;
                let model = Box::new(tab.model().clone());
                self.ui.ocr.status = Some(note.unwrap_or_else(|| {
                    if cancelled {
                        format!("Recognition was cancelled; {pages} page(s) were kept.")
                    } else {
                        format!("{pages} page(s) recognised; writing the text layer.")
                    }
                }));
                self.queue(Command::Run {
                    id: job,
                    job: JobKind::SaveWith {
                        dest: destination,
                        policy: CollisionPolicy::KeepBoth,
                        mode: libellus_core::SaveMode::Copy,
                        model,
                        store: self.sources.clone(),
                        materialisation: Box::new(materialisation),
                    },
                    cancel,
                });
            }
            Event::Progress { progress } => {
                if self.job.as_ref().map(|job| job.id) == Some(progress.job) {
                    self.ui.progress = Some(progress);
                }
            }
            Event::JobDone {
                job,
                ok,
                code,
                message,
                payload,
            } => {
                if self.job.as_ref().map(|running| running.id) != Some(job) {
                    return;
                }
                if self.batch_run.as_ref().map(|run| run.id) == Some(job) {
                    self.finish_batch_file(ok, code, message, payload);
                    return;
                }
                let running = self.job.take().expect("the id was matched above");
                let compress_before = self.pending_compress.take();
                let ocr_pending = self.pending_ocr.take();
                let ua_pending = self.pending_ua.take();
                if let Some(scratch) = self.scratch_pngs.remove(&job) {
                    // The job that read this PNG has ended, successfully or not.
                    // Leaving it behind would make every capture a leaked file.
                    let _ = fs::remove_file(&scratch);
                }
                self.ui.progress = None;
                let compared = self.compare_job == Some(job);
                if compared {
                    self.compare_job = None;
                }

                if let Some(before) = compress_before {
                    match (ok, payload.as_ref().and_then(|payload| payload.bytes)) {
                        (true, Some(after)) => {
                            let report = compress_report(before, after);
                            self.ui.tools.compress_report = Some(report.clone());
                            self.ui.studio.toast = Some(report);
                        }
                        _ => self.ui.tools.compress_report = None,
                    }
                }
                if ok {
                    if let Some(path) = payload.as_ref().and_then(|payload| payload.path.as_ref()) {
                        if running.write_back {
                            if let Some(tab) = running.tab.and_then(|id| self.tabs.get_mut(id)) {
                                let live_nms: BTreeSet<String> = tab
                                    .model()
                                    .annots
                                    .values()
                                    .flatten()
                                    .map(|footprint| footprint.id.clone())
                                    .collect();
                                tab.set_origin(path.clone());
                                tab.session_mut().mark_saved();
                                tab.prune_comments(&live_nms);
                                tab.clear_staged_marks();
                            }
                            self.pending_crops.clear();
                            self.pending_edits = PendingDocumentEdits::default();
                        }
                        self.prefs.note_save(path);
                    }
                }

                let notice = message.or_else(|| {
                    if ok {
                        None
                    } else {
                        code.map(|code| format!("The job failed with {code:?}."))
                    }
                }).or_else(|| {
                    if ok {
                        Some("The job finished.".to_string())
                    } else {
                        Some("The job did not finish.".to_string())
                    }
                });
                if ocr_pending.is_some() {
                    // The recognition dialog stays open so its notice shows the
                    // worker's sentence: a missing pack or an empty page list
                    // arrives here, not as a modal that closed behind it.
                    self.ui.ocr.running = false;
                    self.ui.ocr.status = None;
                    self.ui.ocr.notice = notice.clone();
                }
                if ua_pending.is_some() {
                    self.ui.ua.running = false;
                    self.ui.ua.notice = notice.clone();
                }
                if compared {
                    // A comparison that failed has no `ComparePrepared`, so the
                    // dialog would otherwise sit empty behind the status bar.
                    self.ui.compare.notice = if ok { None } else { notice.clone() };
                }
                if let Some(message) = notice {
                    let kind = if ok {
                        NoticeKind::Success
                    } else {
                        NoticeKind::Error
                    };
                    self.notify(kind, message);
                }
            }
            _ => {}
        }
    }

    fn on_opened(
        &mut self,
        key: libellus_core::SourceKey,
        path: PathBuf,
        info: libellus_core::DocInfo,
    ) {
        self.render = RenderStatus::Available;
        if self
            .pending_insert
            .as_ref()
            .map(|pending| pending.path == path)
            .unwrap_or(false)
        {
            let pending = self.pending_insert.take();
            if let Some(pending) = pending {
                self.on_insert_opened(pending, key, path, info);
                return;
            }
        }
        if self.pending_open.as_deref() != Some(path.as_path()) {
            self.notify(
                NoticeKind::Info,
                "A document finished opening after the open was replaced.",
            );
            return;
        }
        self.pending_open = None;
        if self.ui.modal == Some(Modal::Password) {
            self.ui.modal = None;
            self.ui.password.password.clear();
            self.ui.password.notice = None;
        }

        let opened = match self.sources.open(&path) {
            Ok(opened) => opened,
            Err(error) => {
                self.notify(NoticeKind::Error, error.user_message());
                return;
            }
        };
        if opened.key != key {
            self.notify(
                NoticeKind::Error,
                "The file changed identity while it was opening. Reopen it to be safe.",
            );
            return;
        }
        let Some(source) = self
            .sources
            .source_ref(&key, info.page_count, &info.pdf_version)
        else {
            self.notify(
                NoticeKind::Error,
                "The opened file could not be pinned for editing.",
            );
            return;
        };

        let mut model = identity(&[source]);
        for (source_index, footprint) in info.annotation_footprints {
            let uids: Vec<_> = model
                .pages
                .iter()
                .filter(|page| page.source_index == source_index)
                .map(|page| page.uid)
                .collect();
            for uid in uids {
                let list = model.annots.entry(uid).or_default();
                if !list.iter().any(|known| known.id == footprint.id) {
                    list.push(footprint.clone());
                }
            }
        }

        let annotations = info.annotations;
        let comments = info.comments;
        let annotation_floor = info.annotation_floor;
        let tab_id = self.tabs.open(model);
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.set_origin(path.clone());
            tab.set_page_boxes(&key, info.boxes);
            tab.set_source_info(info.info);
            tab.set_annotations(annotations, annotation_floor);
            tab.set_comments(comments);
        }
        self.clear_transient_ui();
        self.prefs.note_recent(&path, info.page_count, format::now_ms());
    }

    fn open_insert_pages(&mut self, focus: Option<egui::Id>) {
        self.ui.insert_pages.notice = None;
        self.ui.open_modal(Modal::InsertPages, focus);
    }

    /// Validates the insert-pages form and asks the render worker to read the
    /// second file.
    ///
    /// Nothing is inserted here: the page count and the page boxes come from
    /// the renderer, so a range that names a page the file does not have is
    /// refused when its `Opened` reply arrives rather than guessed at now.
    pub fn stage_insert_pages(&mut self) -> Result<(), String> {
        let Some(tab) = self.tabs.active_tab() else {
            return Err("Open a document first.".to_string());
        };
        let tab_id = tab.id();
        let existing_pages = tab.model().page_count();

        let path_text = self.ui.insert_pages.path.trim().to_string();
        if path_text.is_empty() {
            return Err("Type the full path to the PDF whose pages you want to insert.".to_string());
        }
        let path = PathBuf::from(&path_text);
        if !path.exists() {
            return Err(format!("No file exists at {}.", path.display()));
        }
        if !path.is_file() {
            return Err(format!("{} is a folder, not a PDF.", path.display()));
        }

        let pages_text = self.ui.insert_pages.pages.trim().to_string();
        let pages = if pages_text.is_empty() {
            None
        } else {
            let ranges = parse_ranges(&pages_text, u32::MAX).map_err(|e| e.user_message())?;
            Some(expand_ranges(&ranges))
        };

        let after_text = self.ui.insert_pages.after_page.trim().to_string();
        let after = if after_text.is_empty() {
            existing_pages
        } else {
            let page: u32 = after_text.parse().map_err(|_| {
                "Insert after must be a whole page number, or empty to add at the end.".to_string()
            })?;
            if page == 0 || page as usize > existing_pages {
                return Err(format!(
                    "Insert after must be between 1 and {existing_pages}, or empty to add at the end."
                ));
            }
            page as usize
        };

        self.pending_insert = Some(PendingInsert {
            path: path.clone(),
            pages,
            after,
            tab: tab_id,
        });
        self.ui.insert_pages.notice = None;
        self.queue(Command::Open {
            path,
            password: None,
        });
        Ok(())
    }

    /// Applies an insert once the render worker has reported the second file.
    fn on_insert_opened(
        &mut self,
        pending: PendingInsert,
        key: SourceKey,
        path: PathBuf,
        info: libellus_core::DocInfo,
    ) {
        let opened = match self.sources.open(&path) {
            Ok(opened) => opened,
            Err(error) => {
                self.ui.insert_pages.notice = Some(error.user_message());
                return;
            }
        };
        if opened.key != key {
            self.ui.insert_pages.notice = Some(
                "The file changed identity while it was being read. Try the insert again."
                    .to_string(),
            );
            return;
        }
        let page_count = info.page_count;
        let pages: Vec<u32> = match pending.pages {
            Some(list) => list,
            None => (0..page_count).collect(),
        };
        if pages.is_empty() {
            self.ui.insert_pages.notice = Some("The file has no pages to insert.".to_string());
            return;
        }
        if let Some(missing) = pages.iter().find(|&&index| index >= page_count) {
            self.ui.insert_pages.notice = Some(format!(
                "That file has {page_count} page(s); page {} does not exist.",
                missing + 1
            ));
            return;
        }
        let Some(source) = self.sources.source_ref(&key, page_count, &info.pdf_version) else {
            self.ui.insert_pages.notice =
                Some("The file to insert could not be pinned for editing.".to_string());
            return;
        };
        let entries: Vec<(SourceKey, u32)> = pages
            .iter()
            .map(|&index| (key.clone(), index))
            .collect();
        let Some(tab) = self.tabs.get_mut(pending.tab) else {
            self.ui.insert_pages.notice = Some(
                "The document to insert into was closed while the file was being read."
                    .to_string(),
            );
            return;
        };
        match ops::insert_from(tab.model(), &[source], &entries, pending.after) {
            Ok(model) => {
                if let Err(error) = tab.session_mut().commit("insert pages", |_| Ok(model)) {
                    self.ui.insert_pages.notice = Some(error.user_message());
                    return;
                }
                tab.set_page_boxes(&key, info.boxes);
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.ui.insert_pages.notice = None;
                self.notify(
                    NoticeKind::Success,
                    format!(
                        "{} page{} inserted from {}. Save writes the new plan.",
                        pages.len(),
                        if pages.len() == 1 { "" } else { "s" },
                        name
                    ),
                );
                if self.ui.modal == Some(Modal::InsertPages) {
                    self.ui.close_modal();
                }
            }
            Err(error) => self.ui.insert_pages.notice = Some(error.user_message()),
        }
    }

    /// Drains every queued event. Returns how many were applied, which is what a
    /// frame-time report would count.
    pub fn drain(&mut self, events: &Receiver<Event>) -> usize {
        let mut drained = 0;
        while let Ok(event) = events.try_recv() {
            self.apply_event(event);
            drained += 1;
        }
        drained
    }

    /// Dismisses the topmost layer.
    ///
    /// The order is `docs/PRD.md` §7.2's: search, then overlay, then selection,
    /// then mode. The palette is drawn over the modal, so it closes first.
    /// Leaving Organize clears the selection too: Ctrl+R means the page there
    /// and the view here, and a stale selection would make the more specific
    /// command win in the wrong mode.
    pub fn escape(&mut self) -> EscapeOutcome {
        if self.ui.find.open {
            let focus = self.close_find();
            return EscapeOutcome::Consumed(focus);
        }
        if self.ui.palette.is_open() {
            return EscapeOutcome::Consumed(self.ui.palette.close());
        }
        if self.ui.modal.is_some() {
            return EscapeOutcome::Consumed(self.ui.close_modal());
        }
        if !self.ui.mark_capture.points.is_empty() {
            self.ui.mark_capture = MarkCapture::default();
            return EscapeOutcome::Consumed(None);
        }
        if self.ui.annotate_drawing {
            self.ui.annotate_drawing = false;
            return EscapeOutcome::Consumed(None);
        }
        if self.ui.mode != Mode::Pages {
            self.leave_organize();
            return EscapeOutcome::Consumed(None);
        }
        EscapeOutcome::Nothing
    }

    /// Commits one plan operation to the selected pages.
    ///
    /// The selection is copied before the mutation because the operation returns
    /// a new model; keeping a borrow of the old one across the commit would let
    /// the undo snapshot and the new plan disagree about which pages were used.
    /// Staged crops are keyed by output index, so a structural edit clears them
    /// rather than letting an old crop land on a different page.
    fn apply_to_selection<F>(&mut self, label: &str, structural: bool, mutate: F) -> CommandOutcome
    where
        F: FnOnce(&DocumentModel, &[Uid]) -> Result<DocumentModel, CoreError>,
    {
        let Some(tab) = self.tabs.active_tab() else {
            return CommandOutcome::NothingToDo;
        };
        let uids = tab.selected_uids();
        if uids.is_empty() {
            return CommandOutcome::NothingToDo;
        }
        let candidate = mutate(tab.model(), &uids);
        let changed = match &candidate {
            Ok(next) => next != tab.model(),
            Err(_) => false,
        };
        let Some(tab) = self.tabs.active_tab_mut() else {
            return CommandOutcome::NothingToDo;
        };
        match candidate {
            Ok(model) => {
                if let Err(error) = tab.session_mut().commit(label, |_| Ok(model)) {
                    self.notify(NoticeKind::Error, error.user_message());
                    return CommandOutcome::NothingToDo;
                }
                tab.prune_selection();
                if structural && changed && !self.pending_crops.is_empty() {
                    self.pending_crops.clear();
                    self.notify(
                        NoticeKind::Info,
                        "Staged crops were cleared because the page order changed.",
                    );
                }
                CommandOutcome::Ran
            }
            Err(error) => {
                self.notify(NoticeKind::Error, error.user_message());
                CommandOutcome::NothingToDo
            }
        }
    }

    /// Opens the selected pages as a new, unsaved document.
    fn extract_selection(&mut self) -> CommandOutcome {
        let extracted = {
            let Some(tab) = self.tabs.active_tab() else {
                return CommandOutcome::NothingToDo;
            };
            let uids = tab.selected_uids();
            if uids.is_empty() {
                return CommandOutcome::NothingToDo;
            }
            ops::extract_subset(tab.model(), &uids)
        };
        match extracted {
            Ok(model) => {
                if !self.pending_crops.is_empty() {
                    self.pending_crops.clear();
                    self.notify(
                        NoticeKind::Info,
                        "Staged crops were cleared because the pages were extracted.",
                    );
                }
                self.tabs.clear_all_selections();
                self.tabs.open(model);
                self.clear_transient_ui();
                self.ui.mode = Mode::Pages;
                CommandOutcome::Ran
            }
            Err(error) => {
                self.notify(NoticeKind::Error, error.user_message());
                CommandOutcome::NothingToDo
            }
        }
    }

    /// Runs a command, or refuses it with the reason its predicate gives.
    ///
    /// The availability check is here rather than at each call site, so the
    /// keyboard, the palette and the toolbar cannot disagree about whether a
    /// command is allowed — they all go through this function, and it asks the
    /// registry before it does anything.
    pub fn run(&mut self, id: CommandId, focus: Option<egui::Id>) -> CommandOutcome {
        let availability = commands::spec(id).availability(&self.command_context());
        if !availability.is_enabled() {
            match availability.message() {
                Some(message) => self.notify(NoticeKind::Info, message),
                None => self.ui.notice = None,
            }
            return CommandOutcome::Unavailable(availability);
        }
        self.ui.notice = None;

        match id {
            CommandId::Quit => return CommandOutcome::Quit,
            CommandId::Open => {
                self.ui.open_notice = None;
                self.ui.open_modal(Modal::Open, focus);
            }
            CommandId::SelectText => self.request_text(),
            CommandId::Search => self.open_find(focus),
            CommandId::Print => self.open_print(focus),
            CommandId::Preflight => self.open_preflight(focus),
            CommandId::Compare => self.open_compare(focus),
            CommandId::DocumentTools => self.open_document_tools(focus),
            CommandId::Assistant => self.open_assistant(focus),
            CommandId::Connections => self.open_connections(focus),
            CommandId::Save | CommandId::SaveCopy => {
                let copy = id == CommandId::SaveCopy;
                self.open_save(copy, focus);
            }
            CommandId::CropPages => self.open_crop(focus),
            CommandId::Annotate => self.open_annotate(focus),
            CommandId::Overlay => self.open_overlay(focus),
            CommandId::EditText => self.open_text_edit(focus),
            CommandId::EditImage => self.open_image_edit(focus),
            CommandId::Attachments => self.open_attachments(focus),
            CommandId::Tools => {
                let kind = self.ui.tools.kind;
                self.open_tools(kind, focus);
            }
            CommandId::Merge => self.open_tools(ToolKind::Merge, focus),
            CommandId::Split => self.open_tools(ToolKind::Split, focus),
            CommandId::Compress => self.open_tools(ToolKind::Compress, focus),
            CommandId::Batch => self.open_batch(focus),
            CommandId::Ocr => self.open_ocr(focus),
            CommandId::Ua => self.open_ua(focus),
            CommandId::Metadata => self.open_tools(ToolKind::Metadata, focus),
            CommandId::Sanitise => self.open_tools(ToolKind::Sanitise, focus),
            CommandId::ImportImage => self.open_import(focus),
            CommandId::ImportOffice => self.open_office(focus, None),
            CommandId::Capture => self.open_capture(focus),
            CommandId::Scan => self.open_scan(focus),
            CommandId::ExportText => {
                self.open_export(libellus_core::export::job::ExportFormat::Txt, focus)
            }
            CommandId::ExportImage => {
                self.open_export(libellus_core::export::job::ExportFormat::Png, focus)
            }
            CommandId::Comments => {
                if self.ui.mode == Mode::Comments {
                    self.ui.mode = Mode::Pages;
                } else {
                    // A mode that changes no visible surface is a dead control
                    // when the inspector was hidden.
                    self.ui.inspector_visible = true;
                    fill_author(&mut self.ui.comment_author, &self.prefs.profile_name);
                    self.ui.mode = Mode::Comments;
                }
            }
            CommandId::Palette => self.ui.palette.open(focus),
            CommandId::Shortcuts => self.ui.open_modal(Modal::Shortcuts, focus),
            CommandId::Settings => self.ui.open_modal(Modal::Settings, focus),
            CommandId::Notifications => self.open_notifications(focus),
            CommandId::CloseTab => {
                if let Some(id) = self.tabs.active() {
                    self.close_tab(id);
                }
            }
            CommandId::NextTab => {
                self.tabs.cycle(1);
                self.clear_transient_ui();
            }
            CommandId::PreviousTab => {
                self.tabs.cycle(-1);
                self.clear_transient_ui();
            }
            CommandId::Undo => match self.active_tab_mut() {
                Some(tab) => {
                    tab.undo();
                }
                None => return CommandOutcome::NothingToDo,
            },
            CommandId::Redo => match self.active_tab_mut() {
                Some(tab) => {
                    tab.redo();
                }
                None => return CommandOutcome::NothingToDo,
            },
            CommandId::Organize => {
                self.ui.mode = Mode::Organize;
            }
            CommandId::Reading => self.leave_organize(),
            CommandId::RotatePageClockwise => {
                return self.apply_to_selection("rotate pages", false, |model, uids| {
                    Ok(ops::rotate(model, uids, libellus_core::geom::Rotation::R90))
                });
            }
            CommandId::RotatePageCounterClockwise => {
                return self.apply_to_selection("rotate pages", false, |model, uids| {
                    Ok(ops::rotate(model, uids, libellus_core::geom::Rotation::R270))
                });
            }
            CommandId::DeletePages => {
                return self.apply_to_selection("delete pages", true, |model, uids| {
                    ops::delete(model, uids)
                });
            }
            CommandId::DuplicatePages => {
                return self.apply_to_selection("duplicate pages", true, |model, uids| {
                    Ok(ops::duplicate(model, uids))
                });
            }
            CommandId::ExtractPages => return self.extract_selection(),
            CommandId::InsertPages => self.open_insert_pages(focus),
            CommandId::MovePagesLeft | CommandId::MovePagesRight => {
                let target = {
                    let Some(tab) = self.active_tab() else {
                        return CommandOutcome::NothingToDo;
                    };
                    let positions: Vec<usize> = tab
                        .model()
                        .pages
                        .iter()
                        .enumerate()
                        .filter(|(_, page)| tab.is_selected(page.uid))
                        .map(|(index, _)| index)
                        .collect();
                    if positions.is_empty() {
                        return CommandOutcome::NothingToDo;
                    }
                    if id == CommandId::MovePagesLeft {
                        positions[0].saturating_sub(1)
                    } else {
                        positions[positions.len() - 1].saturating_add(1)
                    }
                };
                return self.apply_to_selection("move pages", true, |model, uids| {
                    Ok(ops::move_pages(model, uids, target))
                });
            }
            CommandId::ReversePages => {
                return self.apply_to_selection("reverse pages", true, |model, uids| {
                    Ok(ops::reverse(model, uids))
                });
            }
            CommandId::ZoomIn => match self.active_tab_mut() {
                Some(tab) => {
                    let zoom = tab.zoom().next();
                    tab.set_zoom(zoom);
                }
                None => return CommandOutcome::NothingToDo,
            },
            CommandId::ZoomOut => match self.active_tab_mut() {
                Some(tab) => {
                    let zoom = tab.zoom().previous();
                    tab.set_zoom(zoom);
                }
                None => return CommandOutcome::NothingToDo,
            },
            CommandId::ZoomFitWidth => match self.active_tab_mut() {
                Some(tab) => {
                    let zoom = tab.zoom().reset();
                    tab.set_zoom(zoom);
                }
                None => return CommandOutcome::NothingToDo,
            },
            CommandId::RotateViewClockwise => match self.active_tab_mut() {
                Some(tab) => tab.rotate_view(libellus_core::geom::Rotation::R90),
                None => return CommandOutcome::NothingToDo,
            },
            CommandId::RotateViewCounterClockwise => match self.active_tab_mut() {
                Some(tab) => tab.rotate_view(libellus_core::geom::Rotation::R270),
                None => return CommandOutcome::NothingToDo,
            },
            // Every remaining command is one whose surface is `pending` in the
            // registry, so the availability check above has already refused it. The
            // arm exists for exhaustiveness and the test below proves it is
            // unreachable for an enabled command.
            _ => return CommandOutcome::NothingToDo,
        }

        CommandOutcome::Ran
    }
}

/// One optional text field: blank means absent, not an empty value.
fn optional_field(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// A byte count in binary units, for a compression report.
fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.0} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

/// The compression report: size before, size after and the saving.
///
/// Built from the pinned source bytes and the written file's size, so it
/// reports what the job actually wrote rather than an estimate.
pub fn compress_report(before: u64, after: u64) -> String {
    if before == 0 {
        return format!(
            "Compression: wrote {} (the original size could not be measured).",
            format_bytes(after)
        );
    }
    if after >= before {
        let growth = ((after - before) as f64 / before as f64 * 100.0).round() as i64;
        return format!(
            "Compression: {} → {} (no saving; {}% larger).",
            format_bytes(before),
            format_bytes(after),
            growth
        );
    }
    let saved = ((before - after) as f64 / before as f64 * 100.0).round() as i64;
    format!(
        "Compression: {} → {} (saved {}%).",
        format_bytes(before),
        format_bytes(after),
        saved
    )
}

/// Expands parsed 1-based ranges into 0-based page indices.
fn expand_ranges(ranges: &[libellus_core::split::PageRange]) -> Vec<u32> {
    let mut pages = Vec::new();
    for range in ranges {
        for page in range.first..=range.last {
            pages.push(page - 1);
        }
    }
    pages
}

/// A 1-based page number from a document-tools field.
fn tools_page(name: &str, text: &str) -> Result<u32, String> {
    let page = text
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("{name} must be a whole positive number."))?;
    if page == 0 {
        return Err(format!("{name} is 1-based; page 0 does not exist."));
    }
    Ok(page)
}

/// One finite, normalised rectangle in unrotated page space.
fn tools_rect(fields: &[String; 4]) -> Result<PdfRect, String> {
    let mut values = [0.0f64; 4];
    for (index, field) in fields.iter().enumerate() {
        let value = field
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("Rectangle value {} must be a number.", index + 1))?;
        if !value.is_finite() {
            return Err(format!("Rectangle value {} must be finite.", index + 1));
        }
        values[index] = value;
    }
    let rect = PdfRect::new(values[0], values[1], values[2], values[3]);
    if rect.llx > rect.urx || rect.lly > rect.ury {
        return Err("A rectangle needs llx <= urx and lly <= ury.".to_string());
    }
    Ok(rect)
}

/// Parses `width,height` for the image edit dialog.
fn parse_pair(text: &str, label: &str) -> Result<[f64; 2], String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 2 {
        return Err(format!("{label} needs two comma-separated numbers: width,height."));
    }
    let mut values = [0.0f64; 2];
    for (index, part) in parts.iter().enumerate() {
        let value = part
            .parse::<f64>()
            .map_err(|_| format!("{label} value {} must be a number.", index + 1))?;
        if !value.is_finite() {
            return Err(format!("{label} value {} must be finite.", index + 1));
        }
        values[index] = value;
    }
    Ok(values)
}

/// Parses `left,top,right,bottom` for an image crop, in image pixels.
fn parse_quad(text: &str, label: &str) -> Result<[f64; 4], String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(format!(
            "{label} needs four comma-separated numbers: left,top,right,bottom."
        ));
    }
    let mut values = [0.0f64; 4];
    for (index, part) in parts.iter().enumerate() {
        let value = part
            .parse::<f64>()
            .map_err(|_| format!("{label} value {} must be a number.", index + 1))?;
        if !value.is_finite() {
            return Err(format!("{label} value {} must be finite.", index + 1));
        }
        values[index] = value;
    }
    let [left, top, right, bottom] = values;
    if left < 0.0 || top < 0.0 || right <= left || bottom <= top {
        return Err(
            "Crop needs left >= 0, top >= 0, right > left and bottom > top in image pixels."
                .to_string(),
        );
    }
    Ok(values)
}

/// Flattens the read-only outline tree into indented lines for the dialog.
fn flatten_outline(nodes: &[libellus_core::OutlineNode], depth: usize, out: &mut Vec<String>) {
    for node in nodes {
        let page = node
            .page
            .map(|page| format!("page {page}"))
            .unwrap_or_else(|| "destination not read".to_string());
        out.push(format!("{}{} — {}", "  ".repeat(depth), node.title, page));
        flatten_outline(&node.children, depth.saturating_add(1), out);
    }
}

/// Renders one core comparison report as the dialog's read-only text.
///
/// Core owns the fields and the meaning of `changed`; this only orders them for
/// a person. The limitation sentence is not repeated here because the dialog
/// prints it once under the report from `COMPARE_LIMITATION`.
fn render_compare_report(report: &libellus_core::CompareReport) -> String {
    let changed = report
        .pages
        .iter()
        .filter(|page| page.changed)
        .map(|page| page.page)
        .collect::<Vec<_>>();
    let mut lines = vec![
        format!(
            "First: {} page{}    Second: {} page{}",
            report.first_count,
            if report.first_count == 1 { "" } else { "s" },
            report.second_count,
            if report.second_count == 1 { "" } else { "s" },
        ),
        format!("Changed pages: {} of {}", changed.len(), report.pages.len()),
    ];
    if changed.is_empty() {
        lines.push(
            "No page differs. If you expected a change, check that both paths name the files you meant."
                .to_string(),
        );
    }
    for page in report.pages.iter().filter(|page| page.changed) {
        lines.push(format!("Page {} — changed", page.page));
        if page.size_mismatch {
            lines.push("  page sizes differ".to_string());
        }
        for removed in &page.removed {
            lines.push(format!("  removed: {removed}"));
        }
        for added in &page.added {
            lines.push(format!("  added: {added}"));
        }
        match page.pixel_ratio {
            Some(ratio) => lines.push(format!(
                "  pixels: {} of {} differ ({:.2}%)",
                page.pixel_differing,
                page.pixel_total,
                ratio * 100.0
            )),
            None => lines.push("  pixels: no matching page to compare".to_string()),
        }
    }
    lines.join("\n")
}

/// Parses one required overlay number.
fn overlay_number(name: &str, text: &str) -> Result<f64, String> {
    let value = text
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("{name} must be a number."))?;
    if !value.is_finite() {
        return Err(format!("{name} must be a finite number."));
    }
    Ok(value)
}

fn optional_number(name: &str, text: &str) -> Result<Option<f64>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    overlay_number(name, text).map(Some)
}

fn overlay_u32(name: &str, text: &str) -> Result<u32, String> {
    text.trim()
        .parse::<u32>()
        .map_err(|_| format!("{name} must be a whole number."))
}

fn overlay_u8(name: &str, text: &str) -> Result<u8, String> {
    text.trim()
        .parse::<u8>()
        .map_err(|_| format!("{name} must be a whole number from 1 to 255."))
}

/// Turns three text fields into three optional slots. A blank slot is not an
/// empty stamp: it produces no operator at all.
fn slots(text: &[String; 3]) -> [Option<String>; 3] {
    let mut out = [None, None, None];
    for (slot, value) in out.iter_mut().zip(text.iter()) {
        let value = value.trim();
        if !value.is_empty() {
            *slot = Some(value.to_string());
        }
    }
    out
}

fn slots_use_date(header: &[String; 3], footer: &[String; 3]) -> bool {
    header
        .iter()
        .chain(footer.iter())
        .any(|slot| slot.contains("{date}"))
}

fn read_input_image(path: &str) -> Result<InputImage, String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("Choose an image file.".to_string());
    }
    let bytes = fs::read(path).map_err(|error| format!("The image could not be read: {error}"))?;
    InputImage::from_bytes(bytes).map_err(|error| error.user_message())
}

/// Builds the six rectangle-backed marks from one rectangle.
///
/// A text mark takes quads from its line box; the writer still reads those quads,
/// not this rectangle, so there is no second geometry to keep in step.
fn rect_mark(
    id: AnnotationId,
    kind: MarkKind,
    rect: PdfRect,
    colour: Rgb,
) -> Result<Annotation, String> {
    let mut mark = match kind {
        MarkKind::Note => Annotation::note(id, rect, annot::NoteIcon::Comment),
        MarkKind::FreeText => {
            Annotation::free_text(id, rect, annot::DEFAULT_FREE_TEXT_FONT_SIZE)
        }
        MarkKind::Highlight => {
            Annotation::highlight(id, &[rect]).map_err(|error| error.user_message())?
        }
        MarkKind::Underline => {
            Annotation::underline(id, &[rect]).map_err(|error| error.user_message())?
        }
        MarkKind::StrikeOut => {
            Annotation::strikeout(id, &[rect]).map_err(|error| error.user_message())?
        }
        MarkKind::Ink => {
            return Err("Ink needs a stroke, not a rectangle.".to_string());
        }
    };
    mark.colour = colour;
    Ok(mark)
}

/// The first Save a copy name beside `origin`.
///
/// The `_copy` suffix is a collision-avoidance measure, not a unique name:
/// `CollisionPolicy::KeepBoth` still applies if the user leaves it in place and
/// a file of that name already exists. Keeping this here means the dialog's
/// seed and the writer's collision rule are two halves of one decision, not two
/// independent namers.
fn copy_destination(origin: &Path) -> PathBuf {
    let stem = origin
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".to_string());
    let name = match origin.extension() {
        Some(extension) if !extension.is_empty() => {
            format!("{stem}_copy.{}", extension.to_string_lossy())
        }
        _ => format!("{stem}_copy.pdf"),
    };
    origin.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use libellus_core::geom::Rotation;
    use libellus_core::plan::{identity, DocumentModel};
    use libellus_core::source::{SourceKey, SourceRef};

    fn model(name: &str, pages: u32) -> DocumentModel {
        let path = PathBuf::from(name);
        let source = SourceRef::new(SourceKey::of_path(&path), path, pages);
        identity(&[source])
    }

    fn state_with_a_document() -> AppState {
        let mut state = AppState::new(Settings::default());
        state.tabs.open(model("a.pdf", 3));
        state
    }

    fn reason() -> RenderUnavailableReason {
        RenderUnavailableReason::LibraryMissing {
            searched: vec![PathBuf::from("vendor/pdfium/win-x64/pdfium.dll")],
            hint: "Place the library in vendor/pdfium/win-x64/.".to_string(),
        }
    }

    #[test]
    fn the_screen_is_home_until_a_document_is_open() {
        let state = AppState::new(Settings::default());
        assert_eq!(state.screen(), Screen::Home);

        let mut state = state_with_a_document();
        assert_eq!(state.screen(), Screen::Workspace);

        state.tabs.close_active();
        assert_eq!(state.screen(), Screen::Home, "closing the last tab returns Home");
    }

    #[test]
    fn an_unavailable_renderer_is_the_only_screen_even_with_a_document_open() {
        let mut state = state_with_a_document();
        state.apply_event(Event::RenderUnavailable { reason: reason() });
        assert!(matches!(state.screen(), Screen::StartupError(_)));
    }

    #[test]
    fn an_unbound_renderer_does_not_claim_the_library_is_missing() {
        let state = state_with_a_document();
        assert_eq!(state.render, RenderStatus::Unbound);
        assert_eq!(state.screen(), Screen::Workspace);
    }

    #[test]
    fn a_render_unavailable_event_reaches_the_screen() {
        let mut state = state_with_a_document();
        state.apply_event(Event::RenderUnavailable { reason: reason() });
        match state.screen() {
            Screen::StartupError(reason) => assert!(matches!(
                reason,
                RenderUnavailableReason::LibraryMissing { .. }
            )),
            other => panic!("expected the startup panel, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_renderer_discovered_at_open_still_reaches_the_panel() {
        let mut state = state_with_a_document();
        state.apply_event(Event::OpenFailed {
            code: ErrorCode::PdfiumMissing,
            message: "The PDF renderer library was not found.".to_string(),
            detail: None,
        });
        assert!(matches!(state.screen(), Screen::StartupError(_)));
    }

    #[test]
    fn a_compression_report_states_before_after_and_the_saving() {
        let report = compress_report(2 * 1024 * 1024, 1024 * 1024);
        assert!(report.contains("2.0 MB"), "{report}");
        assert!(report.contains("1.0 MB"), "{report}");
        assert!(report.contains("saved 50%"), "{report}");

        let larger = compress_report(1000, 1500);
        assert!(larger.contains("no saving"), "{larger}");
        assert!(larger.contains("50% larger"), "{larger}");

        let unknown = compress_report(0, 2048);
        assert!(unknown.contains("2 KB"), "{unknown}");
    }

    #[test]
    fn a_finished_compression_job_stores_its_report_from_the_written_size() {
        let mut state = state_with_a_document();
        state.ui.tools.compress_preset = "web".to_string();
        state.ui.tools.compress_output = "small.pdf".to_string();
        state.queue_compress().expect("queue compress");
        let job = state.job.as_ref().expect("running").id;

        state.apply_event(Event::JobDone {
            job,
            ok: true,
            code: None,
            message: None,
            payload: Some(libellus_core::JobPayload {
                path: Some(PathBuf::from("small.pdf")),
                bytes: Some(512),
                pages: Some(1),
            }),
        });
        let report = state
            .ui
            .tools
            .compress_report
            .as_ref()
            .expect("report after a finished compression");
        assert!(report.starts_with("Compression:"), "{report}");
        assert!(report.contains("512 B"), "{report}");
    }

    #[test]
    fn the_print_preview_uses_the_same_job_the_write_would_queue() {
        let mut state = state_with_a_document();
        let total = state.active_tab().unwrap().model().page_count() as u32;
        state.ui.print.nup = "2x2".to_string();
        state.ui.print.pages = String::new();

        let plan = state.print_plan().expect("plan");
        assert_eq!(plan.selected_pages, total);
        assert_eq!(plan.sheets.len(), (total as usize).div_ceil(4));
        assert_eq!(plan.sheets[0].slots[0].page, 1);

        state.ui.print.booklet = true;
        state.ui.print.pages = "1".to_string();
        let plan = state.print_plan().expect("plan");
        assert_eq!(plan.sheets.len(), 1);
        assert_eq!(plan.sheets[0].slots.len(), 1);
        assert_eq!((plan.sheets[0].columns, plan.sheets[0].rows), (2, 1));

        state.ui.print.nup = "9x9".to_string();
        assert!(
            state.print_plan().is_err(),
            "a bad grid is refused before a job exists"
        );
    }

    #[test]
    fn a_needs_password_reply_asks_for_the_password_and_retries_with_it() {
        let mut state = state_with_a_document();
        let path = std::env::temp_dir().join("libellus-locked-probe.pdf");
        std::fs::write(&path, b"%PDF-1.7").expect("write probe");
        state.queue_open(&path).expect("queue open");
        let _ = state.take_commands();

        state.apply_event(Event::OpenFailed {
            code: ErrorCode::NeedsPassword,
            message: "This file is encrypted and needs a password.".to_string(),
            detail: None,
        });
        assert_eq!(state.ui.modal, Some(Modal::Password));
        assert_eq!(state.ui.password.path, path.to_string_lossy());
        assert!(state.ui.password.notice.is_none());

        state.ui.password.password = "secret".to_string();
        state.submit_password().expect("retry");
        let commands = state.take_commands();
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            &commands[0],
            Command::Open { password: Some(password), .. } if password == "secret"
        ));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_wrong_password_keeps_the_sheet_open_with_the_reason() {
        let mut state = state_with_a_document();
        let path = std::env::temp_dir().join("libellus-locked-probe-2.pdf");
        std::fs::write(&path, b"%PDF-1.7").expect("write probe");
        state.queue_open(&path).expect("queue open");
        let _ = state.take_commands();
        state.apply_event(Event::OpenFailed {
            code: ErrorCode::NeedsPassword,
            message: "This file is encrypted and needs a password.".to_string(),
            detail: None,
        });

        state.ui.password.password = "wrong".to_string();
        state.submit_password().expect("retry");
        let _ = state.take_commands();
        state.apply_event(Event::OpenFailed {
            code: ErrorCode::WrongPassword,
            message: "That password did not decrypt the file.".to_string(),
            detail: None,
        });
        assert_eq!(state.ui.modal, Some(Modal::Password));
        assert_eq!(
            state.ui.password.notice.as_deref(),
            Some("That password did not decrypt the file.")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_missing_ocr_pack_does_not_take_the_window_away() {
        // The one narrowing of `native/docs/PLAN.md` T-33 acceptance 2, made
        // because `native/docs/ARCHITECTURE.md` §10 gives this code an inline OCR
        // message. A working editor must not be replaced by a panel over a language
        // pack the user may never open.
        let mut state = state_with_a_document();
        state.apply_event(Event::OpenFailed {
            code: ErrorCode::OcrModelMissing,
            message: "The OCR models were not found at the configured path.".to_string(),
            detail: None,
        });
        assert_eq!(state.screen(), Screen::Workspace);
    }

    #[test]
    fn print_queues_one_imposed_copy_and_leaves_the_plan_alone() {
        let mut state = state_with_a_document();
        assert_eq!(state.run(CommandId::Print, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::Print));

        state.ui.print.output = "printed.pdf".to_string();
        state.ui.print.pages = "1".to_string();
        state.queue_print().expect("queue");

        let commands = state.take_commands();
        assert_eq!(commands.len(), 1);
        match &commands[0] {
            Command::Run {
                job: JobKind::SaveWith { materialisation, mode, .. },
                ..
            } => {
                assert_eq!(*mode, SaveMode::Copy);
                assert!(materialisation.print.is_some());
            }
            other => panic!("expected one save job, got {other:?}"),
        }
        assert!(!state.active_tab().unwrap().dirty());
    }

    #[test]
    fn preflight_opens_a_read_only_dialog() {
        let mut state = state_with_a_document();
        assert_eq!(state.run(CommandId::Preflight, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::Preflight));
        assert!(state.ui.preflight.report.is_empty());
    }

    #[test]
    fn find_fans_out_per_source_and_drops_a_superseded_reply() {
        let mut state = state_with_a_document();
        state.ui.find.query = "revenue".to_string();
        state.open_find(None);

        let commands = state.take_commands();
        assert_eq!(commands.len(), 1, "a one-source plan sends one search");
        let generation = match &commands[0] {
            Command::Search { generation, pages, .. } => {
                assert_eq!(pages, &vec![0, 1, 2]);
                *generation
            }
            other => panic!("expected a search, got {other:?}"),
        };

        let rect = libellus_core::PdfRect::new(1.0, 2.0, 3.0, 4.0);
        state.apply_event(Event::SearchHits {
            generation,
            index: 1,
            hits: vec![libellus_core::Hit {
                rect,
                snippet: "revenue rose".to_string(),
                range: libellus_core::HitRange { start: 0, end: 7 },
            }],
        });
        assert_eq!(state.ui.find.hits.len(), 1);
        assert_eq!(state.ui.find.hits[0].page, 1);

        state.apply_event(Event::SearchDone {
            generation: generation.wrapping_sub(1),
            scanned: 3,
            cancelled: false,
        });
        assert!(
            state.ui.find.scanning,
            "a reply to an older query cannot finish the new one"
        );

        state.apply_event(Event::SearchDone {
            generation,
            scanned: 3,
            cancelled: false,
        });
        assert!(!state.ui.find.scanning);
        assert!(state.ui.find.status.contains("1 result"));
    }

    #[test]
    fn escape_closes_the_find_bar_before_any_other_layer() {
        let mut state = state_with_a_document();
        let invoker = egui::Id::new("toolbar-find");
        state.run(CommandId::Search, Some(invoker));
        assert!(state.ui.find.open);
        assert!(matches!(state.escape(), EscapeOutcome::Consumed(Some(id)) if id == invoker));
        assert!(!state.ui.find.open);
    }

    #[test]
    fn an_empty_find_query_queues_no_work() {
        let mut state = state_with_a_document();
        state.open_find(None);
        assert!(state.take_commands().is_empty());
        assert!(!state.ui.find.scanning);
    }

    #[test]
    fn running_an_unavailable_command_refuses_it_and_changes_nothing() {
        let mut state = state_with_a_document();
        let before = state.tabs.len();

        // Delete pages needs a selection; with none the registry refuses it
        // before the command body runs.
        let outcome = state.run(CommandId::DeletePages, None);
        assert!(matches!(outcome, CommandOutcome::Unavailable(_)));
        assert_eq!(state.tabs.len(), before);
        assert!(!state.tabs.active_tab().unwrap().dirty());
    }

    #[test]
    fn undo_steps_back_one_edit_in_the_active_tab() {
        let mut state = state_with_a_document();
        let uid = state.tabs.active_tab().unwrap().model().pages[0].uid;
        state
            .tabs
            .active_tab_mut()
            .unwrap()
            .session_mut()
            .commit_infallible("rotate", |current| {
                ops::rotate(current, &[uid], Rotation::R90)
            })
            .expect("commit");
        assert!(state.tabs.active_tab().unwrap().dirty());

        assert_eq!(state.run(CommandId::Undo, None), CommandOutcome::Ran);
        assert_eq!(
            state.tabs.active_tab().unwrap().model().pages[0].rotation,
            Rotation::R0
        );
        assert!(!state.tabs.active_tab().unwrap().dirty());
    }

    #[test]
    fn closing_the_last_tab_through_the_registry_returns_to_home() {
        let mut state = state_with_a_document();
        assert_eq!(state.run(CommandId::CloseTab, None), CommandOutcome::Ran);
        assert!(state.tabs.is_empty());
        assert_eq!(state.screen(), Screen::Home);
    }

    #[test]
    fn quit_is_an_outcome_rather_than_a_side_effect() {
        // `AppState` does not own a window, so the only thing it can do about Quit
        // is say so. `app.rs` is what turns this into a viewport command.
        let mut state = AppState::new(Settings::default());
        assert_eq!(state.run(CommandId::Quit, None), CommandOutcome::Quit);
    }

    #[test]
    fn every_enabled_command_has_a_handler() {
        for command in commands::all() {
            let mut state = state_with_a_document();
            if !command
                .availability(&state.command_context())
                .is_enabled()
            {
                continue;
            }
            assert_ne!(
                state.run(command.id, None),
                CommandOutcome::NothingToDo,
                "{:?} is enabled but has no handler",
                command.id
            );
        }
    }

    #[test]
    fn selection_is_per_tab_and_reported_to_the_registry() {
        let mut state = state_with_a_document();
        let uid = state.tabs.active_tab().unwrap().model().pages[0].uid;
        assert!(!state.command_context().has_page_selection);
        state.tabs.active_tab_mut().unwrap().select_only(uid);
        assert!(state.command_context().has_page_selection);

        let other = state.tabs.open(model("b.pdf", 2));
        assert!(
            !state.tabs.get(other).unwrap().has_selection(),
            "a selection belongs to the document it was made in"
        );
        let first_tab = state.tabs.iter().next().unwrap().id();
        state.tabs.activate(first_tab);
        assert!(state.command_context().has_page_selection);
    }

    #[test]
    fn page_commands_run_on_a_selected_page() {
        for id in [
            CommandId::RotatePageClockwise,
            CommandId::RotatePageCounterClockwise,
            CommandId::DuplicatePages,
            CommandId::MovePagesLeft,
            CommandId::MovePagesRight,
            CommandId::ReversePages,
            CommandId::DeletePages,
            CommandId::ExtractPages,
        ] {
            let mut state = state_with_a_document();
            let uid = state.tabs.active_tab().unwrap().model().pages[1].uid;
            state.tabs.active_tab_mut().unwrap().select_only(uid);
            assert_eq!(
                state.run(id, None),
                CommandOutcome::Ran,
                "{id:?} had a selection and still did nothing"
            );
        }
    }

    #[test]
    fn escape_dismisses_the_palette_before_the_modal() {
        let mut state = state_with_a_document();
        let invoker = egui::Id::new("toolbar");
        state.run(CommandId::Shortcuts, Some(invoker));
        state.run(CommandId::Palette, Some(invoker));

        // Palette first, and it returns the control that opened it.
        assert_eq!(
            state.escape(),
            EscapeOutcome::Consumed(Some(invoker)),
            "the palette is the top layer"
        );
        assert!(state.ui.modal.is_some(), "the modal is still up");
        assert_eq!(state.escape(), EscapeOutcome::Consumed(Some(invoker)));
        assert!(state.ui.modal.is_none());
        assert_eq!(state.escape(), EscapeOutcome::Nothing);
    }

    #[test]
    fn escape_leaves_pages_mode_last_and_clears_the_page_selection() {
        let mut state = state_with_a_document();
        let uid = state.tabs.active_tab().unwrap().model().pages[0].uid;
        state.tabs.active_tab_mut().unwrap().select_only(uid);
        state.ui.mode = Mode::Organize;

        assert_eq!(state.escape(), EscapeOutcome::Consumed(None));
        assert_eq!(state.ui.mode, Mode::Pages);
        assert!(!state.command_context().has_page_selection);
    }

    #[test]
    fn a_keystroke_for_a_disabled_command_reports_its_reason() {
        let state = AppState::new(Settings::default());
        let availability = commands::spec(CommandId::ZoomIn).availability(&state.command_context());
        assert_eq!(
            availability.reason(),
            Some("Open a document first."),
            "with no document the reason is the one the user can act on"
        );
    }

    #[test]
    fn a_copy_name_keeps_the_extension_and_the_original() {
        let origin = PathBuf::from("C:\\Work\\report.pdf");
        assert_eq!(
            copy_destination(&origin),
            PathBuf::from("C:\\Work\\report_copy.pdf")
        );
    }

    #[test]
    fn save_without_an_origin_opens_as_a_copy() {
        let mut state = state_with_a_document();
        assert_eq!(state.run(CommandId::Save, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::Save));
        assert!(
            state.ui.save_copy,
            "there is no file this tab could write back to"
        );
        assert_eq!(state.ui.save_policy, CollisionPolicy::KeepBoth);
    }

    #[test]
    fn a_successful_write_back_adopts_the_written_path_and_goes_clean() {
        let mut state = state_with_a_document();
        state
            .tabs
            .active_tab_mut()
            .unwrap()
            .set_origin(PathBuf::from("a.pdf"));
        assert_eq!(state.run(CommandId::Save, None), CommandOutcome::Ran);
        assert!(!state.ui.save_copy);
        assert_eq!(state.ui.save_path, "a.pdf");

        let uid = state.tabs.active_tab().unwrap().model().pages[0].uid;
        state
            .tabs
            .active_tab_mut()
            .unwrap()
            .session_mut()
            .commit_infallible("rotate", |current| {
                ops::rotate(current, &[uid], Rotation::R90)
            })
            .expect("commit");

        state
            .queue_save(
                Path::new("b.pdf"),
                CollisionPolicy::Replace,
                false,
            )
            .expect("queue");
        let job = state.job.as_ref().unwrap().id;
        state.apply_event(Event::JobDone {
            job,
            ok: true,
            code: None,
            message: None,
            payload: Some(libellus_core::JobPayload {
                path: Some(PathBuf::from("b.pdf")),
                bytes: None,
                pages: None,
            }),
        });

        let tab = state.tabs.active_tab().unwrap();
        assert_eq!(tab.origin(), Some(Path::new("b.pdf")));
        assert!(!tab.dirty());
        assert!(state.job.is_none());
        assert_eq!(
            state.prefs.last_save_dir, None,
            "a bare filename has no folder to remember"
        );
    }

    #[test]
    fn a_job_deletes_the_scratch_png_it_read_even_when_it_fails() {
        // The captured file is seeded here rather than made through an OS
        // utility: the rule under test is ownership at JobDone, not capture.
        let mut state = AppState::new(Settings::default());
        let scratch = libellus_core::scratch_png("libellus-test");
        fs::write(&scratch, b"a scratch png").expect("write");
        let job = libellus_core::JobId::next();
        state.job = Some(RunningJob {
            id: job,
            cancel: CancelToken::new(),
            tab: None,
            write_back: false,
        });
        state.scratch_pngs.insert(job, scratch.clone());
        assert!(scratch.exists());

        state.apply_event(Event::JobDone {
            job,
            ok: false,
            code: Some(ErrorCode::Io),
            message: Some("The destination was locked.".to_string()),
            payload: None,
        });
        assert!(!scratch.exists(), "a failed job must not leak a page image");
        assert!(state.scratch_pngs.is_empty());
        assert!(state.job.is_none());
    }

    #[test]
    fn one_dpi_rule_serves_every_pixel_input() {
        assert_eq!(AppState::parse_dpi(" 150 "), Ok(150));
        assert!(AppState::parse_dpi("not a number").is_err());
        let below = (libellus_core::limits::EXPORT_DPI_MIN - 1).to_string();
        assert!(AppState::parse_dpi(&below).is_err());
    }

    #[test]
    fn a_structural_page_edit_drops_staged_crops() {
        let mut state = state_with_a_document();
        state.stage_crop(&[1], CropRequest::WholePage);
        let uid = state.tabs.active_tab().unwrap().model().pages[1].uid;
        state.tabs.active_tab_mut().unwrap().select_only(uid);

        assert_eq!(state.run(CommandId::DeletePages, None), CommandOutcome::Ran);
        assert_eq!(state.staged_crop_count(), 0);
        assert_eq!(
            state.ui.notice.as_deref(),
            Some("Staged crops were cleared because the page order changed.")
        );
    }

    #[test]
    fn a_failed_save_keeps_the_staged_crop_for_the_next_attempt() {
        let mut state = state_with_a_document();
        state.stage_crop(&[0], CropRequest::WholePage);
        state
            .queue_save(Path::new("out.pdf"), CollisionPolicy::Replace, true)
            .expect("queue");
        let job = state.job.as_ref().unwrap().id;

        state.apply_event(Event::JobDone {
            job,
            ok: false,
            code: Some(ErrorCode::Io),
            message: Some("The destination was locked.".to_string()),
            payload: None,
        });

        assert_eq!(state.staged_crop_count(), 1);
        assert!(state.job.is_none());
        assert_eq!(state.ui.notice.as_deref(), Some("The destination was locked."));
    }

    fn stage_one_mark(state: &mut AppState) -> String {
        state.ui.annotate_pages = "1".to_string();
        state.ui.annotate_centre = false;
        state.ui.annotate_rect = [
            "10".to_string(),
            "10".to_string(),
            "30".to_string(),
            "30".to_string(),
        ];
        assert_eq!(state.stage_annotation().expect("stage"), 1);
        state.active_tab().unwrap().comments()[0].nm.clone()
    }

    #[test]
    fn a_staged_mark_reaches_the_single_write_path() {
        let mut state = state_with_a_document();
        let nm = stage_one_mark(&mut state);

        let tab = state.active_tab().unwrap();
        assert!(tab.dirty());
        assert_eq!(tab.annotations().len(), 1);
        assert_eq!(tab.comments().len(), 1);
        assert_eq!(tab.model().annots.values().flatten().count(), 1);

        state
            .queue_save(Path::new("out.pdf"), CollisionPolicy::Replace, true)
            .expect("queue");
        let commands = state.take_commands();
        let Command::Run {
            job: JobKind::SaveWith { materialisation, .. },
            ..
        } = &commands[0]
        else {
            panic!("the save did not carry a materialisation");
        };
        assert_eq!(materialisation.annotations.len(), 1);
        assert!(materialisation.removed_annots.is_empty());
        assert_eq!(
            materialisation.annotations.iter().next().unwrap().id.nm(),
            nm
        );
    }

    #[test]
    fn deleting_a_mark_asks_the_writer_to_remove_it_from_the_source() {
        let mut state = state_with_a_document();
        let nm = stage_one_mark(&mut state);
        let serial = annot::parse_nm(&nm).unwrap();

        state.delete_annotation(&nm).expect("delete");
        assert_eq!(
            state
                .active_tab()
                .unwrap()
                .model()
                .annots
                .values()
                .flatten()
                .count(),
            0
        );
        assert!(state.annotation_pending_removal(&nm));

        state
            .queue_save(Path::new("out.pdf"), CollisionPolicy::Replace, true)
            .expect("queue");
        let commands = state.take_commands();
        let Command::Run {
            job: JobKind::SaveWith { materialisation, .. },
            ..
        } = &commands[0]
        else {
            panic!("the save did not carry a materialisation");
        };
        assert!(materialisation
            .removed_annots
            .contains(&AnnotationId(serial)));
    }

    #[test]
    fn resolving_a_comment_updates_the_mark_and_its_row() {
        let mut state = state_with_a_document();
        let nm = stage_one_mark(&mut state);

        assert!(state.toggle_comment_resolved(&nm));
        let tab = state.active_tab().unwrap();
        let serial = annot::parse_nm(&nm).unwrap();
        assert!(tab.annotations().get(AnnotationId(serial)).unwrap().resolved);
        assert!(tab.comments()[0].resolved);
    }

    #[test]
    fn editing_a_comment_updates_the_mark_and_the_panel_row() {
        let mut state = state_with_a_document();
        let nm = stage_one_mark(&mut state);
        state
            .edit_annotation_text(&nm, "Editor".to_string(), "Corrected text".to_string())
            .expect("edit");

        let tab = state.active_tab().unwrap();
        let serial = annot::parse_nm(&nm).unwrap();
        let mark = tab.annotations().get(AnnotationId(serial)).unwrap();
        assert_eq!(mark.author, "Editor");
        assert_eq!(mark.contents, "Corrected text");
        assert_eq!(tab.comments()[0].author, "Editor");
        assert_eq!(tab.comments()[0].body, "Corrected text");
    }

    #[test]
    fn a_drag_mark_uses_the_page_transform_for_its_rectangle() {
        use libellus_core::annot::AnnotKind;
        use libellus_core::geom::Rotation;

        let mut state = state_with_a_document();
        state.ui.annotate_kind = MarkKind::Highlight;
        state.ui.annotate_centre = false;
        let transform = PageTransform::new(Rotation::R90, 200.0, 100.0);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 200.0));
        let uid = state.active_tab().unwrap().model().pages[0].uid;

        state.capture_mark_point(uid, area, transform, egui::pos2(0.0, 0.0));
        state.capture_mark_point(uid, area, transform, egui::pos2(100.0, 200.0));
        state.finish_mark_capture(transform).expect("capture");

        let tab = state.active_tab().unwrap();
        let mark = tab.annotations().iter().next().expect("mark");
        assert!(matches!(mark.kind, AnnotKind::Highlight { .. }));
        assert_eq!(mark.rect, transform.rect_to_pdf(0.0, 0.0, 100.0, 200.0));
        assert_eq!(tab.model().annots.values().flatten().count(), 1);
    }

    #[test]
    fn an_ink_drag_keeps_the_points_in_the_written_stroke() {
        use libellus_core::annot::AnnotKind;
        use libellus_core::geom::Rotation;

        let mut state = state_with_a_document();
        state.ui.annotate_kind = MarkKind::Ink;
        let transform = PageTransform::new(Rotation::R0, 200.0, 100.0);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 100.0));
        let uid = state.active_tab().unwrap().model().pages[0].uid;

        state.capture_mark_point(uid, area, transform, egui::pos2(10.0, 10.0));
        state.capture_mark_point(uid, area, transform, egui::pos2(30.0, 40.0));
        state.finish_mark_capture(transform).expect("ink");

        let mark = state.active_tab().unwrap().annotations().iter().next().unwrap();
        let AnnotKind::Ink { strokes } = &mark.kind else {
            panic!("an ink drag wrote a different subtype");
        };
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].points.len(), 2);
        let expected_first = transform.to_pdf(10.0, 10.0);
        let expected_second = transform.to_pdf(30.0, 40.0);
        assert!((strokes[0].points[0].x - expected_first.x).abs() < 1e-3);
        assert!((strokes[0].points[0].y - expected_first.y).abs() < 1e-3);
        assert!((strokes[0].points[1].x - expected_second.x).abs() < 1e-3);
        assert!((strokes[0].points[1].y - expected_second.y).abs() < 1e-3);
    }

    #[test]
    fn a_staged_overlay_is_one_undo_step_and_undo_hides_it() {
        let mut state = state_with_a_document();
        state.ui.overlay.kind = OverlayKind::Text;
        state.ui.overlay.text = "DRAFT".to_string();

        assert_eq!(state.stage_overlay().expect("stage"), 1);
        assert_eq!(state.active_tab().unwrap().staged_mark_count(), 1);
        assert!(state.active_tab().unwrap().dirty());

        assert_eq!(state.run(CommandId::Undo, None), CommandOutcome::Ran);
        assert_eq!(state.active_tab().unwrap().staged_mark_count(), 0);

        assert_eq!(state.run(CommandId::Redo, None), CommandOutcome::Ran);
        assert_eq!(state.active_tab().unwrap().staged_mark_count(), 1);
    }

    #[test]
    fn a_bates_submission_advances_the_one_shared_counter() {
        use libellus_core::overlay::OverlayContent;

        let mut state = state_with_a_document();
        state.ui.overlay.kind = OverlayKind::Bates;
        state.ui.overlay.pages = "1-3".to_string();
        state.ui.overlay.bates_width = "4".to_string();
        state.ui.overlay.bates_start = "7".to_string();

        assert_eq!(state.stage_overlay().expect("stage"), 1);
        assert_eq!(state.ui.overlay.bates_start, "10");
        let staged = state.active_tab().unwrap().staged_marks();
        let OverlayContent::Number(number) = &staged.overlays[0].content else {
            panic!("a Bates batch wrote a different overlay kind");
        };
        assert_eq!(number.start_at, 7);
        assert_eq!(number.format, "{page:4}");
    }

    #[test]
    fn a_save_carries_the_staged_baked_marks_through_the_single_write_path() {
        let mut state = state_with_a_document();
        state.ui.overlay.kind = OverlayKind::Text;
        state.ui.overlay.text = "CONFIDENTIAL".to_string();
        state.stage_overlay().expect("stage");

        state
            .queue_save(Path::new("out.pdf"), CollisionPolicy::Replace, true)
            .expect("queue");
        let commands = state.take_commands();
        let Command::Run {
            job: JobKind::SaveWith { materialisation, .. },
            ..
        } = &commands[0]
        else {
            panic!("the save did not carry a materialisation");
        };
        assert_eq!(materialisation.overlays.len(), 1);
        assert!(!materialisation.date.is_empty());
    }

    #[test]
    fn a_split_job_carries_one_segment_per_range() {
        let mut state = state_with_a_document();
        state.ui.tools.split_ranges = "1-2,3".to_string();
        state.ui.tools.split_dir = "split-out".to_string();
        state.queue_split().expect("queue split");

        let commands = state.take_commands();
        let Command::Run {
            job: JobKind::SplitToDir { segments, .. },
            ..
        } = &commands[0]
        else {
            panic!("the split did not become a split job");
        };
        assert_eq!(segments.len(), 2);
        assert_eq!((segments[0].first, segments[0].last), (1, 2));
        assert_eq!((segments[1].first, segments[1].last), (3, 3));
        assert!(segments[0].filename.ends_with(".pdf"));
    }

    #[test]
    fn a_compression_tool_writes_through_the_shared_save_job() {
        let mut state = state_with_a_document();
        state.ui.tools.compress_preset = "archive".to_string();
        state.ui.tools.compress_output = "archive.pdf".to_string();
        state.queue_compress().expect("queue compress");

        let commands = state.take_commands();
        let Command::Run {
            job: JobKind::SaveWith { materialisation, .. },
            ..
        } = &commands[0]
        else {
            panic!("compression used a second write path");
        };
        assert_eq!(
            materialisation.compress.as_ref().map(|spec| spec.preset),
            Some(libellus_core::compress::CompressPreset::Archive)
        );
    }

    #[test]
    fn a_metadata_job_leaves_untouched_fields_absent_from_the_draft() {
        let mut state = state_with_a_document();
        state.ui.tools.metadata_original = [
            "Old title".to_string(),
            "Old author".to_string(),
            String::new(),
            String::new(),
            String::new(),
        ];
        state.ui.tools.metadata_value = [
            "New title".to_string(),
            "Old author".to_string(),
            String::new(),
            String::new(),
            String::new(),
        ];
        state.ui.tools.metadata_output = "metadata.pdf".to_string();
        state.queue_metadata().expect("queue metadata");

        assert_eq!(
            state.active_tab().unwrap().model().metadata.title.as_deref(),
            Some("New title")
        );
        assert_eq!(
            state.active_tab().unwrap().model().metadata.author,
            None,
            "a field the user did not edit must not be written"
        );

        let commands = state.take_commands();
        assert!(matches!(
            &commands[0],
            Command::Run {
                job: JobKind::SaveWith { .. },
                ..
            }
        ));
    }

    #[test]
    fn an_unchanged_metadata_form_queues_nothing() {
        let mut state = state_with_a_document();
        state.ui.tools.metadata_original = [
            "Same".to_string(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ];
        state.ui.tools.metadata_value = state.ui.tools.metadata_original.clone();
        state.ui.tools.metadata_output = "metadata.pdf".to_string();
        assert_eq!(
            state.queue_metadata().err().as_deref(),
            Some("Change at least one metadata field before queuing the edit.")
        );
        assert!(!state.active_tab().unwrap().dirty());
        assert!(state.take_commands().is_empty());
    }

    #[test]
    fn a_sanitise_job_carries_the_selected_hazards() {
        let mut state = state_with_a_document();
        state.ui.tools.sanitise_metadata = false;
        state.ui.tools.sanitise_output = "clean.pdf".to_string();
        state.queue_sanitise().expect("queue sanitise");

        let commands = state.take_commands();
        let Command::Run {
            job: JobKind::SaveWith { materialisation, .. },
            ..
        } = &commands[0]
        else {
            panic!("sanitising used a second write path");
        };
        let spec = materialisation.sanitise.expect("sanitise spec");
        assert!(!spec.metadata);
        assert!(spec.scripts);
        assert!(spec.hidden_layers);
        assert!(spec.embedded_files);
    }

    #[test]
    fn each_tool_command_opens_its_own_form() {
        for (id, kind) in [
            (CommandId::Merge, ToolKind::Merge),
            (CommandId::Split, ToolKind::Split),
            (CommandId::Compress, ToolKind::Compress),
            (CommandId::Metadata, ToolKind::Metadata),
            (CommandId::Sanitise, ToolKind::Sanitise),
        ] {
            let mut state = state_with_a_document();
            assert_eq!(state.run(id, None), CommandOutcome::Ran, "{id:?}");
            assert_eq!(state.ui.modal, Some(Modal::Tools), "{id:?}");
            assert_eq!(state.ui.tools.kind, kind, "{id:?}");
        }
    }

    #[test]
    fn import_and_export_commands_open_their_dialogs() {
        let mut state = state_with_a_document();
        assert_eq!(state.run(CommandId::ImportImage, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::Import));

        assert_eq!(state.run(CommandId::ExportText, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::Export));
        assert_eq!(state.ui.export.format, "txt");

        assert_eq!(state.run(CommandId::ExportImage, None), CommandOutcome::Ran);
        assert_eq!(state.ui.export.format, "png");
    }

    #[test]
    fn a_text_export_queues_one_render_command_with_the_chosen_pages() {
        let mut state = state_with_a_document();
        state.ui.export.format = "txt".to_string();
        state.ui.export.pages = "2".to_string();
        state.ui.export.output = "out.txt".to_string();
        state.queue_export().expect("queue export");

        let commands = state.take_commands();
        let Command::Export { spec, .. } = &commands[0] else {
            panic!("the export did not go to the render worker");
        };
        assert_eq!(spec.format, ExportFormat::Txt);
        assert_eq!(spec.pages.len(), 1);
        assert_eq!(spec.pages[0].index, 1);
        assert_eq!(spec.destination, PathBuf::from("out.txt"));
    }

    #[test]
    fn a_prepared_export_is_forwarded_to_the_job_writer() {
        let mut state = state_with_a_document();
        state.ui.export.format = "tiff".to_string();
        state.ui.export.output = "out.tiff".to_string();
        state.queue_export().expect("queue export");
        let commands = state.take_commands();
        let Command::Export { id, .. } = &commands[0] else {
            panic!("the export did not go to the render worker");
        };
        let id = *id;

        let files = std::sync::Arc::new(vec![libellus_core::export::job::ExportFile {
            path: PathBuf::from("out.tiff"),
            bytes: vec![1, 2, 3],
            policy: CollisionPolicy::KeepBoth,
        }]);
        state.apply_event(Event::ExportPrepared {
            job: id,
            files,
            pages: 1,
            note: None,
        });

        let commands = state.take_commands();
        let Command::Run {
            id: write_id,
            job: JobKind::WriteExport { files, .. },
            ..
        } = &commands[0]
        else {
            panic!("the prepared bytes were not sent to the job worker");
        };
        assert_eq!(*write_id, id);
        assert_eq!(files.len(), 1);
    }

    fn an_unchanged_page() -> libellus_core::ComparePage {
        libellus_core::ComparePage {
            page: 1,
            changed: false,
            text_changed: false,
            removed: Vec::new(),
            added: Vec::new(),
            pixel_ratio: Some(0.0),
            pixel_differing: 0,
            pixel_total: 100,
            size_mismatch: false,
        }
    }

    #[test]
    fn compare_opens_from_a_window_with_no_document() {
        let mut state = AppState::new(Settings::default());
        assert_eq!(state.run(CommandId::Compare, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::Compare));
    }

    #[test]
    fn a_no_change_report_says_what_to_check() {
        let report = libellus_core::CompareReport {
            first_count: 1,
            second_count: 1,
            pages: vec![an_unchanged_page()],
            limitation: libellus_core::COMPARE_LIMITATION,
        };
        let text = render_compare_report(&report);
        assert!(text.contains("Changed pages: 0 of 1"));
        assert!(text.contains("check that both paths name the files you meant"));
    }

    #[test]
    fn a_compare_report_fills_the_dialog_without_taking_the_job_slot() {
        let mut state = state_with_a_document();
        let id = libellus_core::JobId::next();
        state.compare_job = Some(id);
        state.job = Some(RunningJob {
            id,
            cancel: CancelToken::new(),
            tab: None,
            write_back: false,
        });
        let mut changed = an_unchanged_page();
        changed.page = 2;
        changed.changed = true;
        changed.text_changed = true;
        changed.removed = vec!["old line".to_string()];
        changed.added = vec!["new line".to_string()];
        changed.pixel_ratio = Some(0.25);
        changed.pixel_differing = 25;
        let report = libellus_core::CompareReport {
            first_count: 2,
            second_count: 2,
            pages: vec![an_unchanged_page(), changed],
            limitation: libellus_core::COMPARE_LIMITATION,
        };

        state.apply_event(Event::ComparePrepared {
            job: id,
            report: std::sync::Arc::new(report),
        });

        let text = &state.ui.compare.report;
        assert!(text.contains("First: 2 pages"));
        assert!(text.contains("Changed pages: 1 of 2"));
        assert!(text.contains("removed: old line"));
        assert!(text.contains("added: new line"));
        assert!(text.contains("25.00%"));
        assert!(state.job.is_some(), "JobDone still owns the terminal event");
    }

    #[test]
    fn a_failed_compare_puts_the_reason_in_its_dialog() {
        let mut state = state_with_a_document();
        let id = libellus_core::JobId::next();
        state.compare_job = Some(id);
        state.job = Some(RunningJob {
            id,
            cancel: CancelToken::new(),
            tab: None,
            write_back: false,
        });

        state.apply_event(Event::JobDone {
            job: id,
            ok: false,
            code: None,
            message: Some("One of the files is not a readable PDF.".to_string()),
            payload: None,
        });

        assert_eq!(
            state.ui.compare.notice.as_deref(),
            Some("One of the files is not a readable PDF.")
        );
        assert!(state.job.is_none());
        assert_eq!(state.compare_job, None);
    }

    #[test]
    fn tools_page_is_one_based_and_rects_are_normalised_by_refusal() {
        assert_eq!(tools_page("Page", "3").expect("page"), 3);
        assert!(tools_page("Page", "0").is_err());
        assert!(tools_page("Page", "x").is_err());

        let good = ["1".to_string(), "2".to_string(), "30".to_string(), "40".to_string()];
        let rect = tools_rect(&good).expect("rectangle");
        assert_eq!((rect.llx, rect.lly, rect.urx, rect.ury), (1.0, 2.0, 30.0, 40.0));
        let inverted = ["30".to_string(), "2".to_string(), "1".to_string(), "40".to_string()];
        assert!(tools_rect(&inverted).is_err());
    }

    #[test]
    fn document_tool_stages_reach_the_single_write_materialisation() {
        let mut state = state_with_a_document();
        state.ui.document_tools.layer_name = "Watermark".to_string();
        state.stage_layer(false).expect("layer");
        state.ui.document_tools.bookmark_title = "Start".to_string();
        state.ui.document_tools.bookmark_page = "2".to_string();
        state.stage_bookmark_add().expect("bookmark");
        state.ui.document_tools.link_target_kind = "uri".to_string();
        state.ui.document_tools.link_target = "https://example.test".to_string();
        state.stage_link().expect("link");
        state.ui.document_tools.field_name = "Name".to_string();
        state.ui.document_tools.field_value = "Ada".to_string();
        state.stage_field_fill().expect("field fill");
        state.stage_redaction().expect("redaction");

        assert_eq!(state.staged_document_edit_count(), 5);
        let tab = state.tabs.active_tab().expect("tab");
        let materialisation = AppState::tab_materialisation(
            tab,
            &state.pending_crops,
            &state.pending_edits,
        );
        assert_eq!(materialisation.layers.changes.len(), 1);
        assert!(!materialisation.layers.changes[0].visible);
        assert_eq!(materialisation.bookmark_edits.len(), 1);
        assert_eq!(materialisation.links.len(), 1);
        assert_eq!(materialisation.form_fills.len(), 1);
        assert_eq!(materialisation.redactions.len(), 1);
    }

    #[test]
    fn staging_a_radio_button_and_a_push_button_carries_their_own_fields() {
        let mut state = state_with_a_document();
        state.ui.document_tools.field_kind = "radio".to_string();
        state.ui.document_tools.field_name = "plan".to_string();
        state.ui.document_tools.field_value = "Monthly".to_string();
        state.stage_field_add().expect("first radio");
        state.ui.document_tools.field_value = "Yearly".to_string();
        state.stage_field_add().expect("second radio");

        state.ui.document_tools.field_value.clear();
        let refused = state
            .stage_field_add()
            .expect_err("a radio button without an option");
        assert!(refused.contains("radio"), "{refused}");

        state.ui.document_tools.field_kind = "pushbutton".to_string();
        state.ui.document_tools.field_name = "send".to_string();
        state.ui.document_tools.field_value = "Send".to_string();
        state.ui.document_tools.field_submit_url = "https://example.test/form".to_string();
        state.stage_field_add().expect("push button");

        state.ui.document_tools.field_submit_url.clear();
        let refused = state
            .stage_field_add()
            .expect_err("a push button without a URL");
        assert!(refused.contains("submit URL"), "{refused}");

        let adds = &state.pending_edits.field_adds;
        assert_eq!(adds.len(), 3);
        assert_eq!(adds[0].kind, libellus_core::FieldKind::Radio);
        assert_eq!(adds[0].name, "plan");
        assert_eq!(adds[0].value.as_deref(), Some("Monthly"));
        assert_eq!(adds[1].value.as_deref(), Some("Yearly"));
        assert_eq!(adds[2].kind, libellus_core::FieldKind::PushButton);
        assert_eq!(adds[2].value.as_deref(), Some("Send"));
        assert_eq!(
            adds[2].submit_url.as_deref(),
            Some("https://example.test/form")
        );
    }

    #[test]
    fn staging_a_store_signature_needs_a_chosen_certificate_and_ignores_the_file_path() {
        let mut state = state_with_a_document();
        state.ui.document_tools.sign_source = "store".to_string();
        state.ui.document_tools.sign_field = "Signature1".to_string();
        let refused = state.stage_signature().expect_err("no certificate chosen");
        assert!(refused.contains("certificate store"), "{refused}");
        assert!(state.pending_edits.signatures.is_empty());

        state.ui.document_tools.sign_cert = "does-not-exist.p12".to_string();
        let refused = state.stage_signature().expect_err("still no certificate chosen");
        assert!(refused.contains("certificate store"), "{refused}");

        state.ui.document_tools.sign_store_thumbprint =
            "0000000000000000000000000000000000000000".to_string();
        let refused = state.stage_signature().expect_err("unknown thumbprint");
        assert!(refused.contains("could not be used"), "{refused}");
        assert!(state.pending_edits.signatures.is_empty());
    }

    fn office_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "libellus-app-office-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn an_office_import_refuses_an_unsupported_format_with_its_own_sentence() {
        let dir = office_temp_dir("legacy");
        let input = dir.join("report.doc");
        fs::write(&input, b"legacy").expect("temp input");
        let mut state = AppState::new(Settings::default());
        state.ui.office.input = input.to_string_lossy().into_owned();
        state.ui.office.output = dir.join("report.pdf").to_string_lossy().into_owned();

        let refused = state.queue_office_import().expect_err("refused");
        assert!(refused.contains("Word 97-2003 document"), "{refused}");
        assert!(refused.contains("save it as .docx"), "{refused}");
        assert!(state.job.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_office_import_without_a_converter_names_the_format_and_the_setting() {
        let dir = office_temp_dir("converter");
        let input = dir.join("report.docx");
        fs::write(&input, b"docx").expect("temp input");
        let mut state = AppState::new(Settings::default());
        state.ui.office.input = input.to_string_lossy().into_owned();
        state.ui.office.output = dir.join("report.pdf").to_string_lossy().into_owned();

        let refused = state.queue_office_import().expect_err("no converter");
        assert!(refused.starts_with("Word document (.docx):"), "{refused}");
        assert!(refused.contains("import.converter"), "{refused}");
        assert!(state.job.is_none());

        state.ui.office.converter = dir.join("missing.exe").to_string_lossy().into_owned();
        let refused = state.queue_office_import().expect_err("missing converter");
        assert!(refused.starts_with("Word document (.docx):"), "{refused}");
        assert!(refused.contains("was not found"), "{refused}");
        assert!(state.job.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_valid_office_import_queues_the_converter_job_and_remembers_it() {
        let dir = office_temp_dir("queue");
        let input = dir.join("sheet.xlsx");
        fs::write(&input, b"xlsx").expect("temp input");
        let converter = dir.join("converter.exe");
        fs::write(&converter, b"binary").expect("temp converter");
        let output = dir.join("sheet.pdf");
        let mut state = AppState::new(Settings::default());
        state.ui.office.input = input.to_string_lossy().into_owned();
        state.ui.office.converter = converter.to_string_lossy().into_owned();
        state.ui.office.output = output.to_string_lossy().into_owned();

        state.queue_office_import().expect("queued");
        assert_eq!(
            state.prefs.import_converter.as_deref(),
            Some(converter.as_path())
        );
        let job = state.job.as_ref().expect("a job").id;
        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                id,
                job:
                    JobKind::OfficeToPdf {
                        input: queued_input,
                        format,
                        converter: queued_converter,
                        output: queued_output,
                        policy,
                        ..
                    },
                ..
            }] => {
                assert_eq!(*id, job);
                assert_eq!(queued_input, &input);
                assert_eq!(*format, libellus_core::OfficeFormat::Xlsx);
                assert_eq!(queued_converter, &converter);
                assert_eq!(queued_output, &output);
                assert_eq!(*policy, CollisionPolicy::KeepBoth);
            }
            other => panic!("expected one OfficeToPdf command, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_format_specific_route_refuses_another_supported_format() {
        let dir = office_temp_dir("route");
        let input = dir.join("sheet.xlsx");
        fs::write(&input, b"xlsx").expect("temp input");
        let mut state = AppState::new(Settings::default());
        state.open_office(None, Some(libellus_core::OfficeFormat::Docx));
        assert_eq!(state.ui.modal, Some(Modal::Office));
        state.ui.office.input = input.to_string_lossy().into_owned();
        let refused = state.queue_office_import().expect_err("wrong route");
        assert!(refused.contains("Excel workbook (.xlsx)"), "{refused}");
        assert!(refused.contains("Word document (.docx)"), "{refused}");
        assert!(state.job.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_office_output_suggestion_follows_the_input_until_edited() {
        assert_eq!(
            AppState::suggest_office_output("C:////Docs////report.docx"),
            "C:////Docs////report.pdf"
        );
        assert_eq!(AppState::suggest_office_output("  "), "");

        let mut state = AppState::new(Settings::default());
        state.prefs.import_converter = Some(PathBuf::from("C:////Tools////office2pdf.exe"));
        state.ui.office.input = "C:////Docs////report.docx".to_string();
        state.open_office(None, None);
        assert_eq!(state.ui.office.output, "C:////Docs////report.pdf");
        assert_eq!(state.ui.office.converter, "C:////Tools////office2pdf.exe");
    }

    #[test]
    fn a_finished_job_is_recorded_in_the_notification_centre() {
        let mut state = state_with_a_document();
        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue");
        let job = state.job.as_ref().expect("job").id;
        state.apply_event(Event::JobDone {
            job,
            ok: true,
            code: None,
            message: Some("Saved C:////out////saved.pdf.".to_string()),
            payload: Some(libellus_core::JobPayload {
                path: Some(PathBuf::from("saved.pdf")),
                bytes: None,
                pages: None,
            }),
        });

        let entries = state.ui.notifications.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].kind, NoticeKind::Success);
        assert_eq!(entries[0].message, "Saved C:////out////saved.pdf.");
        assert_eq!(state.ui.notice.as_deref(), Some(entries[0].message.as_str()));
        assert_eq!(state.ui.notifications.unread(), 1);
    }

    #[test]
    fn a_failed_job_is_recorded_as_an_error() {
        let mut state = state_with_a_document();
        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue");
        let job = state.job.as_ref().expect("job").id;
        state.apply_event(Event::JobDone {
            job,
            ok: false,
            code: Some(ErrorCode::Io),
            message: Some("The destination was locked.".to_string()),
            payload: None,
        });

        let entries = state.ui.notifications.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].kind, NoticeKind::Error);
        assert_eq!(entries[0].message, "The destination was locked.");
        assert_eq!(state.ui.notice.as_deref(), Some("The destination was locked."));
    }

    #[test]
    fn a_refused_command_is_recorded_as_info() {
        let mut state = AppState::new(Settings::default());
        let outcome = state.run(CommandId::Save, None);
        assert!(matches!(outcome, CommandOutcome::Unavailable(_)));

        let entries = state.ui.notifications.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].kind, NoticeKind::Info);
        assert!(!entries[0].message.is_empty());
        assert_eq!(state.ui.notice.as_deref(), Some(entries[0].message.as_str()));
    }

    #[test]
    fn opening_the_notification_centre_marks_every_entry_read() {
        let mut state = AppState::new(Settings::default());
        state.notify(NoticeKind::Info, "First");
        state.notify(NoticeKind::Error, "Second");
        assert_eq!(state.ui.notifications.unread(), 2);

        state.open_notifications(None);
        assert_eq!(state.ui.modal, Some(Modal::Notifications));
        assert_eq!(state.ui.notifications.unread(), 0);
        assert_eq!(state.ui.notifications.entries().len(), 2);
        assert!(state.ui.notifications.entries().iter().all(|entry| entry.read));
    }

    #[test]
    fn the_notifications_command_opens_the_centre() {
        let mut state = AppState::new(Settings::default());
        assert_eq!(state.run(CommandId::Notifications, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::Notifications));
    }

    #[test]
    fn the_local_profile_name_seeds_blank_author_fields() {
        let mut prefs = Settings::default();
        prefs.profile_name = "Rizky".to_string();
        let mut state = AppState::new(prefs);
        assert_eq!(state.ui.comment_author, "Rizky");
        assert_eq!(state.ui.annotate_author, "Rizky");

        state.tabs.open(model("a.pdf", 3));
        state.ui.annotate_author.clear();
        state.open_annotate(None);
        assert_eq!(state.ui.annotate_author, "Rizky");

        state.ui.document_tools.sign_name.clear();
        state.open_document_tools(None);
        assert_eq!(state.ui.document_tools.sign_name, "Rizky");

        state.ui.overlay.sign_name.clear();
        state.open_overlay(None);
        assert_eq!(state.ui.overlay.sign_name, "Rizky");

        state.ui.comment_author.clear();
        state.ui.mode = Mode::Pages;
        state.run(CommandId::Comments, None);
        assert_eq!(state.ui.comment_author, "Rizky");

        // An author the user typed is their own edit and is left alone.
        state.ui.annotate_author = "Budi".to_string();
        state.open_annotate(None);
        assert_eq!(state.ui.annotate_author, "Budi");
    }

    #[test]
    fn the_security_panel_reads_the_windows_certificate_store_when_asked() {
        let mut state = AppState::new(Settings::default());
        assert!(state.ui.studio.security_certs.is_none());
        state.refresh_security_certs();
        #[cfg(windows)]
        match state.ui.studio.security_certs.as_ref() {
            Some(Ok(certificates)) => {
                let keys: Vec<bool> = certificates
                    .iter()
                    .map(|certificate| certificate.has_private_key)
                    .collect();
                assert!(
                    keys.windows(2).all(|pair| pair[0] >= pair[1]),
                    "certificates with a private key come first"
                );
            }
            Some(Err(reason)) => panic!("the store should be readable on Windows: {reason}"),
            None => panic!("refresh must store a result"),
        }
        #[cfg(not(windows))]
        assert!(matches!(state.ui.studio.security_certs, Some(Err(_))));
    }

    #[test]
    fn a_successful_write_back_clears_staged_document_edits() {
        let mut state = state_with_a_document();
        state.ui.document_tools.bookmark_title = "Start".to_string();
        state.ui.document_tools.bookmark_page = "1".to_string();
        state.stage_bookmark_add().expect("bookmark");
        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue");
        let job = state.job.as_ref().expect("job").id;

        state.apply_event(Event::JobDone {
            job,
            ok: true,
            code: None,
            message: None,
            payload: Some(libellus_core::JobPayload {
                path: Some(PathBuf::from("saved.pdf")),
                bytes: None,
                pages: None,
            }),
        });

        assert_eq!(state.staged_document_edit_count(), 0);
    }

    #[test]
    fn assistant_pages_follow_the_plan_and_cite_output_pages() {
        let mut state = state_with_a_document();
        let tab = state.tabs.active_tab().expect("active tab");
        let first = tab.model().pages[0].source_index;
        let second = tab.model().pages[1].source_index;
        let tab = state.tabs.active_tab_mut().expect("active tab");
        tab.set_text(second, vec![libellus_core::TextLine::new("later", vec![])]);
        tab.set_text(first, vec![libellus_core::TextLine::new("earlier", vec![])]);

        let pages = state.assistant_pages().expect("assistant pages");
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0].page, 1);
        assert_eq!(pages[0].text, "earlier");
        assert_eq!(pages[1].page, 2);
        assert_eq!(pages[1].text, "later");
        assert_eq!(pages[2].page, 3);
        assert!(pages[2].text.is_empty(), "unextracted pages stay empty, not invented");
    }

    #[test]
    fn a_missing_pack_names_the_action_that_imports_one() {
        let reason = AppState::assistant_error(AiRefusal::ModelMissing {
            searched: vec![PathBuf::from("ai-packs")],
        });
        assert!(reason.contains("ai-packs"));
        assert!(reason.contains("Import a pack directory"));
    }

    fn text_line(text: &str, left: f64, top: f64, font: &str, size: f64) -> libellus_core::TextLine {
        let mut chars = Vec::new();
        for (index, ch) in text.chars().enumerate() {
            let x = left + index as f64 * size * 0.5;
            chars.push(libellus_core::TextChar::new(
                ch,
                x,
                top - size,
                x + size * 0.5,
                top,
                Some(font.to_string()),
                Some(size),
            ));
        }
        libellus_core::TextLine::new(text, chars)
    }

    #[test]
    fn opening_text_edit_requests_the_page_text_and_builds_blocks_when_it_arrives() {
        let mut state = state_with_a_document();
        let (key, index) = {
            let tab = state.tabs.active_tab().expect("tab");
            (tab.model().pages[0].source_key.clone(), tab.model().pages[0].source_index)
        };
        assert_eq!(state.run(CommandId::EditText, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::EditText));
        assert!(state.ui.text_edit.loading, "a page with no cached text queues extraction");

        let commands = state.take_commands();
        let generation = match commands.as_slice() {
            [Command::ExtractText {
                index: sent,
                generation,
                ..
            }] => {
                assert_eq!(*sent, index);
                *generation
            }
            other => panic!("expected one ExtractText command, got {}", other.len()),
        };

        state.apply_event(Event::TextExtracted {
            key,
            index,
            generation,
            lines: vec![text_line("Hello world", 72.0, 700.0, "F1", 12.0)],
        });
        assert!(!state.ui.text_edit.loading);
        assert_eq!(state.ui.text_edit.blocks.len(), 1);
        assert_eq!(state.ui.text_edit.blocks[0].text, "Hello world");
    }

    #[test]
    fn a_staged_text_edit_carries_its_style_and_reaches_the_materialisation() {
        let mut state = state_with_a_document();
        state
            .tabs
            .active_tab_mut()
            .expect("tab")
            .set_text(0, vec![text_line("Hello", 72.0, 700.0, "F1", 12.0)]);
        state.open_text_edit(None);
        assert!(!state.ui.text_edit.loading);
        assert_eq!(state.ui.text_edit.blocks.len(), 1);

        state.select_text_edit_block(0);
        assert_eq!(state.ui.text_edit.text, "Hello");
        assert_eq!(state.ui.text_edit.font_size, "12");

        state.ui.text_edit.text = "New words".to_string();
        state.ui.text_edit.font_size = "14.5".to_string();
        state.ui.text_edit.colour = "#FF8000".to_string();
        state.ui.text_edit.align = libellus_core::edit::TextAlign::Right;
        state.stage_text_edit().expect("stage");
        assert_eq!(state.staged_text_edit_count(), 1);

        let spec = &state.pending_edits.edits[0];
        assert_eq!(spec.page, 1);
        assert_eq!(spec.block, 1);
        assert_eq!(spec.text, "New words");
        assert_eq!(spec.font_size, Some(14.5));
        assert_eq!(spec.fill, Some(Rgb::new(255, 128, 0)));
        assert_eq!(spec.align, libellus_core::edit::TextAlign::Right);
        assert!(spec.font_face.is_none());

        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue save");
        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                job: JobKind::SaveWith { materialisation, .. },
                ..
            }] => {
                assert_eq!(materialisation.edits.len(), 1);
                assert_eq!(materialisation.edits[0].text, "New words");
            }
            other => panic!("expected one save command, got {}", other.len()),
        }
    }

    #[test]
    fn a_bad_text_edit_is_refused_before_it_is_staged() {
        let mut state = state_with_a_document();
        state
            .tabs
            .active_tab_mut()
            .expect("tab")
            .set_text(0, vec![text_line("Hello", 72.0, 700.0, "F1", 12.0)]);
        state.open_text_edit(None);

        // No block chosen yet.
        assert!(state.stage_text_edit().is_err());
        state.select_text_edit_block(0);

        state.ui.text_edit.font_size = "huge".to_string();
        assert!(state.stage_text_edit().is_err());
        state.ui.text_edit.font_size = "12".to_string();

        state.ui.text_edit.colour = "red".to_string();
        assert!(state.stage_text_edit().is_err());
        state.ui.text_edit.colour.clear();

        // A custom face needs both fields.
        state.ui.text_edit.font_name = "Inter".to_string();
        assert!(state.stage_text_edit().is_err());
        state.ui.text_edit.font_path = "C:\\Fonts\\missing.ttf".to_string();
        assert!(state.stage_text_edit().is_err());
        state.ui.text_edit.font_name.clear();
        state.ui.text_edit.font_path.clear();

        state.ui.text_edit.page = "9".to_string();
        assert!(state.stage_text_edit().is_err());
        state.ui.text_edit.page = "1".to_string();

        assert_eq!(state.staged_text_edit_count(), 0, "no refusal staged anything");
        state.stage_text_edit().expect("the corrected edit stages");
        assert_eq!(state.staged_text_edit_count(), 1);

        state.clear_staged_text_edits();
        assert_eq!(state.staged_text_edit_count(), 0);
    }

    /// A valid 1×1 RGBA PNG: the smallest image `InputImage::from_bytes` decodes.
    const ONE_PIXEL_PNG: [u8; 70] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8,
        6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 100, 96, 248,
        95, 15, 0, 2, 135, 1, 128, 235, 71, 186, 146, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
        130,
    ];

    #[test]
    fn a_staged_image_edit_carries_every_operation_and_reaches_the_materialisation() {
        let mut state = state_with_a_document();
        assert_eq!(state.run(CommandId::EditImage, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::ImageEdit));

        state.ui.image_edit.page = "1".to_string();
        state.ui.image_edit.name = "Im0".to_string();
        state.ui.image_edit.crop = "0,0,50,40".to_string();
        state.ui.image_edit.rotate = "90".to_string();
        state.ui.image_edit.resize = "200,100".to_string();
        state.ui.image_edit.opacity = "40".to_string();
        state.stage_image_edit().expect("stage");
        assert_eq!(state.staged_image_edit_count(), 1);

        let spec = &state.pending_edits.image_edits[0];
        assert_eq!(spec.page, 1);
        assert_eq!(spec.name, "Im0");
        assert_eq!(spec.crop, Some([0.0, 0.0, 50.0, 40.0]));
        assert_eq!(spec.rotate, Some(90));
        assert_eq!(spec.resize, Some([200.0, 100.0]));
        assert_eq!(spec.opacity, Some(0.4));
        assert!(spec.replace.is_none());

        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue save");
        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                job: JobKind::SaveWith { materialisation, .. },
                ..
            }] => {
                assert_eq!(materialisation.image_edits.len(), 1);
                assert_eq!(materialisation.image_edits[0].name, "Im0");
            }
            other => panic!("expected one save command, got {}", other.len()),
        }
    }

    #[test]
    fn a_replaced_image_is_validated_before_it_is_staged() {
        let dir = std::env::temp_dir().join(format!(
            "libellus-app-image-edit-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        let png = dir.join("one.png");
        fs::write(&png, ONE_PIXEL_PNG).expect("write png");
        let junk = dir.join("junk.png");
        fs::write(&junk, b"not an image").expect("write junk");

        let mut state = state_with_a_document();
        state.ui.image_edit.name = "Im0".to_string();
        state.ui.image_edit.replace_path = png.to_string_lossy().into_owned();
        state.stage_image_edit().expect("a valid PNG stages");
        assert_eq!(
            state.pending_edits.image_edits[0].replace.as_ref().map(Vec::len),
            Some(ONE_PIXEL_PNG.len())
        );

        state.ui.image_edit.replace_path = junk.to_string_lossy().into_owned();
        assert!(state.stage_image_edit().is_err(), "junk bytes are refused");

        state.ui.image_edit.replace_path = dir.join("missing.png").to_string_lossy().into_owned();
        assert!(state.stage_image_edit().is_err(), "a missing file is refused");

        let _ = fs::remove_dir_all(&dir);
        assert_eq!(state.staged_image_edit_count(), 1);
    }

    #[test]
    fn a_bad_image_edit_is_refused_before_it_is_staged() {
        let mut state = state_with_a_document();
        state.open_image_edit(None);
        assert_eq!(state.ui.modal, Some(Modal::ImageEdit));

        // No resource name yet.
        state.ui.image_edit.opacity = "50".to_string();
        assert!(state.stage_image_edit().is_err());
        state.ui.image_edit.name = "Im0".to_string();

        // A name with no operation.
        state.ui.image_edit.opacity.clear();
        assert!(state.stage_image_edit().is_err());

        state.ui.image_edit.rotate = "45".to_string();
        assert!(state.stage_image_edit().is_err());
        state.ui.image_edit.rotate.clear();

        state.ui.image_edit.resize = "0,10".to_string();
        assert!(state.stage_image_edit().is_err());
        state.ui.image_edit.resize.clear();

        state.ui.image_edit.crop = "10,0,5,10".to_string();
        assert!(state.stage_image_edit().is_err());
        state.ui.image_edit.crop.clear();

        state.ui.image_edit.opacity = "150".to_string();
        assert!(state.stage_image_edit().is_err());
        state.ui.image_edit.opacity.clear();

        state.ui.image_edit.page = "9".to_string();
        state.ui.image_edit.opacity = "50".to_string();
        assert!(state.stage_image_edit().is_err());
        state.ui.image_edit.page = "1".to_string();

        assert_eq!(state.staged_image_edit_count(), 0, "no refusal staged anything");
        state.stage_image_edit().expect("the corrected edit stages");
        assert_eq!(state.staged_image_edit_count(), 1);

        // Zero degrees is not a rotation and does not satisfy "at least one operation".
        state.clear_staged_image_edits();
        state.ui.image_edit.opacity.clear();
        state.ui.image_edit.rotate = "360".to_string();
        assert!(state.stage_image_edit().is_err());
    }

    #[test]
    fn the_attachments_command_opens_the_dialog() {
        let mut state = state_with_a_document();
        assert_eq!(state.run(CommandId::Attachments, None), CommandOutcome::Ran);
        assert_eq!(state.ui.modal, Some(Modal::Attachments));
    }

    #[test]
    fn a_staged_attachment_is_read_now_and_reaches_the_materialisation() {
        let dir = std::env::temp_dir().join(format!(
            "libellus-app-attachments-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        let notes = dir.join("notes.txt");
        fs::write(&notes, b"notes for the file").expect("write notes");

        let mut state = state_with_a_document();
        state.ui.attachments.add_path = notes.to_string_lossy().into_owned();
        state
            .ui
            .attachments
            .add_name
            .clone_from(&AppState::suggest_attachment_name(&state.ui.attachments.add_path));
        assert_eq!(state.ui.attachments.add_name, "notes.txt");
        state.stage_attachment().expect("stage");
        assert_eq!(state.staged_attachment_count(), 1);
        assert_eq!(state.pending_edits.attachments[0].name, "notes.txt");
        assert_eq!(state.pending_edits.attachments[0].bytes, b"notes for the file");

        // The same name again is refused, whether staged or listed in the file.
        assert!(state.stage_attachment().is_err());
        state.ui.attachments.add_name.clear();
        assert!(state.stage_attachment().is_err(), "derived name is still a duplicate");

        state.ui.attachments.add_path = dir.join("missing.txt").to_string_lossy().into_owned();
        state.ui.attachments.add_name = "missing.txt".to_string();
        assert!(state.stage_attachment().is_err(), "a missing file is refused");

        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue save");
        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                job: JobKind::SaveWith { materialisation, .. },
                ..
            }] => {
                assert_eq!(materialisation.attachments.len(), 1);
                assert_eq!(materialisation.attachments[0].name, "notes.txt");
            }
            other => panic!("expected one save command, got {}", other.len()),
        }

        state.clear_staged_attachments();
        assert_eq!(state.staged_attachment_count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn attachments_are_listed_and_extracted_from_the_pinned_source() {
        let dir = std::env::temp_dir().join(format!(
            "libellus-app-attachments-list-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        let cache = dir.join("cache");
        let base = dir.join("base.pdf");
        libellus_core::import::blank_pdf(
            &libellus_core::import::BlankSpec {
                pages: 1,
                size: libellus_core::import::A4,
            },
            &base,
            CollisionPolicy::Replace,
            &cache,
        )
        .expect("blank pdf");

        let mut store = SourceStore::new(cache.join("store"));
        let opened = store.open(&base).expect("pin base");
        let source = store.source_ref(&opened.key, 1, "1.7").expect("source ref");
        let model = identity(&[source]);
        let materialisation = Materialisation {
            attachments: vec![libellus_core::Attachment {
                name: "notes.txt".to_string(),
                bytes: b"attached bytes".to_vec(),
            }],
            ..Materialisation::default()
        };
        let with_att = dir.join("with.pdf");
        let written = libellus_core::pdf::save::write_document(
            &model,
            &mut store,
            &with_att,
            CollisionPolicy::Replace,
            &CancelToken::default(),
            &mut |_| {},
            &materialisation,
        )
        .expect("write with attachment");
        assert!(written.is_some());

        let mut state = AppState::new(Settings::default());
        let opened = state.sources.open(&with_att).expect("pin with-att");
        state.tabs.open(identity(&[SourceRef::new(
            opened.key,
            with_att.clone(),
            1,
        )]));

        state.open_attachments(None);
        assert_eq!(state.ui.attachments.items.len(), 1);
        assert_eq!(state.ui.attachments.items[0].name, "notes.txt");
        assert_eq!(state.ui.attachments.items[0].size, 14);
        assert!(state.ui.attachments.items[0].readable);

        state.select_attachment(0);
        assert_eq!(state.ui.attachments.name, "notes.txt");
        let dest = dir.join("out-notes.txt");
        state.ui.attachments.extract_path = dest.to_string_lossy().into_owned();
        let first = state.extract_attachment_to().expect("extract");
        assert_eq!(PathBuf::from(&first), dest);
        assert_eq!(fs::read(&dest).expect("read extracted"), b"attached bytes");

        // KeepBoth never overwrites the first extracted copy.
        let second = state.extract_attachment_to().expect("second extract");
        assert_ne!(PathBuf::from(&second), dest);
        assert_eq!(fs::read(&second).expect("read second"), b"attached bytes");

        state.ui.attachments.name = "absent.txt".to_string();
        assert!(state.extract_attachment_to().is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detecting_form_fields_proposes_candidates_and_stages_the_chosen_ones() {
        let mut state = state_with_a_document();
        {
            let tab = state.tabs.active_tab_mut().expect("tab");
            tab.set_text(
                0,
                vec![
                    text_line("Name:", 50.0, 700.0, "F1", 10.0),
                    text_line("[ ]", 50.0, 650.0, "F1", 10.0),
                ],
            );
            tab.set_text(1, vec![text_line("Name:", 50.0, 700.0, "F1", 10.0)]);
            tab.set_text(2, vec![text_line("Plain paragraph", 50.0, 700.0, "F1", 10.0)]);
        }

        state.detect_form_fields();
        assert!(!state.ui.document_tools.detect_loading, "cached text needs no extraction");
        let candidates = state.ui.document_tools.detect_candidates.clone();
        assert_eq!(candidates.len(), 3, "{candidates:?}");
        assert_eq!(candidates[0].page, 1);
        assert_eq!(candidates[0].proposed_type, "text");
        assert_eq!(candidates[0].label, "Name");
        assert_eq!(candidates[1].page, 1);
        assert_eq!(candidates[1].proposed_type, "checkbox");
        assert_eq!(candidates[2].page, 2);
        assert_eq!(candidates[2].label, "Name");
        assert!(state.pending_edits.field_adds.is_empty(), "detection stages nothing");

        // Staging needs a choice.
        assert!(state.stage_detected_fields().is_err());
        for candidate in &candidates {
            state.toggle_detected_field(candidate.id);
        }
        assert_eq!(state.ui.document_tools.detect_selected.len(), 3);
        state.stage_detected_fields().expect("stage detected");
        assert_eq!(state.staged_document_edit_count(), 3);

        let adds = &state.pending_edits.field_adds;
        assert_eq!(adds[0].name, "name");
        assert_eq!(adds[0].kind, libellus_core::FieldKind::Text);
        assert_eq!(adds[0].page, 1);
        assert_eq!(adds[0].rect, candidates[0].box_);
        assert_eq!(adds[0].font_size, 0.0);
        assert_eq!(adds[1].name, "field");
        assert_eq!(adds[1].kind, libellus_core::FieldKind::Checkbox);
        assert_eq!(adds[1].rect, candidates[1].box_);
        assert_eq!(adds[2].name, "name_2", "a repeated label gets a suffix");
        assert_eq!(adds[2].page, 2);
        assert!(state.ui.document_tools.detect_selected.is_empty());

        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue save");
        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                job: JobKind::SaveWith { materialisation, .. },
                ..
            }] => {
                assert_eq!(materialisation.form_adds.len(), 3);
                assert_eq!(materialisation.form_adds[1].kind, libellus_core::FieldKind::Checkbox);
            }
            other => panic!("expected one save command, got {}", other.len()),
        }
    }

    #[test]
    fn detecting_form_fields_waits_for_extracted_text_and_then_runs() {
        let mut state = state_with_a_document();
        let (key, pages) = {
            let tab = state.tabs.active_tab().expect("tab");
            let pages: Vec<u32> = tab
                .model()
                .pages
                .iter()
                .map(|entry| entry.source_index)
                .collect();
            (tab.model().pages[0].source_key.clone(), pages)
        };
        state.detect_form_fields();
        assert!(state.ui.document_tools.detect_loading);
        let commands = state.take_commands();
        let mut generation = 0;
        let mut asked: Vec<u32> = Vec::new();
        for command in &commands {
            match command {
                Command::ExtractText {
                    index, generation: sent, ..
                } => {
                    if generation == 0 {
                        generation = *sent;
                    }
                    assert_eq!(*sent, generation, "one generation covers the whole run");
                    asked.push(*index);
                }
                other => panic!("unexpected command {other:?}"),
            }
        }
        assert_eq!(asked, pages);

        // Still waiting while a page has not arrived.
        state.stage_detected_fields().expect_err("loading refuses staging");
        state.apply_event(Event::TextExtracted {
            key: key.clone(),
            index: pages[0],
            generation,
            lines: vec![text_line("Name:", 50.0, 700.0, "F1", 10.0)],
        });
        assert!(state.ui.document_tools.detect_loading, "two pages still missing");
        state.apply_event(Event::TextExtracted {
            key: key.clone(),
            index: pages[1],
            generation,
            lines: vec![text_line("Email:", 50.0, 700.0, "F1", 10.0)],
        });
        state.apply_event(Event::TextExtracted {
            key,
            index: pages[2],
            generation,
            lines: Vec::new(),
        });
        assert!(!state.ui.document_tools.detect_loading);
        let candidates = &state.ui.document_tools.detect_candidates;
        assert_eq!(candidates.len(), 2, "{candidates:?}");
        assert_eq!(candidates[0].label, "Name");
        assert_eq!(candidates[1].page, 2);
        assert_eq!(candidates[1].label, "Email");
    }

    #[test]
    fn a_detection_with_nothing_to_propose_says_so_and_stages_nothing() {
        let mut state = state_with_a_document();
        {
            let tab = state.tabs.active_tab_mut().expect("tab");
            tab.set_text(0, vec![text_line("No label here", 50.0, 700.0, "F1", 10.0)]);
            tab.set_text(1, Vec::new());
            tab.set_text(2, Vec::new());
        }
        // Pages with no cached text queue extraction; reply empty so the run finishes.
        state.detect_form_fields();
        let commands = state.take_commands();
        let key = state
            .tabs
            .active_tab()
            .expect("tab")
            .model()
            .pages[0]
            .source_key
            .clone();
        let mut generation = 0;
        for command in commands {
            if let Command::ExtractText { index, generation: sent, .. } = command {
                generation = sent;
                state.apply_event(Event::TextExtracted {
                    key: key.clone(),
                    index,
                    generation,
                    lines: Vec::new(),
                });
            }
        }
        assert!(!state.ui.document_tools.detect_loading);
        assert!(state.ui.document_tools.detect_candidates.is_empty());
        let notice = state.ui.document_tools.notice.clone().unwrap_or_default();
        assert!(notice.contains("No form field candidates"), "{notice}");
        assert!(state.stage_detected_fields().is_err());
        assert_eq!(state.staged_document_edit_count(), 0);

        // No document at all is a sentence, not a panic.
        let mut empty = AppState::new(Settings::default());
        empty.detect_form_fields();
        assert!(empty
            .ui
            .document_tools
            .notice
            .as_deref()
            .is_some_and(|text| text.contains("Open a document first")));
        assert!(empty.ui.document_tools.detect_candidates.is_empty());
    }

    #[test]
    fn a_staged_calculation_is_checked_against_known_fields_and_reaches_the_materialisation() {
        let mut state = state_with_a_document();
        for (name, value) in [("A", "10"), ("B", "5"), ("total", "0")] {
            state.ui.document_tools.field_name = name.to_string();
            state.ui.document_tools.field_value = value.to_string();
            state.ui.document_tools.field_kind = "text".to_string();
            state.stage_field_add().expect("field");
        }

        state.ui.document_tools.calc_notation = "  ".to_string();
        assert!(state.stage_calculation().is_err());
        state.ui.document_tools.calc_notation = "total=A+".to_string();
        assert!(state.stage_calculation().is_err());
        state.ui.document_tools.calc_notation = "total=A+Z".to_string();
        let unknown = state.stage_calculation().expect_err("unknown field");
        assert!(unknown.contains("Z"), "{unknown}");
        state.ui.document_tools.calc_notation = "missing=A+B".to_string();
        let missing = state.stage_calculation().expect_err("unknown target");
        assert!(missing.contains("missing"), "{missing}");
        state.ui.document_tools.calc_notation = "total=A/0".to_string();
        assert!(state.stage_calculation().is_err());
        state.ui.document_tools.calc_notation = "total=EVAL(A)".to_string();
        assert!(state.stage_calculation().is_err());
        assert_eq!(state.staged_calculation_count(), 0, "refusals staged nothing");

        state.ui.document_tools.calc_notation = "total=A+B".to_string();
        state.stage_calculation().expect("stage");
        assert_eq!(state.staged_calculation_count(), 1);
        assert_eq!(state.pending_edits.calcs[0].notation, "total=A+B");
        let notice = state.ui.document_tools.notice.clone().unwrap_or_default();
        assert!(notice.contains("15"), "{notice}");

        // A staged fill changes the preview; the earlier notation is kept.
        state.ui.document_tools.field_name = "A".to_string();
        state.ui.document_tools.field_value = "20".to_string();
        state.stage_field_fill().expect("fill");
        state.ui.document_tools.calc_notation = "total=ROUND(A*0.11, 2)".to_string();
        state.stage_calculation().expect("second");
        let notice = state.ui.document_tools.notice.clone().unwrap_or_default();
        assert!(notice.contains("2.2"), "{notice}");
        assert_eq!(state.staged_calculation_count(), 2);
        assert_eq!(state.staged_calculations().len(), 2);
        assert_eq!(state.staged_document_edit_count(), 3 + 1 + 2);

        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue save");
        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                job: JobKind::SaveWith { materialisation, .. },
                ..
            }] => {
                assert_eq!(materialisation.form_calcs.len(), 2);
                assert_eq!(materialisation.form_calcs[0].notation, "total=A+B");
                assert_eq!(
                    materialisation.form_calcs[1].notation,
                    "total=ROUND(A*0.11, 2)"
                );
            }
            other => panic!("expected one save command, got {}", other.len()),
        }

        state.clear_staged_calculations();
        assert_eq!(state.staged_calculation_count(), 0);
        assert!(state.staged_calculations().is_empty());
    }

    #[test]
    fn a_new_field_carries_required_and_max_length_and_refuses_impossible_ones() {
        let mut state = state_with_a_document();
        state.ui.document_tools.field_name = "code".to_string();
        state.ui.document_tools.field_kind = "text".to_string();
        state.ui.document_tools.field_required = true;
        state.ui.document_tools.field_max_length = "4".to_string();
        state.stage_field_add().expect("stage");
        let spec = &state.pending_edits.field_adds[0];
        assert!(spec.required);
        assert_eq!(spec.max_length, Some(4));

        state.ui.document_tools.field_max_length = "0".to_string();
        assert!(state.stage_field_add().is_err());
        state.ui.document_tools.field_max_length = "abc".to_string();
        assert!(state.stage_field_add().is_err());
        state.ui.document_tools.field_max_length = "4".to_string();
        state.ui.document_tools.field_kind = "checkbox".to_string();
        assert!(state.stage_field_add().is_err());
        state.ui.document_tools.field_max_length.clear();
        state.ui.document_tools.field_kind = "pushbutton".to_string();
        state.ui.document_tools.field_submit_url = "https://example.test/submit".to_string();
        assert!(state.stage_field_add().is_err(), "a push button cannot be required");
        assert_eq!(
            state.pending_edits.field_adds.len(),
            1,
            "no refusal staged anything"
        );

        state
            .queue_save(Path::new("saved.pdf"), CollisionPolicy::Replace, false)
            .expect("queue save");
        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                job: JobKind::SaveWith { materialisation, .. },
                ..
            }] => {
                assert!(materialisation.form_adds[0].required);
                assert_eq!(materialisation.form_adds[0].max_length, Some(4));
            }
            other => panic!("expected one save command, got {}", other.len()),
        }
    }

    #[test]
    fn a_batch_convert_writes_each_file_before_asking_for_the_next() {
        let mut state = state_with_a_document();
        state.ui.batch.operation = "convert".to_string();
        state.ui.batch.format = "docx".to_string();
        state.ui.batch.dpi = "150".to_string();
        state.ui.batch.inputs = "one.pdf\ntwo.pdf".to_string();
        state.ui.batch.out_dir = "out".to_string();
        state.queue_batch().expect("queue batch");
        assert!(state.ui.batch.running);
        assert!(state.job.is_some());

        let commands = state.take_commands();
        let Command::BatchConvert {
            id,
            index,
            input,
            format,
            dpi,
            out_dir,
            ..
        } = &commands[0]
        else {
            panic!("the first batch file did not go to the render worker");
        };
        let job = *id;
        assert_eq!(*index, 0);
        assert_eq!(input, &PathBuf::from("one.pdf"));
        assert_eq!(*format, ExportFormat::Docx);
        assert_eq!(*dpi, 150);
        assert_eq!(out_dir, &PathBuf::from("out"));
        assert_eq!(commands.len(), 1, "the second file waits for the first");

        // The render worker prepares the first file; the app forwards the bytes
        // to the job worker's single byte writer under the same job id.
        let files = std::sync::Arc::new(vec![libellus_core::ExportFile {
            path: PathBuf::from("out/one.docx"),
            bytes: vec![1, 2, 3],
            policy: CollisionPolicy::KeepBoth,
        }]);
        state.apply_event(Event::BatchPrepared {
            job,
            index: 0,
            files,
            note: Some("note".to_string()),
        });
        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                id,
                job: JobKind::WriteExport { .. },
                ..
            }] => assert_eq!(*id, job),
            other => panic!("expected one write command, got {}", other.len()),
        }

        // The write reports back; the next input is requested.
        state.apply_event(Event::JobDone {
            job,
            ok: true,
            code: None,
            message: Some("Exported out/one.docx. note".to_string()),
            payload: Some(libellus_core::JobPayload {
                path: Some(PathBuf::from("out/one.docx")),
                bytes: None,
                pages: Some(1),
            }),
        });
        let commands = state.take_commands();
        let Command::BatchConvert { index, input, .. } = &commands[0] else {
            panic!("the second batch file was not requested");
        };
        assert_eq!(*index, 1);
        assert_eq!(input, &PathBuf::from("two.pdf"));

        // The second file fails on the render worker. The batch is over, the
        // slot is free and both inputs have a row.
        state.apply_event(Event::BatchFailed {
            job,
            index: 1,
            message: "The PDF could not be opened.".to_string(),
        });
        assert!(state.job.is_none());
        assert!(!state.ui.batch.running);
        let results = &state.ui.batch.results;
        assert_eq!(results.len(), 2);
        assert!(results[0].ok);
        assert_eq!(results[0].output, Some(PathBuf::from("out/one.docx")));
        assert!(!results[1].ok);
        assert_eq!(results[1].input, PathBuf::from("two.pdf"));
        assert_eq!(results[1].message, "The PDF could not be opened.");
        assert!(
            state
                .ui
                .batch
                .summary
                .as_deref()
                .unwrap_or("")
                .contains("1 of 2"),
            "the summary counts the failure"
        );
    }

    #[test]
    fn a_batch_compress_cancelled_mid_file_records_it_and_never_starts_the_next() {
        let mut state = state_with_a_document();
        state.ui.batch.operation = "compress".to_string();
        state.ui.batch.preset = "web".to_string();
        state.ui.batch.quality = "60".to_string();
        state.ui.batch.inputs = "a.pdf\nb.pdf".to_string();
        state.ui.batch.out_dir = "out".to_string();
        state.queue_batch().expect("queue batch");

        let commands = state.take_commands();
        let Command::Run {
            id,
            job: JobKind::BatchCompress { input, dest, spec },
            ..
        } = &commands[0]
        else {
            panic!("the first compress file did not go to the job worker");
        };
        let job = *id;
        assert_eq!(input, &PathBuf::from("a.pdf"));
        assert_eq!(dest, &PathBuf::from("out/a.pdf"));
        assert_eq!(spec.preset, CompressPreset::Web);
        assert_eq!(spec.image_quality, Some(60));

        // Cancel while the first file is writing. The file that completed is
        // recorded (its output exists); the second is never queued.
        state.cancel_job();
        let _ = state.take_commands();
        state.apply_event(Event::JobDone {
            job,
            ok: true,
            code: None,
            message: Some("Compressed to out/a.pdf (web preset, quality 60).".to_string()),
            payload: Some(libellus_core::JobPayload {
                path: Some(PathBuf::from("out/a.pdf")),
                bytes: Some(100),
                pages: Some(2),
            }),
        });
        assert!(state.job.is_none());
        assert!(!state.ui.batch.running);
        assert_eq!(state.ui.batch.results.len(), 1);
        assert!(state.ui.batch.results[0].ok);
        assert!(
            state
                .ui
                .batch
                .summary
                .as_deref()
                .unwrap_or("")
                .contains("cancelled"),
            "a cancelled batch says so"
        );
        assert!(state.take_commands().is_empty(), "the second file was never queued");
    }

    #[test]
    fn a_batch_refuses_before_a_job_exists() {
        let mut state = state_with_a_document();
        state.ui.batch.inputs = "  \n".to_string();
        state.ui.batch.out_dir = "out".to_string();
        assert_eq!(
            state.queue_batch().err().as_deref(),
            Some("Add at least one PDF path, one per line.")
        );
        assert!(state.job.is_none());

        state.ui.batch.inputs = "a.pdf".to_string();
        state.ui.batch.operation = "convert".to_string();
        state.ui.batch.format = "txt".to_string();
        state.ui.batch.dpi = "150".to_string();
        assert_eq!(
            state.queue_batch().err().as_deref(),
            Some("The batch converter has no writer for Plain text.")
        );
        assert!(state.job.is_none());

        state.ui.batch.format = "docx".to_string();
        state.ui.batch.dpi = "20".to_string();
        assert!(state.queue_batch().is_err());
        assert!(state.job.is_none());

        state.ui.batch.operation = "compress".to_string();
        state.ui.batch.preset = "fast".to_string();
        assert_eq!(
            state.queue_batch().err().as_deref(),
            Some("Choose web, print or archive.")
        );
        assert!(state.job.is_none());
        assert!(state.take_commands().is_empty());
    }

    #[test]
    fn open_documents_are_added_to_the_batch_once() {
        let mut state = state_with_a_document();
        state
            .active_tab_mut()
            .unwrap()
            .set_origin(PathBuf::from("C:/docs/a.pdf"));
        assert_eq!(state.add_open_documents_to_batch(), 1);
        assert_eq!(state.ui.batch.inputs, "C:/docs/a.pdf");
        assert_eq!(
            state.add_open_documents_to_batch(),
            0,
            "a path already listed is not added twice"
        );
        assert_eq!(state.ui.batch.inputs, "C:/docs/a.pdf");
    }

    fn ocr_face(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "libellus-ocr-face-{}-{name}.ttf",
            std::process::id()
        ));
        if !path.exists() {
            std::fs::write(&path, b"placeholder face").expect("temp face");
        }
        path
    }

    #[test]
    fn queue_ocr_refuses_a_missing_face_and_bad_fields() {
        let mut state = state_with_a_document();
        state.open_ocr(None);
        assert_eq!(state.ui.modal, Some(Modal::Ocr));
        assert!(state.ui.ocr.output.ends_with("-searchable.pdf"));

        state.ui.ocr.output = "searchable.pdf".to_string();
        state.ui.ocr.font_path = "definitely-missing-face.ttf".to_string();
        let error = state.queue_ocr().expect_err("missing face");
        assert!(error.contains("does not exist"), "{error}");
        assert!(state.job.is_none());

        state.ui.ocr.font_path = ocr_face("validation").to_string_lossy().into_owned();
        state.ui.ocr.dpi = "10".to_string();
        assert!(state.queue_ocr().is_err());
        assert!(state.job.is_none());

        state.ui.ocr.dpi = "300".to_string();
        state.ui.ocr.languages = " , ".to_string();
        assert!(state.queue_ocr().is_err());
        assert!(state.job.is_none());
        assert!(state.take_commands().is_empty());
    }

    #[test]
    fn an_ocr_pass_recognises_blank_pages_then_writes_the_layer_through_a_copy() {
        let face = ocr_face("flow");
        let mut state = state_with_a_document();
        state.ui.ocr.output = "searchable.pdf".to_string();
        state.ui.ocr.font_path = face.to_string_lossy().into_owned();
        state.queue_ocr().expect("queue ocr");
        assert!(state.ui.ocr.running);
        assert!(state.job.is_some());

        let commands = state.take_commands();
        let job = match &commands[0] {
            Command::OcrPrepare {
                id,
                pages,
                only_without_text,
                dpi,
                languages,
                face,
                show_layer,
                ..
            } => {
                assert_eq!(pages.len(), 3);
                assert_eq!(pages[0].page, 1);
                assert_eq!(pages[2].page, 3);
                assert!(*only_without_text, "a blank page list means pages with no text");
                assert_eq!(*dpi, 300);
                assert_eq!(languages, &vec!["en".to_string()]);
                assert_eq!(face.name, "OCR");
                assert!(!*show_layer);
                *id
            }
            other => panic!("expected one OCR prepare command, got {other:?}"),
        };
        assert_eq!(commands.len(), 1);

        let spec = libellus_core::ocr::OcrLayerSpec {
            page: 1,
            words: vec![libellus_core::RecognisedWord {
                text: "HELLO".to_string(),
                rect: PdfRect::new(4.0, 4.0, 40.0, 20.0),
            }],
            face: libellus_core::font_subset::FontFace {
                name: "OCR".to_string(),
                path: face.clone(),
            },
            show_layer: false,
        };
        state.apply_event(Event::OcrPrepared {
            job,
            specs: vec![spec],
            pages: 1,
            cancelled: false,
            note: Some("1 of 3 page(s) recognised; the text layer is written to the copy.".to_string()),
        });
        assert!(state.ui.ocr.status.is_some());

        let commands = state.take_commands();
        match commands.as_slice() {
            [Command::Run {
                id,
                job: JobKind::SaveWith {
                    dest,
                    mode,
                    materialisation,
                    ..
                },
                ..
            }] => {
                assert_eq!(*id, job);
                assert_eq!(dest, &PathBuf::from("searchable.pdf"));
                assert_eq!(*mode, libellus_core::SaveMode::Copy);
                assert_eq!(materialisation.ocr_layers.len(), 1);
                assert_eq!(materialisation.ocr_layers[0].words[0].text, "HELLO");
            }
            other => panic!("expected one save command, got {}", other.len()),
        }

        state.apply_event(Event::JobDone {
            job,
            ok: true,
            code: None,
            message: Some("Saved searchable.pdf.".to_string()),
            payload: Some(libellus_core::JobPayload {
                path: Some(PathBuf::from("searchable.pdf")),
                bytes: None,
                pages: Some(3),
            }),
        });
        assert!(state.job.is_none());
        assert!(!state.ui.ocr.running);
        assert!(state.ui.ocr.status.is_none());
        assert_eq!(state.ui.ocr.notice.as_deref(), Some("Saved searchable.pdf."));
    }

    #[test]
    fn an_explicit_ocr_page_list_is_not_filtered_by_existing_text() {
        let face = ocr_face("pages");
        let mut state = state_with_a_document();
        state.ui.ocr.output = "searchable.pdf".to_string();
        state.ui.ocr.font_path = face.to_string_lossy().into_owned();
        state.ui.ocr.pages = "2-3".to_string();
        state.ui.ocr.languages = "en, id".to_string();
        state.queue_ocr().expect("queue ocr");

        let commands = state.take_commands();
        match &commands[0] {
            Command::OcrPrepare {
                pages,
                only_without_text,
                languages,
                ..
            } => {
                assert!(!*only_without_text);
                assert_eq!(pages.len(), 2);
                assert_eq!(pages[0].page, 2);
                assert_eq!(pages[1].page, 3);
                assert_eq!(languages.len(), 2);
                assert_eq!(languages[1], "id");
            }
            other => panic!("expected an OCR prepare command, got {other:?}"),
        }
    }

    #[test]
    fn an_ocr_prepare_failure_lands_in_the_dialog_notice() {
        let face = ocr_face("failure");
        let mut state = state_with_a_document();
        state.ui.ocr.output = "searchable.pdf".to_string();
        state.ui.ocr.font_path = face.to_string_lossy().into_owned();
        state.queue_ocr().expect("queue ocr");
        let _ = state.take_commands();
        let job = state.job.as_ref().expect("job").id;

        state.apply_event(Event::JobDone {
            job,
            ok: false,
            code: Some(ErrorCode::OcrModelMissing),
            message: Some(
                "The OCR pack at C:\\packs\\en has no readable glyphs.txt, so no recognition was attempted."
                    .to_string(),
            ),
            payload: None,
        });
        assert!(state.job.is_none());
        assert!(!state.ui.ocr.running);
        assert!(state
            .ui
            .ocr
            .notice
            .as_deref()
            .expect("notice")
            .contains("glyphs.txt"));
        assert!(state.take_commands().is_empty());
    }

    #[test]
    fn scan_cleanup_is_opt_in_and_follows_the_form() {
        let mut form = crate::state::ui::ScanForm::new();
        assert!(
            form.cleanup().is_empty(),
            "a scan is written as captured unless a step is ticked"
        );
        form.clean_deskew = true;
        form.clean_sharpen = true;
        let cleanup = form.cleanup();
        assert!(cleanup.deskew);
        assert!(!cleanup.despeckle);
        assert!(cleanup.sharpen);
        assert!(!cleanup.is_empty());
    }

    #[test]
    fn queue_ua_writes_a_tagged_copy_with_the_form_values() {
        let mut state = state_with_a_document();
        state.open_ua(None);
        assert_eq!(state.ui.modal, Some(Modal::Ua));
        assert!(state.ui.ua.output.ends_with("-accessible.pdf"));

        state.ui.ua.output = "accessible.pdf".to_string();
        state.ui.ua.language = String::new();
        let error = state.queue_ua().expect_err("missing language");
        assert!(error.contains("language"), "{error}");
        assert!(state.job.is_none());

        state.ui.ua.language = "id".to_string();
        state.ui.ua.title = "Judul".to_string();
        state.ui.ua.pages = "1".to_string();
        state.ui.ua.alts = "Satu\n\nDua".to_string();
        state.queue_ua().expect("queue ua");
        let commands = state.take_commands();
        match &commands[0] {
            Command::Run {
                job:
                    JobKind::SaveWith {
                        materialisation,
                        mode,
                        ..
                    },
                ..
            } => {
                let spec = materialisation.ua.as_ref().expect("ua spec");
                assert_eq!(spec.language, "id");
                assert_eq!(spec.title.as_deref(), Some("Judul"));
                assert_eq!(spec.pages, vec![1]);
                assert_eq!(
                    spec.alts,
                    vec!["Satu".to_string(), String::new(), "Dua".to_string()]
                );
                assert_eq!(*mode, libellus_core::SaveMode::Copy);
            }
            other => panic!("expected a SaveWith run, got {other:?}"),
        }
        assert!(state.ui.ua.running);

        let job = state.job.as_ref().expect("job").id;
        state.apply_event(Event::JobDone {
            job,
            ok: true,
            code: None,
            message: Some("Saved accessible.pdf.".to_string()),
            payload: None,
        });
        assert!(state.job.is_none());
        assert!(!state.ui.ua.running);
        assert!(state
            .ui
            .ua
            .notice
            .as_deref()
            .unwrap_or("")
            .contains("Saved"));
    }
}
