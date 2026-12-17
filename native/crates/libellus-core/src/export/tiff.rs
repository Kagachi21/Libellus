//! Baseline TIFF export (FR-60).
//!
//! One multi-page TIFF file: one IFD per page, one uncompressed RGB strip per
//! IFD. The encoder is hand-written over [`RasterImage`] so no second image
//! codec enters the build, and the pixels come from the same `PageRasterizer`
//! seam every other raster export uses.
//!
//! The layout is TIFF 6.0 baseline, little-endian. Each IFD is written first,
//! then its out-of-line values (`BitsPerSample`, `XResolution`,
//! `YResolution`), then the strip the IFD points at; the next IFD follows the
//! strip it does not own, which is why every offset is computed before the
//! first byte of the page is pushed. Alpha is flattened onto white, because
//! baseline RGB TIFF has no alpha channel.

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::limits::{EXPORT_DPI_MAX, EXPORT_DPI_MIN};
use crate::traits::RasterImage;

/// The one sentence a TIFF export report carries.
pub const TIFF_LIMITATION: &str = "TIFF export writes one uncompressed RGB TIFF file with one image (IFD) per exported page at the requested DPI. It writes no LZW, Deflate or JPEG compression, and it flattens transparency onto white because baseline RGB TIFF has no alpha channel.";

/// What one TIFF export produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffExport {
    pub bytes: Vec<u8>,
    /// Always 1: one multi-page file, not one file per page.
    pub file_count: u32,
    /// One per exported page.
    pub ifd_count: u32,
    /// The first page's pixel size; every IFD carries its own dimensions.
    pub width_px: u32,
    pub height_px: u32,
    pub warnings: Vec<String>,
}

/// The thirteen baseline tags, in ascending order as the specification requires.
const TAG_COUNT: u16 = 13;
/// Entry count (2) + 12 bytes per entry + next-IFD offset (4).
const IFD_BYTES: u64 = 2 + 12 * TAG_COUNT as u64 + 4;
/// BitsPerSample (3 × SHORT) + XResolution (RATIONAL) + YResolution (RATIONAL).
const EXTRA_BYTES: u64 = 6 + 8 + 8;

const TAG_IMAGE_WIDTH: u16 = 256;
const TAG_IMAGE_LENGTH: u16 = 257;
const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_STRIP_OFFSETS: u16 = 273;
const TAG_SAMPLES_PER_PIXEL: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_BYTE_COUNTS: u16 = 279;
const TAG_X_RESOLUTION: u16 = 282;
const TAG_Y_RESOLUTION: u16 = 283;
const TAG_PLANAR_CONFIGURATION: u16 = 284;
const TAG_RESOLUTION_UNIT: u16 = 296;

const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;

