//! The error contract.
//!
//! `ErrorCode` is the contract between the engine and every surface that shows
//! an error. A surface maps a code to presentation and never string-matches a
//! message; the CLI maps a code to an exit status. Adding, removing or renaming
//! a variant is a contract change and needs a row in `native/docs/ARCHITECTURE.md` §10.
//!
//! Two rules hold for every message in this file, and they are the reason the
//! strings live here instead of at the call sites:
//!
//! 1. The cause comes first, then the next action.
//! 2. Nothing blames the user. "The file is damaged" is a fact; "you opened a
//!    bad file" is not an acceptable message.
//!
//! The serialised name of each variant is pinned with an explicit `rename`
//! rather than derived from the variant name, because that string leaves the
//! process (JSON from the CLI, the `detail` line in a log) and must not drift
//! when a variant is renamed for readability.

use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The 23 codes of `native/docs/ARCHITECTURE.md` §10.
///
/// The string in `as_str` and the string in `#[serde(rename = ...)]` must stay
/// identical; `as_str` is what the CLI prints and what a JSON consumer reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ErrorCode {
    /// Header is not `%PDF-`.
    #[serde(rename = "not_a_pdf")]
    NotAPdf,
    /// Parse failed part way through.
    #[serde(rename = "damaged")]
    Damaged,
    /// Encrypted and a user password is required.
    #[serde(rename = "needs_password")]
    NeedsPassword,
    /// Decryption failed.
    #[serde(rename = "wrong_password")]
    WrongPassword,
    /// Owner password forbids modification.
    #[serde(rename = "permissions")]
    Permissions,
    /// The rasteriser library was not found on any of the four paths.
    #[serde(rename = "pdfium_missing")]
    PdfiumMissing,
    /// The rasteriser library loaded but is the wrong ABI or architecture.
    #[serde(rename = "pdfium_incompatible")]
    PdfiumIncompatible,
    /// OCR is compiled in and no models were found.
    #[serde(rename = "ocr_model_missing")]
    OcrModelMissing,
    /// Built without the OCR feature, so the surface does not exist.
    #[serde(rename = "ocr_unavailable")]
    OcrUnavailable,
    /// An imported model pack (FR-114) was not found at any searched path.
    #[serde(rename = "ai_model_missing")]
    AiModelMissing,
    /// The plan has zero pages.
    #[serde(rename = "empty_plan")]
    EmptyPlan,
    /// A plan invariant failed.
    #[serde(rename = "invalid_plan")]
    InvalidPlan,
    /// A page in the plan is not in the source the plan names.
    #[serde(rename = "page_index_out_of_range")]
    PageIndexOutOfRange,
    /// The pinned copy of a source is gone.
    #[serde(rename = "source_missing")]
    SourceMissing,
    /// The fingerprint does not match before a destructive write.
    #[serde(rename = "source_changed")]
    SourceChanged,
    /// The destination is not writable or is locked.
    #[serde(rename = "read_only")]
    ReadOnly,
    /// The disk ran out of space during a write.
    #[serde(rename = "disk_full")]
    DiskFull,
    /// Compression produced a file no smaller than the input.
    #[serde(rename = "no_reduction")]
    NoReduction,
    /// A ceiling in `limits` was crossed.
    #[serde(rename = "too_large")]
    TooLarge,
    /// A construct this build does not support.
    #[serde(rename = "unsupported")]
    Unsupported,
    /// The user pressed Cancel. Silent: the state returns to pre-operation.
    #[serde(rename = "cancelled")]
    Cancelled,
    /// Any other operating-system error.
    #[serde(rename = "io")]
    Io,
    /// A bug, including a caught panic in a worker thread.
    #[serde(rename = "internal")]
    Internal,
}

impl ErrorCode {
    /// Every code, in the order of `native/docs/ARCHITECTURE.md` §10.
    ///
    /// Exists so a test or the CLI can assert that the taxonomy is complete
    /// without hard-coding the list a second time.
    pub const ALL: [ErrorCode; 23] = [
        ErrorCode::NotAPdf,
        ErrorCode::Damaged,
        ErrorCode::NeedsPassword,
        ErrorCode::WrongPassword,
        ErrorCode::Permissions,
        ErrorCode::PdfiumMissing,
        ErrorCode::PdfiumIncompatible,
        ErrorCode::OcrModelMissing,
        ErrorCode::OcrUnavailable,
        ErrorCode::AiModelMissing,
        ErrorCode::EmptyPlan,
        ErrorCode::InvalidPlan,
        ErrorCode::PageIndexOutOfRange,
        ErrorCode::SourceMissing,
        ErrorCode::SourceChanged,
        ErrorCode::ReadOnly,
        ErrorCode::DiskFull,
        ErrorCode::NoReduction,
        ErrorCode::TooLarge,
        ErrorCode::Unsupported,
        ErrorCode::Cancelled,
        ErrorCode::Io,
        ErrorCode::Internal,
    ];

