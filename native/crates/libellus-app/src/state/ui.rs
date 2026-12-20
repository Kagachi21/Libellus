//! The window's own state: which mode it is in, which overlay is open, and where
//! focus goes when that overlay closes.
//!
//! Kept apart from the document (`ui/tabs.rs`) because the two have different
//! lifetimes: closing the last tab destroys every `Tab` and leaves the mode, the
//! theme and the rail where they were. Mixing them would mean deciding, on every
//! close, which half of the state was the window's.
//!
//! Focus return is here rather than in each dialog because it is one rule — the
//! control that opened an overlay gets focus back when it closes — and a rule
//! implemented per dialog is a rule that is right in some of them.

use std::path::PathBuf;

use eframe::egui;
use libellus_core::annot::SortKey;
use libellus_core::geom::PdfRect;
use libellus_core::pdf::atomic::CollisionPolicy;
use libellus_core::Progress;

use crate::format;
use crate::state::notifications::NotificationCenter;
use crate::state::prefs::Settings;
use crate::ui::palette::PaletteState;

/// Read or reorganise. PRD v1.0 C-1 separates the two because page surgery and
/// reading want different toolbars; the switch itself arrives with Organize
/// (`native/docs/PLAN.md` T-35).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Pages,
    /// Text selection. The page is still drawn; a text panel beside it shows
    /// glyphs the renderer extracted, which egui can select and copy.
    Text,
    Organize,
    /// The comment list, sorted and filtered over the one annotation scan.
    Comments,
}

/// What the Markup dialog will add. The core owns these six shapes; this enum
/// names the same six so the dialog cannot offer a kind the writer refuses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MarkKind {
    #[default]
    Note,
    FreeText,
    Highlight,
    Underline,
    StrikeOut,
    Ink,
}

impl MarkKind {
    pub const ALL: [MarkKind; 6] = [
        MarkKind::Note,
        MarkKind::FreeText,
        MarkKind::Highlight,
        MarkKind::Underline,
        MarkKind::StrikeOut,
        MarkKind::Ink,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MarkKind::Note => "Sticky note",
            MarkKind::FreeText => "Text box",
            MarkKind::Highlight => "Highlight",
            MarkKind::Underline => "Underline",
            MarkKind::StrikeOut => "Strikeout",
            MarkKind::Ink => "Ink",
        }
    }
}

/// One find result as the shell shows it: the core `Hit` plus the page it came
/// from. The page is not in `Hit` because the matcher reads one page's lines at
/// a time and has no business knowing where that page sits in the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct FindHit {
    pub page: u32,
    pub rect: PdfRect,
    pub snippet: String,
}

/// The find bar's own state.
///
/// `generation` is the query's identity. Every event carrying a different one
/// is dropped in `AppState::apply_event`, so a slow scan cannot paint results
/// for a word the user has already replaced. `hits` is ordered by arrival, which
/// is page order: one query can span several sources, and the worker sends one
/// command per source.
#[derive(Debug, Clone, Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub case_sensitive: bool,
    pub generation: u64,
    pub scanning: bool,
    pub hits: Vec<FindHit>,
    pub current: usize,
    /// Cause and next action when a pass finds nothing, or a sentence with the
    /// result count. An empty bar with no status is a search that may be hung.
    pub status: String,
    /// The control to focus when the bar closes.
    pub return_focus: Option<egui::Id>,
    /// True for the first frame after opening, so the query field takes focus
    /// without stealing it back on every later frame.
    pub focus_pending: bool,
    /// A result row was chosen; the viewer scrolls this source page into view.
    pub jump: Option<u32>,
}

impl FindState {
    /// Moves the selected result, wrapping at both ends.
    ///
    /// Wrapping is deliberate: Enter on the last result should continue from the
    /// first rather than appear to do nothing.
    pub fn move_current(&mut self, delta: isize) -> bool {
        if self.hits.is_empty() {
            return false;
        }
        let len = self.hits.len() as isize;
        self.current = (self.current as isize + delta).rem_euclid(len) as usize;
        true
    }

    pub fn current_hit(&self) -> Option<&FindHit> {
        self.hits.get(self.current)
    }
}

/// One pointer capture, in display points local to the page rectangle.
///
/// Keeping these values on the window rather than on a page widget means the
/// drag survives a repaint, and the release can be converted once through
/// `PageTransform` instead of once per painted frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarkCapture {
    pub uid_raw: u64,
    pub points: Vec<(f32, f32)>,
}

/// One dialog for every mark that is baked into page content.
///
/// The first five kinds map onto the core's `WatermarkContent`; the last three
/// use the same placement and page-selection engine but a different writer
/// (backgrounds are prepended, signatures appended). Keeping the kind list here
/// gives the dialog one visible tab where the core has several renderers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverlayKind {
    #[default]
    Text,
    Stamp,
    Image,
    HeaderFooter,
    Bates,
    PageNumber,
    Background,
    QuickSign,
}

impl OverlayKind {
    pub const ALL: [OverlayKind; 8] = [
        OverlayKind::Text,
        OverlayKind::Stamp,
        OverlayKind::Image,
        OverlayKind::HeaderFooter,
        OverlayKind::Bates,
        OverlayKind::PageNumber,
        OverlayKind::Background,
        OverlayKind::QuickSign,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OverlayKind::Text => "Text watermark",
            OverlayKind::Stamp => "Dynamic stamp",
            OverlayKind::Image => "Image stamp",
            OverlayKind::HeaderFooter => "Header / footer",
            OverlayKind::Bates => "Bates numbering",
            OverlayKind::PageNumber => "Page number",
            OverlayKind::Background => "Page background",
            OverlayKind::QuickSign => "Quick signature",
        }
    }

    /// The form's initial size when the user switches to this kind.
    pub fn default_font_size(self) -> f64 {
        match self {
            OverlayKind::HeaderFooter => {
                libellus_core::overlay::DEFAULT_HEADER_FOOTER_FONT_SIZE
            }
            OverlayKind::Bates => libellus_core::overlay::DEFAULT_BATES_FONT_SIZE,
            OverlayKind::PageNumber => {
                libellus_core::overlay::DEFAULT_PAGE_NUMBER_FONT_SIZE
            }
            _ => libellus_core::overlay::DEFAULT_WATERMARK_FONT_SIZE,
        }
    }
}

