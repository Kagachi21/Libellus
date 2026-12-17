//! The one error type that crosses IPC.
//!
//! Invariant this module protects: **no command returns anything but
//! `Result<T, AppError>`**, and no command path contains `unwrap`, `expect` or
//! `panic!`. Every failure therefore reaches the UI as `{ code, message, detail }`
//! and the UI can branch on `code` instead of matching English text.
//!
//! `code` is the contract (ARCHITECTURE §10). It is serialised as a snake_case
//! identifier while every *field name* on the wire is camelCase — see the note
//! on `ErrorCode` for why the two differ.

use std::io::ErrorKind;

use serde::Serialize;

/// The error taxonomy. The serialised value of each variant is the string the
/// UI switches on; it is deliberately snake_case because these are identifiers,
/// not field names, and they are quoted verbatim in ARCHITECTURE §10.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ErrorCode {
    #[serde(rename = "io")]
    Io,
    #[serde(rename = "read_only")]
    ReadOnly,
    #[serde(rename = "not_a_pdf")]
    NotAPdf,
    #[serde(rename = "damaged")]
    Damaged,
    #[serde(rename = "encrypted")]
    Encrypted,
    #[serde(rename = "wrong_password")]
    WrongPassword,
    #[serde(rename = "empty_plan")]
    EmptyPlan,
    #[serde(rename = "invalid_plan")]
    InvalidPlan,
    #[serde(rename = "page_index_out_of_range")]
    PageIndexOutOfRange,
    #[serde(rename = "source_missing")]
    SourceMissing,
    #[serde(rename = "source_changed")]
    SourceChanged,
    #[serde(rename = "not_found")]
    NotFound,
    #[serde(rename = "disk_full")]
    DiskFull,
    #[serde(rename = "no_reduction")]
    NoReduction,
    #[serde(rename = "too_large")]
    TooLarge,
    #[serde(rename = "cancelled")]
    Cancelled,
    #[serde(rename = "internal")]
    Internal,
}

impl ErrorCode {
    /// The stable wire identifier, for code paths that cannot use serde.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::Io => "io",
            ErrorCode::ReadOnly => "read_only",
            ErrorCode::NotAPdf => "not_a_pdf",
            ErrorCode::Damaged => "damaged",
            ErrorCode::Encrypted => "encrypted",
            ErrorCode::WrongPassword => "wrong_password",
            ErrorCode::EmptyPlan => "empty_plan",
            ErrorCode::InvalidPlan => "invalid_plan",
            ErrorCode::PageIndexOutOfRange => "page_index_out_of_range",
            ErrorCode::SourceMissing => "source_missing",
            ErrorCode::SourceChanged => "source_changed",
            ErrorCode::NotFound => "not_found",
            ErrorCode::DiskFull => "disk_full",
            ErrorCode::NoReduction => "no_reduction",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::Cancelled => "cancelled",
            ErrorCode::Internal => "internal",
        }
    }
}

/// A user-facing failure.
///
/// `message` states the cause and the next action; `detail` carries the path,
/// filename, size or offending token so the UI can show it on its own line.
#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{message}")]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>, detail: Option<String>) -> Self {
        AppError {
            code,
            message: message.into(),
            detail,
        }
    }

    pub fn io(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::Io, message, detail)
    }

    pub fn read_only(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::ReadOnly, message, detail)
    }

    pub fn not_a_pdf(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::NotAPdf, message, detail)
    }

    pub fn damaged(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::Damaged, message, detail)
    }

    pub fn encrypted(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::Encrypted, message, detail)
    }

    pub fn wrong_password(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::WrongPassword, message, detail)
    }

    pub fn empty_plan(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::EmptyPlan, message, detail)
    }

    pub fn invalid_plan(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::InvalidPlan, message, detail)
    }

    pub fn page_index_out_of_range(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::PageIndexOutOfRange, message, detail)
    }

    pub fn source_missing(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::SourceMissing, message, detail)
    }

    pub fn source_changed(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::SourceChanged, message, detail)
    }

    pub fn not_found(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::NotFound, message, detail)
    }

    pub fn disk_full(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::DiskFull, message, detail)
    }

    pub fn no_reduction(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::NoReduction, message, detail)
    }

    pub fn too_large(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::TooLarge, message, detail)
    }

    pub fn cancelled() -> Self {
        AppError::new(
            ErrorCode::Cancelled,
            "The operation was cancelled.",
            None,
        )
    }

    pub fn internal(message: impl Into<String>, detail: Option<String>) -> Self {
        AppError::new(ErrorCode::Internal, message, detail)
    }

    /// True when the failure means "the user asked us to stop", which the UI
    /// reports silently rather than as an error.
    pub fn is_cancelled(&self) -> bool {
        self.code == ErrorCode::Cancelled
    }

    /// Attaches the path a failure came from, keeping any existing detail.
    ///
    /// `File::create` and `fs::read` report the OS message without naming the
    /// file, and "The destination cannot be written to." is not actionable
    /// without the path.
    pub fn named(self, path: &str) -> AppError {
        match self.detail {
            Some(detail) => AppError {
                detail: Some(format!("{path}: {detail}")),
                ..self
            },
            None => AppError {
                detail: Some(String::from(path)),
                ..self
            },
        }
    }
}

/// `ENOSPC` on unix-like systems, `ERROR_DISK_FULL` on Windows. Both are
/// checked by number because `ErrorKind::StorageFull` is not stable in the
/// pinned toolchain.
const ENOSPC_UNIX: i32 = 28;
const ERROR_DISK_FULL_WINDOWS: i32 = 112;

fn is_disk_full(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(ENOSPC_UNIX) | Some(ERROR_DISK_FULL_WINDOWS)
    )
}

/// Maps an I/O failure onto the taxonomy. Permission problems become
/// `read_only` because that is what the UI has a recovery path for; a full disk
/// becomes `disk_full` because the recovery differs (write elsewhere).
impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        let detail = error.raw_os_error().map(|code| format!("os error {code}"));
        if is_disk_full(&error) {
            return AppError::disk_full("There is no space left on the destination.", detail);
        }
        match error.kind() {
            ErrorKind::PermissionDenied => {
                AppError::read_only("The destination cannot be written to.", detail)
            }
            ErrorKind::NotFound => AppError::not_found("The file does not exist.", detail),
            _ => AppError::io("The file could not be read or written.", detail),
        }
    }
}

/// A parse failure is `damaged`, not `io`: the bytes arrived, they just are not
/// a PDF we can read. `not_a_pdf` is reserved for a header that is not `%PDF-`,
/// which is decided before any parsing happens.
impl From<lopdf::Error> for AppError {
    fn from(error: lopdf::Error) -> Self {
        AppError::damaged(
            "The file appears to be damaged and could not be read.",
            Some(error.to_string()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_serialise_as_snake_case_identifiers() {
        let error = AppError::page_index_out_of_range("Source is shorter than the plan.", None);
        let json = serde_json::to_string(&error).expect("serialises");
        assert_eq!(
            json,
            r#"{"code":"page_index_out_of_range","message":"Source is shorter than the plan."}"#
        );
    }

    #[test]
    fn detail_is_omitted_when_absent() {
        let error = AppError::io("Read failed.", None);
        let json = serde_json::to_string(&error).expect("serialises");
        assert!(!json.contains("detail"));
    }

    #[test]
    fn permission_denied_maps_to_read_only() {
        let error = std::io::Error::from(ErrorKind::PermissionDenied);
        assert_eq!(AppError::from(error).code, ErrorCode::ReadOnly);
    }
}
