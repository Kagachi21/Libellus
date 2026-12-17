//! The only module that writes files.
//!
//! Invariant this module protects: **a user's existing file is never truncated.**
//! Every write goes to `<destination>.libellus-tmp` in the destination's own
//! directory (same volume, so the rename is atomic), is flushed to disk, and only
//! then renamed over the destination. A crash mid-write therefore leaves either
//! the old file or the new file, never a half-written one, and at most one temp
//! file which the next startup sweeps away.
//!
//! The temp file lives beside the destination rather than in the OS temp
//! directory on purpose: a rename across volumes is a copy plus a delete, which
//! is not atomic.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::AppError;
use crate::pdf::plan::Collision;

/// The suffix used for every in-flight write. Also what the startup sweep
/// matches on, so the two must not drift.
pub const TEMP_SUFFIX: &str = "libellus-tmp";

/// Where a write to `destination` stages its bytes.
pub fn temp_path_for(destination: &Path) -> PathBuf {
    destination.with_extension(TEMP_SUFFIX)
}

/// Where a write should actually land, once the collision policy is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Write to this path.
    Write(PathBuf),
    /// The policy said skip: an existing file is left alone.
    Skip(PathBuf),
}

impl Target {
    pub fn path(&self) -> &Path {
        match self {
            Target::Write(path) | Target::Skip(path) => path,
        }
    }

    pub fn is_skip(&self) -> bool {
        matches!(self, Target::Skip(_))
    }
}

/// Applies `on_collision` to `destination`.
///
/// `replace` keeps the path, `skip` declines if anything is there, `keepBoth`
/// finds the first free `stem_N.pdf`. The policy is applied identically for a
/// single save and for every file in a split batch.
pub fn resolve(destination: &Path, on_collision: Collision) -> Target {
    if !destination.exists() {
        return Target::Write(destination.to_path_buf());
    }
    match on_collision {
        Collision::Replace => Target::Write(destination.to_path_buf()),
        Collision::Skip => Target::Skip(destination.to_path_buf()),
        Collision::KeepBoth => Target::Write(keep_both_path(destination)),
    }
}

fn keep_both_path(destination: &Path) -> PathBuf {
    let parent = destination.parent().unwrap_or(Path::new(""));
    let stem = destination
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| String::from("document"));
    let extension = destination
        .extension()
        .map(|value| value.to_string_lossy().to_string());

    for counter in 2..10_000u32 {
        let name = match &extension {
            Some(extension) => format!("{stem}_{counter}.{extension}"),
            None => format!("{stem}_{counter}"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    destination.to_path_buf()
}

/// Writes `bytes` to `destination` atomically and returns the byte count.
pub fn write_bytes_atomic(destination: &Path, bytes: &[u8]) -> Result<u64, AppError> {
    write_with_temp(destination, |file| {
        file.write_all(bytes).map_err(AppError::from)
    })
}

/// Writes to `destination` atomically, letting the caller fill the temp file.
///
/// The closure receives a real file handle so a PDF serialiser can stream into
/// it without the whole document being held in memory twice. Returns the number
/// of bytes written.
pub fn write_with_temp<F>(destination: &Path, fill: F) -> Result<u64, AppError>
where
    F: FnOnce(&mut File) -> Result<(), AppError>,
{
    let parent = destination.parent().unwrap_or(Path::new(""));
    if !parent.as_os_str().is_empty() && !parent.is_dir() {
        return Err(AppError::io(
            "The destination folder does not exist.",
            Some(parent.display().to_string()),
        ));
    }
    if destination.is_dir() {
        return Err(AppError::io(
            "The destination is a folder, not a file.",
            Some(destination.display().to_string()),
        ));
    }

    let temp_path = temp_path_for(destination);

    // A leftover temp from an interrupted write must not be appended to.
    if temp_path.exists() {
        let _ = fs::remove_file(&temp_path);
    }

    let mut file = File::create(&temp_path)
        .map_err(|error| AppError::from(error).named(&destination.display().to_string()))?;

    if let Err(error) = fill(&mut file) {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    if let Err(error) = file.flush() {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::from(error).named(&destination.display().to_string()));
    }

    // Flush the bytes themselves before the rename makes them reachable. Without
    // this a crash can leave a renamed file with unwritten content.
    if let Err(error) = file.sync_all() {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::from(error).named(&destination.display().to_string()));
    }

    let written = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    drop(file);

    if let Err(error) = fs::rename(&temp_path, destination) {
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::from(error).named(&destination.display().to_string()));
    }

    Ok(written)
}

/// Removes stale temp files in one directory. Returns how many were removed.
///
/// Called once at startup for the source cache and once for the last-used save
/// directory, so a crash during a write does not leave debris behind.
pub fn sweep_stale(directory: &Path) -> usize {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => return 0,
    };

    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_temp = path
            .extension()
            .map(|extension| extension == TEMP_SUFFIX)
            .unwrap_or(false);
        if is_temp && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_path_keeps_the_directory() {
        let destination = Path::new("/tmp/report.pdf");
        assert_eq!(temp_path_for(destination), Path::new("/tmp/report.libellus-tmp"));
    }

    #[test]
    fn keep_both_counts_up_from_two() {
        let directory = std::env::temp_dir().join("libellus-atomic-test");
        let _ = fs::create_dir_all(&directory);
        let destination = directory.join("document.pdf");
        let _ = fs::remove_file(&destination);
        fs::write(&destination, b"x").expect("write fixture");

        let candidate = keep_both_path(&destination);
        assert_eq!(
            candidate.file_name().map(|name| name.to_string_lossy().to_string()),
            Some(String::from("document_2.pdf"))
        );

        let _ = fs::remove_file(&destination);
        let _ = fs::remove_dir(&directory);
    }

    #[test]
    fn missing_parent_is_reported_as_io() {
        let destination = std::env::temp_dir().join("libellus-absent-dir").join("a.pdf");
        let error = write_bytes_atomic(&destination, b"x").expect_err("must refuse");
        assert_eq!(error.code, crate::error::ErrorCode::Io);
    }
}
