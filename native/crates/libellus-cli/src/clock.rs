//! The one place the CLI reads the system clock.
//!
//! Core never reads a clock: a stamp's date must be a value a test can assert,
//! and a file stamped today must read the same in a year. A dynamic stamp with
//! no `--date` still needs today's date, so the CLI reads it here, formats it as
//! the fixed ISO-shaped `YYYY-MM-DD` that `PLAN.md` T-40 names as the fallback
//! when no locale library is linked, and the report says the date came from the
//! clock rather than from the caller.

use std::time::{SystemTime, UNIX_EPOCH};

/// Today's date in UTC as `YYYY-MM-DD`.
pub fn today_iso() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    format_iso_days(seconds.div_euclid(86_400))
}

/// Formats days since 1970-01-01 as `YYYY-MM-DD`, proleptic Gregorian.
pub fn format_iso_days(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Howard Hinnant's `civil_from_days`: days since the epoch to a calendar date.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_epoch_is_the_first_of_january_1970() {
        assert_eq!(format_iso_days(0), "1970-01-01");
    }

    #[test]
    fn a_leap_day_is_formatted_from_its_day_count() {
        // 2024-01-01 is 19723 days after 1970-01-01; 2024-02-29 is 59 days later.
        assert_eq!(format_iso_days(19_723), "2024-01-01");
        assert_eq!(format_iso_days(19_723 + 59), "2024-02-29");
    }

    #[test]
    fn the_last_day_of_a_year_does_not_roll_into_the_next() {
        assert_eq!(format_iso_days(19_722), "2023-12-31");
    }
}
