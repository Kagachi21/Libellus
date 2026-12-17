//! Reading documents: what a file is, its metadata, its bytes, and whether it
//! changed underneath us.
//!
//! Invariant this module protects: **`probe_document` never throws for a file it
//! can describe.** An encrypted file, a zero-page file and a file whose page tree
//! is partly broken all produce a `DocInfo`, because the UI has states for them
//! (PRD §8) and a thrown error would collapse all three into one error panel. Only
//! "this is not a PDF", "this is too large", "this file is gone" and "this file is
//! unreadable" are errors.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use lopdf::Document;
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::commands::run_blocking;
use crate::error::AppError;
use crate::pdf::meta::{self, DocMetadata};
use crate::pdf::plan::SourceRef;
use crate::pdf::{MAX_INLINE_BYTES, MAX_OPEN_BYTES, describe_bytes, sniff_pdf_header};
use crate::source_store::SourceStatus;
use crate::state::AppState;

/// What the file's permission bits allow. Reported, not enforced: an encrypted
/// file whose permissions cannot be read is reported as fully restricted, which
/// is the conservative answer.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocPermissions {
    pub print: bool,
    pub copy: bool,
    pub modify: bool,
    pub annotate: bool,
}

impl DocPermissions {
    fn full() -> Self {
        DocPermissions {
            print: true,
            copy: true,
            modify: true,
            annotate: true,
        }
    }

    fn restricted() -> Self {
        DocPermissions {
            print: false,
            copy: false,
            modify: false,
            annotate: false,
        }
    }
}

/// Everything the UI needs to build a session. Mirrors `DocInfo` in types.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocInfo {
    pub path: String,
    pub page_count: u32,
    pub pdf_version: String,
    pub encrypted: bool,
    pub needs_password: bool,
    pub permissions: DocPermissions,
    pub file_size: u64,
    pub mtime_ms: u64,
    pub metadata: DocMetadata,
    pub source_key: String,
    pub stability: String,
}

/// Sniff, pin and describe a file.
///
/// `password` is accepted and reported but does not make a source editable.
///
/// [VERIFY] lopdf 0.34's decryption entry point is not part of the API surface
/// this build is allowed to rely on, so an encrypted source stays view-only:
/// pdf.js decrypts for display, and every page operation on it returns
/// `encrypted`. The parameter exists so the signature does not have to change
/// when the decryption path is verified; `wrong_password` is defined in the
/// taxonomy but cannot be produced until then.
#[tauri::command(rename_all = "camelCase")]
pub async fn probe_document(
    app: AppHandle,
    path: String,
    password: Option<String>,
) -> Result<DocInfo, AppError> {
    run_blocking(move || probe(&app, &path, password.as_deref())).await
}

fn probe(app: &AppHandle, path: &str, password: Option<&str>) -> Result<DocInfo, AppError> {
    let file_path = PathBuf::from(path);

    let metadata = fs::metadata(&file_path).map_err(|error| {
        AppError::from(error).named(path)
    })?;
    if !metadata.is_file() {
        return Err(AppError::io(
            "That path is not a file.",
            Some(String::from(path)),
        ));
    }

    let file_size = metadata.len();
    if file_size > MAX_OPEN_BYTES {
        return Err(AppError::too_large(
            format!(
                "This build can open files up to {}. Larger files need the range-reading viewer.",
                describe_bytes(MAX_OPEN_BYTES)
            ),
            Some(format!("{path} is {}", describe_bytes(file_size))),
        ));
    }

    let mtime_ms = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0);

    let bytes = fs::read(&file_path).map_err(|error| AppError::from(error).named(path))?;
    let pdf_version = sniff_pdf_header(&bytes)?;

    // A file that carries an /Encrypt reference is encrypted whether or not we
    // can parse it, so the trailer is checked on both paths.
    let parsed = Document::load_mem(&bytes);
    let encrypted_by_trailer = match &parsed {
        Ok(document) => document.trailer.get(b"Encrypt").is_ok(),
        Err(_) => false,
    };
    let encrypted = encrypted_by_trailer || contains_token(&bytes, b"/Encrypt");

    let document = match parsed {
        Ok(document) => Some(document),
        Err(error) => {
            if encrypted {
                // Expected: an encrypted file may not parse without a password.
                None
            } else {
                return Err(AppError::damaged(
                    "This file appears to be damaged and could not be read.",
                    Some(format!("{path}: {error}")),
                ));
            }
        }
    };

    let page_count = document
        .as_ref()
        .map(|document| document.get_pages().len() as u32)
        .unwrap_or(0);

    let metadata_dictionary = document
        .as_ref()
        .map(meta::read_from_document)
        .unwrap_or_default();

    let opened = {
        let state = app.state::<AppState>();
        let mut store = state.sources()?;
        store.open(&file_path)?
    };

    let needs_password = encrypted && password.is_none();
    let permissions = if encrypted {
        DocPermissions::restricted()
    } else {
        DocPermissions::full()
    };

    Ok(DocInfo {
        path: String::from(path),
        page_count,
        pdf_version,
        encrypted,
        needs_password,
        permissions,
        file_size,
        mtime_ms,
        metadata: metadata_dictionary,
        source_key: opened.key,
        stability: String::from(opened.stability.as_str()),
    })
}

