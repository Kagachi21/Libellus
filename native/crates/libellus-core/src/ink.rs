//! One luminance conversion and one Otsu threshold, shared by OCR
//! binarisation and scan cleanup.
//!
//! Two copies of the threshold rule would drift, and the threshold is the one
//! parameter both features would quietly tune differently.

/// Luminance of every RGBA pixel with alpha composited over white.
///
/// The renderer hands back RGBA; a scan's alpha is normally opaque, but the
/// same blend is used here as in OCR so a transparent background reads as
/// paper rather than as ink.
pub(crate) fn luminance(pixels: &[u8]) -> Vec<u8> {
    pixels
        .chunks_exact(4)
        .map(|pixel| {
            let alpha = pixel[3] as u32;
            let blend = |channel: u8| ((channel as u32 * alpha + 255 * (255 - alpha)) / 255) as u32;
            let r = blend(pixel[0]);
            let g = blend(pixel[1]);
            let b = blend(pixel[2]);
            ((r * 299 + g * 587 + b * 114) / 1000) as u8
        })
        .collect()
}

/// Otsu's threshold for a luminance buffer, or `None` when the buffer has no
/// variance (a blank page has no ink to separate).
pub(crate) fn otsu_threshold(luminance: &[u8]) -> Option<u8> {
    if luminance.is_empty() {
        return None;
    }
    let mut hist = [0u32; 256];
    for &value in luminance {
        hist[value as usize] += 1;
    }
    let total = luminance.len() as f64;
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
        let variance =
            weight_back * weight_front * (mean_back - mean_front) * (mean_back - mean_front);
        if variance > best_variance {
            best_variance = variance;
            best = t as u8;
        }
    }
    if best_variance <= 0.0 {
        return None;
    }
    Some(best)
}
