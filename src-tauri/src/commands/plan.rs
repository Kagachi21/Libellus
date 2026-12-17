//! `apply_plan`: the single write path.
//!
//! Invariant this module protects: **every save is a full materialisation of the
//! plan, and it is atomic.** Save, save-a-copy, extract, merge and split-of-one
//! all reduce to this command (ADR-9), so there is exactly one place that can get
//! the page tree, rotation normalisation or inherited attributes wrong.
//!
//! The bytes come from the source store, never from the user's path: that is what
//! keeps a second save from applying a rotation twice (ARCHITECTURE §2.2). The
//! destination is written through `atomic`, so a crash cannot truncate it.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::commands::run_blocking;
use crate::error::AppError;
use crate::jobs::{self, Progress};
use crate::pdf::atomic;
use crate::pdf::graft;
use crate::pdf::plan::{Collision, PlanDoc};
use crate::state::AppState;

/// The result of a write. Mirrors `SaveOutcome` in types.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveOutcome {
    pub path: String,
    pub bytes_written: u64,
    pub elapsed_ms: u64,
    /// True when the collision policy kept an existing file and wrote nothing.
    pub skipped: bool,
}

/// Writes the plan to `destPath`.
///
/// `overwriteSource` must be true before the destination may be one of the plan's
/// own sources. The check is here rather than only in the UI because this is the
/// last place before a user's file is replaced.
#[tauri::command(rename_all = "camelCase")]
pub async fn apply_plan(
    app: AppHandle,
    plan: PlanDoc,
    dest_path: String,
    on_collision: Collision,
    overwrite_source: bool,
) -> Result<SaveOutcome, AppError> {
    run_blocking(move || {
        write_plan(&app, &plan, &dest_path, on_collision, overwrite_source)
    })
    .await
}

fn write_plan(
    app: &AppHandle,
    plan: &PlanDoc,
    dest_path: &str,
    on_collision: Collision,
    overwrite_source: bool,
) -> Result<SaveOutcome, AppError> {
    let started = Instant::now();
    plan.validate()?;

    let destination = PathBuf::from(dest_path);
    if !overwrite_source && targets_a_source(plan, &destination) {
        return Err(AppError::invalid_plan(
            "Writing over the opened file needs confirmation first.",
            Some(String::from(dest_path)),
        ));
    }

    let state = app.state::<AppState>();
    let job_id = jobs::new_job_id();
    let cancel_flag = jobs::register(state.job_table(), &job_id);
    let mut progress = Progress::new(app.clone(), &job_id, plan.pages.len() as u32);

    let result = (|| -> Result<SaveOutcome, AppError> {
        let documents = {
            let store = state.sources()?;
            graft::load_sources(plan, &store)?
        };

        progress.report("grafting", 0);
        let mut document = graft::graft_plan(
            plan,
            &documents,
            &|| cancel_flag.load(Ordering::SeqCst),
            |done, _total| progress.report("grafting", done),
        )?;

        if cancel_flag.load(Ordering::SeqCst) {
            return Err(AppError::cancelled());
        }

        let target = atomic::resolve(&destination, on_collision);
        if target.is_skip() {
            return Ok(SaveOutcome {
                path: target.path().display().to_string(),
                bytes_written: 0,
                elapsed_ms: started.elapsed().as_millis() as u64,
                skipped: true,
            });
        }

        progress.report("writing", 0);
        let bytes_written = atomic::write_with_temp(target.path(), |file| {
            document.save_to(&mut *file).map_err(|error| {
                AppError::internal(
                    "The document could not be written.",
                    Some(error.to_string()),
                )
            })
        })?;

        // Re-baseline the source we just wrote, so the next Save does not report
        // our own write as an external change. The cached inode is untouched.
        {
            let mut store = state.sources()?;
            store.note_saved(target.path())?;
        }

        Ok(SaveOutcome {
            path: target.path().display().to_string(),
            bytes_written,
            elapsed_ms: started.elapsed().as_millis() as u64,
            skipped: false,
        })
    })();

    progress.finish(&result);
    jobs::retire(state.job_table(), &job_id);

    result
}

/// True when `destination` is one of the plan's own source paths.
fn targets_a_source(plan: &PlanDoc, destination: &Path) -> bool {
    plan.sources
        .iter()
        .any(|source| same_path(destination, Path::new(&source.path)))
}

/// Path equality that survives a case-insensitive filesystem and a relative path.
///
/// Canonicalisation is tried first because it resolves both; the string fallback
/// exists for a destination that does not exist yet.
pub fn same_path(left: &Path, right: &Path) -> bool {
    if let (Ok(left), Ok(right)) = (
        std::fs::canonicalize(left),
        std::fs::canonicalize(right),
    ) {
        return left == right;
    }
    let left = left.to_string_lossy();
    let right = right.to_string_lossy();
    if cfg!(windows) {
        left.eq_ignore_ascii_case(&right)
    } else {
        left == right
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::plan::{MetadataDraft, PageEntry, SourceRef};

    fn plan_with_source(path: &str) -> PlanDoc {
        PlanDoc {
            sources: vec![SourceRef {
                key: String::from("k1"),
                path: String::from(path),
                page_count: 1,
                encrypted: false,
                editable: true,
                stability: String::from("linked"),
            }],
            pages: vec![PageEntry {
                uid: String::from("u0"),
                source_key: String::from("k1"),
                source_index: 0,
                rotation: 0,
            }],
            metadata: MetadataDraft::default(),
        }
    }

    #[test]
    fn a_destination_matching_a_source_is_detected() {
        let plan = plan_with_source("/tmp/report.pdf");
        assert!(targets_a_source(&plan, Path::new("/tmp/report.pdf")));
        assert!(!targets_a_source(&plan, Path::new("/tmp/other.pdf")));
    }
}