    /// The stable wire string. Identical to the serde name by construction.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::NotAPdf => "not_a_pdf",
            ErrorCode::Damaged => "damaged",
            ErrorCode::NeedsPassword => "needs_password",
            ErrorCode::WrongPassword => "wrong_password",
            ErrorCode::Permissions => "permissions",
            ErrorCode::PdfiumMissing => "pdfium_missing",
            ErrorCode::PdfiumIncompatible => "pdfium_incompatible",
            ErrorCode::OcrModelMissing => "ocr_model_missing",
            ErrorCode::OcrUnavailable => "ocr_unavailable",
            ErrorCode::AiModelMissing => "ai_model_missing",
            ErrorCode::EmptyPlan => "empty_plan",
            ErrorCode::InvalidPlan => "invalid_plan",
            ErrorCode::PageIndexOutOfRange => "page_index_out_of_range",
            ErrorCode::SourceMissing => "source_missing",
            ErrorCode::SourceChanged => "source_changed",
            ErrorCode::ReadOnly => "read_only",
            ErrorCode::DiskFull => "disk_full",
            ErrorCode::NoReduction => "no_reduction",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::Unsupported => "unsupported",
            ErrorCode::Cancelled => "cancelled",
            ErrorCode::Io => "io",
            ErrorCode::Internal => "internal",
        }
    }

    /// The cause, stated as a fact about the world.
    pub fn user_message(self) -> &'static str {
        match self {
            ErrorCode::NotAPdf => {
                "The file does not begin with a PDF header, so it cannot be read as a PDF."
            }
            ErrorCode::Damaged => "The file is damaged and could not be read all the way through.",
            ErrorCode::NeedsPassword => {
                "This PDF is encrypted and needs its password before it can be opened."
            }
            ErrorCode::WrongPassword => "That password did not decrypt the file.",
            ErrorCode::Permissions => "The file's permissions do not allow it to be changed.",
            ErrorCode::PdfiumMissing => "The PDF renderer library was not found.",
            ErrorCode::PdfiumIncompatible => {
                "The PDF renderer library that was found is not the expected version or architecture."
            }
            ErrorCode::OcrModelMissing => {
                "The OCR models were not found at the configured path."
            }
            ErrorCode::OcrUnavailable => {
                "This build cannot recognise words from page images."
            }
            ErrorCode::AiModelMissing => {
                "The model pack was not found at any of the searched paths."
            }
            ErrorCode::EmptyPlan => "The document has no pages left, so there is nothing to write.",
            ErrorCode::InvalidPlan => {
                "The page plan failed its consistency check, so the write was stopped."
            }
            ErrorCode::PageIndexOutOfRange => {
                "A page in the plan is no longer present in the source file."
            }
            ErrorCode::SourceMissing => {
                "The pinned copy of a source file is gone, so the plan cannot be rebuilt."
            }
            ErrorCode::SourceChanged => "The file changed on disk after it was opened.",
            ErrorCode::ReadOnly => {
                "The destination cannot be written: it is read-only, locked, or not permitted."
            }
            ErrorCode::DiskFull => "The disk ran out of space while writing.",
            ErrorCode::NoReduction => {
                "Compression produced a file no smaller than the original, so nothing was written."
            }
            ErrorCode::TooLarge => "The file crosses a size limit that Libellus will not cross.",
            ErrorCode::Unsupported => {
                "The file uses a construct this build does not support."
            }
            ErrorCode::Cancelled => "The operation was cancelled.",
            ErrorCode::Io => "The operating system reported an error during a file operation.",
            ErrorCode::Internal => "An internal error stopped the operation.",
        }
    }

    /// The single action that moves the user forward. Always offered, never a
    /// dead end.
    pub fn next_action(self) -> &'static str {
        match self {
            ErrorCode::NotAPdf => "Choose a PDF file.",
            // "Try partial recovery" named a feature no task in the plan builds:
            // not a promise a scheduled task will keep, but a permanent one, and
            // shown to a user at the moment a file has failed to open and they are
            // looking for any way out. Both halves of this are things they can
            // actually do, and the second is the only real recovery for a damaged
            // PDF — the bytes on disk, or a copy of them.
            ErrorCode::Damaged => {
                "Try opening the file in another viewer, or restore it from a backup."
            }
            ErrorCode::NeedsPassword => "Enter the password.",
            ErrorCode::WrongPassword => "Try the password again.",
            ErrorCode::Permissions => "Save a copy instead.",
            ErrorCode::PdfiumMissing => "Run the fetch script named in the startup panel.",
            ErrorCode::PdfiumIncompatible => {
                "Replace it with the pinned release named in the startup panel."
            }
            // There is no fetch script and there will not be one: this product
            // never downloads OCR models. An action telling a stuck user to run a
            // script that does not exist is worse than no advice at all, so this
            // names the one route that does exist — the user brings the pack.
            ErrorCode::OcrModelMissing => "Import a language pack, or choose the pack directory.",
            // There is no `ocr` feature to enable: core has no `[features]`
            // section, and the shipped engine seam is unconditional. This code
            // means a valid local pack was found but no pixel recogniser is
            // linked. The action names the only route that exists; it does not
            // promise a download or a model this product never bundles.
            ErrorCode::OcrUnavailable => "Use a build that includes recognition.",
            ErrorCode::AiModelMissing => "Import a model pack, or choose the pack directory.",
            ErrorCode::EmptyPlan => "Select at least one page.",
            ErrorCode::InvalidPlan => "Retry; if it repeats, report it with the detail line.",
            ErrorCode::PageIndexOutOfRange => "Save a copy, or reopen the file.",
            ErrorCode::SourceMissing => "Save a copy, or reopen the file.",
            ErrorCode::SourceChanged => "Save a copy, or overwrite the file.",
            ErrorCode::ReadOnly => "Save a copy instead.",
            ErrorCode::DiskFull => "Save a copy to another location.",
            ErrorCode::NoReduction => "Dismiss; the original is unchanged.",
            ErrorCode::TooLarge => "Split the file first.",
            ErrorCode::Unsupported => "Dismiss.",
            ErrorCode::Cancelled => "Run it again when ready.",
            ErrorCode::Io => "Retry, or save a copy.",
            ErrorCode::Internal => "Retry; if it repeats, report it with the detail line.",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A code plus the two strings a surface may show.
///
/// `message` defaults to `ErrorCode::user_message` and is replaced only when a
/// call site can say something more specific about the particular file.
/// `detail` is for the log and the `stderr` line, never for the user.
///
/// **There is no `action` field, and there is deliberately no `with_action`.**
/// The message describes what happened and benefits from context, so a call site
/// may replace it; the action tells a stuck user what to do and must be identical
/// wherever the same code appears. A code with two different next-actions teaches
/// users that the advice is unreliable, which costs the whole taxonomy its
/// authority. The action is derived from the code alone, in
/// [`ErrorCode::next_action`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreError {
    pub code: ErrorCode,
    pub message: String,
    pub detail: Option<String>,
}

