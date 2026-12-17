//! Compression presets and custom image quality (FR-44, FR-45).
//!
//! Each preset is one stated policy over image downsampling and stream
//! compression:
//!
//! | Preset | DPI cap | Default image quality | Streams |
//! |---|---|---|---|
//! | `web` | 150 | 60 | lossless DEFLATE recompression |
//! | `print` | 300 | 80 | lossless DEFLATE recompression |
//! | `archive` | none | 100 (no image re-encode) | lossless DEFLATE of uncompressed streams only |
//!
//! **What this build can re-encode.** Images stored as raw samples
//! (`/DeviceGray` or `/DeviceRGB`, 8 bits, no `/SMask`, no `/Decode`, filter
//! absent or `/FlateDecode`) are downsampled with a box filter to the preset's
//! DPI cap and quantised to the quality value, then written back as Flate.
//! A JPEG (`/DCTDecode`) stream is left byte-identical and counted as skipped,
//! because re-encoding JPEG needs a codec this crate does not carry; `archive`
//! therefore leaves every JPEG byte-identical, which is exactly what FR-44
//! asks of it. The report says how many images were re-encoded, downsampled and
//! skipped so a caller never has to assume all of them were touched.
//!
//! A re-encoded stream replaces the original only when it is smaller; a
//! re-encode that grew the file is discarded and counted as skipped, so
//! `compress` never makes an image larger.

use std::collections::BTreeMap;

use lopdf::{Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

use crate::edit::xobject_draws;
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::image_redaction::{self, DecodedImage};
use crate::pdf::{inherit, objects, zlib};

/// The one sentence every compress report carries.
pub const COMPRESS_LIMITATION: &str = "Images stored as raw 8-bit DeviceGray/DeviceRGB samples are downsampled with a box filter to the preset's DPI cap and quantised to the quality value, then written as FlateDecode; a re-encode is kept only when it is smaller. JPEG (/DCTDecode) streams are left byte-identical and counted as skipped because this build carries no JPEG codec. Streams are recompressed losslessly with DEFLATE.";

/// One of the three named compression policies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressPreset {
    Web,
    Print,
    Archive,
}

impl CompressPreset {
    /// Every preset, in the order the CLI help lists them.
    pub const ALL: [CompressPreset; 3] = [
        CompressPreset::Web,
        CompressPreset::Print,
        CompressPreset::Archive,
    ];

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "web" => Some(CompressPreset::Web),
            "print" => Some(CompressPreset::Print),
            "archive" => Some(CompressPreset::Archive),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CompressPreset::Web => "web",
            CompressPreset::Print => "print",
            CompressPreset::Archive => "archive",
        }
    }

    /// The DPI cap for image downsampling; `None` means never downsample.
    pub fn dpi_cap(self) -> Option<u32> {
        match self {
            CompressPreset::Web => Some(150),
            CompressPreset::Print => Some(300),
            CompressPreset::Archive => None,
        }
    }

    /// The image quality used when `--image-quality` is not given.
    pub fn default_quality(self) -> u8 {
        match self {
            CompressPreset::Web => 60,
            CompressPreset::Print => 80,
            CompressPreset::Archive => 100,
        }
    }

    /// The preset's policy in one sentence, for the report.
    pub fn policy(self) -> &'static str {
        match self {
            CompressPreset::Web => {
                "Downsample images to at most 150 DPI, re-encode raw images at quality 60, recompress streams losslessly."
            }
            CompressPreset::Print => {
                "Downsample images to at most 300 DPI, re-encode raw images at quality 80, recompress streams losslessly."
            }
            CompressPreset::Archive => {
                "Re-encode no image (quality 100); recompress uncompressed streams losslessly; JPEG streams stay byte-identical."
            }
        }
    }
}

/// What to compress and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressSpec {
    pub preset: CompressPreset,
    /// 1–100; overrides the preset's default quality when present.
    pub image_quality: Option<u8>,
}

impl CompressSpec {
    pub fn new(preset: CompressPreset) -> Self {
        Self {
            preset,
            image_quality: None,
        }
    }

    pub fn quality(&self) -> u8 {
        self.image_quality
            .unwrap_or_else(|| self.preset.default_quality())
    }

