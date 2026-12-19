//! FR-15…FR-19: the recognition seam and the template recogniser behind it.
//!
//! A language pack is a directory the user imported from a local file: a
//! `glyphs.txt` inside it lists the characters the pack can read as small ink
//! bitmaps. The engine never downloads a pack and never invents a word: a
//! shape that matches no template in the loaded packs is skipped, and a pack
//! without a readable `glyphs.txt` is reported as missing data rather than
//! accepted.
//!
//! The recogniser is deliberately small and honest about what it is. It
//! binarises the page raster (Otsu threshold on luminance, alpha composited
//! over white), splits ink into connected components, groups them into lines
//! by vertical overlap, normalises each shape to a fixed grid and compares it
//! with every template by ink containment. It reads clean, upright,
//! machine-printed text in the faces the pack was built from; skew, handwriting,
//! stamps, photos and tables degrade sharply. That is what
//! [`OCR_ENGINE_LIMITATION`] states and what the dialog shows before a run.
//!
//! Nothing outside this module learns the engine's name, its image format or
//! its pack layout; `ocr::pack` owns finding a pack directory and this module
//! owns reading its glyph file.

use std::path::Path;

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::traits::{PageRasterizer, RasterImage};

use super::pack::{self, OcrPack};
use super::RecognisedWord;

/// What this build does not claim.
pub const OCR_ENGINE_LIMITATION: &str = "Recognition matches each ink shape against the glyph templates in the local language pack. Clean, upright machine-printed text in the faces the pack was built from is read; skew, handwriting, stamps, photos and tables degrade sharply. A shape that matches no template, or matches two templates equally, is skipped rather than guessed.";

/// The quality caveat the dialog shows verbatim before a run (PRD v1.1 §3.3).
pub const OCR_QUALITY_CAVEAT: &str = "Accuracy on clean 300 DPI scans is good; on faxes, skewed photos, handwriting, stamps and tables it degrades sharply, and digits in codes and amounts are the most likely to be wrong. Output is not corrected and not verified, and must not be trusted for figures without visual check.";

/// The width of the normalised comparison grid, in cells.
const GRID_W: usize = 12;
/// The height of the normalised comparison grid, in cells.
const GRID_H: usize = 16;
const GRID_CELLS: usize = GRID_W * GRID_H;

/// Containment a shape must reach against a template to be read as its
/// character. Below it the shape is skipped.
const MATCH_THRESHOLD: f32 = 0.80;

/// How far the best template must beat the second best. A shape that fits two
/// templates almost equally well is ambiguous and is skipped rather than
/// guessed.
const MATCH_MARGIN: f32 = 0.04;

/// Components smaller than this are noise, not glyphs.
const MIN_COMPONENT_PIXELS: u32 = 3;

/// One line an engine produced.
///
/// The text layer flattens these to word boxes; it does not write line or
/// paragraph structure. Keeping the line here gives a real engine a place to
/// return its own grouping without promising that Libellus understands it.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub words: Vec<RecognisedWord>,
}

impl OcrLine {
    pub fn new(text: impl Into<String>, words: Vec<RecognisedWord>) -> Self {
        Self {
            text: text.into(),
            words,
        }
    }
}

/// The one seam between OCR work and a recognition implementation.
///
/// `load` is an associated function because an engine owns its loaded model.
/// `recognise` takes a core raster and the DPI it was rendered at: without the
/// DPI the engine could not map a pixel box to page points, and asking the
/// caller to pre-scale the raster would put the mapping in two places.
/// Dropping an engine releases the model; a real implementation owns that
/// lifetime here rather than in a global.
pub trait OcrEngine {
    /// Reads a validated local pack. Nothing is fetched.
    fn load(pack: &OcrPack) -> CoreResult<Self>
    where
        Self: Sized;

    /// Recognises one page raster into lines and their word boxes in page
    /// points. `dpi` is the resolution the raster was rendered at.
    fn recognise(&self, image: &RasterImage, dpi: u16) -> CoreResult<Vec<OcrLine>>;
}

/// One glyph template: a character and its normalised ink grid.
#[derive(Debug, Clone, PartialEq)]
struct GlyphTemplate {
    ch: char,
    grid: [f32; GRID_CELLS],
}

/// The engine this build ships.
///
/// It loads glyph templates from one or more local language packs and reads a
/// page raster by shape matching. `pack` is the first loaded pack, kept for
/// callers that report which directory was used; `packs` is every pack whose
/// templates were merged, which is how multi-language runs share one engine.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphOcrEngine {
    pub pack: OcrPack,
    pub packs: Vec<OcrPack>,
    templates: Vec<GlyphTemplate>,
}