/// The overlay dialog's fields.
///
/// Values stay as strings until submission, the same rule the Crop and Markup
/// dialogs use: a half-typed number is a value the user is still editing, not a
/// number this state has silently accepted. The Bates field is advanced after a
/// successful submission so the next batch continues the same counter.
#[derive(Debug, Clone)]
pub struct OverlayForm {
    pub kind: OverlayKind,
    pub pages: String,
    pub anchor: String,
    pub opacity: String,
    pub font_size: String,
    pub date: String,
    pub text: String,
    pub stamp_kind: String,
    pub stamp_text: String,
    pub image_path: String,
    pub image_width_mm: String,
    pub image_height_mm: String,
    pub header: [String; 3],
    pub footer: [String; 3],
    pub margin_mm: String,
    pub bates_prefix: String,
    pub bates_suffix: String,
    pub bates_width: String,
    /// The next Bates value. One submission advances it, so two submissions do
    /// not print the same range twice; there is no second counter in the form.
    pub bates_start: String,
    pub page_format: String,
    pub page_prefix: String,
    pub page_suffix: String,
    pub page_start: String,
    pub page_skip_first: bool,
    pub background_colour: String,
    pub background_image: String,
    pub sign_name: String,
    pub sign_image: String,
    pub sign_width_mm: String,
    pub sign_height_mm: String,
    pub notice: Option<String>,
}

impl OverlayForm {
    pub fn new() -> Self {
        Self {
            kind: OverlayKind::Text,
            pages: String::new(),
            anchor: libellus_core::overlay::DEFAULT_WATERMARK_ANCHOR.to_string(),
            opacity: libellus_core::overlay::DEFAULT_WATERMARK_OPACITY.to_string(),
            font_size: OverlayKind::Text.default_font_size().to_string(),
            date: format::today_iso(),
            text: String::new(),
            stamp_kind: "draft".to_string(),
            stamp_text: String::new(),
            image_path: String::new(),
            image_width_mm: String::new(),
            image_height_mm: String::new(),
            header: Default::default(),
            footer: Default::default(),
            margin_mm: libellus_core::overlay::DEFAULT_MARGIN_MM.to_string(),
            bates_prefix: String::new(),
            bates_suffix: String::new(),
            bates_width: libellus_core::overlay::DEFAULT_BATES_WIDTH.to_string(),
            bates_start: "1".to_string(),
            page_format: "{page} / {total}".to_string(),
            page_prefix: String::new(),
            page_suffix: String::new(),
            page_start: "1".to_string(),
            page_skip_first: false,
            background_colour: "#FFFFFF".to_string(),
            background_image: String::new(),
            sign_name: String::new(),
            sign_image: String::new(),
            sign_width_mm: "45".to_string(),
            sign_height_mm: "15".to_string(),
            notice: None,
        }
    }
}

/// The five tools that write a new file without changing the reading view.
///
/// Merge starts from typed paths. The other four start from the active tab and
/// go through the same write path as Save, so a tool cannot leave a second
/// writer behind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolKind {
    #[default]
    Merge,
    Split,
    Compress,
    Metadata,
    Sanitise,
}

impl ToolKind {
    pub const ALL: [ToolKind; 5] = [
        ToolKind::Merge,
        ToolKind::Split,
        ToolKind::Compress,
        ToolKind::Metadata,
        ToolKind::Sanitise,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ToolKind::Merge => "Merge files",
            ToolKind::Split => "Split document",
            ToolKind::Compress => "Compress",
            ToolKind::Metadata => "Edit metadata",
            ToolKind::Sanitise => "Sanitise",
        }
    }
}

/// Fields for the Insert pages dialog.
///
/// `after_page` is 1-based; empty means "at the end". `pages` is 1-based ranges
/// in the file being inserted; empty means every page of that file.
#[derive(Debug, Clone)]
pub struct InsertPagesForm {
    pub path: String,
    pub pages: String,
    pub after_page: String,
    pub notice: Option<String>,
}

impl InsertPagesForm {
    pub fn new() -> Self {
        Self {
            path: String::new(),
            pages: String::new(),
            after_page: String::new(),
            notice: None,
        }
    }
}

/// Fields for the Protect dialog: AES-256 encryption and permissions applied
/// when the protected copy is written. Values stay as typed until submission.
#[derive(Debug, Clone)]
pub struct ProtectForm {
    pub password: String,
    pub owner_password: String,
    pub allow_print: bool,
    pub allow_copy: bool,
    pub allow_edit: bool,
    pub allow_annotate: bool,
    pub output: String,
    pub notice: Option<String>,
}

impl ProtectForm {
    pub fn new() -> Self {
        Self {
            password: String::new(),
            owner_password: String::new(),
            allow_print: true,
            allow_copy: true,
            allow_edit: true,
            allow_annotate: true,
            output: String::new(),
            notice: None,
        }
    }
}

/// Fields for the New document dialog: page size, page count and where the
/// blank PDF is written. The file is created through the single write path and
/// then opened like any other document.
#[derive(Debug, Clone)]
pub struct NewDocForm {
    pub size: usize,
    pub pages: String,
    pub output: String,
    pub notice: Option<String>,
}

impl NewDocForm {
    pub fn new() -> Self {
        Self {
            size: 0,
            pages: "1".to_string(),
            output: String::new(),
            notice: None,
        }
    }
}

/// Fields for the password dialog shown when an open file is encrypted.
#[derive(Debug, Clone)]
pub struct PasswordForm {
    pub path: String,
    pub password: String,
    pub notice: Option<String>,
}

impl PasswordForm {
    pub fn new() -> Self {
        Self {
            path: String::new(),
            password: String::new(),
            notice: None,
        }
    }
}

/// Fields for the Tools dialog.
///
/// Values stay as strings until submission. A half-typed page range or quality
/// is still an edit in progress, not a number this state has accepted.
#[derive(Debug, Clone)]
pub struct ToolsForm {
    pub kind: ToolKind,
    pub merge_inputs: String,
    pub merge_output: String,
    pub split_ranges: String,
    pub split_dir: String,
    pub compress_preset: String,
    pub compress_quality: String,
    pub compress_output: String,
    /// The last compression report: size before, size after and the saving.
    pub compress_report: Option<String>,
    /// Source values in title, author, subject, keywords, creator order.
    pub metadata_original: [String; 5],
    /// The editable copies, compared against `metadata_original` on submit so
    /// an untouched field stays absent from the draft.
    pub metadata_value: [String; 5],
    pub metadata_producer: String,
    pub metadata_output: String,
    pub sanitise_metadata: bool,
    pub sanitise_scripts: bool,
    pub sanitise_hidden_layers: bool,
    pub sanitise_embedded_files: bool,
    pub sanitise_output: String,
    pub notice: Option<String>,
}

