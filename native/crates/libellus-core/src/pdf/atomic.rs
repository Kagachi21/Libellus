//! The only way a file is written.
//!
//! The invariant this module protects: **no user file is ever truncated, and no
//! batch ever deletes something the user already had.** Two defects live here:
//!
//! - `docs/QA-REPORT.md` (Tauri build) QA-03: a batch that reported the path it
//!   *asked* for rather than the path it *wrote*, so `KeepBoth` told the user
//!   about `a.pdf` when the file on disk was `a_2.pdf`; and a cancel that deleted
//!   files the user already owned. Hence [`Written::path`] is the resolved path,
//!   and [`cleanup`] takes only paths this batch created.
//! - Writing in place: a failed save must leave the original untouched, so bytes
//!   go to a temp file in the destination's own directory, are flushed to the
//!   device, and are then renamed over the target. The rename is atomic within a
//!   directory, which is why the temp file must be beside the target and not in
//!   the system temp directory.
//!
//! **`cleanup` must never be called with a path the user already had.** It
//! deletes what it is given. The caller collects `Written.path` values whose
//! `created` is true and passes exactly those; that is the whole contract, and
//! the Tauri build's QA-03 is what happens when it is broken.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{io_error, CoreError, CoreResult, ErrorCode};

/// What to do when the destination already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollisionPolicy {
    /// Overwrite. A save over the file the document was opened from.
    Replace,
    /// Leave the existing file alone and write nothing.
    Skip,
    /// Write beside it under a free name: `a_2.pdf`, `a_3.pdf`, …
    KeepBoth,
}

/// The path that was actually written.
///
/// `path` is the resolved path, not the requested one — that difference is the
/// Tauri build's QA-03. `created` is true only when the path did not exist before
/// this call, so it is the exact set a cancelled batch may delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub path: PathBuf,
    pub created: bool,
}

/// How many free names to probe before giving up.
///
/// `KeepBoth` in a directory holding ten thousand `a_N.pdf` files is not a naming
/// problem, it is a directory the user cannot see; failing with a clear message
/// beats spinning.
const MAX_COLLISION_PROBES: u32 = 10_000;

/// Writes `bytes` to `dest` under `policy`.
///
/// `Ok(None)` means exactly one thing: the destination exists and the policy is
/// [`CollisionPolicy::Skip`]. Every other outcome is `Some`, including a write
/// that replaced an existing file.
pub fn write(dest: &Path, bytes: &[u8], policy: CollisionPolicy) -> CoreResult<Option<Written>> {
    let resolved = match resolve_target(dest, policy)? {
        Some(resolved) => resolved,
        None => return Ok(None),
    };

    write_atomically(&resolved.path, bytes)?;
    Ok(Some(resolved))
}

/// Applies the collision policy and reports the path to write and whether it is
/// new.
fn resolve_target(dest: &Path, policy: CollisionPolicy) -> CoreResult<Option<Written>> {
    let exists = dest.exists();

    match policy {
        CollisionPolicy::Replace => Ok(Some(Written {
            path: dest.to_path_buf(),
            created: !exists,
        })),
        CollisionPolicy::Skip => {
            if exists {
                Ok(None)
            } else {
                Ok(Some(Written {
                    path: dest.to_path_buf(),
                    created: true,
                }))
            }
        }
        CollisionPolicy::KeepBoth => {
            if exists {
                Ok(Some(Written {
                    path: free_name(dest)?,
                    created: true,
                }))
            } else {
                Ok(Some(Written {
                    path: dest.to_path_buf(),
                    created: true,
                }))
            }
        }
    }
}

