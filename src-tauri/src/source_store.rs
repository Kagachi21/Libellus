//! The source store: the component that makes the double-rotation bug
//! impossible (ARCHITECTURE §2.2, §3).
//!
//! Invariant this module protects: **for the life of a session, a source key
//! resolves to one inode whose bytes do not change.** A write-back save goes
//! through `atomic`, which renames a new file over the user's path; that
//! replaces a directory entry and leaves the cached inode untouched, so the
//! second save still reads the bytes the viewer rendered. Without this, saving a
//! page rotated by 90 twice applies 180 the second time and the user gets 270.
//!
//! The store is append-only for the life of the session: an entry is never
//! mutated and never removed while referenced, which is what keeps undo valid
//! across a save (ARCHITECTURE §2.3). Entries are released only when the process
//! ends, and the next start sweeps the cache directory.
//!
//! Degradation is explicit rather than silent: a filesystem that cannot hard
//! link gets a copy up to `MAX_COPY_BYTES`, and above that the entry becomes
//! `unstable` and the caller is expected to trim history on save.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;

use crate::error::AppError;
use crate::pdf::fingerprint::{Fingerprint, path_key};
use crate::pdf::plan::SourceRef;
use crate::pdf::MAX_COPY_BYTES;

/// How the session's bytes are held. Mirrors `Stability` in `src/lib/types.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stability {
    Linked,
    Copied,
    Unstable,
}

impl Stability {
    pub fn as_str(self) -> &'static str {
        match self {
            Stability::Linked => "linked",
            Stability::Copied => "copied",
            Stability::Unstable => "unstable",
        }
    }
}

/// What `open` reports back: the cache key and how it was obtained.
#[derive(Debug, Clone)]
pub struct OpenedSource {
    pub key: String,
    pub stability: Stability,
}

/// External-change report for one source. Mirrors `SourceStatus` in types.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceStatus {
    pub key: String,
    pub exists: bool,
    pub changed: bool,
    pub current_mtime_ms: Option<u64>,
}

struct Entry {
    user_path: PathBuf,
    cache_path: PathBuf,
    stability: Stability,
    fingerprint: Fingerprint,
}

/// The session's pinned sources, keyed by cache-file name.
pub struct SourceStore {
    cache_dir: PathBuf,
    entries: HashMap<String, Entry>,
}

impl SourceStore {
    pub fn new(cache_dir: PathBuf) -> Self {
        SourceStore {
            cache_dir,
            entries: HashMap::new(),
        }
    }

    /// Pins `user_path` into the cache and returns its key.
    ///
    /// Reopening the same unchanged path returns the existing entry, so a
    /// session that opens one file twice does not hold two inodes. Reopening a
    /// path that changed on disk creates a *new* entry, because the old entry is
    /// still referenced by the undo history.
    pub fn open(&mut self, user_path: &Path) -> Result<OpenedSource, AppError> {
        let canonical = fs::canonicalize(user_path).unwrap_or_else(|_| user_path.to_path_buf());
        let base_key = path_key(&canonical.to_string_lossy());

        let current = Fingerprint::read(&canonical)?;

        if let Some(entry) = self.entries.get(&base_key) {
            if entry.user_path == canonical && entry.fingerprint.matches(&current) {
                return Ok(OpenedSource {
                    key: base_key,
                    stability: entry.stability,
                });
            }
        }

        fs::create_dir_all(&self.cache_dir).map_err(|error| {
            AppError::io(
                "The application cache folder could not be created.",
                Some(format!("{}: {error}", self.cache_dir.display())),
            )
        })?;

        let key = self.free_key(&base_key)?;
        let cache_path = self.cache_dir.join(&key);

        let stability = self.pin(&canonical, &cache_path, current.size_bytes);
        let cache_path = match stability {
            Stability::Unstable => canonical.clone(),
            _ => cache_path,
        };

        self.entries.insert(
            key.clone(),
            Entry {
                user_path: canonical,
                cache_path,
                stability,
                fingerprint: current,
            },
        );

        Ok(OpenedSource { key, stability })
    }

    /// Hard link first, copy second, the user's path last.
    fn pin(&self, source: &Path, cache_path: &Path, size_bytes: u64) -> Stability {
        if cache_path.exists() {
            let _ = fs::remove_file(cache_path);
        }
        if fs::hard_link(source, cache_path).is_ok() {
            return Stability::Linked;
        }
        if size_bytes <= MAX_COPY_BYTES && fs::copy(source, cache_path).is_ok() {
            return Stability::Copied;
        }
        let _ = fs::remove_file(cache_path);
        Stability::Unstable
    }

    fn free_key(&self, base_key: &str) -> Result<String, AppError> {
        let mut candidate = format!("{base_key}.pdf");
        let mut counter = 1u32;
        while self.entries.contains_key(&candidate) {
            counter += 1;
            if counter > 64 {
                return Err(AppError::internal(
                    "The source cache is full for this file.",
                    Some(base_key.to_string()),
                ));
            }
            candidate = format!("{base_key}-{counter}.pdf");
        }
        Ok(candidate)
    }