impl ToolsForm {
    pub fn new() -> Self {
        Self {
            kind: ToolKind::Merge,
            merge_inputs: String::new(),
            merge_output: String::new(),
            split_ranges: String::new(),
            split_dir: String::new(),
            compress_preset: libellus_core::compress::CompressPreset::Web.as_str().to_string(),
            compress_quality: String::new(),
            compress_output: String::new(),
            compress_report: None,
            metadata_original: Default::default(),
            metadata_value: Default::default(),
            metadata_producer: String::new(),
            metadata_output: String::new(),
            sanitise_metadata: true,
            sanitise_scripts: true,
            sanitise_hidden_layers: true,
            sanitise_embedded_files: true,
            sanitise_output: String::new(),
            notice: None,
        }
    }
}

/// Fields for the image import dialog.
///
/// `keep_both` is a boolean rather than a `CollisionPolicy`: the form owns the
/// user's choice, and the state turns it into the core enum at submission.
#[derive(Debug, Clone)]
pub struct ImportForm {
    pub input: String,
    pub output: String,
    pub dpi: String,
    pub keep_both: bool,
    pub notice: Option<String>,
}

impl ImportForm {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            dpi: libellus_core::limits::DEFAULT_EXPORT_DPI.to_string(),
            keep_both: true,
            notice: None,
        }
    }
}

/// Fields for the Office → PDF dialog (FR-109).
///
/// The converter is a binary the user names; the dialog keeps the typed path
/// between openings, and a conversion that is queued saves it into the
/// `import.converter` preference so the next run starts with it filled in.
#[derive(Debug)]
pub struct OfficeForm {
    pub input: String,
    /// The format the dialog was opened for, when it came from a
    /// format-specific card such as "Word ke PDF". `None` accepts any of the
    /// three supported formats.
    pub expected: Option<libellus_core::OfficeFormat>,
    pub converter: String,
    pub output: String,
    /// True once the user has edited the output field, so typing an input path
    /// stops overwriting a destination they chose.
    pub output_edited: bool,
    pub keep_both: bool,
    pub notice: Option<String>,
}

impl OfficeForm {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            expected: None,
            converter: String::new(),
            output: String::new(),
            output_edited: false,
            keep_both: true,
            notice: None,
        }
    }
}

/// Fields for the direct text edit dialog (FR-93/FR-94).
///
/// `blocks` is the FR-92 paragraph model for the page, built from the text the
/// render worker extracted. The dialog never groups glyphs itself: it lists the
/// blocks core produced and stages one `EditSpec` for the next Save.
#[derive(Debug, Clone)]
pub struct TextEditForm {
    /// Output page number, 1-based.
    pub page: String,
    pub blocks: Vec<libellus_core::layout::Block>,
    /// True while the page's text extraction is in flight.
    pub loading: bool,
    /// The source page whose text produced `blocks`.
    pub source_index: Option<u32>,
    /// Index into `blocks` of the block being edited.
    pub selected: Option<usize>,
    pub text: String,
    /// Empty keeps the block's own size.
    pub font_size: String,
    /// Empty keeps the page's fill colour.
    pub colour: String,
    pub align: libellus_core::edit::TextAlign,
    /// Optional custom TrueType face: both fields or neither.
    pub font_name: String,
    pub font_path: String,
    pub notice: Option<String>,
}

impl TextEditForm {
    pub fn new() -> Self {
        Self {
            page: "1".to_string(),
            blocks: Vec::new(),
            loading: false,
            source_index: None,
            selected: None,
            text: String::new(),
            font_size: String::new(),
            colour: String::new(),
            align: libellus_core::edit::TextAlign::Left,
            font_name: String::new(),
            font_path: String::new(),
            notice: None,
        }
    }
}

/// Fields for the image edit dialog (FR-97).
///
/// `images` is the core inventory for the typed output page, read from the
/// first pinned source. Choosing a row fills the resource name; the remaining
/// fields are optional and at least one operation is required to stage.
#[derive(Debug, Clone)]
pub struct ImageEditForm {
    /// Output page number, 1-based.
    pub page: String,
    pub images: Vec<libellus_core::ImageInfo>,
    pub selected: Option<usize>,
    /// Resource name in the page's `/Resources /XObject`, without its slash.
    pub name: String,
    /// PNG or JPEG file that replaces the image object under the same id.
    pub replace_path: String,
    /// `left,top,right,bottom` in image pixels, top measured from the top.
    pub crop: String,
    /// Clockwise degrees, a multiple of 90. Empty or 0 means no rotation.
    pub rotate: String,
    /// `width,height` in points.
    pub resize: String,
    /// Percent 0..=100, written as a `0..=1` fraction.
    pub opacity: String,
    pub notice: Option<String>,
}

impl ImageEditForm {
    pub fn new() -> Self {
        Self {
            page: "1".to_string(),
            images: Vec::new(),
            selected: None,
            name: String::new(),
            replace_path: String::new(),
            crop: String::new(),
            rotate: String::new(),
            resize: String::new(),
            opacity: String::new(),
            notice: None,
        }
    }
}

/// Fields for the portfolio attachments dialog (FR-63).
///
/// `items` is what the open file already carries; additions are staged for the
/// next Save. Extraction writes the decoded bytes straight to a chosen path.
#[derive(Debug, Clone)]
pub struct AttachmentForm {
    pub items: Vec<libellus_core::AttachmentInfo>,
    pub selected: Option<usize>,
    /// Attachment name used for extraction, filled from the selected row.
    pub name: String,
    /// Destination path for the extracted bytes.
    pub extract_path: String,
    /// File to attach on the next Save.
    pub add_path: String,
    /// Attachment name for the added file; follows the file name until edited.
    pub add_name: String,
    pub add_name_edited: bool,
    pub notice: Option<String>,
}

impl AttachmentForm {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            selected: None,
            name: String::new(),
            extract_path: String::new(),
            add_path: String::new(),
            add_name: String::new(),
            add_name_edited: false,
            notice: None,
        }
    }
}

/// Fields for the screen-capture dialog.
///
/// Capture writes a scratch PNG through the core platform module; the output
/// and DPI are the two choices the user has to make before that image is
/// queued through `ImagesToPdf`. Keeping them as strings follows the other
/// file dialogs: a half-typed DPI is still an edit, not an accepted number.
#[derive(Debug, Clone)]
pub struct CaptureForm {
    pub output: String,
    pub dpi: String,
    pub notice: Option<String>,
}

impl CaptureForm {
    pub fn new() -> Self {
        Self {
            output: String::new(),
            dpi: libellus_core::limits::DEFAULT_EXPORT_DPI.to_string(),
            notice: None,
        }
    }
}

/// Fields for the scanner dialog.
///
/// `devices` is the platform's last answer, not a cached guess. An empty list
/// with no error is a real answer; a refusal keeps the list from the last
/// successful refresh and shows why the refresh failed. The three cleanup
/// flags are opt-in: a scan is written as captured unless one is ticked.
#[derive(Debug, Clone)]
pub struct ScanForm {
    pub devices: Vec<libellus_core::ScanDevice>,
    pub device: String,
    pub dpi: String,
    pub output: String,
    pub keep_both: bool,
    pub clean_deskew: bool,
    pub clean_despeckle: bool,
    pub clean_sharpen: bool,
    pub notice: Option<String>,
}

