//! TrueType parsing and glyph subsetting.
//!
//! One sfnt reader serves both [`crate::metrics`] and this module: the table
//! directory, `cmap` (formats 4 and 12), `head`, `hhea`, `hmtx`, `maxp`,
//! `loca` and `glyf`. The subset is built into a complete sfnt, not patched in
//! place: new glyph ids are assigned in character order, composite components
//! are closed over and their indices rewritten, and `head`, `hhea`, `maxp`,
//! `hmtx`, `loca` and `cmap` are rebuilt rather than left describing the
//! original font.
//!
//! Only `glyf`/`loca` outlines are read; an OpenType/CFF face is refused as
//! not TrueType.

use std::collections::BTreeMap;

use crate::TextRefusal;

/// The result of subsetting a TrueType face to the characters in a text.
#[derive(Debug, Clone)]
pub struct SubsetFont {
    /// A complete sfnt carrying only the glyphs the text uses, plus `.notdef`.
    pub bytes: Vec<u8>,
    /// The new glyph id of each character, in character order from 1.
    pub codes: BTreeMap<char, u16>,
    /// Advance widths in thousandths of an em, indexed by new glyph id.
    pub widths: Vec<i64>,
    /// Glyphs in the subset, including `.notdef`.
    pub glyph_count: u32,
    pub bbox: [i16; 4],
    pub ascender: i16,
    pub descender: i16,
    pub cap_height: i16,
    pub italic_angle: i16,
    /// `1000 / unitsPerEm`, for converting font units to PDF text space.
    pub em_scale: f64,
}

/// Reads the face and subsets it to the characters in `text`.
pub fn subset(bytes: &[u8], text: &str) -> Result<SubsetFont, TextRefusal> {
    let sfnt = Sfnt::parse(bytes)?;
    sfnt.subset(text)
}

// ---------------------------------------------------------------------------
// Byte access
// ---------------------------------------------------------------------------

fn take<'a>(bytes: &'a [u8], at: usize, len: usize, table: &'static str) -> Result<&'a [u8], TextRefusal> {
    let end = at
        .checked_add(len)
        .ok_or(TextRefusal::TableDamaged(table))?;
    bytes
        .get(at..end)
        .ok_or(TextRefusal::TableDamaged(table))
}

fn u16be(bytes: &[u8], at: usize, table: &'static str) -> Result<u16, TextRefusal> {
    let value = take(bytes, at, 2, table)?;
    Ok(u16::from_be_bytes([value[0], value[1]]))
}

fn i16be(bytes: &[u8], at: usize, table: &'static str) -> Result<i16, TextRefusal> {
    Ok(u16be(bytes, at, table)? as i16)
}

fn u32be(bytes: &[u8], at: usize, table: &'static str) -> Result<u32, TextRefusal> {
    let value = take(bytes, at, 4, table)?;
    Ok(u32::from_be_bytes([value[0], value[1], value[2], value[3]]))
}

fn put_u16(out: &mut Vec<u8>, at: usize, value: u16) {
    let bytes = value.to_be_bytes();
    out[at..at + 2].copy_from_slice(&bytes);
}

fn put_u32(out: &mut Vec<u8>, at: usize, value: u32) {
    let bytes = value.to_be_bytes();
    out[at..at + 4].copy_from_slice(&bytes);
}

// ---------------------------------------------------------------------------
// The source sfnt
// ---------------------------------------------------------------------------

pub(crate) struct Sfnt<'a> {
    bytes: &'a [u8],
    tables: BTreeMap<[u8; 4], (usize, usize)>,
    pub(crate) num_glyphs: u16,
    pub(crate) units_per_em: u16,
    index_to_loc: i16,
    pub(crate) num_hmetrics: u16,
    offsets: Vec<u32>,
    pub(crate) ascender: i16,
    pub(crate) descender: i16,
    cap_height: i16,
    italic_angle: i16,
    bbox: [i16; 4],
    pub(crate) cmap: Cmap<'a>,
}