impl GlyphOcrEngine {
    fn recognise_image(&self, image: &RasterImage, dpi: u16) -> CoreResult<Vec<OcrLine>> {
        if dpi == 0 {
            return Err(CoreError::new(ErrorCode::InvalidPlan).with_message(
                "The raster resolution was 0 DPI, so pixel boxes cannot be mapped to page points.",
            ));
        }
        let Some((ink, width, height)) = binarise(image) else {
            return Ok(Vec::new());
        };
        let (labels, components) = find_components(&ink, width, height);
        let max_width = ((width as u32) * 9) / 10;
        let max_height = ((height as u32) * 9) / 10;
        let mut glyphs: Vec<Glyph> = Vec::new();
        for (index, component) in components.iter().enumerate() {
            if component.area < MIN_COMPONENT_PIXELS {
                continue;
            }
            let w = component.max_x - component.min_x + 1;
            let h = component.max_y - component.min_y + 1;
            if w > max_width || h > max_height || h < 3 {
                continue;
            }
            let (mask, mask_w, mask_h) =
                component_mask(&labels, width, component, (index + 1) as u32);
            let Some(grid) = normalise_mask(&mask, mask_w, mask_h) else {
                continue;
            };
            if let Some(ch) = self.classify(&grid) {
                glyphs.push(Glyph {
                    ch,
                    min_x: component.min_x,
                    max_x: component.max_x,
                    min_y: component.min_y,
                    max_y: component.max_y,
                });
            }
        }
        if glyphs.is_empty() {
            return Ok(Vec::new());
        }

        // Group glyphs into lines by vertical overlap, top to bottom.
        glyphs.sort_by_key(|glyph| (glyph.min_y + glyph.max_y, glyph.min_x));
        let mut lines: Vec<Vec<Glyph>> = Vec::new();
        for glyph in glyphs {
            let centre = (glyph.min_y + glyph.max_y) as f32 / 2.0;
            let height = (glyph.max_y - glyph.min_y + 1) as f32;
            let placed = lines.iter_mut().rev().find(|line| {
                let (line_centre, line_height) = line_stats(line);
                let tolerance = 0.5 * height.max(line_height);
                (centre - line_centre).abs() <= tolerance
            });
            match placed {
                Some(line) => line.push(glyph),
                None => lines.push(vec![glyph]),
            }
        }
        lines.sort_by(|a, b| {
            let (a_centre, _) = line_stats(a);
            let (b_centre, _) = line_stats(b);
            a_centre
                .partial_cmp(&b_centre)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let scale = 72.0 / dpi as f64;
        let page_height_pt = height as f64 * scale;
        let mut result = Vec::new();
        for mut line in lines {
            line.sort_by_key(|glyph| glyph.min_x);
            let (_, line_height) = line_stats(&line);
            let space_gap = line_height * 0.45;
            let mut words: Vec<RecognisedWord> = Vec::new();
            let mut current: Option<PendingWord> = None;
            for glyph in &line {
                let joins = current
                    .as_ref()
                    .map(|word| {
                        let gap = glyph.min_x as i64 - word.max_x as i64;
                        gap as f32 <= space_gap
                    })
                    .unwrap_or(false);
                match current.as_mut() {
                    Some(word) if joins => {
                        word.text.push(glyph.ch);
                        word.min_y = word.min_y.min(glyph.min_y);
                        word.max_y = word.max_y.max(glyph.max_y);
                        word.max_x = word.max_x.max(glyph.max_x);
                    }
                    _ => {
                        if let Some(word) = current.take() {
                            words.push(word.into_recognised(scale, page_height_pt));
                        }
                        current = Some(PendingWord {
                            text: glyph.ch.to_string(),
                            min_x: glyph.min_x,
                            min_y: glyph.min_y,
                            max_x: glyph.max_x,
                            max_y: glyph.max_y,
                        });
                    }
                }
            }
            if let Some(word) = current.take() {
                words.push(word.into_recognised(scale, page_height_pt));
            }
            if words.is_empty() {
                continue;
            }
            let text = words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            result.push(OcrLine::new(text, words));
        }
        Ok(result)
    }

    /// Best template for a normalised shape, or `None` when none reaches the
    /// threshold or the top two are too close to tell apart.
    fn classify(&self, grid: &[f32; GRID_CELLS]) -> Option<char> {
        let mut best: Option<(f32, char)> = None;
        let mut second = f32::NEG_INFINITY;
        for template in &self.templates {
            let score = containment(grid, &template.grid);
            if best.map_or(true, |(best_score, _)| score > best_score) {
                second = best.map(|(best_score, _)| best_score).unwrap_or(f32::NEG_INFINITY);
                best = Some((score, template.ch));
            } else if score > second {
                second = score;
            }
        }
        let (score, ch) = best?;
        if score < MATCH_THRESHOLD {
            return None;
        }
        if second.is_finite() && score - second < MATCH_MARGIN {
            return None;
        }
        Some(ch)
    }
}

impl OcrEngine for GlyphOcrEngine {
    fn load(pack: &OcrPack) -> CoreResult<Self> {
        let templates = load_templates(pack)?;
        Ok(Self {
            pack: pack.clone(),
            packs: vec![pack.clone()],
            templates,
        })
    }

    fn recognise(&self, image: &RasterImage, dpi: u16) -> CoreResult<Vec<OcrLine>> {
        if !image.is_consistent() {
            return Err(CoreError::new(ErrorCode::Internal).with_message(
                "The page raster did not match its dimensions, so recognition was not attempted.",
            ));
        }
        self.recognise_image(image, dpi)
    }
}

/// Resolves and loads the one active language pack for a run.
///
/// Model resolution is explicit and ordered: the caller's root when given,
/// then the default roots. A missing pack names every path it searched through
/// `pack::require_pack`, so the user can import one without guessing.
pub fn load_for_language(
    roots: &[std::path::PathBuf],
    language: &str,
) -> CoreResult<GlyphOcrEngine> {
    load_for_languages(roots, &[language.to_string()])
}

/// Loads and merges every named language pack into one engine.
///
/// A pack is looked up and validated per language before any pixel is read, so
/// a missing or corrupt pack is reported before a page is rasterised. The
/// first language's pack is the one `pack` reports; templates from later packs
/// join the same comparison table, which is what makes a mixed-language scan
/// readable without a second engine.
pub fn load_for_languages(
    roots: &[std::path::PathBuf],
    languages: &[String],
) -> CoreResult<GlyphOcrEngine> {
    let mut packs = Vec::new();
    let mut templates = Vec::new();
    for language in languages {
        let language = language.trim().to_ascii_lowercase();
        if language.is_empty() {
            continue;
        }
        let pack = pack::require_pack(roots, &language)?;
        templates.extend(load_templates(&pack)?);
        packs.push(pack);
    }
    let Some(first) = packs.first().cloned() else {
        return Err(CoreError::new(ErrorCode::OcrModelMissing)
            .with_message("No OCR language was named, so no language pack was loaded.")
            .with_detail("languages=[]"));
    };
    Ok(GlyphOcrEngine {
        pack: first,
        packs,
        templates,
    })
}

/// The directory an imported pack lives under, named for callers that show it.
pub fn pack_root_hint(root: &Path) -> String {
    format!("Import a language pack into {}.", root.display())
}

/// Reads one pack's `glyphs.txt` into templates.
fn load_templates(pack: &OcrPack) -> CoreResult<Vec<GlyphTemplate>> {
    let path = pack.path.join("glyphs.txt");
    let text = std::fs::read_to_string(&path).map_err(|error| {
        CoreError::new(ErrorCode::OcrModelMissing)
            .with_message(format!(
                "The OCR pack at {} has no readable glyphs.txt, so no recognition was attempted.",
                pack.path.display()
            ))
            .with_detail(format!(
                "pack={} file={} error={error}",
                pack.path.display(),
                path.display()
            ))
    })?;
    parse_glyph_pack(&text).map_err(|reason| {
        CoreError::new(ErrorCode::OcrModelMissing)
            .with_message(format!(
                "The OCR pack at {} could not be read: {reason}",
                pack.path.display()
            ))
            .with_detail(format!(
                "pack={} file={}",
                pack.path.display(),
                path.display()
            ))
    })
}

/// Parses the glyph file.
///
/// One glyph is a header line `@ U+XXXX` followed by ink rows of `#` (ink) and
/// `.` (paper). Rows may be any size; each is normalised to the comparison
/// grid on load, exactly as a raster shape is normalised on recognition.
/// Blank lines separate glyphs; `//` starts a comment.
fn parse_glyph_pack(text: &str) -> Result<Vec<GlyphTemplate>, String> {
    let mut templates: Vec<GlyphTemplate> = Vec::new();
    let mut pending: Option<(char, usize)> = None;
    let mut rows: Vec<Vec<bool>> = Vec::new();
    for (number, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if let Some(rest) = line.strip_prefix('@') {
            if let Some((ch, header_line)) = pending.take() {
                templates.push(finish_template(ch, &rows, header_line)?);
                rows.clear();
            }
            let token = rest.split_whitespace().next().ok_or_else(|| {
                format!(
                    "line {}: a glyph header needs a code point such as U+0041.",
                    number + 1
                )
            })?;
            let hex = token
                .strip_prefix("U+")
                .or_else(|| token.strip_prefix("u+"))
                .ok_or_else(|| {
                    format!(
                        "line {}: `{token}` is not a U+XXXX code point.",
                        number + 1
                    )
                })?;
            let code = u32::from_str_radix(hex, 16).map_err(|_| {
                format!(
                    "line {}: `{token}` is not a hexadecimal code point.",
                    number + 1
                )
            })?;
            let ch = char::from_u32(code).ok_or_else(|| {
                format!(
                    "line {}: U+{hex} is not a Unicode scalar value.",
                    number + 1
                )
            })?;
            pending = Some((ch, number + 1));
            continue;
        }
        if pending.is_none() {
            return Err(format!(
                "line {}: `{line}` appears before any `@ U+XXXX` header.",
                number + 1
            ));
        }
        if !line.chars().all(|c| c == '#' || c == '.') {
            return Err(format!(
                "line {}: a glyph row may contain only `#` and `.`.",
                number + 1
            ));
        }
        rows.push(line.chars().map(|c| c == '#').collect());
    }
    if let Some((ch, header_line)) = pending.take() {
        templates.push(finish_template(ch, &rows, header_line)?);
    }
    if templates.is_empty() {
        return Err("the file lists no glyphs.".to_string());
    }
    Ok(templates)
}

fn finish_template(ch: char, rows: &[Vec<bool>], header_line: usize) -> Result<GlyphTemplate, String> {
    if rows.is_empty() {
        return Err(format!(
            "line {header_line}: U+{:04X} has no bitmap rows.",
            ch as u32
        ));
    }
    let width = rows[0].len();
    if width == 0 || rows.iter().any(|row| row.len() != width) {
        return Err(format!(
            "line {header_line}: U+{:04X} has rows of different widths.",
            ch as u32
        ));
    }
    let height = rows.len();
    let mut mask = Vec::with_capacity(width * height);
    for row in rows {
        mask.extend_from_slice(row);
    }
    let grid = normalise_mask(&mask, width, height).ok_or_else(|| {
        format!(
            "line {header_line}: U+{:04X} has no ink.",
            ch as u32
        )
    })?;
    Ok(GlyphTemplate { ch, grid })
}

#[derive(Debug, Clone, Copy)]
struct Glyph {
    ch: char,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
}

struct PendingWord {
    text: String,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
}

impl PendingWord {
    fn into_recognised(self, scale: f64, page_height_pt: f64) -> RecognisedWord {
        // Pixel rows run down from the top; PDF points run up from the bottom.
        let left = self.min_x as f64 * scale;
        let right = (self.max_x + 1) as f64 * scale;
        let top = page_height_pt - self.min_y as f64 * scale;
        let bottom = page_height_pt - (self.max_y + 1) as f64 * scale;
        RecognisedWord {
            text: self.text,
            rect: crate::geom::PdfRect::new(left, bottom, right, top),
        }
    }
}

/// Centre y (pixels) and mean glyph height of a line.
fn line_stats(line: &[Glyph]) -> (f32, f32) {
    let top = line.iter().map(|g| g.min_y).min().unwrap_or(0) as f32;
    let bottom = line.iter().map(|g| g.max_y).max().unwrap_or(0) as f32;
    let mean_height = line
        .iter()
        .map(|g| (g.max_y - g.min_y + 1) as f32)
        .sum::<f32>()
        / line.len().max(1) as f32;
    ((top + bottom) / 2.0, mean_height)
}

/// Otsu threshold over luminance, returning an ink bitmap where `true` is ink.
/// `None` when the page has no contrast (all one tone), which means no words.
fn binarise(image: &RasterImage) -> Option<(Vec<bool>, usize, usize)> {
    let width = image.width as usize;
    let height = image.height as usize;
    if width == 0 || height == 0 {
        return None;
    }
    let mut hist = [0u32; 256];
    let mut luminance = Vec::with_capacity(width * height);
    for pixel in image.pixels.chunks_exact(4) {
        let alpha = pixel[3] as u32;
        let blend = |channel: u8| ((channel as u32 * alpha + 255 * (255 - alpha)) / 255) as u32;
        let r = blend(pixel[0]);
        let g = blend(pixel[1]);
        let b = blend(pixel[2]);
        let value = ((r * 299 + g * 587 + b * 114) / 1000) as u8;
        hist[value as usize] += 1;
        luminance.push(value);
    }
    let total = (width * height) as f64;
    let sum_all: f64 = (0..256).map(|i| i as f64 * hist[i] as f64).sum();
    let mut sum_back = 0.0f64;
    let mut weight_back = 0.0f64;
    let mut best = 0u8;
    let mut best_variance = -1.0f64;
    for (t, count) in hist.iter().enumerate() {
        weight_back += *count as f64;
        if weight_back == 0.0 {
            continue;
        }
        let weight_front = total - weight_back;
        if weight_front == 0.0 {
            break;
        }
        sum_back += t as f64 * *count as f64;
        let mean_back = sum_back / weight_back;
        let mean_front = (sum_all - sum_back) / weight_front;
        let variance = weight_back * weight_front * (mean_back - mean_front) * (mean_back - mean_front);
        if variance > best_variance {
            best_variance = variance;
            best = t as u8;
        }
    }
    if best_variance <= 0.0 {
        return None;
    }
    let ink: Vec<bool> = luminance.iter().map(|&value| value <= best).collect();
    Some((ink, width, height))
}

#[derive(Debug, Clone, Copy)]
struct Component {
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    area: u32,
}

/// 8-connected components of the ink bitmap. Labels are 1-based into `list`.
fn find_components(ink: &[bool], width: usize, height: usize) -> (Vec<u32>, Vec<Component>) {
    let mut labels = vec![0u32; width * height];
    let mut list: Vec<Component> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..width * height {
        if !ink[start] || labels[start] != 0 {
            continue;
        }
        let id = (list.len() + 1) as u32;
        labels[start] = id;
        stack.push(start);
        let mut min_x = width;
        let mut max_x = 0usize;
        let mut min_y = height;
        let mut max_y = 0usize;
        let mut area = 0u32;
        while let Some(position) = stack.pop() {
            let x = position % width;
            let y = position / width;
            area = area.saturating_add(1);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            for ny in y0..=y1 {
                for nx in x0..=x1 {
                    let next = ny * width + nx;
                    if ink[next] && labels[next] == 0 {
                        labels[next] = id;
                        stack.push(next);
                    }
                }
            }
        }
        list.push(Component {
            min_x: min_x as u32,
            min_y: min_y as u32,
            max_x: max_x as u32,
            max_y: max_y as u32,
            area,
        });
    }
    (labels, list)
}

fn component_mask(
    labels: &[u32],
    width: usize,
    component: &Component,
    id: u32,
) -> (Vec<bool>, usize, usize) {
    let mask_width = (component.max_x - component.min_x + 1) as usize;
    let mask_height = (component.max_y - component.min_y + 1) as usize;
    let mut mask = vec![false; mask_width * mask_height];
    for y in 0..mask_height {
        for x in 0..mask_width {
            let gx = component.min_x as usize + x;
            let gy = component.min_y as usize + y;
            if labels[gy * width + gx] == id {
                mask[y * mask_width + x] = true;
            }
        }
    }
    (mask, mask_width, mask_height)
}

/// Scales a glyph's ink into the comparison grid, preserving its aspect ratio
/// and centring it in both directions. Each grid cell is a 2x2 supersample of
/// the source, so a thin stroke reads as partial coverage rather than a hard
/// bit and small shape differences survive the downscale.
fn normalise_mask(mask: &[bool], width: usize, height: usize) -> Option<[f32; GRID_CELLS]> {
    if width == 0 || height == 0 || mask.len() != width * height {
        return None;
    }
    let mut min_x = width;
    let mut max_x = 0usize;
    let mut min_y = height;
    let mut max_y = 0usize;
    let mut any = false;
    for y in 0..height {
        for x in 0..width {
            if mask[y * width + x] {
                any = true;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if !any {
        return None;
    }
    let ink_width = max_x - min_x + 1;
    let ink_height = max_y - min_y + 1;
    let scale = (GRID_W as f32 / ink_width as f32).min(GRID_H as f32 / ink_height as f32);
    let target_w = ink_width as f32 * scale;
    let target_h = ink_height as f32 * scale;
    let offset_x = (GRID_W as f32 - target_w) / 2.0;
    let offset_y = (GRID_H as f32 - target_h) / 2.0;
    let mut grid = [0.0f32; GRID_CELLS];
    for gy in 0..GRID_H {
        for gx in 0..GRID_W {
            let mut hits = 0u32;
            for sy in 0..2 {
                for sx in 0..2 {
                    let px = (gx as f32 + (sx as f32 + 0.5) / 2.0 - offset_x) / scale;
                    let py = (gy as f32 + (sy as f32 + 0.5) / 2.0 - offset_y) / scale;
                    if px >= 0.0 && py >= 0.0 {
                        let ix = px.floor() as usize;
                        let iy = py.floor() as usize;
                        if ix < ink_width && iy < ink_height {
                            let mask_x = min_x + ix;
                            let mask_y = min_y + iy;
                            if mask[mask_y * width + mask_x] {
                                hits += 1;
                            }
                        }
                    }
                }
            }
            grid[gy * GRID_W + gx] = hits as f32 / 4.0;
        }
    }
    Some(grid)
}

/// How much of the larger ink mass two grids share: `dot / max(na, nb)`.
///
/// Containment rather than cosine because cosine rates a shape whose ink is a
/// subset of a larger template (a `C` against an `O`) too close to that
/// template; containment keeps the smaller shape's own template at 1.0 and the
/// superset below it, and the margin rule in `classify` rejects the rest.
fn containment(a: &[f32; GRID_CELLS], b: &[f32; GRID_CELLS]) -> f32 {
    let mut dot = 0.0f32;
    let mut norm_a = 0.0f32;
    let mut norm_b = 0.0f32;
    for i in 0..GRID_CELLS {
        dot += a[i] * b[i];
        norm_a += a[i] * a[i];
        norm_b += b[i] * b[i];
    }
    let larger = norm_a.max(norm_b);
    if larger <= 0.0 {
        0.0
    } else {
        dot / larger
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn scratch_root() -> PathBuf {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "libellus-ocr-engine-{}-{serial}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("scratch root");
        root
    }

    /// A tiny 5x7 bitmap face used to build packs and test rasters. The
    /// recogniser only ever sees the resulting shapes; the face itself lives
    /// here so the test does not depend on any installed font.
    fn face() -> &'static [(char, [&'static str; 7])] {
        &[
            ('H', ["#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"]),
            ('E', ["#####", "#....", "#....", "####.", "#....", "#....", "#####"]),
            ('L', ["#....", "#....", "#....", "#....", "#....", "#....", "#####"]),
            ('O', [".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."]),
            ('P', ["####.", "#...#", "#...#", "####.", "#....", "#....", "#...."]),
            ('D', ["####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####."]),
            ('F', ["#####", "#....", "#....", "####.", "#....", "#....", "#...."]),
            ('C', [".###.", "#...#", "#....", "#....", "#....", "#...#", ".###."]),
            ('R', ["####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#"]),
            ('K', ["#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#"]),
            ('1', ["..#..", ".###.", "..#..", "..#..", "..#..", "..#..", ".###."]),
            ('2', [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"]),
            ('3', ["####.", "....#", "....#", ".###.", "....#", "....#", "####."]),
        ]
    }

    fn glyph_block(ch: char, rows: &[&str; 7]) -> String {
        let mut block = format!("@ U+{:04X}\n", ch as u32);
        for row in rows {
            block.push_str(row);
            block.push('\n');
        }
        block
    }

    fn write_pack(root: &Path, language: &str, chars: &[char]) -> PathBuf {
        let pack_dir = root.join(language);
        std::fs::create_dir_all(&pack_dir).expect("pack dir");
        let mut text = String::from("// Libellus OCR glyph pack\n");
        for &(ch, rows) in face() {
            if chars.contains(&ch) {
                text.push_str(&glyph_block(ch, &rows));
                text.push('\n');
            }
        }
        std::fs::write(pack_dir.join("glyphs.txt"), text).expect("glyphs");
        pack_dir
    }

    /// Draws `text` with the 5x7 face at `scale` pixels per cell: black opaque
    /// ink on an opaque white page.
    fn render(text: &str, scale: u32) -> RasterImage {
        let cells: u32 = text
            .chars()
            .map(|ch| if ch == ' ' { 4 } else { 6 })
            .sum();
        let width = (cells + 2) * scale;
        let height = 9 * scale;
        let mut pixels = vec![255u8; (width * height * 4) as usize];
        let mut cursor = scale; // one cell of left margin
        let top = scale;
        for ch in text.chars() {
            if ch == ' ' {
                cursor += 4 * scale;
                continue;
            }
            let rows = face()
                .iter()
                .find(|(candidate, _)| *candidate == ch)
                .map(|(_, rows)| *rows)
                .unwrap_or([".....", ".....", ".....", ".....", ".....", ".....", "....."]);
            for (row_index, row) in rows.iter().enumerate() {
                for (col_index, cell) in row.chars().enumerate() {
                    if cell != '#' {
                        continue;
                    }
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let x = cursor + col_index as u32 * scale + dx;
                            let y = top + row_index as u32 * scale + dy;
                            if x < width && y < height {
                                let offset = ((y * width + x) * 4) as usize;
                                pixels[offset] = 0;
                                pixels[offset + 1] = 0;
                                pixels[offset + 2] = 0;
                                pixels[offset + 3] = 255;
                            }
                        }
                    }
                }
            }
            cursor += 6 * scale;
        }
        RasterImage::new(width, height, pixels)
    }

    #[test]
    fn a_pack_reads_printed_words_and_places_their_boxes_in_page_points() {
        let root = scratch_root();
        write_pack(&root, "en", &['H', 'E', 'L', 'O', 'P', 'D', 'F', 'C', 'R', 'K', '1', '2', '3']);
        let engine = load_for_language(&[root.clone()], "en").expect("load");
        assert_eq!(engine.pack.language, "en");
        assert_eq!(engine.packs.len(), 1);

        let raster = render("HELLO PDF", 4);
        let lines = engine.recognise(&raster, 72).expect("recognised");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "HELLO PDF");
        assert_eq!(lines[0].words.len(), 2);
        assert_eq!(lines[0].words[0].text, "HELLO");
        assert_eq!(lines[0].words[1].text, "PDF");

        // At 72 DPI one pixel is one point. The glyph starts one cell (4 px)
        // from the left and one cell from the top of a 36 px tall page.
        let first = &lines[0].words[0].rect;
        assert!((first.llx - 4.0).abs() < 1.0, "left {}", first.llx);
        assert!((first.ury - 32.0).abs() < 1.0, "top {}", first.ury);
        assert!((first.lly - 4.0).abs() < 1.0, "bottom {}", first.lly);
        assert!(lines[0].words[1].rect.llx > first.urx, "words do not overlap");
        assert!(first.width() > 0.0 && first.height() > 0.0);

        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn the_dpi_maps_the_same_pixels_to_half_size_boxes_at_twice_the_resolution() {
        let root = scratch_root();
        write_pack(&root, "en", &['H', 'E', 'L', 'O', 'P', 'D', 'F']);
        let engine = load_for_language(&[root.clone()], "en").expect("load");
        let raster = render("HELLO", 4);
        let at_72 = engine.recognise(&raster, 72).expect("72");
        let at_144 = engine.recognise(&raster, 144).expect("144");
        assert_eq!(at_72[0].text, at_144[0].text);
        let a = &at_72[0].words[0].rect;
        let b = &at_144[0].words[0].rect;
        assert!((a.width() / 2.0 - b.width()).abs() < 0.01);
        assert!((a.height() / 2.0 - b.height()).abs() < 0.01);
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn two_lines_are_read_top_to_bottom_each_with_its_own_words() {
        let root = scratch_root();
        write_pack(&root, "en", &['H', 'E', 'L', 'O', 'P', 'D', 'F', 'C', 'R', 'K', '1', '2', '3']);
        let engine = load_for_language(&[root.clone()], "en").expect("load");

        // Two rasters stacked: "HELLO PDF" on the upper half, "OCR 123" below.
        let upper = render("HELLO PDF", 4);
        let lower = render("OCR 123", 4);
        let gap = 12u32;
        let width = upper.width.max(lower.width);
        let height = upper.height + gap + lower.height;
        let mut pixels = vec![255u8; (width * height * 4) as usize];
        let blit = |pixels: &mut Vec<u8>, source: &RasterImage, top: u32| {
            for y in 0..source.height {
                for x in 0..source.width {
                    let src = ((y * source.width + x) * 4) as usize;
                    let dst = (((top + y) * width + x) * 4) as usize;
                    pixels[dst..dst + 4].copy_from_slice(&source.pixels[src..src + 4]);
                }
            }
        };
        blit(&mut pixels, &upper, 0);
        blit(&mut pixels, &lower, upper.height + gap);

        let raster = RasterImage::new(width, height, pixels);
        let lines = engine.recognise(&raster, 72).expect("recognised");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "HELLO PDF");
        assert_eq!(lines[1].text, "OCR 123");
        assert!(lines[0].words[0].rect.lly > lines[1].words[0].rect.ury);

        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_pack_without_glyphs_is_reported_as_missing_data_not_accepted() {
        let root = scratch_root();
        let pack_dir = root.join("en");
        std::fs::create_dir_all(&pack_dir).expect("pack dir");
        std::fs::write(pack_dir.join("model.bin"), b"data").expect("model file");

        let error = load_for_language(&[root.clone()], "en").expect_err("no glyphs");
        assert_eq!(error.code, ErrorCode::OcrModelMissing);
        assert!(error.message.contains("glyphs.txt"), "{}", error.message);
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_corrupt_glyph_file_names_the_reason_and_loads_nothing() {
        let root = scratch_root();
        let pack_dir = root.join("en");
        std::fs::create_dir_all(&pack_dir).expect("pack dir");
        std::fs::write(
            pack_dir.join("glyphs.txt"),
            "@ U+0041\n##.##\n#...\n", // second row shorter than the first
        )
        .expect("glyphs");
        let error = load_for_language(&[root.clone()], "en").expect_err("corrupt");
        assert_eq!(error.code, ErrorCode::OcrModelMissing);
        assert!(error.message.contains("different widths"), "{}", error.message);

        std::fs::write(pack_dir.join("glyphs.txt"), "@ U+0041\n.....\n").expect("glyphs");
        let error = load_for_language(&[root.clone()], "en").expect_err("no ink");
        assert!(error.message.contains("no ink"), "{}", error.message);
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_shape_with_no_template_is_skipped_rather_than_guessed() {
        let root = scratch_root();
        write_pack(&root, "en", &['H', 'E', 'L', 'O']);
        let engine = load_for_language(&[root.clone()], "en").expect("load");

        // A solid block matches no letter template.
        let mut pixels = vec![255u8; 40 * 40 * 4];
        for y in 10..30u32 {
            for x in 10..30u32 {
                let offset = ((y * 40 + x) * 4) as usize;
                pixels[offset] = 0;
                pixels[offset + 1] = 0;
                pixels[offset + 2] = 0;
            }
        }
        let block = RasterImage::new(40, 40, pixels);
        assert!(engine.recognise(&block, 72).expect("recognised").is_empty());

        // A blank white page has no ink at all.
        let blank = RasterImage::new(16, 16, vec![255u8; 16 * 16 * 4]);
        assert!(engine.recognise(&blank, 72).expect("recognised").is_empty());

        // Only letters in the pack are read: "P" is not in it, so "H" survives
        // and the rest is skipped rather than approximated.
        let raster = render("HELLO", 4);
        let lines = engine.recognise(&raster, 72).expect("recognised");
        assert_eq!(lines[0].text, "HELLO");
        let partial = render("HP", 4);
        let lines = engine.recognise(&partial, 72).expect("recognised");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "H");

        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn several_language_packs_merge_into_one_engine() {
        let root = scratch_root();
        write_pack(&root, "en", &['H', 'E', 'L', 'O']);
        write_pack(&root, "id", &['P', 'D', 'F']);
        let engine = load_for_languages(
            &[root.clone()],
            &["en".to_string(), "id".to_string()],
        )
        .expect("load both");
        assert_eq!(engine.packs.len(), 2);
        assert_eq!(engine.pack.language, "en");

        let raster = render("HELLO PDF", 4);
        let lines = engine.recognise(&raster, 72).expect("recognised");
        assert_eq!(lines[0].text, "HELLO PDF");

        let error = load_for_languages(&[root.clone()], &[]).expect_err("no language");
        assert_eq!(error.code, ErrorCode::OcrModelMissing);
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn an_inconsistent_raster_or_zero_dpi_is_refused() {
        let root = scratch_root();
        write_pack(&root, "en", &['H']);
        let engine = load_for_language(&[root.clone()], "en").expect("load");
        let image = RasterImage::new(2, 2, vec![0u8; 8]);
        assert_eq!(
            engine.recognise(&image, 72).expect_err("refused").code,
            ErrorCode::Internal
        );
        let good = RasterImage::new(2, 2, vec![255u8; 16]);
        assert_eq!(
            engine.recognise(&good, 0).expect_err("refused").code,
            ErrorCode::InvalidPlan
        );
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_missing_pack_is_reported_before_any_pixels_are_read() {
        let root = scratch_root();
        let roots = vec![root.clone()];
        let error = load_for_language(&roots, "id").expect_err("missing pack");
        assert_eq!(error.code, ErrorCode::OcrModelMissing);
        assert!(error.detail.expect("detail").contains("id"));

        std::fs::remove_dir_all(&root).expect("cleanup");
    }
}