impl ScanForm {
    pub fn new() -> Self {
        Self {
            devices: Vec::new(),
            device: String::new(),
            dpi: libellus_core::DEFAULT_SCAN_DPI.to_string(),
            output: String::new(),
            keep_both: true,
            clean_deskew: false,
            clean_despeckle: false,
            clean_sharpen: false,
            notice: None,
        }
    }

    /// The cleanup steps the scan job will apply before the page is written.
    pub fn cleanup(&self) -> libellus_core::ScanCleanup {
        libellus_core::ScanCleanup {
            deskew: self.clean_deskew,
            despeckle: self.clean_despeckle,
            sharpen: self.clean_sharpen,
        }
    }
}

/// The three assistant operations that work without a network call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AssistantOperation {
    #[default]
    Summary,
    Ask,
    Translate,
}

impl AssistantOperation {
    pub const ALL: [AssistantOperation; 3] = [
        AssistantOperation::Summary,
        AssistantOperation::Ask,
        AssistantOperation::Translate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AssistantOperation::Summary => "Summarise",
            AssistantOperation::Ask => "Ask a question",
            AssistantOperation::Translate => "Translate",
        }
    }
}

/// Fields for the local document assistant.
///
/// The pack path is typed because this build has no folder picker. `languages`
/// is filled from the pack manifest when the pack is loaded, so the target list
/// is a fact read from the pack rather than a language count guessed by the UI.
#[derive(Debug, Clone)]
pub struct AssistantForm {
    pub operation: AssistantOperation,
    pub pack_dir: String,
    pub loaded_pack: String,
    pub languages: Vec<String>,
    pub target: String,
    pub question: String,
    pub summary_limit: String,
    pub report: String,
    pub notice: Option<String>,
}

impl AssistantForm {
    pub fn new() -> Self {
        Self {
            operation: AssistantOperation::Summary,
            pack_dir: String::new(),
            loaded_pack: String::new(),
            languages: Vec::new(),
            target: String::new(),
            question: String::new(),
            summary_limit: libellus_core::ai::summarize::DEFAULT_MAX_SENTENCES.to_string(),
            report: String::new(),
            notice: None,
        }
    }
}

/// Fields for the Print dialog.
///
/// The dialog produces one `PrintJob`. It does not spool a printer: the job is
/// written through `Materialisation.print` and the report says the OS print
/// dialog is the handoff point. Values stay as strings until submission so a
/// half-typed `2x` grid is still an edit, not an accepted N-up.
#[derive(Debug, Clone)]
pub struct PrintForm {
    pub sheet: String,
    pub orientation: String,
    pub nup: String,
    pub booklet: bool,
    pub marks: String,
    pub pages: String,
    pub output: String,
    pub notice: Option<String>,
}

impl PrintForm {
    pub fn new() -> Self {
        Self {
            sheet: libellus_core::print::SheetSize::A4.as_str().to_string(),
            orientation: libellus_core::print::Orientation::Portrait.as_str().to_string(),
            nup: "1x1".to_string(),
            booklet: false,
            marks: libellus_core::print::Marks::None.as_str().to_string(),
            pages: String::new(),
            output: String::new(),
            notice: None,
        }
    }
}

/// Fields for the offset preflight dialog.
///
/// The report is a rendered string, not a second copy of `Finding`: core owns
/// the findings and the sentence printed here is built from them once, at run
/// time. There is no renderer in this path, because every offset check reads the
/// page tree and resource dictionaries.
#[derive(Debug, Clone)]
pub struct PreflightForm {
    pub profile: String,
    pub min_dpi: String,
    pub report: String,
    pub notice: Option<String>,
}

impl PreflightForm {
    pub fn new() -> Self {
        Self {
            profile: libellus_core::PREFLIGHT_PROFILES[0].to_string(),
            min_dpi: String::new(),
            report: String::new(),
            notice: None,
        }
    }
}

/// Fields for the Compare dialog.
///
/// The report is a rendered string built from one core `CompareReport`; the
/// dialog never compares lines or pixels itself. Both files are read by the
/// render worker, which is the only owner of pdfium.
#[derive(Debug, Clone)]
pub struct CompareForm {
    pub first: String,
    pub second: String,
    pub report: String,
    pub notice: Option<String>,
}

impl CompareForm {
    pub fn new() -> Self {
        Self {
            first: String::new(),
            second: String::new(),
            report: String::new(),
            notice: None,
        }
    }
}

/// The six sections of the document-tools dialog.
///
/// They share a modal because all six stage writer instructions rather than
/// changing the page plan, and a separate window for each would make Save's
/// staging rules six places to remember. The section is the only thing that
/// chooses which fields are shown; the staged edits stay pending across
/// section switches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DocumentToolsSection {
    #[default]
    Layers,
    Bookmarks,
    Links,
    Fields,
    Redact,
    Sign,
}

impl DocumentToolsSection {
    pub const ALL: [DocumentToolsSection; 6] = [
        DocumentToolsSection::Layers,
        DocumentToolsSection::Bookmarks,
        DocumentToolsSection::Links,
        DocumentToolsSection::Fields,
        DocumentToolsSection::Redact,
        DocumentToolsSection::Sign,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DocumentToolsSection::Layers => "Layers",
            DocumentToolsSection::Bookmarks => "Bookmarks",
            DocumentToolsSection::Links => "Links",
            DocumentToolsSection::Fields => "Fields",
            DocumentToolsSection::Redact => "Redaction",
            DocumentToolsSection::Sign => "Sign",
        }
    }
}