impl CoreError {
    /// An error carrying the taxonomy's own message for `code`.
    pub fn new(code: ErrorCode) -> Self {
        Self {
            code,
            message: code.user_message().to_string(),
            detail: None,
        }
    }

    /// Replaces the cause with a message specific to this file or this plan.
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    /// Adds a line for the log. Never shown to the user.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// The code, so a surface can match on it rather than on a string.
    pub fn code(&self) -> ErrorCode {
        self.code
    }

    /// The full sentence a surface shows: cause, then next action.
    pub fn user_message(&self) -> String {
        format!("{} {}", without_trailing_period(&self.message), self.next_action())
    }

    /// The single offered action for this code.
    ///
    /// Derived from the code and nothing else, on purpose. Two call sites that
    /// raise the same code must offer the same advice, or the taxonomy stops
    /// being something a user can learn. Only [`CoreError::message`] carries
    /// context.
    pub fn next_action(&self) -> &'static str {
        self.code.next_action()
    }

    /// True only for the one code that must be silent.
    pub fn is_cancelled(&self) -> bool {
        matches!(self.code, ErrorCode::Cancelled)
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.detail {
            Some(detail) => write!(f, "{} [{}] ({})", self.message, self.code.as_str(), detail),
            None => write!(f, "{} [{}]", self.message, self.code.as_str()),
        }
    }
}

impl std::error::Error for CoreError {}

/// Convenience alias. Signatures in this crate spell out `Result<_, CoreError>`
/// so a reader never has to resolve the alias to know what can fail.
pub type CoreResult<T> = Result<T, CoreError>;

impl From<std::io::Error> for CoreError {
    fn from(err: std::io::Error) -> Self {
        CoreError::new(io_code(&err)).with_message(err.to_string())
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(err: serde_json::Error) -> Self {
        CoreError::new(ErrorCode::Internal)
            .with_message("A stored file could not be read as JSON.")
            .with_detail(err.to_string())
    }
}

/// Maps an operating-system error onto the taxonomy and keeps the path, because
/// "the file could not be written" without the path is not an error message.
pub fn io_error(err: std::io::Error, path: &Path) -> CoreError {
    CoreError::new(io_code(&err))
        .with_message(format!("{}: {}", path.display(), err))
        .with_detail(err.to_string())
}

fn io_code(err: &std::io::Error) -> ErrorCode {
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => ErrorCode::ReadOnly,
        std::io::ErrorKind::NotFound => ErrorCode::SourceMissing,
        _ if is_disk_full(err) => ErrorCode::DiskFull,
        _ => ErrorCode::Io,
    }
}

/// `ENOSPC` on Linux and the BSDs, `ERROR_DISK_FULL`/`ERROR_HANDLE_DISK_FULL`
/// on Windows. Checked by raw code because `ErrorKind::StorageFull` is not
/// stable.
fn is_disk_full(err: &std::io::Error) -> bool {
    matches!(err.raw_os_error(), Some(28) | Some(112) | Some(39))
}

/// Keeps `user_message()` from producing "…file.. Save a copy."
fn without_trailing_period(text: &str) -> &str {
    let trimmed = text.trim_end();
    trimmed.strip_suffix('.').unwrap_or(trimmed)
}