/// Encodes `images` as one multi-page TIFF at `dpi`.
pub fn write(images: &[RasterImage], dpi: u16) -> CoreResult<TiffExport> {
    if images.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("There are no pages to export, so no TIFF was written."));
    }
    if !(EXPORT_DPI_MIN..=EXPORT_DPI_MAX).contains(&dpi) {
        return Err(CoreError::new(ErrorCode::Unsupported).with_message(format!(
            "The DPI must be between {EXPORT_DPI_MIN} and {EXPORT_DPI_MAX}, and {dpi} was given."
        )));
    }

    let mut strips: Vec<u64> = Vec::with_capacity(images.len());
    for image in images {
        if image.width == 0 || image.height == 0 {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("A page rendered to zero pixels, so no TIFF was written."));
        }
        if !image.is_consistent() {
            return Err(CoreError::new(ErrorCode::Internal).with_message(
                "A page raster does not match the dimensions it reports, so no TIFF was written.",
            ));
        }
        let bytes = u64::from(image.width)
            .saturating_mul(u64::from(image.height))
            .saturating_mul(3);
        strips.push(bytes);
    }

    let per_page = IFD_BYTES.saturating_add(EXTRA_BYTES);
    let mut total: u64 = 8;
    for strip in &strips {
        total = total
            .saturating_add(per_page)
            .saturating_add(*strip);
    }
    if total > u64::from(u32::MAX) {
        return Err(CoreError::new(ErrorCode::TooLarge).with_message(
            "The TIFF would be larger than 4 GB, which baseline TIFF offsets cannot address.",
        ));
    }

    let mut out: Vec<u8> = Vec::with_capacity(total as usize);
    out.extend_from_slice(b"II");
    push_u16(&mut out, 42);
    push_u32(&mut out, 8);

    let first = &images[0];
    let mut cursor: u64 = 8;
    let mut warnings: Vec<String> = Vec::new();
    for (index, image) in images.iter().enumerate() {
        let last = index + 1 == images.len();
        if image.width != first.width || image.height != first.height {
            warnings.push(format!(
                "Page {} is {}x{} px while page 1 is {}x{} px; each IFD keeps its own dimensions.",
                index + 1,
                image.width,
                image.height,
                first.width,
                first.height
            ));
        }

        let ifd_offset = cursor;
        let bits_offset = ifd_offset + IFD_BYTES;
        let x_resolution_offset = bits_offset + 6;
        let y_resolution_offset = x_resolution_offset + 8;
        let strip_offset = ifd_offset + per_page;
        let strip_bytes = strips[index];
        let next_ifd = if last {
            0
        } else {
            strip_offset + strip_bytes
        };

        push_u16(&mut out, TAG_COUNT);
        push_entry(&mut out, TAG_IMAGE_WIDTH, TYPE_LONG, 1, image.width);
        push_entry(&mut out, TAG_IMAGE_LENGTH, TYPE_LONG, 1, image.height);
        push_entry(
            &mut out,
            TAG_BITS_PER_SAMPLE,
            TYPE_SHORT,
            3,
            offset_u32(bits_offset)?,
        );
        push_entry(&mut out, TAG_COMPRESSION, TYPE_SHORT, 1, 1);
        push_entry(&mut out, TAG_PHOTOMETRIC, TYPE_SHORT, 1, 2);
        push_entry(
            &mut out,
            TAG_STRIP_OFFSETS,
            TYPE_LONG,
            1,
            offset_u32(strip_offset)?,
        );
        push_entry(&mut out, TAG_SAMPLES_PER_PIXEL, TYPE_SHORT, 1, 3);
        push_entry(&mut out, TAG_ROWS_PER_STRIP, TYPE_LONG, 1, image.height);
        push_entry(
            &mut out,
            TAG_STRIP_BYTE_COUNTS,
            TYPE_LONG,
            1,
            offset_u32(strip_bytes)?,
        );
        push_entry(
            &mut out,
            TAG_X_RESOLUTION,
            TYPE_RATIONAL,
            1,
            offset_u32(x_resolution_offset)?,
        );
        push_entry(
            &mut out,
            TAG_Y_RESOLUTION,
            TYPE_RATIONAL,
            1,
            offset_u32(y_resolution_offset)?,
        );
        push_entry(&mut out, TAG_PLANAR_CONFIGURATION, TYPE_SHORT, 1, 1);
        push_entry(&mut out, TAG_RESOLUTION_UNIT, TYPE_SHORT, 1, 2);
        push_u32(&mut out, offset_u32(next_ifd)?);

        push_u16(&mut out, 8);
        push_u16(&mut out, 8);
        push_u16(&mut out, 8);
        push_u32(&mut out, u32::from(dpi));
        push_u32(&mut out, 1);
        push_u32(&mut out, u32::from(dpi));
        push_u32(&mut out, 1);

        for pixel in image.pixels.chunks_exact(4) {
            let alpha = u32::from(pixel[3]);
            if alpha == 255 {
                out.extend_from_slice(&pixel[..3]);
            } else {
                let flatten = |channel: u8| -> u8 {
                    ((u32::from(channel) * alpha + 255 * (255 - alpha)) / 255) as u8
                };
                out.push(flatten(pixel[0]));
                out.push(flatten(pixel[1]));
                out.push(flatten(pixel[2]));
            }
        }

        cursor = strip_offset + strip_bytes;
    }

    Ok(TiffExport {
        bytes: out,
        file_count: 1,
        ifd_count: u32::try_from(images.len()).unwrap_or(u32::MAX),
        width_px: first.width,
        height_px: first.height,
        warnings,
    })
}