/// Fields for the document-tools dialog.
///
/// Every geometric value stays a string until submission, as in Crop and
/// Markup: a half-typed rectangle is still an edit, not a number this state has
/// accepted. `inventory` is rendered text read from the pinned source; no
/// `lopdf` value is held by the window.
#[derive(Clone)]
pub struct DocumentToolsForm {
    pub section: DocumentToolsSection,
    pub inventory: String,
    pub notice: Option<String>,
    /// Layer names are matched exactly against the inventory.
    pub layer_name: String,
    pub layer_visible: bool,
    /// `all` or a 1-based page list receiving the `/Properties` entry.
    pub layer_pages: String,
    pub bookmark_title: String,
    pub bookmark_page: String,
    pub bookmark_parent: String,
    pub link_page: String,
    pub link_rect: [String; 4],
    /// `page` or `uri`.
    pub link_target_kind: String,
    pub link_target: String,
    pub field_name: String,
    pub field_value: String,
    /// `text`, `checkbox`, `dropdown`, `radio` or `pushbutton`.
    pub field_kind: String,
    pub field_page: String,
    pub field_rect: [String; 4],
    pub field_options: String,
    /// Push button only: the http/https URL its `/SubmitForm` action targets.
    pub field_submit_url: String,
    /// New field: refuse the Save while this field has no value.
    pub field_required: bool,
    /// New text field: maximum character count, empty for no limit.
    pub field_max_length: String,
    /// FR-104 calculation notation `target=expression` to stage next.
    pub calc_notation: String,
    /// Fields read from the pinned source by the last Fields inventory read;
    /// a calculation is checked against these plus the staged fields.
    pub fields: Vec<libellus_core::FieldInfo>,
    /// FR-103 candidates from the last detection run, in core's order.
    pub detect_candidates: Vec<libellus_core::FieldCandidate>,
    /// Ids of candidates chosen to become fields.
    pub detect_selected: std::collections::BTreeSet<u32>,
    /// True while detection waits for page text to be extracted.
    pub detect_loading: bool,
    /// Generation of the extraction request detection is waiting on.
    pub detect_generation: Option<u64>,
    /// Source pages whose text detection is still waiting for.
    pub detect_waiting: Vec<(libellus_core::source::SourceKey, u32)>,
    pub redact_page: String,
    pub redact_rect: [String; 4],
    pub redact_images: bool,
    /// `file` for a PKCS#12 file, `store` for the Windows certificate store.
    pub sign_source: String,
    /// Certificates read from the Windows Personal stores, as last loaded.
    pub sign_store_certs: Vec<libellus_certstore::StoreCertificate>,
    /// SHA-1 thumbprint of the chosen store certificate.
    pub sign_store_thumbprint: String,
    pub sign_cert: String,
    /// Held only for the current submission. The custom `Debug` omits it so a
    /// state dump cannot print a certificate password.
    pub sign_password: String,
    pub sign_page: String,
    pub sign_rect: [String; 4],
    pub sign_field: String,
    pub sign_name: String,
    pub sign_reason: String,
    pub sign_location: String,
    pub sign_date: String,
}

impl std::fmt::Debug for DocumentToolsForm {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DocumentToolsForm")
            .field("section", &self.section)
            .field("inventory", &self.inventory)
            .field("notice", &self.notice)
            .field("sign_password", &"****")
            .finish_non_exhaustive()
    }
}

impl Default for DocumentToolsForm {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentToolsForm {
    pub fn new() -> Self {
        Self {
            section: DocumentToolsSection::default(),
            inventory: String::new(),
            notice: None,
            layer_name: String::new(),
            layer_visible: true,
            layer_pages: "all".to_string(),
            bookmark_title: String::new(),
            bookmark_page: "1".to_string(),
            bookmark_parent: String::new(),
            link_page: "1".to_string(),
            link_rect: ["10".to_string(), "10".to_string(), "80".to_string(), "30".to_string()],
            link_target_kind: "page".to_string(),
            link_target: "1".to_string(),
            field_name: String::new(),
            field_value: String::new(),
            field_kind: "text".to_string(),
            field_page: "1".to_string(),
            field_rect: ["10".to_string(), "10".to_string(), "120".to_string(), "30".to_string()],
            field_options: String::new(),
            field_submit_url: String::new(),
            field_required: false,
            field_max_length: String::new(),
            calc_notation: String::new(),
            fields: Vec::new(),
            detect_candidates: Vec::new(),
            detect_selected: std::collections::BTreeSet::new(),
            detect_loading: false,
            detect_generation: None,
            detect_waiting: Vec::new(),
            redact_page: "1".to_string(),
            redact_rect: ["10".to_string(), "10".to_string(), "100".to_string(), "30".to_string()],
            redact_images: false,
            sign_source: "file".to_string(),
            sign_store_certs: Vec::new(),
            sign_store_thumbprint: String::new(),
            sign_cert: String::new(),
            sign_password: String::new(),
            sign_page: "1".to_string(),
            sign_rect: ["10".to_string(), "10".to_string(), "180".to_string(), "50".to_string()],
            sign_field: "Signature1".to_string(),
            sign_name: String::new(),
            sign_reason: String::new(),
            sign_location: String::new(),
            sign_date: String::new(),
        }
    }
}

/// Fields for the export dialog.
///
/// The format is kept as the CLI spelling so one parser decides what a typed
/// format means in both surfaces. A half-typed DPI or quality is still a string
/// here, not a number the state has accepted.
#[derive(Debug, Clone)]
pub struct ExportForm {
    pub format: String,
    pub output: String,
    pub pages: String,
    pub dpi: String,
    pub jpeg_quality: String,
    pub notice: Option<String>,
}

impl ExportForm {
    pub fn new() -> Self {
        Self {
            format: libellus_core::export::job::ExportFormat::Txt.as_str().to_string(),
            output: String::new(),
            pages: String::new(),
            dpi: libellus_core::limits::DEFAULT_EXPORT_DPI.to_string(),
            jpeg_quality: "85".to_string(),
            notice: None,
        }
    }
}

/// One row of the Batch dialog's result list (FR-70).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchFileResult {
    pub input: PathBuf,
    pub ok: bool,
    /// The path actually written, when the file succeeded.
    pub output: Option<PathBuf>,
    /// The worker's sentence, or the render worker's refusal.
    pub message: String,
}

/// Fields for the Batch dialog (FR-70).
///
/// `inputs` is one path per line because the shell has no native multi-file
/// picker; "Add open documents" fills it from the open tabs' origins. Values
/// stay strings until submission, like every other tool form, so a half-typed
/// DPI or quality is still an edit in progress.
#[derive(Debug, Clone)]
pub struct BatchForm {
    /// `convert` or `compress`, the same spellings the operation parser takes.
    pub operation: String,
    /// Convert format: docx, xlsx, tiff or pptx.
    pub format: String,
    pub dpi: String,
    /// Compress preset: web, print or archive.
    pub preset: String,
    /// Optional image quality, 1-100; empty keeps the preset's default.
    pub quality: String,
    /// One input path per line.
    pub inputs: String,
    pub out_dir: String,
    /// Rows from the last or current batch, in input order.
    pub results: Vec<BatchFileResult>,
    /// The completion line once the batch has finished.
    pub summary: Option<String>,
    /// True while the batch in `AppState::batch_run` is in flight.
    pub running: bool,
    /// A refusal from the form, shown in the dialog.
    pub notice: Option<String>,
}