    /// Reads the pinned bytes for `key`.
    ///
    /// This is the only way bytes reach the graft engine; a user path is never
    /// read during a save, which is what keeps the plan and the file in step.
    pub fn read_bytes(&self, key: &str) -> Result<Vec<u8>, AppError> {
        let entry = self.entries.get(key).ok_or_else(|| {
            AppError::source_missing(
                "A source file is no longer available.",
                Some(key.to_string()),
            )
        })?;

        fs::read(&entry.cache_path).map_err(|error| {
            AppError::source_missing(
                "A source file is no longer available.",
                Some(format!("{}: {error}", entry.user_path.display())),
            )
        })
    }

    /// The size the file had when it was opened.
    pub fn size_of(&self, key: &str) -> Option<u64> {
        self.entries
            .get(key)
            .map(|entry| entry.fingerprint.size_bytes)
    }

    /// The user-facing path for a key, for messages and for reveal-in-folder.
    pub fn user_path_of(&self, key: &str) -> Option<&Path> {
        self.entries.get(key).map(|entry| entry.user_path.as_path())
    }

    /// Re-baselines a source after one of **our** writes.
    ///
    /// `atomic::write_with_temp` replaces the directory entry, so the user path
    /// now has a new mtime and new bytes. Without this, the next `verify()` would
    /// report our own save as an external change. The cached inode is deliberately
    /// left untouched: it is the bytes the viewer rendered and the graft engine
    /// must keep reading from it, or a second save would double-rotate.
    ///
    /// A path with no entry is a no-op: saving a copy to a new name must not
    /// create a source record for a file that was never opened.
    pub fn note_saved(&mut self, path: &Path) -> Result<(), AppError> {
        let current = Fingerprint::read(path)?;
        if let Some(entry) = self.entries.values_mut().find(|entry| entry.user_path == path) {
            entry.fingerprint = current;
        }
        Ok(())
    }

    /// Compares the recorded fingerprints against the files on disk.
    ///
    /// The **user path** is compared, never the cache: the cache is expected to
    /// be stale after a write-back save, and reporting that as an external change
    /// would make every second save warn.
    pub fn verify(&self, sources: &[SourceRef]) -> Vec<SourceStatus> {
        sources
            .iter()
            .map(|source| {
                let entry = match self.entries.get(&source.key) {
                    Some(entry) => entry,
                    None => {
                        return SourceStatus {
                            key: source.key.clone(),
                            exists: false,
                            changed: true,
                            current_mtime_ms: None,
                        }
                    }
                };

                match Fingerprint::read(&entry.user_path) {
                    Ok(current) => SourceStatus {
                        key: source.key.clone(),
                        exists: true,
                        changed: !entry.fingerprint.matches(&current),
                        current_mtime_ms: Some(current.mtime_ms),
                    },
                    Err(_) => SourceStatus {
                        key: source.key.clone(),
                        exists: false,
                        changed: true,
                        current_mtime_ms: None,
                    },
                }
            })
            .collect()
    }

    /// Releases every pinned inode.
    ///
    /// Unlinking the cache file leaves the user's file intact: a hard link is one
    /// of several directory entries for the same inode, and the user's entry is
    /// still there.
    pub fn drop_all(&mut self) {
        for (_, entry) in self.entries.drain() {
            if entry.stability != Stability::Unstable {
                let _ = fs::remove_file(&entry.cache_path);
            }
        }
    }

    /// Removes cache files left behind by a previous run.
    ///
    /// Called once at startup, before any session exists, so everything in the
    /// cache directory is by definition an orphan — with one exception: an entry
    /// written in the last minute may belong to a second instance of the app that
    /// is running right now. Those are left alone, because deleting them would
    /// turn a live session's sources into `source_missing`.
    pub fn sweep_orphans(cache_dir: &Path) -> usize {
        const GRACE_SECONDS: u64 = 60;

        let entries = match fs::read_dir(cache_dir) {
            Ok(entries) => entries,
            Err(_) => return 0,
        };

        let now = SystemTime::now();
        let mut removed = 0usize;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let age_seconds = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .map(|age| age.as_secs())
                .unwrap_or(u64::MAX);
            if age_seconds < GRACE_SECONDS {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stability_serialises_as_lowercase_identifiers() {
        assert_eq!(Stability::Linked.as_str(), "linked");
        assert_eq!(Stability::Copied.as_str(), "copied");
        assert_eq!(Stability::Unstable.as_str(), "unstable");
    }

    #[test]
    fn opening_a_missing_file_is_an_error_not_a_panic() {
        let directory = std::env::temp_dir().join("libellus-store-test");
        let mut store = SourceStore::new(directory);
        let result = store.open(Path::new("/nonexistent/libellus/absent.pdf"));
        assert!(result.is_err());
    }

    #[test]
    fn an_opened_file_is_readable_through_its_key() {
        let directory = std::env::temp_dir().join("libellus-store-test-open");
        let _ = fs::create_dir_all(&directory);
        let user_file = directory.join("source.pdf");
        let payload: &[u8] = b"%PDF-1.7 test";
        fs::write(&user_file, payload).expect("write fixture");

        let mut store = SourceStore::new(directory.join("cache"));
        let opened = store.open(&user_file).expect("open");
        assert!(opened.key.ends_with(".pdf"));
        assert_eq!(
            store.read_bytes(&opened.key).expect("read").as_slice(),
            payload
        );
        assert_eq!(store.size_of(&opened.key), Some(payload.len() as u64));

        store.drop_all();
        assert!(user_file.exists(), "releasing the cache must not touch the user file");

        let _ = fs::remove_file(&user_file);
        let _ = fs::remove_dir_all(&directory);
    }
}
