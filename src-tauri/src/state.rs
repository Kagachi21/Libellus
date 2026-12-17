//! Managed application state.
//!
//! Invariant this module protects: **no global mutable state, and no lock held
//! across an `await`, a file write or a parse.** Everything is reached through
//! `tauri::State<AppState>`, each sub-store has its own `Mutex`, and guards are
//! taken for the shortest window that works — long enough to read the bytes a
//! command needs, never long enough to cover the work done on them.
//!
//! The accessors exist so the poison case is handled in one place per store
//! instead of at every call site. The job registry is handed out by reference
//! because its own functions take the lock internally.

use std::sync::Mutex;

use crate::config::ConfigStore;
use crate::error::AppError;
use crate::jobs::JobTable;
use crate::source_store::SourceStore;

/// The whole of the Rust process's mutable state.
pub struct AppState {
    sources: Mutex<SourceStore>,
    config: Mutex<ConfigStore>,
    jobs: JobTable,
}

impl AppState {
    pub fn new(sources: SourceStore, config: ConfigStore) -> Self {
        AppState {
            sources: Mutex::new(sources),
            config: Mutex::new(config),
            jobs: Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// The source store. Hold the guard only while reading bytes.
    pub fn sources(&self) -> Result<std::sync::MutexGuard<'_, SourceStore>, AppError> {
        self.sources
            .lock()
            .map_err(|_| AppError::internal("The source cache is in an inconsistent state.", None))
    }

    /// The preferences and recent list.
    pub fn config(&self) -> Result<std::sync::MutexGuard<'_, ConfigStore>, AppError> {
        self.config
            .lock()
            .map_err(|_| AppError::internal("The settings store is in an inconsistent state.", None))
    }

    /// The job registry, for `jobs::register` / `cancel` / `retire`.
    pub fn job_table(&self) -> &JobTable {
        &self.jobs
    }
}