impl BatchForm {
    pub fn new() -> Self {
        Self {
            operation: "convert".to_string(),
            format: libellus_core::export::job::ExportFormat::Docx
                .as_str()
                .to_string(),
            dpi: libellus_core::limits::DEFAULT_EXPORT_DPI.to_string(),
            preset: libellus_core::compress::CompressPreset::Web
                .as_str()
                .to_string(),
            quality: String::new(),
            inputs: String::new(),
            out_dir: String::new(),
            results: Vec::new(),
            summary: None,
            running: false,
            notice: None,
        }
    }
}

/// Fields for the OCR dialog (FR-15…FR-19, FR-107, FR-108).
///
/// Language codes are a comma-separated list because the engine loads and
/// merges one local pack per code; a blank page list means "pages with no text
/// layer", which the render worker resolves before it reads any pixels. Every
/// value stays a string until submission, like every other tool form.
#[derive(Debug, Clone)]
pub struct OcrForm {
    /// Comma- or space-separated language codes, e.g. `en, id`.
    pub languages: String,
    /// 1-based page list; blank means pages that have no text layer yet.
    pub pages: String,
    pub dpi: String,
    /// Folder holding imported language packs; blank searches the defaults.
    pub pack_root: String,
    /// Substitute face name written into `/BaseFont`.
    pub font_name: String,
    /// TrueType file for the invisible layer's substitute face.
    pub font_path: String,
    /// True writes render mode 0 so the layer is visible for alignment checks.
    pub show_layer: bool,
    /// Output copy written through the single write path.
    pub output: String,
    /// True while the recognition pass and its write are in flight.
    pub running: bool,
    /// What the render worker reported about the pass, while it runs.
    pub status: Option<String>,
    /// A refusal from the form or the worker, shown in the dialog.
    pub notice: Option<String>,
}

impl OcrForm {
    pub fn new() -> Self {
        Self {
            languages: "en".to_string(),
            pages: String::new(),
            dpi: libellus_core::limits::DEFAULT_OCR_DPI.to_string(),
            pack_root: String::new(),
            font_name: "OCR".to_string(),
            font_path: String::new(),
            show_layer: false,
            output: String::new(),
            running: false,
            status: None,
            notice: None,
        }
    }
}

/// Fields for the PDF/UA tagging dialog.
///
/// Alt texts are one per line and are matched to image draws in document
/// order; an empty line is kept as a missing Alt rather than replaced with a
/// guess. The output is always a copy: tagging changes the file and must never
/// replace the source the plan still references.
#[derive(Debug, Clone)]
pub struct UaForm {
    pub language: String,
    pub title: String,
    /// 1-based page list; blank means every page.
    pub pages: String,
    pub alts: String,
    pub output: String,
    pub keep_both: bool,
    pub running: bool,
    pub notice: Option<String>,
}

impl UaForm {
    pub fn new() -> Self {
        Self {
            language: "en".to_string(),
            title: String::new(),
            pages: String::new(),
            alts: String::new(),
            output: String::new(),
            keep_both: true,
            running: false,
            notice: None,
        }
    }
}

/// Fields for the cloud connector dialog.
///
/// No token lives here. The PKCE verifier and state are kept in `AppState`'s
/// pending authorization, not in this form and never in `settings.json`.
#[derive(Debug, Clone)]
pub struct CloudForm {
    pub provider: String,
    pub account: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub tenant: String,
    pub authorize_url: String,
    pub code: String,
    pub state: String,
    pub upload_path: String,
    pub download_dir: String,
    pub entries: Vec<libellus_net::RemoteEntry>,
    pub notice: Option<String>,
}

impl CloudForm {
    pub fn new() -> Self {
        Self {
            provider: libellus_net::ProviderKind::GoogleDrive.as_str().to_string(),
            account: String::new(),
            client_id: String::new(),
            redirect_uri: "libellus://callback".to_string(),
            tenant: String::new(),
            authorize_url: String::new(),
            code: String::new(),
            state: String::new(),
            upload_path: String::new(),
            download_dir: String::new(),
            entries: Vec::new(),
            notice: None,
        }
    }
}

/// The overlays the shell can mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    /// Path-based file open. No native picker dependency: the same field works
    /// on the desktop and in the browser preview.
    Open,
    /// Save or Save a copy. The same dialog with a different default path and
    /// origin rule, so there is one writer and one collision choice.
    Save,
    /// Insert pages from another file at a position in the plan.
    InsertPages,
    /// Password and permissions for the protected copy.
    Protect,
    /// A blank document from a page size and page count.
    NewDoc,
    /// The open file is encrypted; ask for its password.
    Password,
    /// Crop margins staged for the next save. Cropping changes the `/CropBox`
    /// only; the dialog says so because a crop is not a redaction.
    Crop,
    /// Markup form. A mark is staged in the plan and written on the next Save.
    Annotate,
    /// Watermarks, stamps, numbering, backgrounds and quick signatures. Every
    /// one is staged for the next Save, never written by the dialog itself.
    Overlay,
    /// Direct text edit: replace one paragraph block's words, face, size,
    /// colour and alignment. Staged for the next Save.
    EditText,
    /// Image edit: replace, crop, rotate, resize or set opacity on one placed
    /// image. Staged for the next Save.
    ImageEdit,
    /// Portfolio attachments: add, list and extract `/Names /EmbeddedFiles`.
    Attachments,
    /// Merge, split, compress, metadata and sanitise. Unlike Overlay these
    /// tools write a new file when their Run button is pressed.
    Tools,
    /// A saved PNG becomes one PDF page through `images_to_pdf`.
    Import,
    /// DOCX, XLSX or PPTX through a converter binary the user names (FR-109).
    Office,
    /// The session's notifications, opened from the topbar bell.
    Notifications,
    /// One scanner page becomes a PNG and then one PDF page through `images_to_pdf`.
    Scan,
    /// Text, raster and Office exports through the one export job model.
    Export,
    /// Batch convert and compress across a list of files (FR-70).
    Batch,
    /// Make a scanned document searchable with a local language pack
    /// (FR-15…FR-19, FR-108).
    Ocr,
    /// Structure tags, alt text and a reading-order tree written to a copy.
    Ua,
    /// Imposition to a print-ready PDF. The OS print dialog is a handoff, not
    /// a driver this application owns.
    Print,
    /// Read-only offset checks over the page tree.
    Preflight,
    /// Two-file text and pixel comparison on the render worker.
    Compare,
    /// Layers, bookmarks, links, form fields, redaction and certificate
    /// signatures. All six stage instructions for the next Save.
    DocumentTools,
    /// Local summary, question and translation from extracted text and a
    /// user-imported pack. No network call is made from this dialog.
    Assistant,
    /// Connector prerequisites and the service-backed client surfaces. It
    /// reports what is unavailable rather than offering a sign-in that is not
    /// wired.
    Connections,
    Shortcuts,
    Settings,
    Capture,
}