/// Reads a document's bytes for the viewer, base64-encoded.
///
/// The argument is called `path` for contract compatibility, but it is resolved
/// as a **source key first**: if the source store knows the key, the pinned inode
/// is read, which is the same bytes the graft engine will read. Only when no
/// entry matches is the argument treated as a filesystem path, which is what the
/// damaged-file recovery path needs.
///
/// The payload is base64 rather than a JSON number array. A 20 MB document as a
/// number array is roughly 80 MB of JSON with twenty million elements to parse;
/// base64 is 1.33x the bytes and one decode. This is the transport that decides
/// the open ceiling, which is why `MAX_OPEN_BYTES` is 256 MB and not the
/// architecture's 2 GB: the parser could take more, the IPC channel cannot.
#[tauri::command(rename_all = "camelCase")]
pub async fn read_file_bytes(
    app: AppHandle,
    path: String,
    max_bytes: u64,
) -> Result<String, AppError> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let limit = max_bytes.min(MAX_INLINE_BYTES);

        let pinned = {
            let store = state.sources()?;
            store.size_of(&path).map(|size| (size, store.read_bytes(&path)))
        };

        let bytes = match pinned {
            Some((size, bytes)) => {
                if size > limit {
                    return Err(too_large_for(&path, size, limit));
                }
                bytes?
            }
            None => {
                let file_size = fs::metadata(Path::new(&path))
                    .map(|metadata| metadata.len())
                    .map_err(|error| AppError::from(error).named(&path))?;
                if file_size > limit {
                    return Err(too_large_for(&path, file_size, limit));
                }
                fs::read(Path::new(&path)).map_err(|error| AppError::from(error).named(&path))?
            }
        };

        sniff_pdf_header(&bytes)?;
        Ok(STANDARD.encode(&bytes))
    })
    .await
}

fn too_large_for(path: &str, size: u64, limit: u64) -> AppError {
    AppError::too_large(
        format!(
            "This file is larger than the {} this build can hold in memory at once.",
            describe_bytes(limit)
        ),
        Some(format!("{path} is {}", describe_bytes(size))),
    )
}

/// Compares the recorded fingerprints against the files on disk.
///
/// Non-fatal by design: the answer is a report, and the UI decides whether to
/// warn, offer a save-a-copy, or proceed (PRD E-6).
#[tauri::command(rename_all = "camelCase")]
pub async fn verify_sources(
    app: AppHandle,
    sources: Vec<SourceRef>,
) -> Result<Vec<SourceStatus>, AppError> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let store = state.sources()?;
        Ok(store.verify(&sources))
    })
    .await
}

/// Reads the Info dictionary of a file for the inspector.
///
/// Reads the source, not the draft: the inspector shows what the file says, and
/// the Tools modal shows what the user typed (ADR-8).
#[tauri::command(rename_all = "camelCase")]
pub async fn read_metadata(app: AppHandle, path: String) -> Result<DocMetadata, AppError> {
    // The handle is in the signature for symmetry with the other document
    // commands; a metadata read goes straight to the source path.
    let _ = &app;
    run_blocking(move || meta::read(Path::new(&path))).await
}

/// True when `needle` occurs anywhere in `haystack`. Used only to decide whether
/// a file that failed to parse is encrypted, so a false positive costs a
/// "needs password" prompt rather than data.
fn contains_token(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_search_finds_the_encrypt_marker() {
        assert!(contains_token(b"<< /Filter /Standard /Encrypt >>", b"/Encrypt"));
        assert!(!contains_token(b"<< /Type /Catalog >>", b"/Encrypt"));
        assert!(!contains_token(b"", b"/Encrypt"));
    }
}
