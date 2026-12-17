//! Bates numbering: prefix, suffix, fixed width, start value and continuation.
//!
//! A Bates label is a page number with a fixed-width counter and a prefix, so
//! this module builds a [`NumberSpec`] and lets the overlay engine place it.
//! What it adds over `pagenum` is the counter that survives a file boundary:
//! [`BatesCounter`] is owned by whoever runs a batch and advanced once per
//! stamped page, because resetting to the start value on the second file is
//! the obvious wrong answer for an exhibit bundle.
//!
//! **The width is digits, not a pad string.** `ACME-` with width 6 is
//! `ACME-000001`; a width of 0 or more than 12 is refused rather than clamped,
//! because a label that silently prints fewer digits than asked is a label a
//! court clerk has to re-stamp.

use crate::color::Rgb;

use super::pagenum::NumberSpec;

/// The widest zero-padded counter a label may ask for.
pub const MAX_BATES_WIDTH: u8 = 12;

/// Point size of a Bates label when the caller names none.
pub const DEFAULT_FONT_SIZE: f64 = 10.0;

/// How one Bates label reads.
#[derive(Debug, Clone, PartialEq)]
pub struct BatesSpec {
    pub prefix: String,
    pub suffix: String,
    /// Counter digits, `1..=MAX_BATES_WIDTH`.
    pub width: u8,
    /// The value printed on the first stamped page of the first file.
    pub start_at: u32,
    pub font_size: f64,
    pub colour: Rgb,
}

impl BatesSpec {
    pub fn new(prefix: impl Into<String>, width: u8, start_at: u32) -> Result<Self, String> {
        if width == 0 || width > MAX_BATES_WIDTH {
            return Err(format!(
                "Bates width must be between 1 and {MAX_BATES_WIDTH} digits, and {width} is not."
            ));
        }
        if start_at == 0 {
            return Err("Bates start value must be at least 1.".to_string());
        }
        Ok(Self {
            prefix: prefix.into(),
            suffix: String::new(),
            width,
            start_at,
            font_size: DEFAULT_FONT_SIZE,
            colour: Rgb::grey(60),
        })
    }

    /// The label for one counter value, with the prefix and suffix around it.
    pub fn format(&self, value: u32) -> String {
        format!(
            "{}{:0width$}{}",
            self.prefix,
            value,
            self.suffix,
            width = self.width as usize
        )
    }

    /// The page-number spec that renders this label on the write path.
    pub fn number_spec(&self) -> NumberSpec {
        let mut spec = NumberSpec::new(format!("{{page:{}}}", self.width));
        spec.prefix = self.prefix.clone();
        spec.suffix = self.suffix.clone();
        spec.start_at = self.start_at;
        spec.font_size = self.font_size;
        spec.colour = self.colour;
        spec
    }
}

/// The one counter a batch owns, advanced once per stamped page.
///
/// `next` is the value the first stamped page of the next file receives. A
/// single-file `watermark --bates` builds a counter from the start value and
/// uses it once; a batch keeps one across every file in the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatesCounter {
    next: u32,
}

impl BatesCounter {
    pub fn new(start_at: u32) -> Self {
        Self {
            next: start_at.max(1),
        }
    }

    pub fn next(&self) -> u32 {
        self.next
    }

    /// The number spec for one file: the start value is this counter's value.
    ///
    /// The printed value is `next + page_number - 1`, so page 1 of the second
    /// file prints exactly the value the first file's last page left behind.
    pub fn number_spec(&self, spec: &BatesSpec) -> NumberSpec {
        let mut number = spec.number_spec();
        number.start_at = self.next;
        number
    }

    /// Advances past `highest_page`, the 1-based highest page that was stamped.
    ///
    /// The last value printed in this file is `next + highest_page - 1`, so the
    /// next file starts at `next + highest_page`. Advancing by the count of
    /// stamped pages instead would leave a gap when a page range skips pages,
    /// because the printed value follows the page number.
    pub fn advance_past(&mut self, highest_page: u32) {
        self.next = self.next.saturating_add(highest_page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bates_label_pads_the_counter_to_its_width() {
        let spec = BatesSpec::new("ACME-", 6, 1).expect("spec");
        assert_eq!(spec.format(1), "ACME-000001");
        assert_eq!(spec.format(42), "ACME-000042");
    }

    #[test]
    fn a_suffix_follows_the_counter() {
        let mut spec = BatesSpec::new("ACME-", 4, 1).expect("spec");
        spec.suffix = "-CONF".to_string();
        assert_eq!(spec.format(7), "ACME-0007-CONF");
    }

    #[test]
    fn the_number_spec_renders_the_same_label_through_the_template() {
        let spec = BatesSpec::new("ACME-", 6, 1).expect("spec");
        let number = spec.number_spec();
        assert_eq!(
            super::super::template::format(&number.format, number.start_at, 10, "").expect("formatted"),
            "000001"
        );
        assert_eq!(number.prefix, "ACME-");
    }

    #[test]
    fn a_width_outside_the_range_is_refused() {
        assert!(BatesSpec::new("ACME-", 0, 1).is_err());
        assert!(BatesSpec::new("ACME-", MAX_BATES_WIDTH + 1, 1).is_err());
    }

    #[test]
    fn a_counter_continues_into_the_second_file() {
        let spec = BatesSpec::new("ACME-", 6, 1).expect("spec");
        let mut counter = BatesCounter::new(1);
        let first = counter.number_spec(&spec);
        assert_eq!(first.start_at, 1);
        counter.advance_past(3);
        assert_eq!(counter.next(), 4);
        let second = counter.number_spec(&spec);
        assert_eq!(second.start_at, 4);
        assert_eq!(
            super::super::template::format(&second.format, second.start_at, 3, "").expect("formatted"),
            "000004"
        );
    }
}