/// The design's sidebar destinations. The studio shell draws one of these in
/// the content area; `Editor` is the workspace with the open documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    Home,
    Files,
    Tools,
    Editor,
    Convert,
    Ocr,
    Sign,
    Forms,
    Protect,
    Ai,
    Cloud,
    Settings,
}

impl View {
    pub fn label(self) -> &'static str {
        match self {
            View::Home => "Beranda",
            View::Files => "File Saya",
            View::Tools => "Semua Alat",
            View::Editor => "Editor PDF",
            View::Convert => "Konversi",
            View::Ocr => "OCR",
            View::Sign => "Tanda Tangan",
            View::Forms => "Formulir",
            View::Protect => "Keamanan",
            View::Ai => "Asisten AI",
            View::Cloud => "Cloud & Kolaborasi",
            View::Settings => "Pengaturan",
        }
    }
}

/// Which panel the Settings view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPanel {
    General,
    Account,
    Appearance,
    Security,
    Shortcuts,
    About,
}

impl SettingsPanel {
    pub const ALL: [SettingsPanel; 6] = [
        SettingsPanel::General,
        SettingsPanel::Account,
        SettingsPanel::Appearance,
        SettingsPanel::Security,
        SettingsPanel::Shortcuts,
        SettingsPanel::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsPanel::General => "Umum",
            SettingsPanel::Account => "Akun",
            SettingsPanel::Appearance => "Tampilan",
            SettingsPanel::Security => "Keamanan",
            SettingsPanel::Shortcuts => "Pintasan",
            SettingsPanel::About => "Tentang",
        }
    }
}

/// The studio shell's own state: which view is showing, whether the sidebar is
/// collapsed, and the few fields a view keeps between visits.
#[derive(Debug, Clone)]
pub struct StudioState {
    pub view: View,
    pub sidebar_collapsed: bool,
    pub settings_panel: SettingsPanel,
    /// The AI view's question box and last answer.
    pub ai_question: String,
    pub ai_answer: Option<String>,
    /// A transient message shown bottom-right; cleared by the next action.
    pub toast: Option<String>,
    /// Certificates read from the Windows certificate store for the Security
    /// panel, or the reason they could not be read. `None` means not loaded.
    pub security_certs: Option<Result<Vec<libellus_certstore::StoreCertificate>, String>>,
}

impl StudioState {
    pub fn new() -> Self {
        Self {
            view: View::Home,
            sidebar_collapsed: false,
            settings_panel: SettingsPanel::General,
            ai_question: String::new(),
            ai_answer: None,
            toast: None,
            security_certs: None,
        }
    }
}

#[derive(Debug)]
pub struct UiState {
    pub mode: Mode,
    /// The studio shell: sidebar view and its own fields.
    pub studio: StudioState,
    pub modal: Option<Modal>,
    pub palette: PaletteState,
    /// The find bar is not a modal: the page stays visible and scrollable while
    /// the scan streams results into the inspector.
    pub find: FindState,
    /// The control to give focus back to when the current overlay closes.
    pub return_focus: Option<egui::Id>,
    pub rail_visible: bool,
    pub inspector_visible: bool,
    /// The path in the Open dialog, seeded from the last directory used.
    pub open_path: String,
    /// A bad path typed into the Open dialog, kept until the next attempt.
    pub open_notice: Option<String>,
    /// The path in the Save dialog, seeded from the tab's origin or stem.
    pub save_path: String,
    /// Whether the Save dialog was opened by Save a copy.
    pub save_copy: bool,
    /// What the Save dialog does when the destination exists.
    pub save_policy: CollisionPolicy,
    /// A bad path typed into the Save dialog.
    pub save_notice: Option<String>,
    /// The last progress report from the running job, cleared on `JobDone`.
    pub progress: Option<Progress>,
    /// 1-based page numbers typed into the Crop dialog, e.g. `1,3-5`.
    pub crop_pages: String,
    pub crop_left: String,
    pub crop_top: String,
    pub crop_right: String,
    pub crop_bottom: String,
    /// Reset crops the listed pages back to their media boxes.
    pub crop_reset: bool,
    /// A bad page list or margin typed into the Crop dialog.
    pub crop_notice: Option<String>,
    /// Comment panel controls. `comment_state` is `None` for all, `Some(true)`
    /// for resolved and `Some(false)` for open comments.
    pub comment_sort: SortKey,
    pub comment_author: String,
    pub comment_state: Option<bool>,
    /// The comment being edited, and the two editable fields. `None` means no
    /// row is open; the fields stay so a cancelled edit leaves no stale text.
    pub comment_edit_nm: Option<String>,
    pub comment_edit_author: String,
    pub comment_edit_body: String,
    /// Markup form. Geometry is in unrotated PDF points, and `annotate_centre`
    /// avoids making the user type it for a page-sized placement.
    pub annotate_pages: String,
    pub annotate_kind: MarkKind,
    pub annotate_colour: String,
    pub annotate_opacity: String,
    pub annotate_author: String,
    pub annotate_contents: String,
    pub annotate_centre: bool,
    pub annotate_rect: [String; 4],
    pub annotate_notice: Option<String>,
    /// True while drags on the page place marks instead of reading pages.
    pub annotate_drawing: bool,
    /// A drag in progress while `annotate_drawing` is on.
    pub mark_capture: MarkCapture,
    /// The one overlay dialog's fields, kept between openings so a correction
    /// does not start from an empty form.
    pub overlay: OverlayForm,
    /// Direct text edit dialog's page, blocks and fields.
    pub text_edit: TextEditForm,
    /// Image edit dialog's page, inventory and fields.
    pub image_edit: ImageEditForm,
    /// Portfolio attachments dialog's list, fields and notice.
    pub attachments: AttachmentForm,
    /// The one Tools dialog's fields, kept between tool switches so a path typed
    /// for a merge is still there after checking a split range.
    pub tools: ToolsForm,
    /// One insertion queued from the Insert pages dialog, awaiting its file.
    pub insert_pages: InsertPagesForm,
    pub protect: ProtectForm,
    pub new_doc: NewDocForm,
    pub password: PasswordForm,
    pub import: ImportForm,
    pub office: OfficeForm,
    pub capture: CaptureForm,
    pub scan: ScanForm,
    pub export: ExportForm,
    /// The Batch dialog's fields, rows and running state (FR-70).
    pub batch: BatchForm,
    /// The OCR dialog's fields and running state (FR-15…FR-19, FR-108).
    pub ocr: OcrForm,
    /// The PDF/UA dialog's fields and running state.
    pub ua: UaForm,
    /// The cloud connector dialog's fields. Tokens stay in the keychain seam.
    pub cloud: CloudForm,
    /// The session's notification log behind the topbar bell.
    pub notifications: NotificationCenter,
    pub print: PrintForm,
    pub preflight: PreflightForm,
    pub compare: CompareForm,
    pub document_tools: DocumentToolsForm,
    pub assistant: AssistantForm,
    /// The last refusal, kept until a command runs.
    ///
    /// A shortcut pressed on a disabled command has to say something, or it is
    /// indistinguishable from a broken key. The palette shows the reason under the
    /// row, and this is the same sentence for the same press made from the toolbar
    /// or the keyboard. It is not a toast: a toast has a duration, and a reason the
    /// user did not finish reading is a reason that was not shown.
    pub notice: Option<String>,
}

