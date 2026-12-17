//! Presentation-free formatting: byte sizes, relative times, elided paths,
//! counters and suggested filenames.
//!
//! The invariant this module protects: **every function here is pure.** No clock
//! is read inside, no locale is consulted, no filesystem is touched. `now` is a
//! parameter everywhere it is needed, which is what makes a relative time
//! testable and what stops "2 minutes ago" from depending on when a test ran.
//!
//! Locale freedom is deliberate, not laziness: the product ships in one language
//! and a locale-aware formatter would pull a data table into a binary whose whole
//! premise is that it does not grow. Where alignment matters, the caller pads a
//! fixed-width column — the UI face has no tabular figures (ADR-13).

use std::path::Path;

const KIB: f64 = 1024.0;

/// `"812 B"`, `"12.4 KB"`, `"12.4 MB"`, `"1.2 GB"`.
///
/// One decimal above a kilobyte, because the only place a size is compared is
/// "before and after compress", where the difference is in the tenths.
pub fn format_bytes(bytes: u64) -> String {
    let value = bytes as f64;
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    if value < KIB * KIB {
        return format!("{:.1} KB", value / KIB);
    }
    if value < KIB * KIB * KIB {
        return format!("{:.1} MB", value / (KIB * KIB));
    }
    format!("{:.1} GB", value / (KIB * KIB * KIB))
}

/// How long ago `then_ms` was, relative to `now_ms`.
///
/// Both are milliseconds since the Unix epoch. A `then_ms` in the future — a
/// clock that moved, or a file copied from another machine — reads as "just now"
/// rather than as a negative duration.
pub fn format_relative_time(then_ms: i64, now_ms: i64) -> String {
    let elapsed_ms = now_ms.saturating_sub(then_ms);
    if elapsed_ms < 45_000 {
        return "just now".to_string();
    }

    let seconds = elapsed_ms / 1_000;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;

    if minutes < 2 {
        return "1 minute ago".to_string();
    }
    if minutes < 45 {
        return format!("{minutes} minutes ago");
    }
    if hours < 2 {
        return "1 hour ago".to_string();
    }
    if hours < 22 {
        return format!("{hours} hours ago");
    }
    if days < 2 {
        return "yesterday".to_string();
    }
    if days < 26 {
        return format!("{days} days ago");
    }

    let months = days / 30;
    if months < 2 {
        return "1 month ago".to_string();
    }
    if months < 11 {
        return format!("{months} months ago");
    }

    let years = days / 365;
    if years < 2 {
        return "1 year ago".to_string();
    }
    format!("{years} years ago")
}

/// Keeps the head and the tail of `text` and elides the middle.
///
/// The middle is what goes, not the end, because the two useful parts of a path
/// are the file name and the top-level folder that says where it lives. A
/// one-character budget degenerates to a single ellipsis rather than to a wrong
/// string.
pub fn middle_ellipsis(text: &str, max_chars: usize) -> String {
    let characters: Vec<char> = text.chars().collect();
    if characters.len() <= max_chars {
        return text.to_string();
    }
    if max_chars <= 1 {
        return "\u{2026}".to_string();
    }

    let keep = max_chars - 1;
    let head_len = (keep + 1) / 2;
    let tail_len = keep - head_len;

    let mut out = String::with_capacity(max_chars);
    for character in characters.iter().take(head_len) {
        out.push(*character);
    }
    out.push('\u{2026}');
    if tail_len > 0 {
        for character in characters.iter().skip(characters.len() - tail_len) {
            out.push(*character);
        }
    }
    out
}

/// `"page 3 of 12"`. One place, so the status bar and the indicator cannot
/// disagree.
pub fn format_page_counter(current: u32, total: u32) -> String {
    if total == 0 {
        return "page 0 of 0".to_string();
    }
    let current = current.clamp(1, total);
    format!("page {current} of {total}")
}

/// The file name without its extension. Empty when there is none, which a caller
/// must handle rather than receiving a panic from `unwrap`.
pub fn stem_of(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_string()
}

/// The file name with its extension. Empty when there is none.
pub fn basename(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string()
}

/// `<stem> - copy.pdf`, the name Save a copy offers.
pub fn suggest_copy_name(stem: &str) -> String {
    if stem.is_empty() {
        return "Untitled - copy.pdf".to_string();
    }
    format!("{stem} - copy.pdf")
}

