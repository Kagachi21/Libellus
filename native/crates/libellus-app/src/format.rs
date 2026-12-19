//! UI-side formatting that has rules rather than taste.
//!
//! Two of these exist because a document is not a web page: the dirty marker has
//! to survive a monochrome screenshot (PRD v1.0 C-9: "the dirty marker must not be
//! a colour change alone"), and a size or a page count is read in a column, so it
//! must not be formatted by whichever call site happens to print it.
//!
//! Nothing here touches a font, a theme or a widget. That is what makes it
//! testable, and it is why the numbers are formatted once instead of at each of
//! the dozen places that show them.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// The dirty marker: a plain ASCII asterisk, not a bullet and not a dot.
///
/// ASCII because the bundled UI face may not carry a typographic bullet, and
/// because a marker that renders as a missing-glyph box is worse than no marker.
/// It is a *prefix* rather than a suffix so it survives a truncated tab title,
/// which is the state where the user most needs to know the document is unsaved.
pub const DIRTY_MARKER: &str = "*";

/// A tab or window title, with the dirty marker when the document has unsaved
/// changes.
pub fn tab_title(title: &str, dirty: bool) -> String {
    if dirty {
        format!("{DIRTY_MARKER} {title}")
    } else {
        title.to_string()
    }
}

/// "1 page" or "12 pages", never "1 pages".
pub fn page_count(count: u32) -> String {
    if count == 1 {
        "1 page".to_string()
    } else {
        format!("{count} pages")
    }
}

/// The letter an avatar circle shows for a display name: the first character,
/// uppercased, or `L` for the product when no name is set.
pub fn initial(name: &str) -> String {
    match name.trim().chars().next() {
        Some(ch) => ch.to_uppercase().collect(),
        None => "L".to_string(),
    }
}

/// Where pinned source bytes live for this user.
///
/// A fixed directory in the system temp folder, rather than a `dirs` dependency
/// or a path beside the executable: the app has no dependency on a directory
/// convention library, and a source pin is a session artefact, not a document
/// the user chose to keep. `SourceStore` still owns every decision about grade
/// and filename; this only answers where its root is.
pub fn source_cache_dir() -> PathBuf {
    std::env::temp_dir().join("libellus").join("sources")
}

/// The current wall clock in milliseconds since the epoch.
///
/// A clock before 1970 reads as zero rather than panicking: `SystemTime` is a
/// system call, and a bad RTC is not a reason to take down a window.
pub fn now_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_millis() as i64,
        Err(_) => 0,
    }
}

/// Today's date in UTC as `YYYY-MM-DD`.
///
/// Core reads no clock, and it should stay that way: a stamp's date is a value
/// the writer receives, not something it discovers. The UI is the surface that
/// fills a blank date field, so the read happens here and the user can edit the
/// result before anything is staged.
pub fn today_iso() -> String {
    let seconds = now_ms() / 1000;
    let days = seconds.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Days since 1970-01-01 to a proleptic Gregorian date.
///
/// Howard Hinnant's `civil_from_days`, the same conversion the headless CLI
/// uses. Two binaries own their clocks; the engine owns neither.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days.saturating_add(719_468);
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

/// A relative time for a recent-files row ("2 hours ago").
///
/// Months are 30 days and there is no "years" step: a recent file older than a few
/// months is not a useful entry, and `limits::MAX_RECENTS` keeps the list short
/// enough that the exact date is never the question. A timestamp in the future —
/// a clock that moved backwards between two runs — reads as "just now" instead of
/// a negative count.
pub fn relative_time(now_ms: i64, then_ms: i64) -> String {
    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    const MONTH: i64 = 30 * DAY;

    let delta = now_ms.saturating_sub(then_ms);
    if delta < MINUTE {
        "just now".to_string()
    } else if delta < HOUR {
        plural(delta / MINUTE, "minute")
    } else if delta < DAY {
        plural(delta / HOUR, "hour")
    } else if delta < MONTH {
        plural(delta / DAY, "day")
    } else {
        plural(delta / MONTH, "month")
    }
}

fn plural(count: i64, unit: &str) -> String {
    if count == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{count} {unit}s ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dirty_title_carries_a_marker_and_a_clean_one_does_not() {
        assert_eq!(tab_title("packet.pdf", true), "* packet.pdf");
        assert_eq!(tab_title("packet.pdf", false), "packet.pdf");
        // The marker is ASCII: a non-ASCII marker is a missing glyph in a font
        // set this crate has not bundled yet.
        assert!(DIRTY_MARKER.is_ascii());
    }

    #[test]
    fn a_page_count_is_plural_only_above_one() {
        assert_eq!(page_count(0), "0 pages");
        assert_eq!(page_count(1), "1 page");
        assert_eq!(page_count(2), "2 pages");
    }

    #[test]
    fn a_relative_time_names_the_largest_unit_that_fits() {
        let now = 1_700_000_000_000;
        assert_eq!(relative_time(now, now), "just now");
        assert_eq!(relative_time(now, now - 59_000), "just now");
        assert_eq!(relative_time(now, now - 60_000), "1 minute ago");
        assert_eq!(relative_time(now, now - 120_000), "2 minutes ago");
        assert_eq!(relative_time(now, now - 3_600_000), "1 hour ago");
        assert_eq!(relative_time(now, now - 86_400_000), "1 day ago");
        assert_eq!(relative_time(now, now - 60 * 86_400_000), "2 months ago");
    }

    #[test]
    fn a_timestamp_from_the_future_reads_as_just_now() {
        // A clock that stepped backwards must not produce "-3 minutes ago".
        assert_eq!(relative_time(1_000, 5_000), "just now");
    }

    #[test]
    fn an_avatar_initial_is_the_first_letter_or_the_product_default() {
        assert_eq!(initial("rizky"), "R");
        assert_eq!(initial("  Aditya"), "A");
        assert_eq!(initial(""), "L");
        assert_eq!(initial("   "), "L");
    }

    #[test]
    fn the_app_clock_formats_iso_dates_without_a_locale_dependency() {
        let (year, month, day) = civil_from_days(0);
        assert_eq!((year, month, day), (1970, 1, 1));
        let (year, month, day) = civil_from_days(19_723 + 59);
        assert_eq!((year, month, day), (2024, 2, 29));
    }
}
