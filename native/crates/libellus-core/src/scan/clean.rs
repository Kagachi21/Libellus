//! FR-110: optional pixel cleanup before a scan becomes a PDF page.
//!
//! The three steps run in one fixed order on one captured raster: deskew
//! rotates the image about its centre so text lines are horizontal, despeckle
//! removes isolated dark blobs, and sharpen applies an unsharp mask. The page
//! keeps its pixel dimensions and alpha; nothing is cropped, and colour,
//! brightness and contrast are not changed. Cleanup runs on pixels on their way
//! into `images_to_pdf` and never rewrites an existing PDF page.

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::traits::RasterImage;

/// The one honest statement about what cleanup changes.
pub const SCAN_CLEAN_LIMITATION: &str = "Cleanup works on the pixels of one captured page before it becomes a PDF page: deskew rotates the whole image about its centre (corners are filled white and nothing is cropped), despeckle removes isolated dark blobs of at most 4 pixels, and sharpen applies an unsharp mask. The page keeps its pixel dimensions, and colour, brightness and contrast are not changed. An existing PDF page is never rewritten.";

/// Largest dark blob despeckle removes, in pixels.
pub const SPECKLE_MAX_PIXELS: u32 = 4;

/// Largest skew angle deskew searches for, in degrees.
pub const DESKEW_MAX_DEGREES: f32 = 10.0;

/// Below this estimated angle the page is treated as straight and its pixels
/// are left untouched.
const DESKEW_MIN_DEGREES: f32 = 0.2;

/// Coarse and fine search steps of the skew estimate, in degrees.
const DESKEW_COARSE_STEP: f32 = 0.5;
const DESKEW_FINE_STEP: f32 = 0.1;

/// Amount of the unsharp mask sharpen applies.
const SHARPEN_AMOUNT: f32 = 1.0;

/// The longest side of the ink grid the skew estimate projects, in cells.
/// Downsampling keeps the angle search linear in a bounded number of points;
/// a cell is ink when any pixel inside it is ink, so thin strokes survive.
const SKEW_GRID_MAX_SIDE: usize = 900;

/// Which cleanup steps the user asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanCleanup {
    pub deskew: bool,
    pub despeckle: bool,
    pub sharpen: bool,
}

impl ScanCleanup {
    /// No step requested.
    pub const NONE: Self = Self {
        deskew: false,
        despeckle: false,
        sharpen: false,
    };

    /// True when no step was requested, so the raster can skip cleanup.
    pub fn is_empty(&self) -> bool {
        !(self.deskew || self.despeckle || self.sharpen)
    }
}

/// What cleanup actually did to the pixels, filled by the cleanup itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanCleanupReport {
    pub width: u32,
    pub height: u32,
    /// The skew the estimator measured, in degrees counter-clockwise.
    pub deskew_degrees: f32,
    /// True when the rotation was applied.
    pub deskew_applied: bool,
    /// Dark blobs removed by despeckle.
    pub speckles_removed: u32,
    /// True when the unsharp mask ran.
    pub sharpened: bool,
}

