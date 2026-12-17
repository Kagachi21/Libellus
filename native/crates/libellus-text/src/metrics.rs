//! Font metrics from a TrueType file.
//!
//! The reader is the same [`Sfnt`] parser the subsetter uses, so a width
//! measured here and a width written into a `/W` array cannot disagree: both
//! come from the same `hmtx` entry scaled by the same `unitsPerEm`.
//!
//! Sizes are in points and advances are returned in points for a given size;
//! `advance_units` exposes the raw font units for a caller that needs them.

use crate::subset::Sfnt;
use crate::TextRefusal;

/// A parsed TrueType face, borrowed from the bytes it was read from.
pub struct FontMetrics<'a> {
    sfnt: Sfnt<'a>,
}

impl<'a> FontMetrics<'a> {
    /// Parses the metrics tables of a TrueType sfnt.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, TextRefusal> {
        Ok(Self {
            sfnt: Sfnt::parse(bytes)?,
        })
    }

    pub fn units_per_em(&self) -> u16 {
        self.sfnt.units_per_em
    }

    pub fn glyph_count(&self) -> u16 {
        self.sfnt.num_glyphs
    }

    /// The ascender as a fraction of the em.
    pub fn ascender_ratio(&self) -> f64 {
        self.sfnt.ascender as f64 / self.sfnt.units_per_em as f64
    }

    /// The descender as a fraction of the em (negative below the baseline).
    pub fn descender_ratio(&self) -> f64 {
        self.sfnt.descender as f64 / self.sfnt.units_per_em as f64
    }

    /// The glyph id for `ch`, or `None` when the face maps it to `.notdef` or
    /// does not map it at all.
    pub fn glyph_id(&self, ch: char) -> Option<u16> {
        self.sfnt.cmap.glyph(ch).filter(|id| *id != 0)
    }

    pub fn has_glyph(&self, ch: char) -> bool {
        self.glyph_id(ch).is_some()
    }

    /// The advance width of `ch` in font units.
    pub fn advance_units(&self, ch: char) -> Option<u16> {
        let glyph = self.glyph_id(ch)?;
        self.sfnt.advance(glyph).ok()
    }

    /// The advance width of `ch` in points at `size` pt.
    pub fn advance_points(&self, ch: char, size: f64) -> Option<f64> {
        let units = self.advance_units(ch)?;
        Some(units as f64 * size / self.sfnt.units_per_em as f64)
    }

    /// The width of `text` at `size` pt, or `None` when a character has no
    /// glyph — a missing glyph is not silently measured as zero.
    pub fn text_width(&self, text: &str, size: f64) -> Option<f64> {
        let mut total = 0.0;
        for ch in text.chars() {
            if matches!(ch, '\n' | '\r') {
                continue;
            }
            total += self.advance_points(ch, size)?;
        }
        Some(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u16(out: &mut Vec<u8>, at: usize, value: u16) {
        out[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn put_u32(out: &mut Vec<u8>, at: usize, value: u32) {
        out[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    /// A two-glyph face: 'A' maps to glyph 1 (advance 600), `.notdef` is 500,
    /// 1000 units per em.
    fn tiny_font() -> Vec<u8> {
        let mut head = vec![0u8; 54];
        put_u16(&mut head, 18, 1000);
        put_u16(&mut head, 50, 0);

        let mut hhea = vec![0u8; 36];
        put_u16(&mut hhea, 4, 800);
        put_u16(&mut hhea, 6, (-200i16) as u16);
        put_u16(&mut hhea, 34, 2);

        let mut maxp = vec![0u8; 6];
        put_u16(&mut maxp, 4, 2);

        let mut hmtx = vec![0u8; 8];
        put_u16(&mut hmtx, 0, 500);
        put_u16(&mut hmtx, 4, 600);

        let loca = vec![0u8; 6];

        // Format 4 cmap with one segment mapping 'A' to glyph 1.
        let segments = 2usize;
        let mut format4 = vec![0u8; 16 + 8 * segments + 2];
        put_u16(&mut format4, 0, 4);
        put_u16(&mut format4, 2, format4.len() as u16);
        put_u16(&mut format4, 6, (segments * 2) as u16);
        put_u16(&mut format4, 8, 4);
        put_u16(&mut format4, 10, 1);
        let ends = 14usize;
        let starts = 16 + segments * 2;
        let deltas = starts + segments * 2;
        let ranges = deltas + segments * 2;
        let glyphs = ranges + segments * 2;
        put_u16(&mut format4, ends, b'A' as u16);
        put_u16(&mut format4, starts, b'A' as u16);
        put_u16(&mut format4, deltas, 0);
        put_u16(&mut format4, ranges, (segments * 2) as u16);
        put_u16(&mut format4, glyphs, 1);
        put_u16(&mut format4, ends + 2, u16::MAX);
        put_u16(&mut format4, starts + 2, u16::MAX);
        put_u16(&mut format4, deltas + 2, 1);

        let mut cmap = vec![0u8; 12];
        put_u16(&mut cmap, 2, 1);
        put_u16(&mut cmap, 4, 3);
        put_u16(&mut cmap, 6, 1);
        put_u32(&mut cmap, 8, 12);
        cmap.extend_from_slice(&format4);

        let tables: [([u8; 4], Vec<u8>); 6] = [
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"maxp", maxp),
            (*b"hmtx", hmtx),
            (*b"loca", loca),
            (*b"cmap", cmap),
        ];

        let count = tables.len();
        let mut out = vec![0u8; 12 + 16 * count];
        put_u32(&mut out, 0, 0x0001_0000);
        put_u16(&mut out, 4, count as u16);
        let mut offset = 12 + 16 * count;
        for (index, (tag, data)) in tables.iter().enumerate() {
            let record = 12 + index * 16;
            out[record..record + 4].copy_from_slice(tag);
            put_u32(&mut out, record + 8, offset as u32);
            put_u32(&mut out, record + 12, data.len() as u32);
            out.extend_from_slice(data);
            offset += data.len();
        }
        out
    }

    #[test]
    fn a_mapped_character_reports_its_advance_in_points() {
        let bytes = tiny_font();
        let metrics = FontMetrics::parse(&bytes).expect("parsed");
        assert_eq!(metrics.units_per_em(), 1000);
        assert_eq!(metrics.glyph_id('A'), Some(1));
        assert_eq!(metrics.advance_units('A'), Some(600));
        let advance = metrics.advance_points('A', 10.0).expect("advance");
        assert!((advance - 6.0).abs() < 1e-9, "600/1000 em at 10 pt is 6 pt");
        let width = metrics.text_width("AA", 10.0).expect("width");
        assert!((width - 12.0).abs() < 1e-9);
    }

    #[test]
    fn an_unmapped_character_is_none_rather_than_zero() {
        let bytes = tiny_font();
        let metrics = FontMetrics::parse(&bytes).expect("parsed");
        assert!(!metrics.has_glyph('B'));
        assert_eq!(metrics.advance_points('B', 10.0), None);
        assert_eq!(metrics.text_width("AB", 10.0), None);
    }

    #[test]
    fn vertical_ratios_come_from_hhea_and_units_per_em() {
        let bytes = tiny_font();
        let metrics = FontMetrics::parse(&bytes).expect("parsed");
        assert!((metrics.ascender_ratio() - 0.8).abs() < 1e-9);
        assert!((metrics.descender_ratio() + 0.2).abs() < 1e-9);
    }

    #[test]
    fn garbage_is_refused_by_name() {
        let error = FontMetrics::parse(b"not a font").err().expect("refused");
        assert_eq!(error.code(), "not_truetype");
    }
}
