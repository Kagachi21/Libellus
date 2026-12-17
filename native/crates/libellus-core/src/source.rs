//! A source file's identity and its fingerprint.
//!
//! The invariant this module protects: **the plan refers to a source by an
//! opaque key, and a source's identity is its path, not its bytes.** Two opens
//! of the same path are the same source, so a document that lists the same file
//! twice shares one pinned copy. That is what makes `duplicate` and `extract`
//! cheap, and what makes a second save re-materialise from bytes that never
//! moved.
//!
//! The fingerprint answers exactly one question: *does the file on disk still
//! hold what the plan was validated against?* It is not a cryptographic
//! identity. It reads the size, the modification time and a hash of the first
//! and last 64 KiB, which detects an external edit or a replaced file. It does
//! not detect a deliberate collision inside an unchanged size and timestamp,
//! because that is not the threat model of a local document editor with no
//! network access.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::error::{io_error, CoreError, ErrorCode};

/// How many bytes at each end of the file the fingerprint reads.
pub const FINGERPRINT_WINDOW: u64 = 65_536;

// ---------------------------------------------------------------------------
// Key
// ---------------------------------------------------------------------------

/// An opaque source identifier: 16 lowercase hex characters derived from the
/// absolute path.
///
/// Opaque on purpose. The UI never parses it, the plan only compares it, and the
/// cache uses it as a filename. Deriving it from the path (rather than from the
/// bytes) is what makes two opens of one file the same source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourceKey(pub String);

impl SourceKey {
    /// The key for `path`, derived from the path's own bytes.
    ///
    /// The caller passes an already-canonicalised path where possible; two
    /// spellings of one file are two keys, which is a duplicate pin and a
    /// warning at open, not a correctness problem.
    pub fn of_path(path: &Path) -> Self {
        SourceKey(fnv1a_hex(path.to_string_lossy().as_bytes()))
    }

    /// The key as a string, for a cache filename or a JSON field.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// True when the key carries nothing, which only a defaulted struct does.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Stability
// ---------------------------------------------------------------------------

/// How strongly the pinned bytes are held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stability {
    /// A hard link into the cache: a directory entry, no bytes copied, and the
    /// original inode stays alive even if the user path is replaced.
    Linked,
    /// A byte copy into the cache, used when a hard link is impossible (a
    /// different volume, or a filesystem that refuses links).
    Copied,
    /// No pin at all: the file is read from its own path every time. Recorded
    /// above `limits::MAX_COPY_BYTES`, and the session says so once, because a
    /// file that moves or changes under an unstable source cannot be rebuilt.
    #[default]
    Unstable,
}

impl Stability {
    /// True when the store holds bytes of its own for this source.
    pub fn is_pinned(self) -> bool {
        matches!(self, Stability::Linked | Stability::Copied)
    }

    /// The sentence shown when a source could not be pinned.
    pub fn explanation(self) -> &'static str {
        match self {
            Stability::Linked | Stability::Copied => "This file is pinned for the session.",
            Stability::Unstable => {
                "This file is used in place and must stay where it is while the document is open."
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Fingerprint
// ---------------------------------------------------------------------------

/// What the file looked like when it was opened.
///
/// The hashes are hex-encoded so the session file stays readable by a person
/// debugging a stale-fingerprint report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub mtime_ms: i64,
    /// Hash of the first [`FINGERPRINT_WINDOW`] bytes.
    #[serde(default)]
    pub head_hash: String,
    /// Hash of the last [`FINGERPRINT_WINDOW`] bytes.
    #[serde(default)]
    pub tail_hash: String,
}

impl Fingerprint {
    /// Reads the fingerprint of `path`.
    ///
    /// A file shorter than one window hashes the same bytes for head and tail,
    /// which is correct: it has no tail distinct from its head.
    pub fn read(path: &Path) -> Result<Fingerprint, CoreError> {
        let metadata = fs::metadata(path).map_err(|err| io_error(err, path))?;
        let size_bytes = metadata.len();
        let mtime_ms = metadata
            .modified()
            .map(system_time_ms)
            .unwrap_or(0);

        let mut file = File::open(path).map_err(|err| io_error(err, path))?;

        let mut head = Vec::new();
        file.by_ref()
            .take(FINGERPRINT_WINDOW)
            .read_to_end(&mut head)
            .map_err(|err| io_error(err, path))?;

        let tail = if size_bytes > FINGERPRINT_WINDOW {
            let offset = size_bytes.saturating_sub(FINGERPRINT_WINDOW);
            file.seek(SeekFrom::Start(offset))
                .map_err(|err| io_error(err, path))?;
            let mut tail = Vec::new();
            file.by_ref()
                .take(FINGERPRINT_WINDOW)
                .read_to_end(&mut tail)
                .map_err(|err| io_error(err, path))?;
            tail
        } else {
            head.clone()
        };

        Ok(Fingerprint {
            size_bytes,
            mtime_ms,
            head_hash: fnv1a_hex(&head),
            tail_hash: fnv1a_hex(&tail),
        })
    }

    /// True when two fingerprints describe the same state of the same file.
    ///
    /// Every component must match. A touched file with identical content is
    /// reported as changed on purpose: the plan was validated against the state
    /// the user saw, and re-baselining is an explicit act
    /// (`SourceStore::note_saved`), never an inference.
    pub fn matches(&self, other: &Fingerprint) -> bool {
        self.size_bytes == other.size_bytes
            && self.mtime_ms == other.mtime_ms
            && self.head_hash == other.head_hash
            && self.tail_hash == other.tail_hash
    }

    /// True when nothing was recorded, which only a defaulted struct is.
    pub fn is_empty(&self) -> bool {
        self.size_bytes == 0 && self.head_hash.is_empty() && self.tail_hash.is_empty()
    }
}

// ---------------------------------------------------------------------------
// SourceRef
// ---------------------------------------------------------------------------

/// One source file as the plan knows it.
///
/// `path` is the user's path and is used for display, reveal-in-folder and the
/// fingerprint only. Reading bytes for a write goes through the store, so a
/// path that moved cannot silently change what gets written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRef {
    #[serde(default)]
    pub key: SourceKey,
    #[serde(default)]
    pub path: PathBuf,
    #[serde(default)]
    pub page_count: u32,
    /// The header version, e.g. `"1.7"`. Empty when it could not be read.
    #[serde(default)]
    pub pdf_version: String,
    #[serde(default)]
    pub encrypted: bool,
    /// False when the writer cannot decrypt the file or its permissions forbid
    /// modification. Viewing still works.
    #[serde(default)]
    pub editable: bool,
    #[serde(default)]
    pub stability: Stability,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub fingerprint: Fingerprint,
}

impl SourceRef {
    /// A reference with only the fields a caller usually knows. Everything else
    /// is filled in by `SourceStore::source_ref`.
    pub fn new(key: SourceKey, path: PathBuf, page_count: u32) -> Self {
        Self {
            key,
            path,
            page_count,
            editable: true,
            ..Default::default()
        }
    }

