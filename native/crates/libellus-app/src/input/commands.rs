//! One registry entry per product command.
//!
//! The registry is the only place a command's label, category, chord and
//! availability are written down. The palette, the toolbar, the shortcut sheet and
//! the keyboard all read it, so a command that is missing here is missing
//! everywhere and cannot be half-added (`native/docs/ARCHITECTURE.md` §2.4:
//! "Palette, toolbar, menus and shortcuts all resolve here").
//!
//! **Availability is two questions, not one.** The first is the product's: is
//! there a document, a selection, something to undo. The second is this build's:
//! does the surface that runs the command exist yet. They are separate fields
//! because a command can be unavailable for either reason and the reason shown has
//! to be the true one — "Select at least one page" when nothing is selected, and
//! "Page rotation arrives with Organize" when something is. Collapsing them into
//! one predicate would make one of the two answers a lie.
//!
//! **Every command the product has is here, including the ones that cannot run.**
//! A command omitted until its dialog exists is a command the palette cannot tell
//! the user about, and `docs/PRD.md` R-32 is explicit that unavailable commands are
//! shown disabled with a reason rather than hidden. `pending` names the task that
//! brings the surface, so the disabled row is a schedule and not an apology.
//!
//! Table order is dispatch order: the keyboard takes the first *enabled* command
//! whose chord matches, which is what lets `Ctrl+R` mean the view in Pages mode and
//! the selected pages in Organize.

use libellus_core::pdf::encrypt::{PermissionAction, PermissionSet};

use crate::input::shortcuts::ShortcutId;

/// A command's stable identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandId {
    Open,
    Capture,
    Scan,
    Save,
    SaveCopy,
    Print,
    Preflight,
    Compare,
    DocumentTools,
    Assistant,
    Connections,
    CloseTab,
    Quit,
    Undo,
    Redo,
    Organize,
    Reading,
    RotatePageClockwise,
    RotatePageCounterClockwise,
    DeletePages,
    DuplicatePages,
    ExtractPages,
    MovePagesLeft,
    MovePagesRight,
    ReversePages,
    InsertPages,
    CropPages,
    Annotate,
    Overlay,
    EditText,
    EditImage,
    Attachments,
    Comments,
    ZoomIn,
    ZoomOut,
    ZoomFitWidth,
    RotateViewClockwise,
    RotateViewCounterClockwise,
    NextTab,
    PreviousTab,
    SelectText,
    Search,
    Merge,
    Split,
    Compress,
    Batch,
    Metadata,
    Sanitise,
    Tools,
    Ocr,
    Ua,
    ImportImage,
    ImportOffice,
    ExportText,
    ExportImage,
    Palette,
    Shortcuts,
    Settings,
    Notifications,
}

impl CommandId {
    /// Every id, so a test can prove the table is complete.
    #[allow(dead_code)]
    pub const ALL: [CommandId; 59] = [
        CommandId::Open,
        CommandId::Capture,
        CommandId::Scan,
        CommandId::Save,
        CommandId::SaveCopy,
        CommandId::Print,
        CommandId::Preflight,
        CommandId::Compare,
        CommandId::DocumentTools,
        CommandId::Assistant,
        CommandId::Connections,
        CommandId::CloseTab,
        CommandId::Quit,
        CommandId::Undo,
        CommandId::Redo,
        CommandId::Organize,
        CommandId::Reading,
        CommandId::RotatePageClockwise,
        CommandId::RotatePageCounterClockwise,
        CommandId::DeletePages,
        CommandId::DuplicatePages,
        CommandId::ExtractPages,
        CommandId::MovePagesLeft,
        CommandId::MovePagesRight,
        CommandId::ReversePages,
        CommandId::InsertPages,
        CommandId::CropPages,
        CommandId::Annotate,
        CommandId::Overlay,
        CommandId::EditText,
        CommandId::EditImage,
        CommandId::Attachments,
        CommandId::Comments,
        CommandId::ZoomIn,
        CommandId::ZoomOut,
        CommandId::ZoomFitWidth,
        CommandId::RotateViewClockwise,
        CommandId::RotateViewCounterClockwise,
        CommandId::NextTab,
        CommandId::PreviousTab,
        CommandId::SelectText,
        CommandId::Search,
        CommandId::Merge,
        CommandId::Split,
        CommandId::Compress,
        CommandId::Batch,
        CommandId::Metadata,
        CommandId::Sanitise,
        CommandId::Tools,
        CommandId::Ocr,
        CommandId::Ua,
        CommandId::ImportImage,
        CommandId::ImportOffice,
        CommandId::ExportText,
        CommandId::ExportImage,
        CommandId::Palette,
        CommandId::Shortcuts,
        CommandId::Settings,
        CommandId::Notifications,
    ];
}

