//! The pinned source store.
//!
//! The invariant this module protects: **a write never reads the user's path.**
//! Every page a document is rebuilt from comes from the bytes pinned here when
//! the file was opened. That is the fix for the double-rotation defect
//! (`docs/QA-REPORT.md` (Tauri build) QA-04 lineage, ADR-06): open, rotate page
//! 3, save, rotate page 3 again, save — the second save must start from the
//! *pristine* source page, not from the file the first save just wrote. Reading
//! the user's path at save time is what produced `/Rotate 270` instead of
//! `/Rotate 180`.
//!
//! Pinning has three grades, tried in order:
//!
//! 1. **hard link** into the cache — a directory entry, no bytes copied. If the
//!    atomic write later replaces the user path, the old inode stays alive
//!    because the cache still references it, which is exactly the behaviour the
//!    double-rotation fix needs.
//! 2. **copy**, for files at or below `limits::MAX_COPY_BYTES`, when a link is
//!    impossible (a different volume, or a filesystem that refuses links).
//! 3. **path only**, recorded as `Stability::Unstable`, above that ceiling. A
//!    copy is refused rather than silently costing the disk, and the session
//!    says once that the file must stay put.
//!
//! `note_saved` refreshes a fingerprint and never touches pinned bytes. That
//! asymmetry is deliberate and is the second half of the Tauri build's QA-04
//! fix: the fingerprint must describe the file as it is *now*, while the pin
//! must still describe the file as it was *opened*.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::error::{io_error, CoreError, ErrorCode};
use crate::limits;
use crate::source::{Fingerprint, SourceKey, SourceRef, Stability};

/// The result of pinning a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedSource {
    pub key: SourceKey,
    pub stability: Stability,
}

/// What a source looks like now, compared with what the plan was validated
/// against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Ok,
    Changed,
    Missing,
}

/// One row of a `verify` result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStatus {
    pub key: SourceKey,
    pub path: PathBuf,
    pub state: SourceState,
}

impl SourceStatus {
    /// True when a destructive write may proceed against this source.
    pub fn is_clean(&self) -> bool {
        matches!(self.state, SourceState::Ok)
    }
}

#[derive(Debug, Clone)]
struct Entry {
    key: SourceKey,
    user_path: PathBuf,
    cache_path: Option<PathBuf>,
    stability: Stability,
    fingerprint: Fingerprint,
    size_bytes: u64,
}

/// The pinned sources of one session.
///
/// Not `Sync` by construction: one store belongs to one session, and a job gets
/// a copy of the model and reads bytes through a store it owns. Sharing a store
/// across threads would need a lock, and the store is cheap to clone by path.
#[derive(Debug, Clone)]
pub struct SourceStore {
    root: PathBuf,
    entries: BTreeMap<SourceKey, Entry>,
}

