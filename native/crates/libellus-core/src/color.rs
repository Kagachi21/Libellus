//! One colour type for the whole crate.
//!
//! It lives here rather than in `annot::model` because four features need it and
//! only one of them is an annotation: a watermark, a redaction rectangle, a form
//! field's border and a print mark all take a colour. Leaving it in the
//! annotation module would make `overlay` depend on `annot`, which is a
//! dependency in the wrong direction and a second `Rgb` waiting to be written by
//! whoever notices.
//!
//! 8-bit components, because that is what a hex field and a colour picker speak.
//! PDF wants `0.0..=1.0` floats, so the conversion happens in one method and no
//! content stream can receive a component outside the range.

/// An RGB colour with 8-bit components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Rgb = Rgb::new(0, 0, 0);
    pub const WHITE: Rgb = Rgb::new(255, 255, 255);
    pub const RED: Rgb = Rgb::new(200, 45, 45);
    /// The highlight yellow of `native/docs/ARCHITECTURE.md` §7's palette.
    pub const HIGHLIGHT_YELLOW: Rgb = Rgb::new(255, 226, 92);

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// The three components in `0.0..=1.0`.
    pub fn as_f64(self) -> (f64, f64, f64) {
        (
            self.r as f64 / 255.0,
            self.g as f64 / 255.0,
            self.b as f64 / 255.0,
        )
    }

    /// `#RRGGBB`, for a colour field and for a failure message a person can read.
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Parses `RRGGBB`, with or without a leading `#`.
    ///
    /// Six digits are required: a shorter value is ambiguous and a longer one
    /// silently drops its tail in most colour fields, which is the kind of
    /// mistake a user cannot see in the resulting PDF.
    pub fn parse_hex(text: &str) -> Option<Self> {
        let digits = text.trim().strip_prefix('#').unwrap_or_else(|| text.trim());
        if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |start: usize| {
            u8::from_str_radix(&digits[start..start + 2], 16).expect("six hex digits were checked")
        };
        Some(Self::new(byte(0), byte(2), byte(4)))
    }

    /// A grey from one component.
    pub const fn grey(level: u8) -> Self {
        Self::new(level, level, level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_converts_to_unit_components() {
        let (r, g, b) = Rgb::new(255, 128, 0).as_f64();
        assert_eq!(r, 1.0);
        assert!((g - 128.0 / 255.0).abs() < 1e-12);
        assert_eq!(b, 0.0);
    }

    #[test]
    fn a_colour_prints_as_six_hex_digits() {
        assert_eq!(Rgb::new(255, 128, 0).to_hex(), "#FF8000");
        assert_eq!(Rgb::BLACK.to_hex(), "#000000");
        assert_eq!(Rgb::grey(128).to_hex(), "#808080");
    }

    #[test]
    fn a_hex_colour_accepts_an_optional_hash_and_nothing_shorter() {
        assert_eq!(Rgb::parse_hex("FFF8E1"), Some(Rgb::new(0xFF, 0xF8, 0xE1)));
        assert_eq!(Rgb::parse_hex(" #fff8e1 "), Some(Rgb::new(0xFF, 0xF8, 0xE1)));
        assert_eq!(Rgb::parse_hex("FFF"), None);
        assert_eq!(Rgb::parse_hex("FFF8E1FF"), None);
        assert_eq!(Rgb::parse_hex("GGGGGG"), None);
    }
}