/// The palette's grouping and the sheet's sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    File,
    Edit,
    View,
    Pages,
    Tools,
    Export,
    App,
    Help,
}

impl Category {
    /// The order the shortcut sheet lists them in: the order the work happens.
    pub const ALL: [Category; 8] = [
        Category::File,
        Category::Edit,
        Category::View,
        Category::Pages,
        Category::Tools,
        Category::Export,
        Category::App,
        Category::Help,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::File => "File",
            Category::Edit => "Edit",
            Category::View => "View",
            Category::Pages => "Pages",
            Category::Tools => "Tools",
            Category::Export => "Export",
            Category::App => "Application",
            Category::Help => "Help",
        }
    }
}

/// The product's own availability question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Always,
    NeedsDocument,
    NeedsSelection,
    NeedsEditableDocument,
    NeedsEditableSelection,
    /// The document's permissions must allow this action (FR-66).
    Permits(PermissionAction),
    CanUndo,
    CanRedo,
}

/// What the registry needs to know about the moment it is asked.
///
/// `has_page_selection` is read from the active tab, so a page command is enabled
/// only when identities in that document are selected. `document_editable` is
/// still true for a document this build built itself, because no `DocInfo` has
/// been read from a file yet. `permissions` defaults to everything allowed; no
/// opened file has had its permissions read into the context yet, so it too is
/// filled at the one place that builds this struct in `state/mod.rs`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommandContext {
    pub document_open: bool,
    pub has_page_selection: bool,
    pub document_editable: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub dirty: bool,
    /// What the open document's encryption permissions allow (FR-66). A denied
    /// print, copy or edit disables the matching commands with the denial's own
    /// reason, so the app honours the permissions instead of merely writing them.
    pub permissions: PermissionSet,
}

/// Whether a command can run, and why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Enabled,
    Disabled {
        reason: &'static str,
        /// The task that brings the surface, when the reason is that it does not
        /// exist yet. `None` for a state the user can change themselves.
        arrives_with: Option<&'static str>,
    },
}

impl Availability {
    pub const ENABLED: Availability = Availability::Enabled;

    pub const fn blocked(reason: &'static str) -> Self {
        Availability::Disabled {
            reason,
            arrives_with: None,
        }
    }

    pub const fn later(reason: &'static str, task: &'static str) -> Self {
        Availability::Disabled {
            reason,
            arrives_with: Some(task),
        }
    }

    pub fn is_enabled(self) -> bool {
        matches!(self, Availability::Enabled)
    }

    pub fn reason(self) -> Option<&'static str> {
        match self {
            Availability::Enabled => None,
            Availability::Disabled { reason, .. } => Some(reason),
        }
    }

    pub fn arrives_with(self) -> Option<&'static str> {
        match self {
            Availability::Enabled => None,
            Availability::Disabled { arrives_with, .. } => arrives_with,
        }
    }

    /// The one line a disabled row shows.
    ///
    /// Both halves on one line because the palette shows a single muted sentence
    /// under the row: "Page rotation arrives with Organize (T-35)." A reason
    /// without its task is a dead end; a task without its reason is a build note
    /// leaking into the interface.
    pub fn message(self) -> Option<String> {
        match self {
            Availability::Enabled => None,
            Availability::Disabled { reason, arrives_with } => Some(match arrives_with {
                Some(task) => format!("{reason} ({task})"),
                None => reason.to_string(),
            }),
        }
    }
}