impl SourceStore {
    /// A store that pins into `root`, creating it on first use.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            entries: BTreeMap::new(),
        }
    }

    /// The cache directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Pins `path` and returns its key and grade.
    ///
    /// Opening the same path twice returns the same key and does not re-pin: a
    /// document that lists one file twice shares one pinned copy.
    ///
    /// The pin is a hard link when the filesystem allows one and a byte copy
    /// otherwise, falling back to a path-only `Stability::Unstable` when neither
    /// is possible. The copy is written to a sibling temp name and renamed into
    /// place; it is never written through the cache path itself, for the reason
    /// the comment in the body gives.
    pub fn open(&mut self, path: &Path) -> Result<OpenedSource, CoreError> {
        let resolved = canonical_or_original(path);
        let key = SourceKey::of_path(&resolved);

        if let Some(existing) = self.entries.get(&key) {
            return Ok(OpenedSource {
                key,
                stability: existing.stability,
            });
        }

        let metadata = fs::metadata(&resolved).map_err(|err| io_error(err, &resolved))?;
        if metadata.is_dir() {
            return Err(CoreError::new(ErrorCode::NotAPdf)
                .with_message(format!("{} is a folder, not a PDF.", resolved.display()))
                .with_detail("open() requires a file"));
        }
        let size_bytes = metadata.len();

        fs::create_dir_all(&self.root).map_err(|err| io_error(err, &self.root))?;
        let cache_path = self.root.join(format!("{}.pdf", key.as_str()));

        let mut stability = Stability::Unstable;
        let mut pinned: Option<PathBuf> = None;

        if fs::hard_link(&resolved, &cache_path).is_ok() {
            stability = Stability::Linked;
            pinned = Some(cache_path.clone());
        } else if cache_path.exists()
            && fs::remove_file(&cache_path).is_ok()
            && fs::hard_link(&resolved, &cache_path).is_ok()
        {
            // A cache entry left by a previous session is in the way. Clearing it
            // and re-linking is safe where clearing it and *copying* was not: a
            // hard link never opens its destination for writing, so it cannot
            // truncate the inode it shares with the user's own file. That is the
            // whole reason this retry belongs above the copy branch rather than
            // inside it. The removal's result is checked because the retry is
            // pointless after a failed removal — and a failed removal falls through
            // to the copy branch, which writes a temp name and renames, so the
            // dangerous sequence is unreachable either way.
            stability = Stability::Linked;
            pinned = Some(cache_path.clone());
        } else if size_bytes <= limits::MAX_COPY_BYTES {
            // **The copy is never written to `cache_path`.** A previous session may
            // have created that path by hard-linking `resolved`, in which case the
            // two names are one inode. `fs::copy` opens its destination with
            // truncation, so a copy written straight to the cache path would empty
            // the user's own document and then read back the empty result. A temp
            // name plus a rename avoids it: a rename replaces a directory entry
            // instead of opening the file it names.
            let temp = self.root.join(format!("{}.tmp", key.as_str()));
            let copied = fs::copy(&resolved, &temp).is_ok();

            // A cache file left by a crashed session is a directory entry, not
            // data (ADR-06): it has to be replaced rather than reused, because the
            // plan was never validated against it. That is what the second half of
            // this expression is for — a rename onto an existing name is refused on
            // Windows, so the stale entry is cleared once and the rename retried
            // once. The removal's result is checked, because retrying after a
            // failed removal can only fail again.
            let renamed = copied
                && match fs::rename(&temp, &cache_path) {
                    Ok(()) => true,
                    Err(_) => {
                        fs::remove_file(&cache_path).is_ok()
                            && fs::rename(&temp, &cache_path).is_ok()
                    }
                };

            if renamed {
                stability = Stability::Copied;
                pinned = Some(cache_path.clone());
            } else {
                // The temp file is ours and nobody else knows its name; a failed
                // copy may have left a partial one behind.
                let _ = fs::remove_file(&temp);
            }
        }

        let fingerprint = Fingerprint::read(&resolved)?;

        self.entries.insert(
            key.clone(),
            Entry {
                key: key.clone(),
                user_path: resolved,
                cache_path: pinned,
                stability,
                fingerprint,
                size_bytes,
            },
        );

        Ok(OpenedSource { key, stability })
    }

    /// The plan's view of a pinned source.
    ///
    /// `page_count` and `pdf_version` are the reader's answers and are passed in:
    /// this store pins bytes and hashes them, and it never parses a PDF. They were
    /// hard-coded to `0` and `""` until QA-13, which made every `SourceRef` this
    /// function could return fail [`SourceRef::is_usable`] and fail invariant I3 for
    /// every page — a public API that could not produce a usable value, with each
    /// caller overwriting the two fields by hand afterwards.
    ///
    /// `encrypted` and `editable` stay constants, and the reason belongs here rather
    /// than at each call site: `load::load_bytes` returns `NeedsPassword` before it
    /// constructs a `PdfCtx`, so no caller can reach this function holding a file
    /// the writer cannot read, and `encrypted: false` / `editable: true` is then the
    /// truth rather than an assumption. When a password path lands, this is the one
    /// place that has to learn about it.
    pub fn source_ref(
        &self,
        key: &SourceKey,
        page_count: u32,
        pdf_version: &str,
    ) -> Option<SourceRef> {
        self.entries.get(key).map(|entry| SourceRef {
            key: entry.key.clone(),
            path: entry.user_path.clone(),
            page_count,
            pdf_version: pdf_version.to_string(),
            encrypted: false,
            editable: true,
            stability: entry.stability,
            size_bytes: entry.size_bytes,
            fingerprint: entry.fingerprint.clone(),
        })
    }

    /// The bytes a write must graft from.
    ///
    /// A pinned entry whose cache file has disappeared returns `SourceMissing`
    /// rather than falling back to the user's path: the plan was validated
    /// against the pinned bytes, and silently reading a path that may have
    /// changed underneath is the defect this store exists to prevent.
    pub fn read_bytes(&self, key: &SourceKey) -> Result<Vec<u8>, CoreError> {
        let entry = self.entries.get(key).ok_or_else(|| {
            CoreError::new(ErrorCode::SourceMissing)
                .with_message("This source is not pinned in this session.")
                .with_detail(format!("key={}", key.as_str()))
        })?;

        match &entry.cache_path {
            Some(cache) => fs::read(cache).map_err(|_| {
                CoreError::new(ErrorCode::SourceMissing)
                    .with_message(format!(
                        "The pinned copy of {} is gone.",
                        entry.user_path.display()
                    ))
                    .with_detail(format!("cache={}", cache.display()))
            }),
            None => fs::read(&entry.user_path).map_err(|err| io_error(err, &entry.user_path)),
        }
    }

    /// The size of a pinned source in bytes.
    pub fn size_of(&self, key: &SourceKey) -> Option<u64> {
        self.entries.get(key).map(|entry| entry.size_bytes)
    }

    /// The stability grade of a pinned source.
    pub fn stability_of(&self, key: &SourceKey) -> Option<Stability> {
        self.entries.get(key).map(|entry| entry.stability)
    }

    /// The cache path, when the source was pinned with bytes of its own.
    pub fn cache_path_of(&self, key: &SourceKey) -> Option<&Path> {
        self.entries
            .get(key)
            .and_then(|entry| entry.cache_path.as_deref())
    }

    /// True when the store knows this key.
    pub fn contains(&self, key: &SourceKey) -> bool {
        self.entries.contains_key(key)
    }

    /// The number of pinned sources.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when nothing is pinned.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Checks every source in `refs` against the file on disk.
    ///
    /// The baseline is the store's own fingerprint when the store knows the key,
    /// and the reference's fingerprint otherwise. That is what makes
    /// `note_saved` re-baseline a second consecutive save: the store, not the
    /// caller's stale copy, is the authority after a write.
    pub fn verify(&self, refs: &[SourceRef]) -> Vec<SourceStatus> {
        refs.iter()
            .map(|reference| {
                let entry = self.entries.get(&reference.key);

                if let Some(entry) = entry {
                    if let Some(cache) = &entry.cache_path {
                        if !cache.exists() {
                            return SourceStatus {
                                key: reference.key.clone(),
                                path: reference.path.clone(),
                                state: SourceState::Missing,
                            };
                        }
                    }
                }

                let baseline = match entry {
                    Some(entry) => &entry.fingerprint,
                    None => &reference.fingerprint,
                };

                match Fingerprint::read(&reference.path) {
                    Ok(current) => SourceStatus {
                        key: reference.key.clone(),
                        path: reference.path.clone(),
                        state: if current.matches(baseline) {
                            SourceState::Ok
                        } else {
                            SourceState::Changed
                        },
                    },
                    Err(_) => SourceStatus {
                        key: reference.key.clone(),
                        path: reference.path.clone(),
                        state: SourceState::Missing,
                    },
                }
            })
            .collect()
    }

    /// Re-baselines the fingerprint of `path` after a successful write.
    ///
    /// Touches no pinned bytes. See the module note: the fingerprint describes
    /// the file now, the pin describes the file as opened.
    pub fn note_saved(&mut self, path: &Path) {
        let resolved = canonical_or_original(path);
        let fresh = match Fingerprint::read(&resolved) {
            Ok(fingerprint) => fingerprint,
            // A destination that cannot be stat'ed is not an error here: the
            // write already succeeded, and the next verify will report Missing.
            Err(_) => return,
        };
        let size = fresh.size_bytes;

        for entry in self.entries.values_mut() {
            let is_user_path = entry.user_path == resolved;
            let is_cache_path = entry
                .cache_path
                .as_deref()
                .map(|cache| cache == resolved.as_path())
                .unwrap_or(false);
            if is_user_path || is_cache_path {
                entry.fingerprint = fresh.clone();
                entry.size_bytes = size;
            }
        }
    }

    /// Drops every pin and removes the cache files this store created.
    ///
    /// The temp file is removed as well, and unconditionally: a `{key}.tmp` is this
    /// store's own file whether or not a copy ever reached its rename, and leaving
    /// it behind would leave a leak that only the age-guarded sweep could collect.
    pub fn drop_all(&mut self) {
        for entry in self.entries.values() {
            if let Some(cache) = &entry.cache_path {
                let _ = fs::remove_file(cache);
            }
            let _ = fs::remove_file(self.root.join(format!("{}.tmp", entry.key.as_str())));
        }
        self.entries.clear();
    }

    /// How long a temp file must be untouched before the sweep removes it.
    ///
    /// `sweep_orphans` runs at startup, and another instance may be between
    /// `fs::copy` and `fs::rename` on exactly this name. Deleting a live temp would
    /// turn that instance's pin into `Stability::Unstable`, so a temp is a candidate
    /// only once it is older than this. It lives here rather than in `limits.rs`
    /// because `limits.rs` is the file of refusal ceilings with sentences a user is
    /// shown, and this is neither a ceiling nor something a user ever sees.
    const TMP_SWEEP_GRACE: Duration = Duration::from_secs(60 * 60);

    /// Removes cache files in this store's own directory that nothing is using.
    ///
    /// Called at startup by the caller; the grace period for a second instance's
    /// in-flight work is this function's own business, since it is the only code
    /// that can see the temp files.
    ///
    /// **It cannot be pointed at another directory.** The sweep walks `self.root`
    /// and takes no path argument: a delete loop that accepts a directory is one
    /// argument away from erasing the folder the user keeps their documents in,
    /// and the argument would look perfectly reasonable at the call site.
    ///
    /// **It cannot delete a file that is not a cache entry.** A candidate must have
    /// a `.pdf` or `.tmp` extension and a stem of exactly sixteen lowercase ASCII
    /// hex characters — the shape [`SourceKey::of_path`] produces and [`Self::open`]
    /// names its cache files with. A file that does not look like a cache name was
    /// not written by this code, so this code does not remove it, even inside its
    /// own directory.
    ///
    /// Two kinds of file are collected, and they are collected on different rules:
    ///
    /// - a **`.pdf` pin** goes when no live source claims it;
    /// - a **`.tmp` copy** goes when it is older than [`Self::TMP_SWEEP_GRACE`],
    ///   whether or not its source is live. A temp is left behind only by a crash
    ///   between `fs::copy` and `fs::rename`, so its source being live says nothing
    ///   about whether the file is still being written by somebody.
    pub fn sweep_orphans(&self) -> Result<usize, CoreError> {
        let listing = match fs::read_dir(&self.root) {
            Ok(listing) => listing,
            // No cache directory yet means nothing to sweep.
            Err(_) => return Ok(0),
        };

        let mut removed = 0usize;
        for item in listing.flatten() {
            let path = item.path();
            let extension = match path.extension().and_then(|ext| ext.to_str()) {
                Some(extension) => extension,
                None => continue,
            };
            let stem = match path.file_stem().and_then(|stem| stem.to_str()) {
                Some(stem) => stem,
                None => continue,
            };
            if !is_cache_name(stem) {
                continue;
            }

            match extension {
                "pdf" => {
                    if self.entries.contains_key(&SourceKey(stem.to_string())) {
                        continue;
                    }
                }
                "tmp" => {
                    if !is_older_than(&path, Self::TMP_SWEEP_GRACE) {
                        continue;
                    }
                }
                _ => continue,
            }

            if fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

/// True when `stem` has the shape of a cache file name.
///
/// Sixteen lowercase ASCII hex characters: what [`SourceKey::of_path`] produces and
/// what [`SourceStore::open`] uses to name a pinned copy. The sweep deletes only
/// names that pass this, so a `holiday-photos.pdf` that finds its way into the cache
/// directory is not a candidate. Uppercase is rejected on purpose — a key is
/// lowercase, so an uppercase stem is somebody else's file.
fn is_cache_name(stem: &str) -> bool {
    stem.len() == 16
        && stem
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// True when `path`'s modification time is at least `grace` in the past.
///
/// A file whose mtime cannot be read, or that is stamped in the future because a
/// clock moved, is treated as **not** old enough. The conservative answer keeps a
/// file that might still be in use, and the cost of being wrong that way is one
/// temp file surviving until the next sweep.
fn is_older_than(path: &Path, grace: Duration) -> bool {
    let modified = match fs::metadata(path).and_then(|metadata| metadata.modified()) {
        Ok(modified) => modified,
        Err(_) => return false,
    };
    match SystemTime::now().duration_since(modified) {
        Ok(age) => age >= grace,
        Err(_) => false,
    }
}

/// `fs::canonicalize` when it works, the path as given otherwise.
///
/// A canonical path makes two spellings of one file the same key. When it fails
/// the file is usually about to be reported missing anyway, and the raw path is
/// a better key than an error at this point.
fn canonical_or_original(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "libellus-{}-{}-{}",
                label,
                std::process::id(),
                serial
            ));
            let _ = fs::create_dir_all(&path);
            TempDir { path }
        }

        fn join(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        let mut file = fs::File::create(path).expect("create fixture");
        file.write_all(bytes).expect("write fixture");
        file.flush().expect("flush fixture");
    }

    #[test]
    fn opening_twice_pins_once() {
        let dir = TempDir::new("store-twice");
        let user = dir.join("input.pdf");
        write_file(&user, b"%PDF-1.7\nfirst\n");

        let mut store = SourceStore::new(dir.join("cache"));
        let first = store.open(&user).expect("first open");
        let second = store.open(&user).expect("second open");
        assert_eq!(first.key, second.key);
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn deleting_a_cache_entry_leaves_the_user_file_intact() {
        let dir = TempDir::new("store-cache");
        let user = dir.join("input.pdf");
        write_file(&user, b"%PDF-1.7\nbody\n");

        let mut store = SourceStore::new(dir.join("cache"));
        let opened = store.open(&user).expect("open");
        let cache = store
            .cache_path_of(&opened.key)
            .expect("a pinned source has a cache path")
            .to_path_buf();
        assert!(cache.exists(), "the pin was created");

        let before = fs::metadata(&user).expect("stat before");
        fs::remove_file(&cache).expect("remove the cache entry");
        let after = fs::metadata(&user).expect("stat after");

        assert_eq!(before.len(), after.len(), "size is unchanged");
        assert_eq!(
            before.modified().ok(),
            after.modified().ok(),
            "mtime is unchanged"
        );

        // The pin is gone, so reading must fail loudly rather than quietly
        // reading a path the plan was not validated against.
        let read = store.read_bytes(&opened.key);
        assert_eq!(read.err().map(|e| e.code), Some(ErrorCode::SourceMissing));
    }

    #[test]
    fn note_saved_makes_a_second_verify_clean() {
        let dir = TempDir::new("store-save");
        let user = dir.join("input.pdf");
        write_file(&user, b"%PDF-1.7 aaa\n");

        let mut store = SourceStore::new(dir.join("cache"));
        let opened = store.open(&user).expect("open");
        let reference = store
            .source_ref(&opened.key, 1, "1.7")
            .expect("reference");

        let clean = store.verify(std::slice::from_ref(&reference));
        assert_eq!(clean.len(), 1);
        assert_eq!(clean[0].state, SourceState::Ok);

        // An external edit. The head hash changes even when the size does not,
        // so this does not depend on the filesystem's mtime resolution.
        write_file(&user, b"%PDF-1.7 bbb\n");
        let changed = store.verify(std::slice::from_ref(&reference));
        assert_eq!(changed[0].state, SourceState::Changed);

        store.note_saved(&user);
        let rebaselined = store.verify(std::slice::from_ref(&reference));
        assert_eq!(rebaselined[0].state, SourceState::Ok);

        // A second consecutive save must also report clean: this is the QA-04
        // regression, and it is the whole reason `note_saved` exists.
        store.note_saved(&user);
        let again = store.verify(std::slice::from_ref(&reference));
        assert_eq!(again[0].state, SourceState::Ok);
    }

    #[test]
    fn a_missing_file_verifies_as_missing() {
        let dir = TempDir::new("store-missing");
        let user = dir.join("input.pdf");
        write_file(&user, b"%PDF-1.7\n");

        let mut store = SourceStore::new(dir.join("cache"));
        let opened = store.open(&user).expect("open");
        let reference = store
            .source_ref(&opened.key, 1, "1.7")
            .expect("reference");

        fs::remove_file(&user).expect("delete the user file");
        let status = store.verify(std::slice::from_ref(&reference));
        assert_eq!(status[0].state, SourceState::Missing);
    }

    #[test]
    fn drop_all_removes_the_pins_but_not_the_user_file() {
        let dir = TempDir::new("store-drop");
        let user = dir.join("input.pdf");
        write_file(&user, b"%PDF-1.7\n");

        let mut store = SourceStore::new(dir.join("cache"));
        let opened = store.open(&user).expect("open");
        let cache = store
            .cache_path_of(&opened.key)
            .expect("cache path")
            .to_path_buf();

        store.drop_all();
        assert!(store.is_empty());
        assert!(!cache.exists(), "the pin was removed");
        assert!(user.exists(), "the user file was not touched");
    }

    #[test]
    fn sweep_removes_only_files_this_store_does_not_claim() {
        let dir = TempDir::new("store-sweep");
        let cache_dir = dir.join("cache");
        fs::create_dir_all(&cache_dir).expect("cache dir");
        let user = dir.join("input.pdf");
        write_file(&user, b"%PDF-1.7\n");

        let mut store = SourceStore::new(&cache_dir);
        let opened = store.open(&user).expect("open");
        let live = store
            .cache_path_of(&opened.key)
            .expect("cache path")
            .to_path_buf();

        let orphan = cache_dir.join("0000000000000000.pdf");
        write_file(&orphan, b"stale");

        let removed = store.sweep_orphans().expect("sweep");
        assert_eq!(removed, 1);
        assert!(live.exists(), "the live pin survived");
        assert!(!orphan.exists(), "the orphan was removed");
        assert!(user.exists(), "the user's own file was not touched");
    }

    #[test]
    fn sweep_leaves_a_file_that_is_not_shaped_like_a_cache_entry() {
        let dir = TempDir::new("store-sweep-shape");
        let cache_dir = dir.join("cache");
        fs::create_dir_all(&cache_dir).expect("cache dir");

        // A real document that a user, or a backup tool, put inside the cache
        // directory. This store does not claim it and never will — but it also
        // does not look like a cache name, so the sweep has no business with it.
        let foreign = cache_dir.join("holiday-photos.pdf");
        write_file(&foreign, b"%PDF-1.7\nnot a cache entry\n");
        // Uppercase hex is not a key either: `SourceKey` is lowercase.
        let shouty = cache_dir.join("0123456789ABCDEF.pdf");
        write_file(&shouty, b"%PDF-1.7\nnot a cache entry\n");

        let store = SourceStore::new(&cache_dir);
        let removed = store.sweep_orphans().expect("sweep");

        assert_eq!(
            removed, 0,
            "the sweep removed a file that is not a cache entry"
        );
        assert!(foreign.exists(), "a foreign document was deleted");
        assert!(shouty.exists(), "an uppercase stem was deleted");
    }

    #[test]
    fn a_stale_cache_entry_is_replaced_without_truncating_the_user_file() {
        let dir = TempDir::new("store-stale");
        let cache_dir = dir.join("cache");
        fs::create_dir_all(&cache_dir).expect("cache dir");
        let user = dir.join("input.pdf");
        let body = b"%PDF-1.7\nthis is the user's document\n";
        write_file(&user, body);

        // A cache entry left by a previous session: a hard link to the user's
        // file, so the two names are one inode. This is exactly what `open`
        // itself produces on the happy path.
        let key = SourceKey::of_path(&fs::canonicalize(&user).expect("canonical path"));
        let stale = cache_dir.join(format!("{}.pdf", key.as_str()));
        fs::hard_link(&user, &stale).expect("seed a stale pin");

        let mut store = SourceStore::new(&cache_dir);
        let opened = store.open(&user).expect("open over a stale entry");

        // The defect this test exists for: a copy written straight to the cache
        // path truncates the inode it shares with the user's document, then reads
        // that empty inode and copies nothing.
        assert_eq!(
            fs::read(&user).expect("read the user file"),
            body,
            "the user's document was truncated by the pin"
        );
        // `Linked`, because the stale entry is cleared and re-linked rather than
        // copied over: a hard link never opens its destination for writing, so the
        // re-link cannot truncate the inode it shares with the user's file. The
        // copy branch below it is still the path that must never write through the
        // cache name, and this test does not exercise it — the pin is a link here.
        assert_eq!(opened.stability, Stability::Linked);
        assert_eq!(
            fs::read(store.cache_path_of(&opened.key).expect("cache path")).expect("read the pin"),
            body,
            "the pin does not hold the user's bytes"
        );
        assert!(
            !cache_dir.join(format!("{}.tmp", key.as_str())).exists(),
            "a temp file survived a successful pin"
        );
    }
}