/// `<stem>_<first>-<last>.pdf`, the name a split segment uses.
///
/// Both ends are always written, including a single-page range, because
/// `stem_25.pdf` and `stem_25-25.pdf` sorting differently is a support question
/// nobody wants.
pub fn suggest_range_name(stem: &str, first: u32, last: u32) -> String {
    if stem.is_empty() {
        return format!("Untitled_{first}-{last}.pdf");
    }
    format!("{stem}_{first}-{last}.pdf")
}

/// `{stem}_p{nnn}.{ext}`, zero-padded to the width of the page count, so a folder
/// of exports sorts in page order.
pub fn suggest_image_name(stem: &str, page: u32, total: u32, extension: &str) -> String {
    let width = digit_count(total.max(1));
    let stem = if stem.is_empty() { "page" } else { stem };
    format!("{stem}_p{page:0width$}.{extension}")
}

fn digit_count(value: u32) -> usize {
    let mut digits = 1usize;
    let mut remaining = value;
    while remaining >= 10 {
        remaining /= 10;
        digits += 1;
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn byte_sizes_use_one_unit_boundary_each() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(13_000_000), "12.4 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.0 GB");
    }

    #[test]
    fn relative_time_needs_an_explicit_now() {
        let now = 1_700_000_000_000i64;
        assert_eq!(format_relative_time(now, now), "just now");
        assert_eq!(format_relative_time(now - 10_000, now), "just now");
        assert_eq!(format_relative_time(now - 90_000, now), "1 minute ago");
        assert_eq!(format_relative_time(now - 5 * 60_000, now), "5 minutes ago");
        assert_eq!(format_relative_time(now - 90 * 60_000, now), "1 hour ago");
        assert_eq!(format_relative_time(now - 5 * 3_600_000, now), "5 hours ago");
        assert_eq!(format_relative_time(now - 30 * 3_600_000, now), "yesterday");
        assert_eq!(format_relative_time(now - 5 * 86_400_000, now), "5 days ago");
        assert_eq!(
            format_relative_time(now - 70 * 86_400_000, now),
            "2 months ago"
        );
        assert_eq!(
            format_relative_time(now - 800 * 86_400_000, now),
            "2 years ago"
        );
        // A clock that moved backwards must not produce a negative duration.
        assert_eq!(format_relative_time(now + 60_000, now), "just now");
    }

    #[test]
    fn middle_ellipsis_keeps_the_head_and_the_tail() {
        assert_eq!(middle_ellipsis("short", 10), "short");
        assert_eq!(middle_ellipsis("abcdefghij", 10), "abcdefghij");
        // 30 characters, a 21-character budget: 10 from the head, 10 from the
        // tail, one for the ellipsis.
        let elided = middle_ellipsis("/very/long/path/to/a/report.pdf", 21);
        assert_eq!(elided.chars().count(), 21);
        assert!(elided.starts_with("/very/long"));
        assert!(elided.ends_with("report.pdf"));
        assert!(elided.contains('\u{2026}'));
        assert_eq!(middle_ellipsis("abcdef", 1), "\u{2026}");
    }

    #[test]
    fn page_counter_clamps_into_range() {
        assert_eq!(format_page_counter(3, 12), "page 3 of 12");
        assert_eq!(format_page_counter(0, 12), "page 1 of 12");
        assert_eq!(format_page_counter(99, 12), "page 12 of 12");
        assert_eq!(format_page_counter(1, 0), "page 0 of 0");
    }

    #[test]
    fn stems_and_basenames_are_empty_rather_than_panicking() {
        let path = PathBuf::from("/tmp/report.final.pdf");
        assert_eq!(stem_of(&path), "report.final");
        assert_eq!(basename(&path), "report.final.pdf");
        assert_eq!(stem_of(Path::new("/tmp")), "tmp");
        assert_eq!(basename(Path::new("/tmp")), "tmp");
    }

    #[test]
    fn suggested_names_match_the_documented_shapes() {
        assert_eq!(suggest_copy_name("report"), "report - copy.pdf");
        assert_eq!(suggest_copy_name(""), "Untitled - copy.pdf");
        assert_eq!(suggest_range_name("report", 1, 10), "report_1-10.pdf");
        assert_eq!(suggest_range_name("report", 25, 25), "report_25-25.pdf");
        assert_eq!(
            suggest_image_name("report", 7, 120, "png"),
            "report_p007.png"
        );
        assert_eq!(suggest_image_name("report", 1, 9, "jpg"), "report_p1.jpg");
    }
}
