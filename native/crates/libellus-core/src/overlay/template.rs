//! The token template shared by page numbers, headers, footers and stamps.
//!
//! One parser for `{page}`, `{page:0N}`, `{total}` and `{date}`, because a
//! second one is a second set of rules for what a stray `{` means. The caller
//! supplies the number already adjusted for its own start value: a page number
//! adds `start_at`, a header prints the page's own number, and neither has to
//! know how the other offsets it.
//!
//! **No clock here.** `date` is the caller's string, already formatted. A core
//! function that reads the system clock cannot be asserted in a test, and a
//! stamp's date is the one thing a reviewer checks first.

use crate::error::{CoreError, ErrorCode};

/// Replaces every token in `template` with its value.
pub fn format(template: &str, number: u32, total: u32, date: &str) -> Result<String, CoreError> {
    let mut body = String::new();
    let mut rest = template;

    while let Some(open) = rest.find('{') {
        body.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("The format has a `{` with no `}` after it.")
                .with_detail(template.to_string()));
        };
        body.push_str(&resolve(&after[..close], number, total, date, template)?);
        rest = &after[close + 1..];
    }
    body.push_str(rest);
    Ok(body)
}

fn resolve(
    token: &str,
    number: u32,
    total: u32,
    date: &str,
    template: &str,
) -> Result<String, CoreError> {
    match token {
        "page" => Ok(number.to_string()),
        "total" => Ok(total.to_string()),
        "date" => Ok(date.to_string()),
        _ => {
            if let Some(width) = token.strip_prefix("page:") {
                let width = width.parse::<usize>().map_err(|_| unknown(token, template))?;
                if width == 0 || width > 12 {
                    return Err(unknown(token, template));
                }
                return Ok(format!("{number:0width$}"));
            }
            Err(unknown(token, template))
        }
    }
}

fn unknown(token: &str, template: &str) -> CoreError {
    CoreError::new(ErrorCode::Unsupported)
        .with_message(format!("`{{{token}}}` is not a page-number token."))
        .with_detail(format!(
            "format `{template}`; the tokens are {{page}}, {{page:03}}, {{total}} and {{date}}"
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_resolves_every_token() {
        assert_eq!(
            format("Page {page} of {total} — {date}", 3, 10, "2026-12-11").expect("formatted"),
            "Page 3 of 10 — 2026-12-11"
        );
    }

    #[test]
    fn a_width_pads_the_page_number() {
        assert_eq!(format("{page:6}", 2, 10, "").expect("formatted"), "000002");
    }

    #[test]
    fn an_unknown_token_is_refused_and_named() {
        let error = format("{pgae}", 1, 1, "").err().expect("refused");
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert!(error.message.contains("{pgae}"), "{}", error.message);
    }

    #[test]
    fn a_width_of_zero_is_refused_rather_than_ignored() {
        assert!(format("{page:0}", 1, 1, "").is_err());
    }

    #[test]
    fn an_unterminated_token_is_refused() {
        assert!(format("{page", 1, 1, "").is_err());
    }
}