impl<'a> Sfnt<'a> {
    pub(crate) fn parse(bytes: &'a [u8]) -> Result<Self, TextRefusal> {
        if u32be(bytes, 0, "sfnt")? != 0x0001_0000 {
            return Err(TextRefusal::NotTrueType);
        }
        let count = u16be(bytes, 4, "sfnt")? as usize;
        if count > 4096 {
            return Err(TextRefusal::NotTrueType);
        }
        let mut tables = BTreeMap::new();
        for index in 0..count {
            let at = 12usize
                .checked_add(index.checked_mul(16).ok_or(TextRefusal::TableDamaged("sfnt"))?)
                .ok_or(TextRefusal::TableDamaged("sfnt"))?;
            let record = take(bytes, at, 16, "sfnt")?;
            let tag = [record[0], record[1], record[2], record[3]];
            let offset = u32be(bytes, at + 8, "sfnt")? as usize;
            let length = u32be(bytes, at + 12, "sfnt")? as usize;
            take(bytes, offset, length, "sfnt")?;
            tables.insert(tag, (offset, length));
        }

        let head = tables
            .get(b"head")
            .map(|(offset, _)| *offset)
            .ok_or(TextRefusal::TableMissing("head"))?;
        let head_len = tables.get(b"head").map(|(_, len)| *len).unwrap_or(0);
        if head_len < 54 {
            return Err(TextRefusal::TableDamaged("head"));
        }
        let units_per_em = u16be(bytes, head + 18, "head")?;
        if !(16..=16384).contains(&units_per_em) {
            return Err(TextRefusal::TableDamaged("head"));
        }
        let index_to_loc = i16be(bytes, head + 50, "head")?;
        let bbox = [
            i16be(bytes, head + 36, "head")?,
            i16be(bytes, head + 38, "head")?,
            i16be(bytes, head + 40, "head")?,
            i16be(bytes, head + 42, "head")?,
        ];

        let maxp = tables
            .get(b"maxp")
            .map(|(offset, _)| *offset)
            .ok_or(TextRefusal::TableMissing("maxp"))?;
        let num_glyphs = u16be(bytes, maxp + 4, "maxp")?;

        let hhea = tables
            .get(b"hhea")
            .map(|(offset, _)| *offset)
            .ok_or(TextRefusal::TableMissing("hhea"))?;
        let hhea_len = tables.get(b"hhea").map(|(_, len)| *len).unwrap_or(0);
        if hhea_len < 36 {
            return Err(TextRefusal::TableDamaged("hhea"));
        }
        let ascender = i16be(bytes, hhea + 4, "hhea")?;
        let descender = i16be(bytes, hhea + 6, "hhea")?;
        let num_hmetrics = u16be(bytes, hhea + 34, "hhea")?;
        if num_hmetrics == 0 || num_hmetrics > num_glyphs {
            return Err(TextRefusal::TableDamaged("hhea"));
        }

        let loca = tables
            .get(b"loca")
            .map(|(offset, _)| *offset)
            .ok_or(TextRefusal::TableMissing("loca"))?;
        let mut offsets = Vec::with_capacity(num_glyphs as usize + 1);
        for index in 0..=num_glyphs as usize {
            let value = match index_to_loc {
                0 => u16be(bytes, loca + index * 2, "loca")? as u32 * 2,
                1 => u32be(bytes, loca + index * 4, "loca")?,
                _ => return Err(TextRefusal::TableDamaged("head")),
            };
            offsets.push(value);
        }
        if offsets.windows(2).any(|pair| pair[1] < pair[0]) {
            return Err(TextRefusal::TableDamaged("loca"));
        }

        let cmap_offset = tables
            .get(b"cmap")
            .map(|(offset, _)| *offset)
            .ok_or(TextRefusal::CmapMissing)?;
        let cmap_len = tables.get(b"cmap").map(|(_, len)| *len).unwrap_or(0);
        let cmap_bytes = take(bytes, cmap_offset, cmap_len, "cmap")?;
        let cmap = Cmap::parse(cmap_bytes)?;

        let cap_height = tables
            .get(b"OS/2")
            .and_then(|(offset, len)| {
                if *len >= 90 && u32be(bytes, *offset, "OS/2").ok()? >= 0x0002_0000 {
                    i16be(bytes, offset + 88, "OS/2").ok()
                } else {
                    None
                }
            })
            .unwrap_or(ascender);

        let italic_angle = tables
            .get(b"post")
            .and_then(|(offset, len)| {
                if *len >= 8 {
                    let fixed = u32be(bytes, offset + 4, "post").ok()?;
                    Some((fixed as i64 / 65536) as i16)
                } else {
                    None
                }
            })
            .unwrap_or(0);

        Ok(Sfnt {
            bytes,
            tables,
            num_glyphs,
            units_per_em,
            index_to_loc,
            num_hmetrics,
            offsets,
            ascender,
            descender,
            cap_height,
            italic_angle,
            bbox,
            cmap,
        })
    }

