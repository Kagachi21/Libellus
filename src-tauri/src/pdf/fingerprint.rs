//! File fingerprints for external-modification detection (PRD E-6).
//!
//! Invariant this module protects: a fingerprint is cheap to take and cheap to
//! compare, and it describes the **user's file**, never the cache copy. Size and
//! mtime decide the answer; the head and tail digests are there for the case
//! where an application rewrites a file without changing its size and the
//! filesystem has coarse mtime resolution.
//!
//! [VERIFY] ARCHITECTURE §4.1 specifies `sha2` for this. The pinned dependency
//! list for B1 does not include it, so the digest here is FNV-1a 64-bit,
//! implemented inline. That is sufficient for change *detection* (the job) but
//! not for adversarial tamper resistance (which is not the job). Swapping in
//! SHA-256 later touches only `digest64` and the width of the two fields.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::error::AppError;
use crate::pdf::HEAD_TAIL_BYTES;

/// What we recorded about a file when it was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    pub size_bytes: u64,
    pub mtime_ms: u64,
    pub head_digest: u64,
    pub tail_digest: u64,
}

impl Fingerprint {
    /// Records the fingerprint of the file at `path`.
    ///
    /// Reads at most `2 * HEAD_TAIL_BYTES` regardless of file size, so this is
    /// safe to call on a 2 GB document.
    pub fn read(path: &Path) -> Result<Fingerprint, AppError> {
        let mut file = File::open(path).map_err(|error| {
            AppError::io(
                "The file could not be opened to be fingerprinted.",
                Some(format!("{}: {error}", path.display())),
            )
        })?;

        let metadata = file.metadata().map_err(|error| {
            AppError::io(
                "The file could not be inspected.",
                Some(format!("{}: {error}", path.display())),
            )
        })?;

        let size_bytes = metadata.len();
        let mtime_ms = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|since| since.as_millis() as u64)
            .unwrap_or(0);

        let head_len = HEAD_TAIL_BYTES.min(size_bytes as usize);
        let mut head = vec![0u8; head_len];
        if head_len > 0 {
            file.read_exact(&mut head).map_err(|error| {
                AppError::io(
                    "The start of the file could not be read.",
                    Some(format!("{}: {error}", path.display())),
                )
            })?;
        }

        let tail_len = HEAD_TAIL_BYTES.min(size_bytes as usize);
        let mut tail = vec![0u8; tail_len];
        if tail_len > 0 {
            let start = size_bytes.saturating_sub(tail_len as u64);
            file.seek(SeekFrom::Start(start)).map_err(|error| {
                AppError::io(
                    "The end of the file could not be reached.",
                    Some(format!("{}: {error}", path.display())),
                )
            })?;
            file.read_exact(&mut tail).map_err(|error| {
                AppError::io(
                    "The end of the file could not be read.",
                    Some(format!("{}: {error}", path.display())),
                )
            })?;
        }

        Ok(Fingerprint {
            size_bytes,
            mtime_ms,
            head_digest: digest64(&head),
            tail_digest: digest64(&tail),
        })
    }

    /// True when the two fingerprints describe the same content state.
    ///
    /// mtime is compared first because it is the signal every editor updates;
    /// the digests catch a same-size rewrite that left the mtime alone.
    pub fn matches(&self, other: &Fingerprint) -> bool {
        if self.size_bytes != other.size_bytes {
            return false;
        }
        if self.mtime_ms != other.mtime_ms {
            return false;
        }
        self.head_digest == other.head_digest && self.tail_digest == other.tail_digest
    }
}

/// FNV-1a, 64-bit. Stable across runs and platforms, which is all a fingerprint
/// needs; it is not a cryptographic hash and is not used as one.
pub fn digest64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = OFFSET_BASIS;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// A stable cache key for a path: the low 64 bits of the path's digest, as hex.
///
/// Two different paths colliding is possible in principle and handled in
/// `SourceStore::open` by suffixing the key rather than by trusting the hash.
pub fn path_key(path: &str) -> String {
    format!("{:016x}", digest64(path.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_is_stable_and_distinguishes_input() {
        assert_eq!(digest64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(digest64(b"a"), digest64(b"a"));
        assert_ne!(digest64(b"a"), digest64(b"b"));
    }

    #[test]
    fn path_keys_are_sixteen_hex_characters() {
        let key = path_key("/tmp/report.pdf");
        assert_eq!(key.len(), 16);
        assert!(key.chars().all(|character| character.is_ascii_hexdigit()));
    }

    #[test]
    fn size_difference_breaks_a_match() {
        let a = Fingerprint {
            size_bytes: 10,
            mtime_ms: 5,
            head_digest: 1,
            tail_digest: 2,
        };
        let b = Fingerprint {
            size_bytes: 11,
            ..a
        };
        assert!(!a.matches(&b));
    }
}