impl Rule {
    pub fn evaluate(self, context: &CommandContext) -> Availability {
        match self {
            Rule::Always => Availability::ENABLED,
            Rule::NeedsDocument => {
                if context.document_open {
                    Availability::ENABLED
                } else {
                    Availability::blocked("Open a document first.")
                }
            }
            Rule::NeedsSelection => {
                if !context.document_open {
                    Availability::blocked("Open a document first.")
                } else if !context.has_page_selection {
                    Availability::blocked("Select at least one page.")
                } else {
                    Availability::ENABLED
                }
            }
            Rule::NeedsEditableDocument => {
                if !context.document_open {
                    Availability::blocked("Open a document first.")
                } else if !context.document_editable {
                    // PRD v1.1 §3.1: a document whose permissions forbid
                    // modification disables the tools with this sentence, and it
                    // is the same sentence here rather than a second phrasing.
                    Availability::blocked("This document does not permit changes.")
                } else if let Some(reason) = context.permissions.denial(PermissionAction::Edit) {
                    Availability::blocked(reason)
                } else {
                    Availability::ENABLED
                }
            }
            Rule::NeedsEditableSelection => {
                if !context.document_open {
                    Availability::blocked("Open a document first.")
                } else if !context.has_page_selection {
                    Availability::blocked("Select at least one page.")
                } else if !context.document_editable {
                    Availability::blocked("This document does not permit changes.")
                } else if let Some(reason) = context.permissions.denial(PermissionAction::Edit) {
                    Availability::blocked(reason)
                } else {
                    Availability::ENABLED
                }
            }
            Rule::Permits(action) => {
                if !context.document_open {
                    Availability::blocked("Open a document first.")
                } else if let Some(reason) = context.permissions.denial(action) {
                    Availability::blocked(reason)
                } else {
                    Availability::ENABLED
                }
            }
            Rule::CanUndo => {
                if context.can_undo {
                    Availability::ENABLED
                } else {
                    Availability::blocked("There is nothing to undo.")
                }
            }
            Rule::CanRedo => {
                if context.can_redo {
                    Availability::ENABLED
                } else {
                    Availability::blocked("There is nothing to redo.")
                }
            }
        }
    }
}

/// The surface a command needs, and the task that brings it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    pub reason: &'static str,
    pub task: &'static str,
}

/// One command.
#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub id: CommandId,
    pub label: &'static str,
    pub category: Category,
    /// The default chord. `None` means the palette and the toolbar are the only
    /// ways in, which is the truth for the tool dialogs — the PRD binds no key to
    /// Merge or to Crop.
    pub shortcut: Option<ShortcutId>,
    pub rule: Rule,
    /// `None` when the shell can run the command today.
    pub pending: Option<Pending>,
}

impl CommandSpec {
    /// The product rule first, then the build's own gap.
    ///
    /// In that order because the product question is the one the user can answer:
    /// telling someone that "Page rotation arrives with Organize" while they also
    /// have nothing selected is true but useless, and the selection is the thing
    /// they will need to fix anyway.
    pub fn availability(&self, context: &CommandContext) -> Availability {
        match self.rule.evaluate(context) {
            Availability::Enabled => match self.pending {
                Some(pending) => Availability::later(pending.reason, pending.task),
                None => Availability::ENABLED,
            },
            disabled => disabled,
        }
    }
}