fn offset_u32(value: u64) -> CoreResult<u32> {
    u32::try_from(value).map_err(|_| {
        CoreError::new(ErrorCode::TooLarge)
            .with_message("The TIFF would be larger than 4 GB, which baseline TIFF offsets cannot address.")
    })
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// One 12-byte directory entry. A value that fits in four bytes is stored in
/// the entry itself, left-justified; anything larger is an offset to the
/// out-of-line data.
fn push_entry(out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32) {
    push_u16(out, tag);
    push_u16(out, kind);
    push_u32(out, count);
    if kind == TYPE_SHORT && count == 1 {
        push_u16(out, value as u16);
        push_u16(out, 0);
    } else {
        push_u32(out, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, rgba: [u8; 4]) -> RasterImage {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            pixels.extend_from_slice(&rgba);
        }
        RasterImage::new(width, height, pixels)
    }

    #[test]
    fn a_single_page_is_a_little_endian_tiff_with_one_ifd() {
        let export = write(&[solid(2, 3, [255, 0, 0, 255])], 150).expect("encode");
        assert_eq!(&export.bytes[..2], b"II");
        assert_eq!(export.file_count, 1);
        assert_eq!(export.ifd_count, 1);
        assert_eq!(export.width_px, 2);
        assert_eq!(export.height_px, 3);
        let first_ifd = u32::from_le_bytes(export.bytes[4..8].try_into().expect("header"));
        assert_eq!(first_ifd, 8);
        let entries = u16::from_le_bytes(export.bytes[8..10].try_into().expect("count"));
        assert_eq!(entries, TAG_COUNT);
        // The single strip is 2 x 3 RGB pixels, all red.
        assert_eq!(export.bytes.len(), 8 + (IFD_BYTES + EXTRA_BYTES + 18) as usize);
        assert_eq!(&export.bytes[export.bytes.len() - 18..], &[255, 0, 0].repeat(6)[..]);
    }

    #[test]
    fn each_page_gets_an_ifd_and_the_chain_links_them() {
        let export = write(
            &[solid(1, 1, [255, 255, 255, 255]), solid(1, 1, [0, 0, 255, 255])],
            150,
        )
        .expect("encode");
        assert_eq!(export.ifd_count, 2);
        let first_ifd = u32::from_le_bytes(export.bytes[4..8].try_into().expect("header")) as usize;
        let first_next = u32::from_le_bytes(
            export.bytes[first_ifd + 2 + 12 * TAG_COUNT as usize..][..4]
                .try_into()
                .expect("next offset"),
        ) as usize;
        assert_eq!(first_next, 8 + (IFD_BYTES + EXTRA_BYTES + 3) as usize);
        let second_count = u16::from_le_bytes(export.bytes[first_next..first_next + 2].try_into().expect("count"));
        assert_eq!(second_count, TAG_COUNT);
        let second_next = u32::from_le_bytes(
            export.bytes[first_next + 2 + 12 * TAG_COUNT as usize..][..4]
                .try_into()
                .expect("next offset"),
        );
        assert_eq!(second_next, 0);
    }

    #[test]
    fn alpha_is_flattened_onto_white() {
        let export = write(&[solid(1, 1, [0, 0, 0, 0])], 150).expect("encode");
        assert_eq!(&export.bytes[export.bytes.len() - 3..], &[255, 255, 255]);
    }

    #[test]
    fn an_empty_export_or_a_bad_dpi_is_refused() {
        assert!(write(&[], 150).is_err());
        assert!(write(&[solid(1, 1, [0, 0, 0, 255])], 1).is_err());
    }
}
