//! Dynamic stamps: Approved, Draft, or a custom line, each with a date.
//!
//! A dynamic stamp is not a second placement engine. It is a `TextStamp` whose
//! string this module computes, handed to the same anchor grid, the same
//! rotation and the same write path as a typed watermark. What it adds is a
//! body chosen by name and a date appended to it.
//!
//! **The date is a parameter.** `native/docs/PLAN.md` T-40 permits the CLI to
//! read the system clock when the user gave none, and requires it to say so in
//! the report. Core never reads a clock: `format_stamp` takes the string it is
//! given, so the same call with the same date always writes the same bytes.

use crate::error::{CoreError, ErrorCode};

/// The shape a date is expected in when a caller has no locale library.
///
/// The CLI's clock reader formats `YYYY-MM-DD`, and the report states that
/// shape. A caller may pass any already-formatted string: this module does not
/// parse it, because parsing dates is not what a stamp does.
pub const STAMP_DATE_FORMAT: &str = "YYYY-MM-DD";

/// The three bodies a dynamic stamp can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampKind {
    Approved,
    Draft,
    Custom,
}

impl StampKind {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "approved" => Some(Self::Approved),
            "draft" => Some(Self::Draft),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Draft => "draft",
            Self::Custom => "custom",
        }
    }

    /// The body a named stamp carries, or `None` for Custom.
    pub fn default_text(self) -> Option<&'static str> {
        match self {
            Self::Approved => Some("APPROVED"),
            Self::Draft => Some("DRAFT"),
            Self::Custom => None,
        }
    }
}

/// The one string a dynamic stamp bakes: the body, a space, and the date.
///
/// Approved and Draft carry their own body. Passing custom text with either of
/// them is refused rather than ignored, because a caller that typed both
/// expected both and would get one.
pub fn format_stamp(
    kind: StampKind,
    custom: Option<&str>,
    date: &str,
) -> Result<String, CoreError> {
    let body = match (kind.default_text(), custom) {
        (Some(default), None) => default.to_string(),
        (Some(_), Some(text)) if text.is_empty() => {
            return Err(refusal("Approved and Draft stamps carry their own text; do not pass --text with them."))
        }
        (Some(_), Some(_)) => {
            return Err(refusal("Approved and Draft stamps carry their own text; pass custom text only with a custom stamp."))
        }
        (None, Some(text)) if !text.trim().is_empty() => text.trim().to_string(),
        (None, _) => return Err(refusal("A custom stamp needs its text.")),
    };

    if date.trim().is_empty() {
        return Err(refusal("A dynamic stamp needs a date, and none was supplied."));
    }

    Ok(format!("{body} {}", date.trim()))
}

fn refusal(message: &'static str) -> CoreError {
    CoreError::new(ErrorCode::InvalidPlan).with_message(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approved_stamp_carries_its_body_and_the_date() {
        let text = format_stamp(StampKind::Approved, None, "2026-12-11").expect("stamped");
        assert_eq!(text, "APPROVED 2026-12-11");
    }

    #[test]
    fn a_draft_stamp_carries_its_body_and_the_date() {
        let text = format_stamp(StampKind::Draft, None, "2026-12-11").expect("stamped");
        assert_eq!(text, "DRAFT 2026-12-11");
    }

    #[test]
    fn a_custom_stamp_uses_the_callers_text() {
        let text = format_stamp(StampKind::Custom, Some("  PAID  "), "2026-12-11").expect("stamped");
        assert_eq!(text, "PAID 2026-12-11");
    }

    #[test]
    fn a_custom_stamp_without_text_is_refused() {
        assert!(format_stamp(StampKind::Custom, None, "2026-12-11").is_err());
        assert!(format_stamp(StampKind::Custom, Some("   "), "2026-12-11").is_err());
    }

    #[test]
    fn a_named_stamp_with_custom_text_is_refused_rather_than_ignored() {
        assert!(format_stamp(StampKind::Approved, Some("PAID"), "2026-12-11").is_err());
    }

    #[test]
    fn a_stamp_with_no_date_is_refused() {
        assert!(format_stamp(StampKind::Approved, None, "").is_err());
    }

    #[test]
    fn the_three_kind_names_round_trip_through_their_parser() {
        for kind in [StampKind::Approved, StampKind::Draft, StampKind::Custom] {
            assert_eq!(StampKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(StampKind::parse("paid"), None);
    }
}