/// `a.pdf` → `a_2.pdf`, then `a_3.pdf`, until a name is free.
///
/// There is a window between the `exists()` probe and the rename that follows it,
/// in which a second process could take the same name. Accepted rather than
/// locked: this is a single-user desktop application, the window is microseconds,
/// and the outcome of losing the race is one of the two files overwriting the
/// other's *new* name rather than either touching the user's original. Recorded in
/// `native/docs/DEVIATIONS.md` under `T-03`.
fn free_name(dest: &Path) -> CoreResult<PathBuf> {
    let directory = directory_of(dest);
    let stem = dest
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".to_string());
    let extension = dest
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned());

    let mut index: u32 = 2;
    while index < MAX_COLLISION_PROBES {
        let candidate = directory.join(candidate_name(&stem, extension.as_deref(), index));
        if !candidate.exists() {
            return Ok(candidate);
        }
        index = index.saturating_add(1);
    }

    Err(CoreError::new(ErrorCode::Io)
        .with_message(format!(
            "Could not find a free name beside {} after {MAX_COLLISION_PROBES} attempts.",
            dest.display()
        ))
        .with_detail("KeepBoth exhausted its probe budget"))
}

fn candidate_name(stem: &str, extension: Option<&str>, index: u32) -> String {
    match extension {
        Some(extension) if !extension.is_empty() => format!("{stem}_{index}.{extension}"),
        _ => format!("{stem}_{index}"),
    }
}

/// The directory a path lives in, as a path that can be joined onto.
fn directory_of(path: &Path) -> PathBuf {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// Write to a temp file beside the target, flush it, rename it into place.
fn write_atomically(target: &Path, bytes: &[u8]) -> CoreResult<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let directory = directory_of(target);
    let stem = target
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".to_string());
    let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = directory.join(format!(
        ".{stem}.{}.{serial}.libellus-tmp",
        std::process::id()
    ));

    let outcome = (|| -> CoreResult<()> {
        let mut file = fs::File::create(&temp).map_err(|error| io_error(error, &temp))?;
        file.write_all(bytes).map_err(|error| io_error(error, &temp))?;
        // Flush to the device before the rename: a rename that lands before the
        // bytes do leaves an empty file where a document used to be.
        file.sync_all().map_err(|error| io_error(error, &temp))?;
        // Drop the handle before renaming. On Windows a rename over an open file
        // fails; on every platform closing first is the documented order.
        drop(file);
        fs::rename(&temp, target).map_err(|error| rename_error(error, target))?;
        // The bytes are durable at this point; the *name* is not. A power loss
        // between the rename and the next natural flush leaves the new file
        // unreachable and the old one already unlinked — the same "empty file where
        // a document used to be" outcome the `sync_all` above exists to prevent,
        // arriving by the other door.
        //
        // Best effort, deliberately. By here the write has happened from the
        // caller's point of view, and reporting `ReadOnly` because a directory
        // could not be flushed would be a lie about a save that succeeded: the
        // bytes and the name are both on disk as far as anything can observe.
        // On Windows a directory cannot be opened as a file, so the durability
        // guarantee is POSIX-shaped and the Windows path is best-effort — said
        // here so a later reader does not take the missing error for an oversight.
        sync_directory(&directory);
        Ok(())
    })();

    if outcome.is_err() {
        // Never leave a temp file behind: the next launch would sweep it, but the
        // user would see it in the folder in the meantime.
        let _ = fs::remove_file(&temp);
    }

    outcome
}

/// Flushes a directory's own entry table, on the platforms that allow it.
///
/// Returns nothing on purpose: a failure is not an error at the call site, which
/// explains why. `File::open` on a directory fails on Windows, so the error path
/// there is the expected one rather than a defect, and swallowing it is what keeps
/// the guarantee POSIX-shaped without pretending it is universal.
fn sync_directory(directory: &Path) {
    if let Ok(handle) = fs::File::open(directory) {
        let _ = handle.sync_all();
    }
}