    fn table(&self, tag: &[u8; 4]) -> Result<&'a [u8], TextRefusal> {
        let (offset, length) = self
            .tables
            .get(tag)
            .ok_or(TextRefusal::TableMissing("sfnt"))?;
        take(self.bytes, *offset, *length, "sfnt")
    }

    fn glyph(&self, id: u16) -> Result<&'a [u8], TextRefusal> {
        let glyf = self.table(b"glyf")?;
        let from = *self
            .offsets
            .get(id as usize)
            .ok_or(TextRefusal::TableDamaged("loca"))? as usize;
        let to = *self
            .offsets
            .get(id as usize + 1)
            .ok_or(TextRefusal::TableDamaged("loca"))? as usize;
        if to < from || to > glyf.len() {
            return Err(TextRefusal::TableDamaged("loca"));
        }
        Ok(&glyf[from..to])
    }

    /// The advance width of a glyph in font units.
    pub(crate) fn advance(&self, id: u16) -> Result<u16, TextRefusal> {
        let hmtx = self.table(b"hmtx")?;
        let last = (self.num_hmetrics - 1) as usize;
        if id < self.num_hmetrics {
            u16be(hmtx, id as usize * 4, "hmtx")
        } else {
            u16be(hmtx, last * 4, "hmtx")
        }
    }

    fn lsb(&self, id: u16) -> Result<i16, TextRefusal> {
        let hmtx = self.table(b"hmtx")?;
        if id < self.num_hmetrics {
            i16be(hmtx, id as usize * 4 + 2, "hmtx")
        } else {
            i16be(
                hmtx,
                self.num_hmetrics as usize * 4 + (id - self.num_hmetrics) as usize * 2,
                "hmtx",
            )
        }
    }

    fn subset(&self, text: &str) -> Result<SubsetFont, TextRefusal> {
        let mut chars: Vec<char> = Vec::new();
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            if !chars.contains(&ch) {
                chars.push(ch);
            }
        }
        if chars.is_empty() {
            return Err(TextRefusal::TextEmpty);
        }
        // One segment per character keeps format 4's 16-bit table length
        // truthful. A block this large is refused instead of writing a cmap
        // whose declared length wraps.
        if chars.len() > 6000 {
            return Err(TextRefusal::TooManyGlyphs(chars.len()));
        }
        chars.sort_unstable();

        let mut originals: Vec<u16> = vec![0];
        let mut new_of_original: BTreeMap<u16, u16> = BTreeMap::from([(0, 0)]);
        let mut codes: BTreeMap<char, u16> = BTreeMap::new();
        for ch in chars {
            let original = self
                .cmap
                .glyph(ch)
                .filter(|id| *id != 0)
                .ok_or(TextRefusal::GlyphMissing(ch))?;
            let new = match new_of_original.get(&original) {
                Some(new) => *new,
                None => assign(&mut originals, &mut new_of_original, original)?,
            };
            codes.insert(ch, new);
        }

        // A composite glyph draws through other glyphs. Those components must
        // be in the subset too, and their indices must be rewritten below.
        let mut cursor = 1usize;
        while cursor < originals.len() {
            let original = originals[cursor];
            for (_, child) in components(self.glyph(original)?)? {
                if !new_of_original.contains_key(&child) {
                    assign(&mut originals, &mut new_of_original, child)?;
                }
            }
            cursor += 1;
        }

        let mut glyf = Vec::new();
        let mut loca = vec![0u32];
        for &original in &originals {
            let mut data = self.glyph(original)?.to_vec();
            for (at, child) in components(&data)? {
                let new = *new_of_original
                    .get(&child)
                    .ok_or(TextRefusal::TableDamaged("glyf"))?;
                data[at..at + 2].copy_from_slice(&new.to_be_bytes());
            }
            glyf.extend_from_slice(&data);
            while glyf.len() % 4 != 0 {
                glyf.push(0);
            }
            loca.push(glyf.len() as u32);
        }

        let short = loca.last().copied().unwrap_or(0) / 2 <= u16::MAX as u32;
        let mut loca_bytes = Vec::new();
        for value in &loca {
            let at = loca_bytes.len();
            if short {
                put_u16(&mut loca_bytes, at, (value / 2) as u16);
            } else {
                put_u32(&mut loca_bytes, at, *value);
            }
        }

        let em_scale = 1000.0 / self.units_per_em as f64;
        let mut hmtx = Vec::new();
        let mut widths = vec![0i64; originals.len()];
        for (new, &original) in originals.iter().enumerate() {
            let advance = self.advance(original)?;
            let lsb = self.lsb(original)?;
            widths[new] = (advance as f64 * em_scale).round() as i64;
            let at = hmtx.len();
            put_u16(&mut hmtx, at, advance);
            put_u16(&mut hmtx, at + 2, lsb as u16);
        }

        let count = originals.len();
        if count > u16::MAX as usize {
            return Err(TextRefusal::TooManyGlyphs(count));
        }
        let glyph_count = count as u16;

        let mut head = self.table(b"head")?[..54].to_vec();
        put_u32(&mut head, 8, 0);
        put_u16(&mut head, 50, if short { 0 } else { 1 });

        let mut hhea = self.table(b"hhea")?[..36].to_vec();
        put_u16(&mut hhea, 34, glyph_count);

        let original_maxp = self.table(b"maxp")?;
        let mut maxp = original_maxp[..6].to_vec();
        if original_maxp.len() >= 32 && u32be(original_maxp, 0, "maxp")? == 0x0001_0000 {
            maxp.extend_from_slice(&original_maxp[6..32]);
        }
        put_u16(&mut maxp, 4, glyph_count);

        let mut tables = vec![
            Table {
                tag: *b"head",
                data: head,
            },
            Table {
                tag: *b"hhea",
                data: hhea,
            },
            Table {
                tag: *b"hmtx",
                data: hmtx,
            },
            Table {
                tag: *b"maxp",
                data: maxp,
            },
            Table {
                tag: *b"cmap",
                data: build_cmap(&codes),
            },
            Table {
                tag: *b"glyf",
                data: glyf,
            },
            Table {
                tag: *b"loca",
                data: loca_bytes,
            },
        ];
        for tag in [*b"name", *b"OS/2", *b"post"] {
            if let Some(location) = self.tables.get(&tag) {
                tables.push(Table {
                    tag,
                    data: take(self.bytes, location.0, location.1, "sfnt")?.to_vec(),
                });
            }
        }

        Ok(SubsetFont {
            bytes: build_sfnt(&tables),
            codes,
            widths,
            glyph_count: glyph_count as u32,
            bbox: self.bbox,
            ascender: self.ascender,
            descender: self.descender,
            cap_height: self.cap_height,
            italic_angle: self.italic_angle,
            em_scale,
        })
    }
}

