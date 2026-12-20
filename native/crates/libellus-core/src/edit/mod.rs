//! Content-stream surgery and paragraph replacement.
//!
//! `stream.rs` is the only place that removes glyph-showing operators. Redaction
//! calls the same function, so a second "remove these glyphs" implementation
//! must never be added beside it. `paragraph.rs` decides which block to replace
//! and writes the new text through the single write path.

mod paragraph;
pub mod rtl;
pub(crate) mod stream;

pub use paragraph::{materialise, EditReport, EditSpec, TextAlign};
pub use rtl::{
    caret_after_last_visual, caret_from_visual, logical_actual, prepare as prepare_line,
    selection_from_visual, shaped_logical, PreparedLine,
};
pub use stream::{
    mark_content, remaining_in_rect, remove_block_text, ContentMark, MarkEdit, MarkKind, StreamEdit,
    TextMatrix,
};

pub(crate) use paragraph::{normalise_contents, replace_contents};
pub(crate) use stream::{content_operations, xobject_draws, ContentOperation, XObjectDraw};

use crate::error::{CoreError, ErrorCode};

/// A condition under which a text operation would be plausible and wrong.
///
/// Each variant has a stable `code()` that a report can print. The codes are
/// deliberately more specific than `ErrorCode::Unsupported`: "unsupported" is
/// the exit status, while "clipped_text" is the reason this page was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    RotatedPage { rotate: i32 },
    RotatedText,
    FormXObject,
    ClippedText,
    FontNotEmbedded { name: String },
    FontMetricsUnavailable { name: String },
    FontResourceNotFound { name: String },
    BlockNotFound,
    UnreadableContent,
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::RotatedPage { .. } => "rotated_page",
            Refusal::RotatedText => "rotated_text",
            Refusal::FormXObject => "form_xobject",
            Refusal::ClippedText => "clipped_text",
            Refusal::FontNotEmbedded { .. } => "font_not_embedded",
            Refusal::FontMetricsUnavailable { .. } => "font_metrics_unavailable",
            Refusal::FontResourceNotFound { .. } => "font_resource_not_found",
            Refusal::BlockNotFound => "block_not_found",
            Refusal::UnreadableContent => "unreadable_content",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Refusal::RotatedPage { rotate } => format!(
                "This page declares /Rotate {rotate}. These operations assume unrotated page space, so the request was refused."
            ),
            Refusal::RotatedText => {
                "This page draws rotated text, whose glyph positions this operation cannot determine safely."
                    .to_string()
            }
            Refusal::FormXObject => {
                "This page draws text through a Form XObject, where a change would affect every instance."
                    .to_string()
            }
            Refusal::ClippedText => {
                "This page clips its content, and this operation does not know the clip shape."
                    .to_string()
            }
            Refusal::FontNotEmbedded { name } => format!(
                "The face {name} is not embedded, so there are no metrics to lay out the replacement."
            ),
            Refusal::FontMetricsUnavailable { name } => format!(
                "The embedded face {name} needs a CID mapping this build cannot read, so its metrics cannot be used."
            ),
            Refusal::FontResourceNotFound { name } => format!(
                "No page font resource matches the block face {name}, so the replacement cannot select it."
            ),
            Refusal::BlockNotFound => {
                "No glyph-showing operator was found at the requested position, so nothing was changed."
                    .to_string()
            }
            Refusal::UnreadableContent => {
                "A content stream uses an encoding this build cannot decode, so it was not rewritten."
                    .to_string()
            }
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}