impl ScanCleanupReport {
    /// One line for the completion message, naming only what changed.
    pub fn note(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.deskew_applied {
            parts.push(format!("deskew {:.1}°", self.deskew_degrees));
        }
        if self.speckles_removed > 0 {
            parts.push(format!("{} speckle(s) removed", self.speckles_removed));
        }
        if self.sharpened {
            parts.push("sharpened".to_string());
        }
        if parts.is_empty() {
            "cleanup found nothing to change".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// Applies the requested steps to `image` and returns the new raster.
///
/// The input is not modified. A raster whose buffer does not match its
/// dimensions is refused before any pixel is read.
pub fn clean(
    image: &RasterImage,
    cleanup: &ScanCleanup,
) -> CoreResult<(RasterImage, ScanCleanupReport)> {
    if image.width == 0 || image.height == 0 || !image.is_consistent() {
        return Err(CoreError::new(ErrorCode::Internal).with_message(
            "The scan could not be cleaned because its pixel buffer does not match its dimensions.",
        ));
    }
    let width = image.width as usize;
    let height = image.height as usize;
    let mut pixels = image.pixels.clone();
    let mut report = ScanCleanupReport {
        width: image.width,
        height: image.height,
        deskew_degrees: 0.0,
        deskew_applied: false,
        speckles_removed: 0,
        sharpened: false,
    };

    if cleanup.deskew {
        let luminance = crate::ink::luminance(&pixels);
        if let Some(threshold) = crate::ink::otsu_threshold(&luminance) {
            let ink: Vec<bool> = luminance.iter().map(|&v| v <= threshold).collect();
            let angle = estimate_skew(&ink, width, height);
            report.deskew_degrees = angle;
            if angle.abs() >= DESKEW_MIN_DEGREES {
                pixels = rotate(&pixels, width, height, angle);
                report.deskew_applied = true;
            }
        }
    }
    if cleanup.despeckle {
        report.speckles_removed = despeckle(&mut pixels, width, height);
    }
    if cleanup.sharpen {
        sharpen(&mut pixels, width, height);
        report.sharpened = true;
    }

    Ok((
        RasterImage::new(image.width, image.height, pixels),
        report,
    ))
}

/// Estimates the visual counter-clockwise rotation, in degrees, that makes
/// rows of ink most concentrated.
///
/// Positive is counter-clockwise on screen: content that descends to the right
/// (visually rotated clockwise) needs a positive angle to straighten.
fn estimate_skew(ink: &[bool], width: usize, height: usize) -> f32 {
    let max_side = width.max(height);
    if max_side == 0 {
        return 0.0;
    }
    let scale = (max_side as f32 / SKEW_GRID_MAX_SIDE as f32).max(1.0);
    let grid_w = ((width as f32) / scale).ceil().max(1.0) as usize;
    let grid_h = ((height as f32) / scale).ceil().max(1.0) as usize;
    let mut grid = vec![false; grid_w * grid_h];
    let mut any = false;
    for y in 0..height {
        let gy = ((y as f32) / scale) as usize;
        let row = y * width;
        for x in 0..width {
            if ink[row + x] {
                let gx = ((x as f32) / scale) as usize;
                grid[gy.min(grid_h - 1) * grid_w + gx.min(grid_w - 1)] = true;
                any = true;
            }
        }
    }
    if !any {
        return 0.0;
    }
    let mut points: Vec<(f32, f32)> = Vec::new();
    for y in 0..grid_h {
        for x in 0..grid_w {
            if grid[y * grid_w + x] {
                points.push((x as f32, y as f32));
            }
        }
    }
    let cx = (grid_w as f32 - 1.0) / 2.0;
    let cy = (grid_h as f32 - 1.0) / 2.0;
    let bins = grid_h + grid_w + 4;

    let mut best_angle = 0.0f32;
    let mut best_score = 0u64;
    let coarse_steps = (DESKEW_MAX_DEGREES / DESKEW_COARSE_STEP).round() as i32;
    for step in -coarse_steps..=coarse_steps {
        let angle = step as f32 * DESKEW_COARSE_STEP;
        let score = projection_score(&points, cx, cy, angle, bins, grid_w, grid_h);
        // A straight page ties across a small plateau of angles around zero
        // (integer row bins cannot tell them apart), so the tie goes to the
        // angle closest to zero: an unskewed page must not be rotated.
        if score > best_score || (score == best_score && angle.abs() < best_angle.abs()) {
            best_score = score;
            best_angle = angle;
        }
    }
    let fine_steps = (DESKEW_COARSE_STEP / DESKEW_FINE_STEP).round() as i32;
    let center = best_angle;
    let mut refined = center;
    let mut refined_score = best_score;
    for step in -fine_steps..=fine_steps {
        let angle = center + step as f32 * DESKEW_FINE_STEP;
        if angle.abs() > DESKEW_MAX_DEGREES + DESKEW_FINE_STEP {
            continue;
        }
        let score = projection_score(&points, cx, cy, angle, bins, grid_w, grid_h);
        if score > refined_score
            || (score == refined_score && angle.abs() < refined.abs())
        {
            refined_score = score;
            refined = angle;
        }
    }
    // Round away float noise from the step arithmetic (e.g. 3.9000001).
    (refined * 10.0).round() / 10.0
}

/// Sum of squared row counts after rotating the points visually
/// counter-clockwise by `angle` degrees.
fn projection_score(
    points: &[(f32, f32)],
    cx: f32,
    cy: f32,
    angle: f32,
    bins: usize,
    grid_w: usize,
    grid_h: usize,
) -> u64 {
    let radians = angle.to_radians();
    let (sin, cos) = radians.sin_cos();
    let offset = (grid_w as f32 + 2.0) / 2.0;
    let mut hist = vec![0u32; bins];
    for &(x, y) in points {
        let dx = x - cx;
        let dy = y - cy;
        // Visual counter-clockwise rotation in y-down coordinates:
        // x' = cx + dx cos + dy sin, y' = cy - dx sin + dy cos.
        let rotated_y = cy - dx * sin + dy * cos;
        let bin = (rotated_y + offset).round();
        if bin >= 0.0 && (bin as usize) < bins {
            hist[bin as usize] += 1;
        }
    }
    let _ = grid_h;
    hist.iter().map(|&count| count as u64 * count as u64).sum()
}

/// Rotates the RGBA image visually counter-clockwise by `degrees` about its
/// centre with bilinear sampling; pixels that fall outside become opaque white.
fn rotate(pixels: &[u8], width: usize, height: usize, degrees: f32) -> Vec<u8> {
    let radians = degrees.to_radians();
    let (sin, cos) = radians.sin_cos();
    let cx = (width as f32 - 1.0) / 2.0;
    let cy = (height as f32 - 1.0) / 2.0;
    let max_x = (width - 1) as f32;
    let max_y = (height - 1) as f32;
    let mut out = vec![255u8; width * height * 4];
    for y in 0..height {
        let dy = y as f32 - cy;
        let out_row = y * width * 4;
        for x in 0..width {
            let dx = x as f32 - cx;
            // Inverse of the visual counter-clockwise rotation above.
            let sx = cx + dx * cos - dy * sin;
            let sy = cy + dx * sin + dy * cos;
            if sx < 0.0 || sy < 0.0 || sx > max_x || sy > max_y {
                continue;
            }
            let x0 = sx.floor() as usize;
            let y0 = sy.floor() as usize;
            let x1 = (x0 + 1).min(width - 1);
            let y1 = (y0 + 1).min(height - 1);
            let fx = sx - x0 as f32;
            let fy = sy - y0 as f32;
            let base = out_row + x * 4;
            let top_left = (y0 * width + x0) * 4;
            let top_right = (y0 * width + x1) * 4;
            let bottom_left = (y1 * width + x0) * 4;
            let bottom_right = (y1 * width + x1) * 4;
            for channel in 0..4 {
                let top = pixels[top_left + channel] as f32 * (1.0 - fx)
                    + pixels[top_right + channel] as f32 * fx;
                let bottom = pixels[bottom_left + channel] as f32 * (1.0 - fx)
                    + pixels[bottom_right + channel] as f32 * fx;
                let value = top * (1.0 - fy) + bottom * fy;
                out[base + channel] = value.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Removes 8-connected dark blobs of at most [`SPECKLE_MAX_PIXELS`] pixels by
/// turning them opaque white. Returns how many blobs were removed.
fn despeckle(pixels: &mut [u8], width: usize, height: usize) -> u32 {
    let luminance = crate::ink::luminance(pixels);
    let Some(threshold) = crate::ink::otsu_threshold(&luminance) else {
        return 0;
    };
    let ink: Vec<bool> = luminance.iter().map(|&v| v <= threshold).collect();
    let total = width * height;
    let limit = SPECKLE_MAX_PIXELS as usize;
    let mut visited = vec![false; total];
    let mut stack: Vec<usize> = Vec::new();
    let mut component: Vec<usize> = Vec::new();
    let mut removed = 0u32;
    for start in 0..total {
        if !ink[start] || visited[start] {
            continue;
        }
        visited[start] = true;
        stack.clear();
        component.clear();
        stack.push(start);
        let mut count = 0usize;
        while let Some(index) = stack.pop() {
            count += 1;
            if component.len() <= limit {
                component.push(index);
            }
            let x = (index % width) as isize;
            let y = (index / width) as isize;
            for dy in -1..=1 {
                let ny = y + dy;
                if ny < 0 || ny >= height as isize {
                    continue;
                }
                for dx in -1..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = x + dx;
                    if nx < 0 || nx >= width as isize {
                        continue;
                    }
                    let neighbor = ny as usize * width + nx as usize;
                    if ink[neighbor] && !visited[neighbor] {
                        visited[neighbor] = true;
                        stack.push(neighbor);
                    }
                }
            }
        }
        if count <= limit {
            for &index in &component {
                let base = index * 4;
                pixels[base..base + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
            removed += 1;
        }
    }
    removed
}

/// Unsharp mask on the RGB channels: `out = c + amount * (c - blur)` with a
/// separable 3×3 `[1 2 1] / 4` blur. Alpha is untouched.
fn sharpen(pixels: &mut [u8], width: usize, height: usize) {
    if width == 0 || height == 0 {
        return;
    }
    // Horizontal pass: 4× the horizontal blur, kept in integers.
    let mut temp = vec![0u16; width * height * 3];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let left = row + x.saturating_sub(1);
            let mid = row + x;
            let right = row + (x + 1).min(width - 1);
            for channel in 0..3 {
                temp[(row + x) * 3 + channel] = pixels[left * 4 + channel] as u16
                    + 2 * pixels[mid * 4 + channel] as u16
                    + pixels[right * 4 + channel] as u16;
            }
        }
    }
    // Vertical pass completes the 16× blur, then the mask is added back.
    for y in 0..height {
        let up = y.saturating_sub(1) * width;
        let mid = y * width;
        let down = (y + 1).min(height - 1) * width;
        for x in 0..width {
            let base = (mid + x) * 4;
            for channel in 0..3 {
                let blur_times_16 = temp[(up + x) * 3 + channel] as u32
                    + 2 * temp[(mid + x) * 3 + channel] as u32
                    + temp[(down + x) * 3 + channel] as u32;
                let original = pixels[base + channel] as f32;
                let blur = blur_times_16 as f32 / 16.0;
                let value = original + SHARPEN_AMOUNT * (original - blur);
                pixels[base + channel] = value.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white(width: u32, height: u32) -> RasterImage {
        RasterImage::new(width, height, vec![255u8; (width * height * 4) as usize])
    }

    fn set_black(image: &mut RasterImage, x: u32, y: u32) {
        let base = ((y * image.width + x) * 4) as usize;
        image.pixels[base..base + 4].copy_from_slice(&[0, 0, 0, 255]);
    }

    fn is_black(image: &RasterImage, x: u32, y: u32) -> bool {
        let base = ((y * image.width + x) * 4) as usize;
        image.pixels[base] < 128
    }

    fn max_row_ink(image: &RasterImage) -> u32 {
        (0..image.height)
            .map(|y| {
                (0..image.width)
                    .filter(|&x| is_black(image, x, y))
                    .count() as u32
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn no_step_requested_returns_the_same_pixels_and_an_empty_report() {
        let mut image = white(16, 16);
        set_black(&mut image, 4, 4);
        let (cleaned, report) = clean(&image, &ScanCleanup::NONE).expect("clean");
        assert_eq!(cleaned.pixels, image.pixels);
        assert_eq!(report.deskew_degrees, 0.0);
        assert!(!report.deskew_applied);
        assert_eq!(report.speckles_removed, 0);
        assert!(!report.sharpened);
        assert_eq!(report.note(), "cleanup found nothing to change");
    }

    #[test]
    fn deskew_straightens_a_tilted_rule_and_reports_the_angle() {
        // A 3-pixel-thick bar descending to the right by 4 degrees: visually
        // rotated clockwise, so a positive (counter-clockwise) deskew fixes it.
        let mut image = white(140, 90);
        let slope = 4.0f32.to_radians().tan();
        for x in 30..110u32 {
            let y = 45.0 + (x as f32 - 70.0) * slope;
            for thickness in 0..3 {
                let yy = (y.round() as i32 + thickness).clamp(0, 89) as u32;
                set_black(&mut image, x, yy);
            }
        }
        let before = max_row_ink(&image);
        let (cleaned, report) = clean(
            &image,
            &ScanCleanup {
                deskew: true,
                ..ScanCleanup::NONE
            },
        )
        .expect("clean");
        assert!(report.deskew_applied, "a 4 degree tilt must be corrected");
        assert!(
            (report.deskew_degrees - 4.0).abs() <= 0.6,
            "angle {} is not about 4 degrees",
            report.deskew_degrees
        );
        let after = max_row_ink(&cleaned);
        assert!(
            after >= 50 && after > before + 10,
            "row concentration before {before}, after {after}"
        );
        assert!(report.note().starts_with("deskew "));
    }

    #[test]
    fn deskew_leaves_a_straight_page_untouched() {
        let mut image = white(120, 80);
        for x in 20..100u32 {
            for y in 38..41u32 {
                set_black(&mut image, x, y);
            }
        }
        let (cleaned, report) = clean(
            &image,
            &ScanCleanup {
                deskew: true,
                ..ScanCleanup::NONE
            },
        )
        .expect("clean");
        assert!(!report.deskew_applied);
        assert!(report.deskew_degrees.abs() < DESKEW_MIN_DEGREES);
        assert_eq!(cleaned.pixels, image.pixels);
    }

    #[test]
    fn despeckle_removes_isolated_dots_but_keeps_a_block() {
        let mut image = white(60, 60);
        // Two isolated 2x2 specks (4 pixels each) and one 5x7 block (35 pixels).
        for &(sx, sy) in &[(5u32, 5u32), (40, 30)] {
            for dy in 0..2 {
                for dx in 0..2 {
                    set_black(&mut image, sx + dx, sy + dy);
                }
            }
        }
        for dy in 0..7 {
            for dx in 0..5 {
                set_black(&mut image, 20 + dx, 20 + dy);
            }
        }
        let (cleaned, report) = clean(
            &image,
            &ScanCleanup {
                despeckle: true,
                ..ScanCleanup::NONE
            },
        )
        .expect("clean");
        assert_eq!(report.speckles_removed, 2);
        assert!(!is_black(&cleaned, 5, 5));
        assert!(!is_black(&cleaned, 41, 31));
        assert!(is_black(&cleaned, 22, 22), "the 5x7 block must survive");
        assert!(is_black(&cleaned, 24, 26), "the 5x7 block must survive");
        assert_eq!(report.note(), "2 speckle(s) removed");
    }

    #[test]
    fn sharpen_increases_edge_contrast_without_touching_alpha() {
        let mut image = white(4, 1);
        for (x, value, alpha) in [(0u32, 100u8, 128u8), (1, 100, 128), (2, 200, 128), (3, 200, 128)] {
            let base = (x * 4) as usize;
            image.pixels[base..base + 4].copy_from_slice(&[value, value, value, alpha]);
        }
        let (cleaned, report) = clean(
            &image,
            &ScanCleanup {
                sharpen: true,
                ..ScanCleanup::NONE
            },
        )
        .expect("clean");
        assert!(report.sharpened);
        let value = |x: usize, channel: usize| cleaned.pixels[x * 4 + channel];
        assert!(value(1, 0) < 100, "the dark side of the edge gets darker");
        assert!(value(2, 0) > 200, "the light side of the edge gets lighter");
        for x in 0..4 {
            assert_eq!(value(x, 3), 128, "alpha must be unchanged");
        }
        assert_eq!(report.note(), "sharpened");
    }

    #[test]
    fn an_inconsistent_raster_is_refused() {
        let image = RasterImage::new(4, 4, vec![255u8; 12]);
        let error = clean(&image, &ScanCleanup::NONE).err().expect("refused");
        assert_eq!(error.code, ErrorCode::Internal);
    }
}
