//! Everything that is not a document: preferences, the recent list, revealing a
//! file in the OS file manager, and cancelling a job.
//!
//! Invariant this module protects: **preferences can never block the app.** A
//! missing, unreadable or corrupt preferences file yields defaults, and a failure
//! to write it is reported without affecting the document the user is working on.
//!
//! `reveal_in_folder` spawns the platform's file manager directly instead of
//! linking `tauri-plugin-shell`. That plugin would hand the WebView a general
//! process-execution capability, which the trust boundary forbids; one hard-coded
//! binary per platform does not.

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::commands::run_blocking;
use crate::config::{Prefs, RecentsEntry};
use crate::error::AppError;
use crate::jobs;
use crate::state::AppState;

/// The recent list, newest first, with `missing` recomputed against the
/// filesystem.
#[tauri::command(rename_all = "camelCase")]
pub async fn load_recents(app: AppHandle) -> Result<Vec<RecentsEntry>, AppError> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let config = state.config()?;
        Ok(config.load_recents())
    })
    .await
}

/// Replaces the recent list. Rust prunes it to twelve and writes it atomically.
#[tauri::command(rename_all = "camelCase")]
pub async fn store_recents(
    app: AppHandle,
    entries: Vec<RecentsEntry>,
) -> Result<(), AppError> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let config = state.config()?;
        config.store_recents(&entries)
    })
    .await
}

/// The persisted preferences, or defaults.
#[tauri::command(rename_all = "camelCase")]
pub async fn load_prefs(app: AppHandle) -> Result<Prefs, AppError> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let config = state.config()?;
        Ok(config.load_prefs())
    })
    .await
}

/// Persists the preferences atomically.
#[tauri::command(rename_all = "camelCase")]
pub async fn store_prefs(app: AppHandle, prefs: Prefs) -> Result<(), AppError> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let config = state.config()?;
        config.store_prefs(&prefs)
    })
    .await
}

/// Shows a file in the OS file manager, selected where the platform allows it.
#[tauri::command(rename_all = "camelCase")]
pub async fn reveal_in_folder(app: AppHandle, path: String) -> Result<(), AppError> {
    run_blocking(move || {
        let _ = &app;
        reveal(Path::new(&path))
    })
    .await
}

fn reveal(path: &Path) -> Result<(), AppError> {
    if !path.exists() {
        return Err(AppError::not_found(
            "That file no longer exists.",
            Some(path.display().to_string()),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        // `/select,<path>` opens the containing folder with the file selected.
        // The path is quoted because it is one argument containing a comma.
        let argument = format!("/select,\"{}\"", path.display());
        std::process::Command::new("explorer")
            .arg(argument)
            .spawn()
            .map_err(|error| {
                AppError::io(
                    "The file manager could not be opened.",
                    Some(format!("{}: {error}", path.display())),
                )
            })?;
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map_err(|error| {
                AppError::io(
                    "The file manager could not be opened.",
                    Some(format!("{}: {error}", path.display())),
                )
            })?;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // Linux file managers have no portable "select this file" flag, so the
        // containing folder is opened instead.
        let folder: PathBuf = path.parent().unwrap_or(path).to_path_buf();
        std::process::Command::new("xdg-open")
            .arg(&folder)
            .spawn()
            .map_err(|error| {
                AppError::io(
                    "The file manager could not be opened.",
                    Some(format!("{}: {error}", folder.display())),
                )
            })?;
    }

    Ok(())
}

/// Asks a running job to stop.
///
/// An unknown id is not an error: the job may have finished between the click and
/// the message arriving, which is a race the user should never see reported.
#[tauri::command(rename_all = "camelCase")]
pub async fn cancel_job(app: AppHandle, job_id: String) -> Result<(), AppError> {
    let state = app.state::<AppState>();
    jobs::cancel(state.job_table(), &job_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revealing_a_missing_file_is_not_found() {
        let error = reveal(Path::new("/nonexistent/libellus/absent.pdf"))
            .expect_err("must refuse");
        assert_eq!(error.code, crate::error::ErrorCode::NotFound);
    }
}
