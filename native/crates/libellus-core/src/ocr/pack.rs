//! OCR language packs, imported from a local directory only.
//!
//! Nothing is downloaded and no pack is bundled here. A pack is a non-empty
//! directory named by language code (`en`, `id`, ...) under a pack root. The
//! roots are the `--pack` directory when one was named, or the default roots
//! otherwise; `require_pack` names every path it searched when a pack is
//! missing, because "the models were not found" without a path is an error the
//! user cannot act on.

use std::path::{Path, PathBuf};

use crate::error::{CoreError, ErrorCode};

/// The directory searched beside the working directory and the binary when no
/// pack root was named.
pub const PACK_DIR_NAME: &str = "ocr-packs";

/// What the pack layout promises.
pub const PACK_LIMITATION: &str = "Packs are imported from a local directory only; nothing is downloaded. A pack is a non-empty directory named by language code under the pack root.";

/// A language pack found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrPack {
    pub language: String,
    pub path: PathBuf,
}

impl OcrPack {
    pub fn display_name(&self) -> String {
        format!("{} ({})", self.language, self.path.display())
    }
}

/// The roots searched when no pack directory was named: the working
/// directory's `ocr-packs`, then the one beside the executable.
pub fn default_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from(PACK_DIR_NAME)];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let beside = dir.join(PACK_DIR_NAME);
            if !roots.contains(&beside) {
                roots.push(beside);
            }
        }
    }
    roots
}

/// True when `path` is a directory with at least one entry. An empty directory
/// is not a pack: accepting it would defer "the pack is corrupt" to first use.
pub fn is_pack_dir(path: &Path) -> bool {
    match std::fs::read_dir(path) {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => false,
    }
}

/// Looks for a pack for `language` under `roots`, in order.
pub fn find_pack(roots: &[PathBuf], language: &str) -> Option<OcrPack> {
    let language = language.trim().to_ascii_lowercase();
    if language.is_empty() {
        return None;
    }
    for root in roots {
        let candidate = root.join(&language);
        if is_pack_dir(&candidate) {
            return Some(OcrPack {
                language,
                path: candidate,
            });
        }
    }
    None
}

/// Like [`find_pack`], but a missing pack is `OcrModelMissing` naming every
/// searched path.
pub fn require_pack(roots: &[PathBuf], language: &str) -> Result<OcrPack, CoreError> {
    match find_pack(roots, language) {
        Some(pack) => Ok(pack),
        None => {
            let language = language.trim().to_ascii_lowercase();
            let mut detail = String::from("searched, in order:");
            for root in roots {
                detail.push_str(&format!("\n  {}", root.join(&language).display()));
            }
            Err(CoreError::new(ErrorCode::OcrModelMissing)
                .with_message(format!(
                    "No OCR language pack for `{language}` was found, so nothing was recognised."
                ))
                .with_detail(detail))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn scratch_root() -> PathBuf {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "libellus-ocr-pack-{}-{serial}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("scratch root");
        root
    }

    #[test]
    fn a_non_empty_language_directory_is_a_pack() {
        let root = scratch_root();
        let pack = root.join("en");
        std::fs::create_dir_all(&pack).expect("pack dir");
        std::fs::write(pack.join("model.bin"), b"data").expect("model file");

        let found = find_pack(&[root.clone()], "EN").expect("found");
        assert_eq!(found.language, "en");
        assert_eq!(found.path, pack);

        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn an_empty_directory_is_not_a_pack() {
        let root = scratch_root();
        std::fs::create_dir_all(root.join("en")).expect("empty pack dir");
        assert!(find_pack(&[root.clone()], "en").is_none());
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_missing_pack_names_every_searched_path() {
        let roots = vec![PathBuf::from("first"), PathBuf::from("second")];
        let error = require_pack(&roots, "id").expect_err("refused");
        assert_eq!(error.code, ErrorCode::OcrModelMissing);
        let detail = error.detail.expect("detail");
        let first = detail.find("first").expect("first path");
        let second = detail.find("second").expect("second path");
        assert!(first < second, "search order must be preserved: {detail}");
        assert!(detail.contains("id"), "{detail}");
    }
}