/// Maps a rename failure onto the taxonomy.
///
/// A rename that is refused because another program holds the destination open is
/// the most common real-world save failure: a PDF open in Acrobat, or in a browser
/// tab's viewer, produces `PermissionDenied` on Windows. The generic mapping
/// already reports `ReadOnly`, but its message says "could not be written", which
/// sends the user to check folder permissions when the fix is to close a window.
/// This is the one failure worth naming a cause for.
fn rename_error(error: std::io::Error, target: &Path) -> CoreError {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        return CoreError::new(ErrorCode::ReadOnly)
            .with_message(format!(
                "{} could not be replaced. It may be open in another program.",
                target.display()
            ))
            .with_detail(error.to_string());
    }
    io_error(error, target)
}

/// Deletes the paths a batch created.
///
/// **Only pass paths whose [`Written::created`] is true.** This function cannot
/// tell a file it created from one the user had; that is the caller's knowledge
/// and the reason the Tauri build's QA-03 happened. A path that no longer exists
/// is a no-op, so calling twice is safe.
pub fn cleanup(created: &[PathBuf]) {
    for path in created {
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static DIR_SERIAL: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let serial = DIR_SERIAL.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "libellus-atomic-{}-{}-{}",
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

    fn read(path: &Path) -> Vec<u8> {
        fs::read(path).expect("read back")
    }

    fn leftover_temp_files(directory: &Path) -> Vec<String> {
        let listing = fs::read_dir(directory).expect("list");
        let mut found = Vec::new();
        for item in listing.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if name.ends_with(".libellus-tmp") {
                found.push(name);
            }
        }
        found
    }

    #[test]
    fn replace_overwrites_an_existing_file_and_reports_it_as_not_created() {
        let dir = TempDir::new("replace");
        let target = dir.join("a.pdf");
        fs::write(&target, b"old").expect("seed");

        let written = write(&target, b"new", CollisionPolicy::Replace)
            .expect("write")
            .expect("some");

        assert_eq!(written.path, target);
        assert!(!written.created, "the user already had this file");
        assert_eq!(read(&target), b"new");
        assert!(leftover_temp_files(&dir.path).is_empty());
    }

    #[test]
    fn replace_on_a_new_path_reports_it_as_created() {
        let dir = TempDir::new("replace-new");
        let target = dir.join("a.pdf");

        let written = write(&target, b"new", CollisionPolicy::Replace)
            .expect("write")
            .expect("some");

        assert!(written.created);
        assert_eq!(read(&target), b"new");
    }

    #[test]
    fn skip_returns_none_and_leaves_the_bytes_untouched() {
        let dir = TempDir::new("skip");
        let target = dir.join("a.pdf");
        fs::write(&target, b"old").expect("seed");

        let written = write(&target, b"new", CollisionPolicy::Skip).expect("write");
        assert!(written.is_none(), "Skip reports that it wrote nothing");
        assert_eq!(read(&target), b"old");
    }

    #[test]
    fn keep_both_writes_beside_the_existing_file_and_reports_the_real_path() {
        let dir = TempDir::new("keepboth");
        let target = dir.join("a.pdf");
        fs::write(&target, b"old").expect("seed");

        let written = write(&target, b"new", CollisionPolicy::KeepBoth)
            .expect("write")
            .expect("some");

        assert_eq!(written.path, dir.join("a_2.pdf"));
        assert!(written.created);
        assert_eq!(read(&target), b"old", "the original is untouched");
        assert_eq!(read(&written.path), b"new");
    }

    #[test]
    fn keep_both_steps_over_a_second_collision() {
        let dir = TempDir::new("keepboth-3");
        let target = dir.join("a.pdf");
        fs::write(&target, b"one").expect("seed");
        fs::write(dir.join("a_2.pdf"), b"two").expect("seed");

        let written = write(&target, b"three", CollisionPolicy::KeepBoth)
            .expect("write")
            .expect("some");

        assert_eq!(written.path, dir.join("a_3.pdf"));
        assert_eq!(read(&dir.join("a_2.pdf")), b"two");
        assert_eq!(read(&written.path), b"three");
    }

    #[test]
    fn keep_both_on_a_free_name_uses_the_name_it_was_given() {
        let dir = TempDir::new("keepboth-free");
        let target = dir.join("a.pdf");

        let written = write(&target, b"new", CollisionPolicy::KeepBoth)
            .expect("write")
            .expect("some");

        assert_eq!(written.path, target);
        assert!(written.created);
    }

    #[test]
    fn a_name_without_an_extension_still_collides_sanely() {
        let dir = TempDir::new("noext");
        let target = dir.join("out");
        fs::write(&target, b"old").expect("seed");

        let written = write(&target, b"new", CollisionPolicy::KeepBoth)
            .expect("write")
            .expect("some");

        assert_eq!(written.path, dir.join("out_2"));
    }

    #[test]
    fn no_temp_file_survives_a_successful_write() {
        let dir = TempDir::new("temp");
        let target = dir.join("a.pdf");

        for _ in 0..3 {
            let _ = write(&target, b"payload", CollisionPolicy::Replace).expect("write");
        }

        assert!(
            leftover_temp_files(&dir.path).is_empty(),
            "left behind: {:?}",
            leftover_temp_files(&dir.path)
        );
    }

    #[test]
    fn a_failed_write_leaves_the_destination_and_no_temp_file() {
        let dir = TempDir::new("fail");
        // A directory where the file should be: the rename cannot succeed.
        let target = dir.join("a.pdf");
        fs::create_dir_all(&target).expect("seed a directory");

        let outcome = write(&target, b"payload", CollisionPolicy::Replace);
        assert!(outcome.is_err());
        assert!(target.is_dir(), "the destination was not replaced");
        assert!(leftover_temp_files(&dir.path).is_empty());
    }

    #[test]
    fn cleanup_removes_only_what_it_is_given_and_tolerates_a_missing_path() {
        let dir = TempDir::new("cleanup");
        let created = dir.join("a_2.pdf");
        let kept = dir.join("a.pdf");
        fs::write(&created, b"batch output").expect("seed");
        fs::write(&kept, b"user file").expect("seed");

        cleanup(&[created.clone(), dir.join("never-existed.pdf")]);

        assert!(!created.exists(), "the batch output was removed");
        assert!(kept.exists(), "a file cleanup was not told about survived");

        // Calling again is a no-op rather than an error.
        cleanup(&[created, dir.join("never-existed.pdf")]);
        assert!(kept.exists());
    }

    #[test]
    fn writing_into_a_missing_directory_fails_rather_than_creating_it() {
        let dir = TempDir::new("missing-dir");
        let target = dir.join("nope").join("a.pdf");
        let outcome = write(&target, b"payload", CollisionPolicy::Replace);
        assert!(outcome.is_err(), "a missing directory is the caller's problem");
    }

    #[test]
    fn a_locked_destination_names_the_likely_cause() {
        // The error a rename produces when the target is open in another program.
        // Constructed rather than provoked: holding a file open is not portable,
        // and the mapping is what is being tested.
        let error = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "held open");
        let mapped = rename_error(error, Path::new("docs").join("report.pdf").as_path());

        assert_eq!(mapped.code, ErrorCode::ReadOnly);
        assert!(
            mapped.message.contains("open in another program"),
            "the message must name the likely cause, got: {}",
            mapped.message
        );
        assert!(
            mapped.message.contains("report.pdf"),
            "the message must name the file, got: {}",
            mapped.message
        );
        assert!(
            !mapped.message.contains("could not be written"),
            "the generic sentence is the defect this function exists to avoid"
        );
    }

    #[test]
    fn any_other_rename_failure_keeps_the_generic_mapping() {
        let error = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        let mapped = rename_error(error, Path::new("docs").join("report.pdf").as_path());

        assert_eq!(mapped.code, ErrorCode::SourceMissing);
        assert!(!mapped.message.contains("open in another program"));
    }
}