fn assign(
    originals: &mut Vec<u16>,
    new_of_original: &mut BTreeMap<u16, u16>,
    original: u16,
) -> Result<u16, TextRefusal> {
    if originals.len() >= u16::MAX as usize {
        return Err(TextRefusal::TooManyGlyphs(originals.len()));
    }
    let new = originals.len() as u16;
    originals.push(original);
    new_of_original.insert(original, new);
    Ok(new)
}

// ---------------------------------------------------------------------------
// Composite closure
// ---------------------------------------------------------------------------

/// Byte offset of each component's glyph-index field, paired with its value.
fn components(data: &[u8]) -> Result<Vec<(usize, u16)>, TextRefusal> {
    if data.len() < 10 {
        return Ok(Vec::new());
    }
    if i16be(data, 0, "glyf")? >= 0 {
        return Ok(Vec::new());
    }
    let mut at = 10usize;
    let mut out = Vec::new();
    loop {
        let flags = u16be(data, at, "glyf")?;
        let field = at + 2;
        let glyph = u16be(data, field, "glyf")?;
        out.push((field, glyph));
        at = field + 2;
        at += if flags & 0x0001 != 0 { 4 } else { 2 };
        if flags & 0x0008 != 0 {
            at += 2;
        } else if flags & 0x0040 != 0 {
            at += 4;
        } else if flags & 0x0080 != 0 {
            at += 8;
        }
        if flags & 0x0020 == 0 {
            break;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// cmap
// ---------------------------------------------------------------------------

pub(crate) struct Cmap<'a> {
    table: &'a [u8],
    subtable: usize,
}

impl<'a> Cmap<'a> {
    pub(crate) fn parse(table: &'a [u8]) -> Result<Self, TextRefusal> {
        let count = u16be(table, 2, "cmap")? as usize;
        let mut best: Option<(u8, usize)> = None;
        for index in 0..count {
            let at = 4usize
                .checked_add(index.checked_mul(8).unwrap_or(usize::MAX))
                .unwrap_or(usize::MAX);
            let Ok(platform) = u16be(table, at, "cmap") else {
                continue;
            };
            let Ok(encoding) = u16be(table, at + 2, "cmap") else {
                continue;
            };
            let Ok(offset) = u32be(table, at + 4, "cmap") else {
                continue;
            };
            let subtable = offset as usize;
            let Ok(format) = u16be(table, subtable, "cmap") else {
                continue;
            };
            let score = match (format, platform, encoding) {
                (12, 3, 10) => 5,
                (12, ..) => 4,
                (4, 3, 1) => 3,
                (4, ..) => 2,
                _ => continue,
            };
            if best.map_or(true, |(current, _)| score > current) {
                best = Some((score, subtable));
            }
        }
        best.map(|(_, subtable)| Cmap { table, subtable })
            .ok_or(TextRefusal::CmapMissing)
    }

    pub(crate) fn glyph(&self, ch: char) -> Option<u16> {
        match u16be(self.table, self.subtable, "cmap").ok()? {
            4 => {
                let sub = &self.table[self.subtable..];
                let count = u16be(sub, 6, "cmap").ok()? as usize / 2;
                let code = ch as u32;
                if code > u16::MAX as u32 || count == 0 {
                    return None;
                }
                let code = code as u16;
                let ends = 14usize;
                let starts = 16 + count * 2;
                let deltas = starts + count * 2;
                let ranges = deltas + count * 2;
                for index in 0..count {
                    let end = u16be(sub, ends + index * 2, "cmap").ok()?;
                    if code > end {
                        continue;
                    }
                    let start = u16be(sub, starts + index * 2, "cmap").ok()?;
                    if code < start {
                        return None;
                    }
                    let delta = u16be(sub, deltas + index * 2, "cmap").ok()?;
                    let range = u16be(sub, ranges + index * 2, "cmap").ok()?;
                    if range == 0 {
                        return Some(code.wrapping_add(delta));
                    }
                    let at = ranges
                        .checked_add(index * 2)?
                        .checked_add(range as usize)?
                        .checked_add((code as usize - start as usize) * 2)?;
                    let found = u16be(sub, at, "cmap").ok()?;
                    if found == 0 {
                        return Some(0);
                    }
                    return Some(found.wrapping_add(delta));
                }
                None
            }
            12 => {
                let sub = &self.table[self.subtable..];
                let groups = u32be(sub, 12, "cmap").ok()? as usize;
                let code = ch as u32;
                for index in 0..groups {
                    let at = 16usize.checked_add(index.checked_mul(12)?)?;
                    let start = u32be(sub, at, "cmap").ok()?;
                    let end = u32be(sub, at + 4, "cmap").ok()?;
                    if code < start || code > end {
                        continue;
                    }
                    let glyph = u32be(sub, at + 8, "cmap").ok()?.checked_add(code - start)?;
                    return u16::try_from(glyph).ok();
                }
                None
            }
            _ => None,
        }
    }
}

fn build_cmap(codes: &BTreeMap<char, u16>) -> Vec<u8> {
    let mut pairs: Vec<(u32, u16)> = codes.iter().map(|(ch, gid)| (*ch as u32, *gid)).collect();
    pairs.sort_unstable();
    let bmp: Vec<(u16, u16)> = pairs
        .iter()
        .filter(|(code, _)| *code <= u16::MAX as u32)
        .map(|(code, gid)| (*code as u16, *gid))
        .collect();
    let segments = bmp.len() + 1;
    let format4_len = 16 + 8 * segments + 2 * bmp.len();
    let mut format4 = vec![0u8; format4_len];
    put_u16(&mut format4, 0, 4);
    put_u16(&mut format4, 2, format4_len as u16);
    put_u16(&mut format4, 6, (segments * 2) as u16);
    let mut power = 1usize;
    while power * 2 <= segments {
        power *= 2;
    }
    put_u16(&mut format4, 8, (power * 2) as u16);
    put_u16(&mut format4, 10, power.trailing_zeros() as u16);
    put_u16(&mut format4, 12, (segments * 2 - power * 2) as u16);

    let ends = 14usize;
    let starts = 16 + segments * 2;
    let deltas = starts + segments * 2;
    let ranges = deltas + segments * 2;
    let glyphs = ranges + segments * 2;
    for (index, (code, gid)) in bmp.iter().enumerate() {
        put_u16(&mut format4, ends + index * 2, *code);
        put_u16(&mut format4, starts + index * 2, *code);
        put_u16(&mut format4, deltas + index * 2, 0);
        put_u16(&mut format4, ranges + index * 2, (segments * 2) as u16);
        put_u16(&mut format4, glyphs + index * 2, *gid);
    }
    let sentinel = segments - 1;
    put_u16(&mut format4, ends + sentinel * 2, u16::MAX);
    put_u16(&mut format4, starts + sentinel * 2, u16::MAX);
    put_u16(&mut format4, deltas + sentinel * 2, 1);

    let high: Vec<(u32, u16)> = pairs
        .into_iter()
        .filter(|(code, _)| *code > u16::MAX as u32)
        .collect();
    let format12 = if high.is_empty() {
        None
    } else {
        let length = 16 + 12 * high.len();
        let mut table = vec![0u8; length];
        put_u16(&mut table, 0, 12);
        put_u32(&mut table, 4, length as u32);
        put_u32(&mut table, 12, high.len() as u32);
        for (index, (code, gid)) in high.iter().enumerate() {
            let at = 16 + index * 12;
            put_u32(&mut table, at, *code);
            put_u32(&mut table, at + 4, *code);
            put_u32(&mut table, at + 8, *gid as u32);
        }
        Some(table)
    };

    let count = if format12.is_some() { 2 } else { 1 };
    let offset4 = 4 + count * 8;
    let offset12 = offset4 + format4.len();
    let mut out = vec![0u8; 4 + count * 8];
    put_u16(&mut out, 2, count as u16);
    put_u16(&mut out, 4, 3);
    put_u16(&mut out, 6, 1);
    put_u32(&mut out, 8, offset4 as u32);
    if format12.is_some() {
        put_u16(&mut out, 12, 3);
        put_u16(&mut out, 14, 10);
        put_u32(&mut out, 16, offset12 as u32);
    }
    out.extend_from_slice(&format4);
    if let Some(table) = format12 {
        out.extend_from_slice(&table);
    }
    out
}

// ---------------------------------------------------------------------------
// sfnt assembly
// ---------------------------------------------------------------------------

struct Table {
    tag: [u8; 4],
    data: Vec<u8>,
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in bytes.chunks(4) {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum = sum.wrapping_add(u32::from_be_bytes(word));
    }
    sum
}

fn build_sfnt(tables: &[Table]) -> Vec<u8> {
    let count = tables.len();
    if count == 0 {
        return Vec::new();
    }
    let mut sorted: Vec<&Table> = tables.iter().collect();
    sorted.sort_by_key(|table| table.tag);

    let mut power = 1usize;
    while power * 2 <= count {
        power *= 2;
    }
    let mut out = vec![0u8; 12 + 16 * count];
    put_u32(&mut out, 0, 0x0001_0000);
    put_u16(&mut out, 4, count as u16);
    put_u16(&mut out, 6, (power * 16) as u16);
    put_u16(&mut out, 8, power.trailing_zeros() as u16);
    put_u16(&mut out, 10, (count * 16 - power * 16) as u16);

    let mut records: Vec<([u8; 4], u32, usize, usize)> = Vec::with_capacity(count);
    let mut offset = 12 + 16 * count;
    for table in sorted {
        let mut padded = table.data.clone();
        while padded.len() % 4 != 0 {
            padded.push(0);
        }
        let start = offset;
        out.extend_from_slice(&padded);
        offset += padded.len();
        records.push((table.tag, checksum(&padded), start, table.data.len()));
    }
    for (index, (tag, sum, at, length)) in records.iter().enumerate() {
        let record = 12 + index * 16;
        out[record..record + 4].copy_from_slice(tag);
        put_u32(&mut out, record + 4, *sum);
        put_u32(&mut out, record + 8, *at as u32);
        put_u32(&mut out, record + 12, *length as u32);
    }
    if let Some(head) = records.iter().find(|record| record.0 == *b"head") {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        put_u32(&mut out, head.2 + 8, adjustment);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_format4_subtable_resolves_one_segment() {
        let mut table = vec![0u8; 16 + 8 * 2 + 2];
        put_u16(&mut table, 0, 4);
        put_u16(&mut table, 2, table.len() as u16);
        put_u16(&mut table, 6, 4);
        put_u16(&mut table, 14, b'A' as u16);
        put_u16(&mut table, 16, b'A' as u16);
        put_u16(&mut table, 18, u16::MAX);
        put_u16(&mut table, 20, u16::MAX);
        put_u16(&mut table, 22, u16::MAX);
        put_u16(&mut table, 28, 4);
        put_u16(&mut table, 32, 3);

        let cmap = Cmap {
            table: &table,
            subtable: 0,
        };
        assert_eq!(cmap.glyph('A'), Some(3));
        assert_eq!(cmap.glyph('B'), None);
        assert_eq!(cmap.glyph('\u{1F600}'), None);
    }

    #[test]
    fn composite_components_report_their_index_fields() {
        let mut glyph = vec![0u8; 24];
        put_u16(&mut glyph, 0, u16::MAX); // -1
        put_u16(&mut glyph, 10, 0x0023); // words, xy, more
        put_u16(&mut glyph, 12, 5);
        put_u16(&mut glyph, 18, 0x0002); // xy, no more
        put_u16(&mut glyph, 20, 7);

        assert_eq!(components(&glyph).expect("components"), vec![(12, 5), (20, 7)]);
    }

    #[test]
    fn a_simple_glyph_has_no_components() {
        let mut glyph = vec![0u8; 12];
        put_u16(&mut glyph, 0, 1);
        assert!(components(&glyph).expect("components").is_empty());
    }

    #[test]
    fn the_generated_cmap_maps_each_character_to_its_new_glyph() {
        let codes = BTreeMap::from([('A', 1u16), ('a', 2), ('\u{1F600}', 3)]);
        let table = build_cmap(&codes);
        let cmap = Cmap {
            table: &table,
            subtable: 0,
        };
        assert_eq!(cmap.glyph('A'), Some(1));
        assert_eq!(cmap.glyph('a'), Some(2));
        assert_eq!(cmap.glyph('\u{1F600}'), Some(3));
    }

    #[test]
    fn an_sfnt_directory_has_a_checksum_adjustment() {
        let mut head = vec![0u8; 54];
        put_u32(&mut head, 12, 0x5F0F3CF5);
        let bytes = build_sfnt(&[Table {
            tag: *b"head",
            data: head,
        }]);
        assert_eq!(u32be(&bytes, 0, "sfnt").expect("signature"), 0x0001_0000);
        assert_eq!(u16be(&bytes, 4, "sfnt").expect("count"), 1);
        assert_ne!(u32be(&bytes, 12 + 16 + 8, "sfnt").expect("adjustment"), 0);
    }

    #[test]
    fn a_face_that_is_not_a_true_type_sfnt_is_refused_by_name() {
        let error = subset(b"not a font", "hello").err().expect("refused");
        assert_eq!(error.code(), "not_truetype");
    }
}