impl UiState {
    pub fn new(prefs: &Settings) -> Self {
        Self {
            mode: Mode::Pages,
            studio: StudioState::new(),
            modal: None,
            palette: PaletteState::default(),
            find: FindState::default(),
            return_focus: None,
            rail_visible: prefs.rail_visible,
            inspector_visible: prefs.inspector_visible,
            open_path: prefs
                .last_open_dir
                .as_ref()
                .map(|dir| dir.to_string_lossy().to_string())
                .unwrap_or_default(),
            open_notice: None,
            save_path: String::new(),
            save_copy: false,
            save_policy: CollisionPolicy::KeepBoth,
            save_notice: None,
            progress: None,
            crop_pages: String::new(),
            crop_left: String::new(),
            crop_top: String::new(),
            crop_right: String::new(),
            crop_bottom: String::new(),
            crop_reset: false,
            crop_notice: None,
            comment_sort: SortKey::Page,
            comment_author: prefs.profile_name.trim().to_string(),
            comment_state: None,
            comment_edit_nm: None,
            comment_edit_author: String::new(),
            comment_edit_body: String::new(),
            annotate_pages: String::new(),
            annotate_kind: MarkKind::Note,
            annotate_colour: libellus_core::annot::Rgb::HIGHLIGHT_YELLOW.to_hex(),
            annotate_opacity: "0.4".to_string(),
            annotate_author: prefs.profile_name.trim().to_string(),
            annotate_contents: String::new(),
            annotate_centre: true,
            annotate_rect: ["0".to_string(), "0".to_string(), "20".to_string(), "20".to_string()],
            annotate_notice: None,
            annotate_drawing: false,
            mark_capture: MarkCapture::default(),
            overlay: OverlayForm::new(),
            text_edit: TextEditForm::new(),
            image_edit: ImageEditForm::new(),
            attachments: AttachmentForm::new(),
            tools: ToolsForm::new(),
            insert_pages: InsertPagesForm::new(),
            protect: ProtectForm::new(),
            new_doc: NewDocForm::new(),
            password: PasswordForm::new(),
            import: ImportForm::new(),
            office: OfficeForm::new(),
            capture: CaptureForm::new(),
            scan: ScanForm::new(),
            export: ExportForm::new(),
            batch: BatchForm::new(),
            ocr: OcrForm::new(),
            ua: UaForm::new(),
            cloud: CloudForm::new(),
            notifications: NotificationCenter::default(),
            print: PrintForm::new(),
            preflight: PreflightForm::new(),
            compare: CompareForm::new(),
            document_tools: DocumentToolsForm::new(),
            assistant: AssistantForm::new(),
            notice: None,
        }
    }

    /// Opens `modal`, remembering `focus` as the control to return to.
    ///
    /// A second open of the same modal is not a toggle: a shortcut pressed while
    /// the sheet is up should leave it up, not flash it closed and open again,
    /// which is what the user would see if this overwrote `return_focus` with the
    /// id of the overlay's own button.
    pub fn open_modal(&mut self, modal: Modal, focus: Option<egui::Id>) {
        if self.modal == Some(modal) {
            return;
        }
        self.modal = Some(modal);
        self.return_focus = focus;
    }

    /// Closes the open modal and returns the id to focus.
    pub fn close_modal(&mut self) -> Option<egui::Id> {
        self.modal = None;
        self.return_focus.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_modal_remembers_the_control_that_opened_it() {
        let mut ui = UiState::new(&Settings::default());
        let invoker = egui::Id::new("toolbar-shortcuts");

        ui.open_modal(Modal::Shortcuts, Some(invoker));
        assert_eq!(ui.modal, Some(Modal::Shortcuts));
        assert_eq!(ui.close_modal(), Some(invoker));
        assert_eq!(ui.modal, None);
        assert_eq!(ui.close_modal(), None, "a second close returns nothing");
    }

    #[test]
    fn opening_the_open_modal_again_keeps_the_original_focus_target() {
        let mut ui = UiState::new(&Settings::default());
        let invoker = egui::Id::new("toolbar-shortcuts");
        ui.open_modal(Modal::Shortcuts, Some(invoker));
        ui.open_modal(Modal::Shortcuts, Some(egui::Id::new("inside-the-sheet")));
        assert_eq!(ui.close_modal(), Some(invoker));
    }

    #[test]
    fn a_different_modal_replaces_the_open_one_and_its_focus_target() {
        let mut ui = UiState::new(&Settings::default());
        ui.open_modal(Modal::Shortcuts, Some(egui::Id::new("a")));
        ui.open_modal(Modal::Settings, Some(egui::Id::new("b")));
        assert_eq!(ui.modal, Some(Modal::Settings));
        assert_eq!(ui.close_modal(), Some(egui::Id::new("b")));
    }

    #[test]
    fn find_navigation_wraps_and_stays_put_when_there_are_no_results() {
        let mut find = FindState::default();
        assert!(!find.move_current(1));
        assert!(!find.move_current(-1));

        find.hits = vec![
            FindHit {
                page: 1,
                rect: PdfRect::new(0.0, 0.0, 1.0, 1.0),
                snippet: "first".to_string(),
            },
            FindHit {
                page: 3,
                rect: PdfRect::new(0.0, 0.0, 1.0, 1.0),
                snippet: "second".to_string(),
            },
        ];
        assert!(find.move_current(1));
        assert_eq!(find.current, 1);
        assert_eq!(find.current_hit().map(|hit| hit.page), Some(3));
        assert!(find.move_current(1));
        assert_eq!(find.current, 0, "the next button continues from the first result");
        assert!(find.move_current(-1));
        assert_eq!(find.current, 1, "the previous button wraps from the first to the last");
    }

    #[test]
    fn the_rail_and_inspector_start_from_the_stored_preference() {
        let mut prefs = Settings::default();
        prefs.rail_visible = false;
        let ui = UiState::new(&prefs);
        assert!(!ui.rail_visible);
        assert!(ui.inspector_visible);
        assert_eq!(ui.mode, Mode::Pages);
    }
}