    pub fn validate(&self) -> CoreResult<()> {
        if let Some(quality) = self.image_quality {
            if quality == 0 || quality > 100 {
                return Err(CoreError::new(ErrorCode::Unsupported)
                    .with_message(format!(
                        "Image quality must be between 1 and 100, and {quality} was given."
                    ))
                    .with_detail(format!("image_quality={quality}")));
            }
        }
        Ok(())
    }
}

/// What the compression pass actually changed, filled by the pass itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressReport {
    pub preset: String,
    pub quality: u8,
    pub dpi_cap: Option<u32>,
    pub images_seen: u32,
    pub images_reencoded: u32,
    pub images_downsampled: u32,
    pub images_skipped: u32,
    pub streams_recompressed: u32,
    pub bytes_before: u64,
    pub bytes_after: u64,
}

/// Compresses the grafted document in place.
pub fn apply(
    doc: &mut Document,
    page_ids: &[ObjectId],
    spec: &CompressSpec,
) -> CoreResult<CompressReport> {
    spec.validate()?;
    let mut report = CompressReport {
        preset: spec.preset.as_str().to_string(),
        quality: spec.quality(),
        dpi_cap: spec.preset.dpi_cap(),
        ..CompressReport::default()
    };

    // ---- Images ----------------------------------------------------------
    let mut seen: BTreeMap<ObjectId, (u32, u32, f64)> = BTreeMap::new();
    for page_id in page_ids {
        let content = page_content_bytes(doc, *page_id);
        let draws = xobject_draws(&content).unwrap_or_default();
        for (name, id, width, height) in page_images(doc, *page_id) {
            let dpi = placement_dpi(&draws, &name, width, height);
            let entry = seen.entry(id).or_insert((width, height, 0.0));
            entry.0 = width;
            entry.1 = height;
            if dpi > entry.2 {
                entry.2 = dpi;
            }
        }
    }
    report.images_seen = u32::try_from(seen.len()).unwrap_or(u32::MAX);

    let quality = report.quality;
    let dpi_cap = report.dpi_cap;
    for (id, (width, height, dpi)) in seen {
        let stored_before = match objects::as_stream(doc, &objects::ref_of(id)) {
            Some(stream) => stream.content.len() as u64,
            None => {
                report.images_skipped = report.images_skipped.saturating_add(1);
                continue;
            }
        };
        if quality >= 100 {
            report.images_skipped = report.images_skipped.saturating_add(1);
            continue;
        }
        let mut image = match image_redaction::decode_image(doc, id) {
            Ok(image) => image,
            Err(_) => {
                report.images_skipped = report.images_skipped.saturating_add(1);
                continue;
            }
        };

        let mut changed = false;
        let mut downsampled = false;
        if let Some(cap) = dpi_cap {
            if cap > 0 && dpi > f64::from(cap) {
                let scale = f64::from(cap) / dpi;
                let new_w = ((f64::from(width) * scale).round() as u32).clamp(1, width);
                let new_h = ((f64::from(height) * scale).round() as u32).clamp(1, height);
                if new_w < width || new_h < height {
                    image = downsample(&image, new_w, new_h);
                    downsampled = true;
                    changed = true;
                }
            }
        }
        if quantise(&mut image.samples, quality) {
            changed = true;
        }
        if !changed {
            report.images_skipped = report.images_skipped.saturating_add(1);
            continue;
        }

        let bytes = zlib::compress(&image.samples);
        let new_len = bytes.len() as u64;
        if new_len >= stored_before {
            report.images_skipped = report.images_skipped.saturating_add(1);
            continue;
        }
        let mut dict = objects::dictionary_of(doc, id)
            .cloned()
            .unwrap_or_default();
        objects::dict_remove(&mut dict, b"Filter");
        objects::dict_remove(&mut dict, b"DecodeParms");
        objects::dict_remove(&mut dict, b"Decode");
        objects::set_object(&mut dict, b"Filter", objects::name_object("FlateDecode"));
        objects::set_object(
            &mut dict,
            b"Width",
            objects::integer_object(i64::from(image.width)),
        );
        objects::set_object(
            &mut dict,
            b"Height",
            objects::integer_object(i64::from(image.height)),
        );
        objects::set_object_at(doc, id, Object::Stream(objects::make_stream(dict, bytes)));

        report.images_reencoded = report.images_reencoded.saturating_add(1);
        if downsampled {
            report.images_downsampled = report.images_downsampled.saturating_add(1);
        }
        report.bytes_before = report.bytes_before.saturating_add(stored_before);
        report.bytes_after = report.bytes_after.saturating_add(new_len);
    }

    // ---- Non-image streams -----------------------------------------------
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        let (before, after, dict, compressed) = {
            let Some(object) = objects::object_at(doc, id) else {
                continue;
            };
            let Object::Stream(stream) = object else {
                continue;
            };
            if objects::get_name(&stream.dict, b"Subtype") == Some("Image") {
                continue;
            }
            if objects::get_name(&stream.dict, b"Type") == Some("XRef") {
                continue;
            }
            let filter = objects::get_name(&stream.dict, b"Filter");
            if !matches!(filter, None | Some("FlateDecode")) {
                continue;
            }
            // Archive leaves existing Flate streams alone and only packs
            // uncompressed ones, so its recompression is strictly lossless.
            if filter == Some("FlateDecode") && spec.preset == CompressPreset::Archive {
                continue;
            }
            let (decoded, ok) = objects::stream_content(stream);
            if !ok {
                continue;
            }
            let compressed = zlib::compress(&decoded);
            if compressed.len() >= stream.content.len() {
                continue;
            }
            let mut dict = stream.dict.clone();
            objects::dict_remove(&mut dict, b"DecodeParms");
            objects::set_object(&mut dict, b"Filter", objects::name_object("FlateDecode"));
            let before = stream.content.len() as u64;
            let after = compressed.len() as u64;
            (before, after, dict, compressed)
        };
        objects::set_object_at(
            doc,
            id,
            Object::Stream(objects::make_stream(dict, compressed)),
        );
        report.streams_recompressed = report.streams_recompressed.saturating_add(1);
        report.bytes_before = report.bytes_before.saturating_add(before);
        report.bytes_after = report.bytes_after.saturating_add(after);
    }

    Ok(report)
}

