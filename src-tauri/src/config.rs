//! Persisted preferences and the recent list.
//!
//! Invariant this module protects: **a corrupt or missing preferences file is
//! never fatal.** The app starts with defaults and the user loses a theme choice,
//! not a document. Both files are written atomically through `pdf::atomic`, so a
//! crash mid-write cannot leave a half-written JSON file that would then fail to
//! parse on every subsequent launch.
//!
//! Two files, two writers, no sharing: `prefs.json` is written only by
//! `store_prefs` and `recents.json` only by `store_recents`. The recent list is
//! replaced wholesale because the UI is its only writer and it holds at most
//! twelve rows, so there is nothing to merge.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::pdf::atomic;

/// How many recent entries are kept (PRD R-03).
pub const RECENTS_LIMIT: usize = 12;

/// Restored window geometry.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Everything persisted between launches.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    /// `system` | `light` | `dark`.
    pub theme: String,
    pub last_open_dir: Option<String>,
    pub last_save_dir: Option<String>,
    pub window: Option<WindowGeometry>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: String::from("system"),
            last_open_dir: None,
            last_save_dir: None,
            window: None,
        }
    }
}

/// One row of the recent list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentsEntry {
    pub path: String,
    pub page_count: u32,
    pub last_opened_ms: u64,
    /// Recomputed at read time; a stored `true` is ignored, so a file that came
    /// back is reported as present again.
    #[serde(default)]
    pub missing: bool,
}

/// Reads and writes the two JSON files in the app config directory.
pub struct ConfigStore {
    directory: PathBuf,
}

impl ConfigStore {
    pub fn new(directory: PathBuf) -> Self {
        ConfigStore { directory }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn prefs_path(&self) -> PathBuf {
        self.directory.join("prefs.json")
    }

    pub fn recents_path(&self) -> PathBuf {
        self.directory.join("recents.json")
    }

    /// Reads the preferences, falling back to defaults on any failure.
    ///
    /// A parse error is reported as defaults rather than as an error: refusing to
    /// start because a theme value was corrupted would be a worse outcome than
    /// starting light-themed.
    pub fn load_prefs(&self) -> Prefs {
        let path = self.prefs_path();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => return Prefs::default(),
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn store_prefs(&self, prefs: &Prefs) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(prefs).map_err(|error| {
            AppError::internal("The preferences could not be encoded.", Some(error.to_string()))
        })?;
        self.ensure_directory()?;
        atomic::write_bytes_atomic(&self.prefs_path(), &bytes).map(|_| ())
    }

    /// Reads the recent list, pruning to the limit and recomputing `missing`.
    pub fn load_recents(&self) -> Vec<RecentsEntry> {
        let path = self.recents_path();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => return Vec::new(),
        };
        let stored: Vec<RecentsEntry> = match serde_json::from_slice(&bytes) {
            Ok(entries) => entries,
            Err(_) => return Vec::new(),
        };
        self.normalise(stored)
    }

    /// Replaces the recent list, pruning to the limit.
    pub fn store_recents(&self, entries: &[RecentsEntry]) -> Result<(), AppError> {
        let normalised = self.normalise(entries.to_vec());
        let bytes = serde_json::to_vec_pretty(&normalised).map_err(|error| {
            AppError::internal("The recent list could not be encoded.", Some(error.to_string()))
        })?;
        self.ensure_directory()?;
        atomic::write_bytes_atomic(&self.recents_path(), &bytes).map(|_| ())
    }

    /// Newest first, at most `RECENTS_LIMIT`, with `missing` recomputed.
    fn normalise(&self, mut entries: Vec<RecentsEntry>) -> Vec<RecentsEntry> {
        entries.sort_by(|left, right| right.last_opened_ms.cmp(&left.last_opened_ms));
        entries.truncate(RECENTS_LIMIT);
        for entry in &mut entries {
            entry.missing = !Path::new(&entry.path).is_file();
        }
        entries
    }

    fn ensure_directory(&self) -> Result<(), AppError> {
        std::fs::create_dir_all(&self.directory).map_err(|error| {
            AppError::io(
                "The settings folder could not be created.",
                Some(format!("{}: {error}", self.directory.display())),
            )
        })
    }
}

/// True when a stored geometry is usable: a window that is mostly off-screen is
/// worse than a centred default (PRD F-5, "off-screen fallback").
pub fn geometry_is_sane(geometry: &WindowGeometry) -> bool {
    const MIN_WIDTH: u32 = 900;
    const MIN_HEIGHT: u32 = 600;
    const OFFSCREEN_LIMIT: i32 = -32;

    geometry.width >= MIN_WIDTH
        && geometry.height >= MIN_HEIGHT
        && geometry.x > OFFSCREEN_LIMIT
        && geometry.y > OFFSCREEN_LIMIT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_operating_system() {
        let prefs = Prefs::default();
        assert_eq!(prefs.theme, "system");
        assert!(prefs.window.is_none());
    }

    #[test]
    fn an_offscreen_geometry_is_rejected() {
        let sane = WindowGeometry {
            x: 100,
            y: 100,
            width: 1280,
            height: 800,
        };
        assert!(geometry_is_sane(&sane));

        let offscreen = WindowGeometry { x: -4000, ..sane };
        assert!(!geometry_is_sane(&offscreen));

        let too_small = WindowGeometry {
            width: 640,
            ..sane
        };
        assert!(!geometry_is_sane(&too_small));
    }

    #[test]
    fn the_recent_list_prunes_and_sorts() {
        let directory = std::env::temp_dir().join("libellus-config-test");
        let store = ConfigStore::new(directory.clone());

        let mut entries = Vec::new();
        for index in 0..20u64 {
            entries.push(RecentsEntry {
                path: format!("/tmp/document-{index}.pdf"),
                page_count: index as u32,
                last_opened_ms: index,
                missing: false,
            });
        }

        let normalised = store.normalise(entries);
        assert_eq!(normalised.len(), RECENTS_LIMIT);
        assert_eq!(normalised[0].last_opened_ms, 19);
        assert!(normalised[0].missing, "a path that does not exist is marked missing");
    }
}
