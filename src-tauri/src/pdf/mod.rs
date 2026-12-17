//! The PDF engine: everything that parses or mutates bytes.
//!
//! Invariant this module protects: **no user file is ever truncated or written
//! in place.** Every mutation produces a new document in memory and every write
//! goes through `atomic`, which writes a sibling temp file and renames it over
//! the destination.
//!
//! This module also owns the size and page ceilings. They live here rather than
//! in a separate `limits.rs` so there is exactly one file to change when a
//! number is revised; ARCHITECTURE §14.4 requires the ceilings to be a stated
//! number rather than a function of available RAM.

pub mod atomic;
pub mod compress;
pub mod fingerprint;
pub mod graft;
pub mod meta;
pub mod plan;

use crate::error::AppError;

/// Warn the user above this size (PRD §6.2 "Large file" banner). Not enforced.
pub const WARN_BYTES: u64 = 1_073_741_824; // 1 GiB

/// Refuse to graft above this size. lopdf loads the whole document, so peak
/// memory is roughly twice the file size; refusing is predictable, running out
/// of memory is not.
pub const MAX_GRAFT_BYTES: u64 = 2_147_483_648; // 2 GiB

/// Refuse to open above this size.
///
/// The constraint is the transport, not the parser. Bytes reach the WebView
/// base64-encoded over IPC, which is 1.33x on the wire plus a full copy on each
/// side; 256 MB is the largest document that can be opened without a stall the
/// user would notice. Raising this requires the range-reading protocol, not a
/// bigger constant.
pub const MAX_OPEN_BYTES: u64 = 268_435_456; // 256 MiB

/// Refuse a plan with more pages than this.
pub const MAX_PAGES: u32 = 20_000;

/// The ceiling for a single `read_file_bytes` call. Matches `MAX_OPEN_BYTES`,
/// because anything that can be opened must be readable.
pub const MAX_INLINE_BYTES: u64 = 268_435_456; // 256 MiB

/// The largest source the store will copy when a hard link is unavailable.
/// Above it the entry becomes `unstable` and history degrades to
/// `trim-on-save` rather than silently copying a 2 GB file.
pub const MAX_COPY_BYTES: u64 = 536_870_912; // 512 MiB

/// How many bytes of a file's head and tail are folded into its fingerprint.
pub const HEAD_TAIL_BYTES: usize = 4096;

/// Recursion ceiling for the object copier. Real page trees are a handful of
/// levels deep; anything past this is a corrupt or hostile file.
pub const MAX_COPY_DEPTH: u32 = 64;

/// Human-readable byte size for error details, e.g. `512 MB`.
pub fn describe_bytes(bytes: u64) -> String {
    const MB: u64 = 1_048_576;
    const GB: u64 = 1_073_741_824;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{} MB", bytes / MB)
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

/// Checks the `%PDF-` header before anything is parsed, and names what the file
/// actually looks like when it is not a PDF.
///
/// Returns the PDF version (`"1.7"`, `"2.0"`) on success. On failure the error is
/// `not_a_pdf` with the detected type in `detail`, which is what PRD §8 requires
/// for a dropped non-PDF: name the file and the detected type, do not guess.
pub fn sniff_pdf_header(bytes: &[u8]) -> Result<String, AppError> {
    if bytes.starts_with(b"%PDF-") {
        let version: String = bytes
            .get(5..8)
            .map(|slice| {
                slice
                    .iter()
                    .take_while(|byte| byte.is_ascii_digit() || **byte == b'.')
                    .map(|byte| *byte as char)
                    .collect()
            })
            .unwrap_or_default();
        let version = if version.is_empty() {
            String::from("1.x")
        } else {
            version
        };
        return Ok(version);
    }

    Err(AppError::not_a_pdf(
        "This file is not a PDF.",
        Some(describe_magic(bytes)),
    ))
}

fn describe_magic(bytes: &[u8]) -> String {
    let detected = if bytes.starts_with(b"%!PS") {
        "PostScript"
    } else if bytes.starts_with(b"PK\x03\x04") {
        "a ZIP archive, such as a .docx or .xlsx file"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "a JPEG image"
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "a PNG image"
    } else if bytes.starts_with(b"GIF8") {
        "a GIF image"
    } else if bytes.starts_with(b"{\\rtf") {
        "an RTF document"
    } else if bytes.starts_with(b"<?xml") || bytes.starts_with(b"<!DOC") {
        "an XML or HTML document"
    } else if bytes.is_empty() {
        "an empty file"
    } else {
        return format!("unrecognised data beginning {:02X?}", &bytes[..bytes.len().min(8)]);
    };

    String::from(detected)
}