/// The image XObjects reachable from one page's inherited resources.
pub(crate) fn page_images(doc: &Document, page_id: ObjectId) -> Vec<(String, ObjectId, u32, u32)> {
    let mut out = Vec::new();
    let Some(resources) = inherit::resolve(doc, page_id).resources else {
        return out;
    };
    let Some(resources) = objects::dict_of(doc, &resources) else {
        return out;
    };
    let Some(entry) = objects::dict_get(resources, b"XObject") else {
        return out;
    };
    let Some(dict) = objects::dict_of(doc, entry) else {
        return out;
    };
    for (key, value) in objects::dict_entries(dict) {
        let Some(id) = objects::object_id(value) else {
            continue;
        };
        let Some(stream) = objects::as_stream(doc, value) else {
            continue;
        };
        if objects::get_name(&stream.dict, b"Subtype") != Some("Image") {
            continue;
        }
        let width = objects::get_int(&stream.dict, b"Width")
            .unwrap_or(0)
            .max(0) as u32;
        let height = objects::get_int(&stream.dict, b"Height")
            .unwrap_or(0)
            .max(0) as u32;
        out.push((String::from_utf8_lossy(key).into_owned(), id, width, height));
    }
    out
}

/// A page's decoded content bytes, read without modifying the page.
pub(crate) fn page_content_bytes(doc: &Document, page_id: ObjectId) -> Vec<u8> {
    let mut out = Vec::new();
    let Some(page) = objects::dictionary_of(doc, page_id) else {
        return out;
    };
    let Some(contents) = objects::dict_get(page, b"Contents") else {
        return out;
    };
    let Some(resolved) = objects::resolve(doc, contents) else {
        return out;
    };
    match resolved {
        Object::Stream(stream) => {
            let (bytes, ok) = objects::stream_content(stream);
            if ok {
                out.extend_from_slice(&bytes);
            }
        }
        Object::Array(items) => {
            for item in items {
                if let Some(stream) = objects::as_stream(doc, item) {
                    let (bytes, ok) = objects::stream_content(stream);
                    if ok {
                        out.extend_from_slice(&bytes);
                        out.push(b'\n');
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// The highest effective DPI this image is drawn at on the page.
pub(crate) fn placement_dpi(draws: &[crate::edit::XObjectDraw], name: &str, width: u32, height: u32) -> f64 {
    let mut best = 0.0f64;
    for draw in draws.iter().filter(|draw| draw.name == name) {
        let matrix = draw.matrix;
        let width_pt = (matrix.a * matrix.a + matrix.b * matrix.b).sqrt();
        let height_pt = (matrix.c * matrix.c + matrix.d * matrix.d).sqrt();
        if width_pt <= 0.0 || height_pt <= 0.0 {
            continue;
        }
        let dpi_x = f64::from(width) * 72.0 / width_pt;
        let dpi_y = f64::from(height) * 72.0 / height_pt;
        let dpi = dpi_x.max(dpi_y);
        if dpi > best {
            best = dpi;
        }
    }
    best
}

/// Box-filters the samples to `new_w` × `new_h`.
fn downsample(image: &DecodedImage, new_w: u32, new_h: u32) -> DecodedImage {
    let components = image.components.max(1);
    let source_w = image.width as usize;
    let source_h = image.height as usize;
    let target_w = new_w as usize;
    let target_h = new_h as usize;
    let mut out = vec![0u8; target_w * target_h * components];

    for y in 0..target_h {
        let y0 = y * source_h / target_h;
        let y1 = (((y + 1) * source_h + target_h - 1) / target_h)
            .max(y0 + 1)
            .min(source_h);
        for x in 0..target_w {
            let x0 = x * source_w / target_w;
            let x1 = (((x + 1) * source_w + target_w - 1) / target_w)
                .max(x0 + 1)
                .min(source_w);
            for component in 0..components {
                let mut sum = 0u64;
                let mut count = 0u64;
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let index = (sy * source_w + sx) * components + component;
                        sum += u64::from(image.samples[index]);
                        count += 1;
                    }
                }
                out[(y * target_w + x) * components + component] = if count == 0 {
                    0
                } else {
                    (sum / count) as u8
                };
            }
        }
    }

    DecodedImage {
        samples: out,
        width: new_w,
        height: new_h,
        components,
        stored_len: image.stored_len,
    }
}

/// Quantises samples towards a coarser grid; returns whether any byte changed.
fn quantise(samples: &mut [u8], quality: u8) -> bool {
    let step = u16::from((100u16.saturating_sub(u16::from(quality)) / 4).max(1));
    if step <= 1 {
        return false;
    }
    let half = step / 2;
    let mut changed = false;
    for sample in samples.iter_mut() {
        let value = u16::from(*sample);
        let quantised = (((value + half) / step) * step).min(255) as u8;
        if quantised != *sample {
            *sample = quantised;
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_state_their_policy() {
        assert_eq!(CompressPreset::parse("WEB"), Some(CompressPreset::Web));
        assert_eq!(CompressPreset::parse("print"), Some(CompressPreset::Print));
        assert_eq!(CompressPreset::parse("archive"), Some(CompressPreset::Archive));
        assert_eq!(CompressPreset::parse("zip"), None);
        assert_eq!(CompressPreset::Web.dpi_cap(), Some(150));
        assert_eq!(CompressPreset::Print.dpi_cap(), Some(300));
        assert_eq!(CompressPreset::Archive.dpi_cap(), None);
        assert_eq!(CompressPreset::Web.default_quality(), 60);
        assert_eq!(CompressPreset::Archive.default_quality(), 100);
    }

    #[test]
    fn quality_must_be_between_one_and_a_hundred() {
        assert!(CompressSpec {
            preset: CompressPreset::Web,
            image_quality: Some(1)
        }
        .validate()
        .is_ok());
        assert!(CompressSpec {
            preset: CompressPreset::Web,
            image_quality: Some(100)
        }
        .validate()
        .is_ok());
        assert!(CompressSpec {
            preset: CompressPreset::Web,
            image_quality: Some(0)
        }
        .validate()
        .is_err());
        assert!(CompressSpec {
            preset: CompressPreset::Web,
            image_quality: Some(101)
        }
        .validate()
        .is_err());
    }

    #[test]
    fn downsampling_halves_the_grid_with_a_box_filter() {
        let image = DecodedImage {
            samples: vec![0, 100, 200, 255],
            width: 2,
            height: 2,
            components: 1,
            stored_len: 4,
        };
        let small = downsample(&image, 1, 1);
        assert_eq!(small.width, 1);
        assert_eq!(small.height, 1);
        assert_eq!(small.samples, vec![138]); // (0+100+200+255)/4 = 138
    }

    #[test]
    fn quantising_reduces_distinct_values() {
        let mut samples = vec![10u8, 12, 128, 250];
        assert!(quantise(&mut samples, 60));
        assert_eq!(samples, vec![10, 10, 130, 250]);
        let mut untouched = vec![10u8, 20, 30];
        assert!(!quantise(&mut untouched, 100));
    }
}