/// The registry.
///
/// A `static` rather than a `const` so `spec` can return a reference into it: a
/// `const` array is a value, and borrowing one yields a reference into a temporary
/// that dies at the end of the expression.
pub static COMMANDS: [CommandSpec; 59] = [
    CommandSpec {
        id: CommandId::Open,
        label: "Open file",
        category: Category::File,
        shortcut: Some(ShortcutId::Open),
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Capture,
        label: "Capture screen",
        category: Category::File,
        shortcut: None,
        rule: Rule::Always,
        // The OS utility now produces a scratch PNG, which enters the same
        // images-to-PDF job as a saved image. A missing utility is reported by
        // the command itself with its name, not hidden as an unavailable row.
        pending: None,
    },
    CommandSpec {
        id: CommandId::Scan,
        label: "Scan a page",
        category: Category::File,
        shortcut: None,
        // Listing and scanning need no open document. An unwired platform
        // refuses inside the dialog with the API's name.
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Save,
        label: "Save",
        category: Category::File,
        shortcut: Some(ShortcutId::Save),
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::SaveCopy,
        label: "Save a copy",
        category: Category::File,
        shortcut: Some(ShortcutId::SaveCopy),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Print,
        label: "Print",
        category: Category::File,
        shortcut: None,
        // FR-66: a document whose permissions deny printing shows this command
        // disabled with the denial's own sentence, not hidden.
        rule: Rule::Permits(PermissionAction::Print),
        pending: None,
    },
    CommandSpec {
        id: CommandId::Preflight,
        label: "Preflight for offset",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Compare,
        label: "Compare files",
        category: Category::Tools,
        shortcut: None,
        // Two typed paths are enough: the dialog seeds the first from the
        // active tab when there is one, but it also opens from Home.
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::DocumentTools,
        label: "Document tools",
        category: Category::Tools,
        shortcut: None,
        // Every section stages writer instructions for an open document, so a
        // layer toggle or a bookmark cannot be staged against nothing.
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Assistant,
        label: "Document assistant",
        category: Category::Tools,
        shortcut: None,
        // The dialog reads extracted text from the open tab and a pack the
        // user imported. With no document there is nothing to summarise, ask
        // about or translate.
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Connections,
        label: "Cloud and services",
        category: Category::App,
        shortcut: None,
        // This surface reports prerequisites and client-only status. It does
        // not sign in, send telemetry or open a socket.
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::CloseTab,
        label: "Close tab",
        category: Category::File,
        shortcut: Some(ShortcutId::CloseTab),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Quit,
        label: "Quit Libellus",
        category: Category::File,
        shortcut: Some(ShortcutId::Quit),
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Undo,
        label: "Undo",
        category: Category::Edit,
        shortcut: Some(ShortcutId::Undo),
        rule: Rule::CanUndo,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Redo,
        label: "Redo",
        category: Category::Edit,
        shortcut: Some(ShortcutId::Redo),
        rule: Rule::CanRedo,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Organize,
        label: "Organize pages",
        category: Category::Pages,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Reading,
        label: "Back to reading",
        category: Category::Pages,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    // The rotate pair comes before the view pair on purpose: same chords, and the
    // page command is the more specific one. See the module note on table order.
    CommandSpec {
        id: CommandId::RotatePageClockwise,
        label: "Rotate pages clockwise",
        category: Category::Pages,
        shortcut: Some(ShortcutId::RotatePageClockwise),
        rule: Rule::NeedsEditableSelection,
        pending: None,
    },
    CommandSpec {
        id: CommandId::RotatePageCounterClockwise,
        label: "Rotate pages counter-clockwise",
        category: Category::Pages,
        shortcut: Some(ShortcutId::RotatePageCounterClockwise),
        rule: Rule::NeedsEditableSelection,
        pending: None,
    },
    CommandSpec {
        id: CommandId::DeletePages,
        label: "Delete pages",
        category: Category::Pages,
        shortcut: Some(ShortcutId::DeletePages),
        rule: Rule::NeedsEditableSelection,
        pending: None,
    },
    CommandSpec {
        id: CommandId::DuplicatePages,
        label: "Duplicate pages",
        category: Category::Pages,
        shortcut: Some(ShortcutId::DuplicatePages),
        rule: Rule::NeedsSelection,
        pending: None,
    },
    CommandSpec {
        id: CommandId::ExtractPages,
        label: "Extract pages",
        category: Category::Pages,
        shortcut: Some(ShortcutId::ExtractPages),
        rule: Rule::NeedsSelection,
        pending: None,
    },
    CommandSpec {
        id: CommandId::MovePagesLeft,
        label: "Move pages left",
        category: Category::Pages,
        shortcut: None,
        rule: Rule::NeedsEditableSelection,
        pending: None,
    },
    CommandSpec {
        id: CommandId::MovePagesRight,
        label: "Move pages right",
        category: Category::Pages,
        shortcut: None,
        rule: Rule::NeedsEditableSelection,
        pending: None,
    },
    CommandSpec {
        id: CommandId::ReversePages,
        label: "Reverse selected pages",
        category: Category::Pages,
        shortcut: None,
        rule: Rule::NeedsEditableSelection,
        pending: None,
    },
    CommandSpec {
        id: CommandId::InsertPages,
        label: "Insert pages from file",
        category: Category::Pages,
        shortcut: None,
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::CropPages,
        label: "Crop pages",
        category: Category::Pages,
        shortcut: None,
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Annotate,
        label: "Add markup",
        category: Category::Edit,
        shortcut: None,
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Overlay,
        label: "Watermark / stamp",
        category: Category::Edit,
        shortcut: None,
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::EditText,
        label: "Edit text",
        category: Category::Edit,
        shortcut: None,
        // A staged replacement is written by Save, so a read-only document
        // must not offer it.
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::EditImage,
        label: "Edit image",
        category: Category::Edit,
        shortcut: None,
        // An image edit is staged for Save, so a read-only document must not
        // offer it.
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Attachments,
        label: "Attachments",
        category: Category::Tools,
        shortcut: None,
        // Listing and extracting read the open document; additions are staged
        // for Save, which a read-only document already disables.
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Comments,
        label: "Comments panel",
        category: Category::View,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::ZoomIn,
        label: "Zoom in",
        category: Category::View,
        shortcut: Some(ShortcutId::ZoomIn),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::ZoomOut,
        label: "Zoom out",
        category: Category::View,
        shortcut: Some(ShortcutId::ZoomOut),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::ZoomFitWidth,
        label: "Fit width",
        category: Category::View,
        shortcut: Some(ShortcutId::ZoomFitWidth),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::RotateViewClockwise,
        label: "Rotate view clockwise",
        category: Category::View,
        shortcut: Some(ShortcutId::RotateViewClockwise),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::RotateViewCounterClockwise,
        label: "Rotate view counter-clockwise",
        category: Category::View,
        shortcut: Some(ShortcutId::RotateViewCounterClockwise),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::NextTab,
        label: "Next tab",
        category: Category::App,
        shortcut: Some(ShortcutId::NextTab),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::PreviousTab,
        label: "Previous tab",
        category: Category::App,
        shortcut: Some(ShortcutId::PreviousTab),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::SelectText,
        label: "Select text",
        category: Category::View,
        shortcut: None,
        // Selecting text is the copy permission's subject: FR-66 names text
        // selection among the commands a denied copy disables.
        rule: Rule::Permits(PermissionAction::Copy),
        pending: None,
    },
    CommandSpec {
        id: CommandId::Search,
        label: "Find in document",
        category: Category::View,
        shortcut: Some(ShortcutId::Search),
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Merge,
        label: "Merge files",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Split,
        label: "Split document",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Compress,
        label: "Compress",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Batch,
        label: "Batch convert and compress",
        category: Category::Tools,
        shortcut: None,
        // A batch works on files by path, so it needs no open document. The
        // dialog seeds its list from the open tabs when there are any.
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Metadata,
        label: "Edit metadata",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::NeedsEditableDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Sanitise,
        label: "Sanitise before sharing",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Tools,
        label: "Tools",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Ocr,
        label: "Make searchable (OCR)",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Ua,
        label: "Make accessible (PDF/UA)",
        category: Category::Tools,
        shortcut: None,
        rule: Rule::NeedsDocument,
        pending: None,
    },
    CommandSpec {
        id: CommandId::ImportImage,
        label: "Import image",
        category: Category::File,
        shortcut: None,
        // A saved PNG can become a new document without opening one first.
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::ImportOffice,
        label: "Import Office file (DOCX, XLSX, PPTX)",
        category: Category::File,
        shortcut: None,
        // An Office file becomes a new PDF without a document open first. A
        // missing converter or an unsupported format is reported inside the
        // dialog with its own sentence.
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::ExportText,
        label: "Export",
        category: Category::Export,
        shortcut: None,
        // Extracting text is what the copy permission restricts (FR-66).
        rule: Rule::Permits(PermissionAction::Copy),
        pending: None,
    },
    CommandSpec {
        id: CommandId::ExportImage,
        label: "Export as image",
        category: Category::Export,
        shortcut: None,
        // Extracting graphics is what the copy permission restricts (FR-66).
        rule: Rule::Permits(PermissionAction::Copy),
        pending: None,
    },
    CommandSpec {
        id: CommandId::Palette,
        label: "Command palette",
        category: Category::App,
        shortcut: Some(ShortcutId::Palette),
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Shortcuts,
        label: "Keyboard shortcuts",
        category: Category::Help,
        shortcut: Some(ShortcutId::Shortcuts),
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Notifications,
        label: "Notifications",
        category: Category::App,
        shortcut: None,
        rule: Rule::Always,
        pending: None,
    },
    CommandSpec {
        id: CommandId::Settings,
        label: "Settings",
        category: Category::App,
        shortcut: Some(ShortcutId::Settings),
        rule: Rule::Always,
        pending: None,
    },
];

/// Every command, in dispatch order.
pub fn all() -> &'static [CommandSpec] {
    &COMMANDS
}