    /// The file's stem, for a suggested output name.
    pub fn stem(&self) -> String {
        crate::format::stem_of(&self.path)
    }

    /// True when the plan may rebuild from this source.
    pub fn is_usable(&self) -> bool {
        self.page_count > 0 && !self.key.is_empty()
    }

    /// Refuses a page index that this source does not have.
    pub fn check_index(&self, index: u32) -> Result<(), CoreError> {
        if index < self.page_count {
            Ok(())
        } else {
            Err(CoreError::new(ErrorCode::PageIndexOutOfRange)
                .with_message(format!(
                    // `saturating_add`, because this branch runs exactly when the
                    // index is out of range and `u32::MAX` is a value a hand-edited
                    // session file can carry. `index + 1` would panic in a debug
                    // build inside the branch built to report the problem.
                    "Page {} was asked for, but {} has {} page(s).",
                    index.saturating_add(1),
                    self.path.display(),
                    self.page_count
                ))
                .with_detail(format!("source_index={index} page_count={}", self.page_count)))
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Milliseconds since the Unix epoch, negative before it.
fn system_time_ms(time: std::time::SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    }
}

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a, 64 bit, as 16 lowercase hex characters.
///
/// Chosen over a cryptographic digest because it needs no dependency and this
/// value detects accidental change, not adversarial collision. A deliberate
/// forgery inside an unchanged size and timestamp is outside the threat model:
/// the product has no network access and no attacker in the loop.
fn fnv1a_hex(bytes: &[u8]) -> String {
    let mut hash = FNV_OFFSET_BASIS;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    let mut out = String::with_capacity(16);
    for shift in (0..16).rev() {
        let nibble = ((hash >> (shift * 4)) & 0xf) as u8;
        out.push(if nibble < 10 {
            (b'0' + nibble) as char
        } else {
            (b'a' + nibble - 10) as char
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_sixteen_hex_characters_and_depends_only_on_the_path() {
        let key = SourceKey::of_path(Path::new("/tmp/report.pdf"));
        assert_eq!(key.as_str().len(), 16);
        assert!(key.as_str().chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(key, SourceKey::of_path(Path::new("/tmp/report.pdf")));
        assert_ne!(key, SourceKey::of_path(Path::new("/tmp/other.pdf")));
    }

    #[test]
    fn hashing_is_stable_for_known_input() {
        // FNV-1a 64 of the empty string is the offset basis.
        assert_eq!(fnv1a_hex(b""), "cbf29ce484222325");
        assert_eq!(fnv1a_hex(b"a").len(), 16);
        assert_ne!(fnv1a_hex(b"a"), fnv1a_hex(b"b"));
    }

    #[test]
    fn matching_requires_every_component() {
        let base = Fingerprint {
            size_bytes: 10,
            mtime_ms: 1_000,
            head_hash: "aa".to_string(),
            tail_hash: "bb".to_string(),
        };
        assert!(base.matches(&base.clone()));
        let mut touched = base.clone();
        touched.mtime_ms = 1_001;
        assert!(!base.matches(&touched));
        let mut resized = base.clone();
        resized.size_bytes = 11;
        assert!(!base.matches(&resized));
    }

    #[test]
    fn a_source_ref_refuses_an_index_it_does_not_have() {
        let reference = SourceRef::new(
            SourceKey::of_path(Path::new("/tmp/a.pdf")),
            PathBuf::from("/tmp/a.pdf"),
            3,
        );
        assert!(reference.check_index(0).is_ok());
        assert!(reference.check_index(2).is_ok());
        assert_eq!(
            reference.check_index(3).err().map(|e| e.code),
            Some(ErrorCode::PageIndexOutOfRange)
        );
    }
}