/// The entry for `id`.
///
/// The `expect` is a claim the registry test below makes true: every variant of
/// `CommandId` appears exactly once. Returning `Option` instead would push a
/// "command not found" branch into every caller to cover a bug that a test already
/// catches at build time.
pub fn spec(id: CommandId) -> &'static CommandSpec {
    COMMANDS
        .iter()
        .find(|command| command.id == id)
        .expect("every CommandId has exactly one registry entry")
}

/// The label for a command, for a caller that has an id and nothing else.
pub fn label(id: CommandId) -> &'static str {
    spec(id).label
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::shortcuts;
    use std::collections::HashSet;

    fn open_document() -> CommandContext {
        CommandContext {
            document_open: true,
            has_page_selection: false,
            document_editable: true,
            can_undo: false,
            can_redo: false,
            dirty: false,
            permissions: PermissionSet::all(),
        }
    }

    #[test]
    fn the_platform_inputs_are_available_without_a_document() {
        for id in [
            CommandId::Capture,
            CommandId::Scan,
            CommandId::ImportOffice,
            CommandId::Batch,
        ] {
            let availability = spec(id).availability(&CommandContext::default());
            assert!(availability.is_enabled(), "{id:?} should be enabled");
            assert!(availability.arrives_with().is_none());
        }
    }

    #[test]
    fn every_command_id_has_exactly_one_entry() {
        for id in CommandId::ALL {
            let count = COMMANDS.iter().filter(|command| command.id == id).count();
            assert_eq!(count, 1, "{id:?} appears {count} times");
        }
        assert_eq!(COMMANDS.len(), CommandId::ALL.len());
    }

    #[test]
    fn every_entry_has_a_label_and_every_shortcut_resolves() {
        for command in COMMANDS.iter() {
            assert!(!command.label.is_empty(), "{:?} has no label", command.id);
            if let Some(shortcut) = command.shortcut {
                assert!(
                    shortcuts::chords(shortcut).next().is_some(),
                    "{:?} names a shortcut with no binding",
                    command.id
                );
                assert!(!shortcuts::label(shortcut).is_empty());
            }
        }
    }

    #[test]
    fn the_commands_the_shell_can_run_today_are_enabled_on_a_document() {
        // The ones whose surface exists in T-33. A command added to this list by
        // accident is caught the moment its `pending` field is filled in.
        let context = CommandContext {
            can_undo: true,
            can_redo: true,
            ..open_document()
        };
        for id in [
            CommandId::Open,
            CommandId::Capture,
            CommandId::Scan,
            CommandId::Save,
            CommandId::SaveCopy,
            CommandId::Print,
            CommandId::Preflight,
            CommandId::Compare,
            CommandId::DocumentTools,
            CommandId::Assistant,
            CommandId::Connections,
            CommandId::CloseTab,
            CommandId::Undo,
            CommandId::Redo,
            CommandId::Organize,
            CommandId::Reading,
            CommandId::ZoomIn,
            CommandId::ZoomOut,
            CommandId::ZoomFitWidth,
            CommandId::RotateViewClockwise,
            CommandId::RotateViewCounterClockwise,
            CommandId::NextTab,
            CommandId::PreviousTab,
            CommandId::SelectText,
            CommandId::Search,
            CommandId::CropPages,
            CommandId::Annotate,
            CommandId::EditText,
            CommandId::EditImage,
            CommandId::Attachments,
            CommandId::Comments,
            CommandId::Merge,
            CommandId::Split,
            CommandId::Compress,
            CommandId::Batch,
            CommandId::Ocr,
            CommandId::Ua,
            CommandId::Metadata,
            CommandId::Sanitise,
            CommandId::Tools,
            CommandId::ImportImage,
            CommandId::ImportOffice,
            CommandId::ExportText,
            CommandId::ExportImage,
            CommandId::Palette,
            CommandId::Shortcuts,
            CommandId::Settings,
            CommandId::Notifications,
            CommandId::Quit,
        ] {
            assert!(
                spec(id).availability(&context).is_enabled(),
                "{id:?} should be enabled"
            );
        }
    }

    #[test]
    fn every_command_in_this_build_has_a_surface() {
        // A command with no surface yet carries `pending: Some` naming the task
        // that brings it, and the palette shows that sentence under the row.
        // This build has none pending: every registered command has a surface.
        let pending: Vec<CommandId> = COMMANDS
            .iter()
            .filter(|command| command.pending.is_some())
            .map(|command| command.id)
            .collect();
        assert!(
            pending.is_empty(),
            "these commands have no surface yet: {pending:?}"
        );
    }

    #[test]
    fn a_page_command_needs_a_selection_and_then_runs() {
        let no_selection = open_document();
        assert_eq!(
            spec(CommandId::DeletePages).availability(&no_selection).reason(),
            Some("Select at least one page.")
        );

        let selected = CommandContext {
            has_page_selection: true,
            ..open_document()
        };
        for id in [
            CommandId::RotatePageClockwise,
            CommandId::RotatePageCounterClockwise,
            CommandId::DeletePages,
            CommandId::DuplicatePages,
            CommandId::ExtractPages,
            CommandId::MovePagesLeft,
            CommandId::MovePagesRight,
            CommandId::ReversePages,
        ] {
            assert!(
                spec(id).availability(&selected).is_enabled(),
                "{id:?} should run on a selection"
            );
        }
    }

    #[test]
    fn a_read_only_document_disables_the_commands_that_write() {
        let read_only = CommandContext {
            has_page_selection: true,
            document_editable: false,
            ..open_document()
        };
        for id in [
            CommandId::Save,
            CommandId::DeletePages,
            CommandId::RotatePageClockwise,
            CommandId::Annotate,
            CommandId::EditText,
            CommandId::EditImage,
            CommandId::Metadata,
        ] {
            assert_eq!(
                spec(id).availability(&read_only).reason(),
                Some("This document does not permit changes."),
                "{id:?}"
            );
        }
        // A command that only reads is unaffected.
        assert!(
            spec(CommandId::ZoomIn)
                .availability(&read_only)
                .is_enabled()
        );
    }

    #[test]
    fn a_denied_permission_disables_the_matching_commands_with_its_reason() {
        // FR-66: the app honours the permission bits instead of merely writing
        // them into the file. Print, text selection and export are the three the
        // acceptance names; edit follows the same rule.
        let restricted = CommandContext {
            permissions: PermissionSet {
                print: false,
                copy: false,
                edit: false,
                annotate: false,
            },
            ..open_document()
        };
        assert_eq!(
            spec(CommandId::Print).availability(&restricted).reason(),
            Some("The document's permissions do not allow printing.")
        );
        for id in [
            CommandId::SelectText,
            CommandId::ExportText,
            CommandId::ExportImage,
        ] {
            assert_eq!(
                spec(id).availability(&restricted).reason(),
                Some("The document's permissions do not allow copying text or images."),
                "{id:?}"
            );
        }
        for id in [CommandId::Save, CommandId::Metadata] {
            assert_eq!(
                spec(id).availability(&restricted).reason(),
                Some("The document's permissions do not allow editing."),
                "{id:?}"
            );
        }
        // A command the permissions do not govern is unaffected.
        assert!(
            spec(CommandId::ZoomIn)
                .availability(&restricted)
                .is_enabled()
        );
    }

    #[test]
    fn undo_and_redo_report_an_empty_history_rather_than_a_missing_surface() {
        let fresh = open_document();
        assert_eq!(
            spec(CommandId::Undo).availability(&fresh).reason(),
            Some("There is nothing to undo.")
        );
        assert_eq!(
            spec(CommandId::Redo).availability(&fresh).reason(),
            Some("There is nothing to redo.")
        );
    }

    #[test]
    fn nothing_that_needs_a_document_is_available_without_one() {
        let empty = CommandContext::default();
        for command in COMMANDS.iter() {
            if command.rule == Rule::Always {
                continue;
            }
            assert!(
                !command.availability(&empty).is_enabled(),
                "{:?} was available with no document",
                command.id
            );
        }
    }

    #[test]
    fn the_page_rotate_pair_precedes_the_view_pair_for_dispatch() {
        // Both pairs answer to Ctrl+R / Ctrl+Shift+R, and the keyboard takes the
        // first enabled match. If the view pair moved above the page pair, Organize
        // would rotate the window instead of the selection.
        let index = |id: CommandId| COMMANDS.iter().position(|c| c.id == id).unwrap();
        assert!(index(CommandId::RotatePageClockwise) < index(CommandId::RotateViewClockwise));
        assert!(
            index(CommandId::RotatePageCounterClockwise)
                < index(CommandId::RotateViewCounterClockwise)
        );
    }

    #[test]
    fn the_palette_has_commands_in_more_than_one_category() {
        // A registry that collapsed into one category would make the sheet's
        // grouping meaningless, and the sheet is generated from this table.
        let categories: HashSet<Category> = COMMANDS.iter().map(|c| c.category).collect();
        assert!(categories.len() >= 5);
    }
}
