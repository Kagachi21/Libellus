//! Job registry, progress emission and cancellation.
//!
//! Invariant this module protects: **`job:done` always arrives.** A job that
//! succeeds, fails or is cancelled emits exactly one terminal event, so the
//! status bar can never be left showing a progress line that will never finish.
//! Progress is throttled to at most eight events per second per job (PRD R-43
//! and ARCHITECTURE §8), which is what keeps a 500-page graft from spending its
//! time serialising progress payloads.
//!
//! The cancel flag is an `AtomicBool` owned by this registry and read by the work
//! loop between pages and between files. Nothing polls the frontend.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::error::AppError;

/// Event names. Must match `EVENTS` in `src/lib/types.ts`.
pub const EVENT_PROGRESS: &str = "job:progress";
pub const EVENT_DONE: &str = "job:done";

/// Minimum gap between two progress events for one job: 125 ms, so eight per
/// second rather than ten.
const THROTTLE_MS: u128 = 125;

/// `jobId -> cancel flag`. Managed in `AppState`.
pub type JobTable = Mutex<HashMap<String, Arc<AtomicBool>>>;

static JOB_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A job id that is unique within a process and sortable by creation.
pub fn new_job_id() -> String {
    let sequence = JOB_COUNTER.fetch_add(1, Ordering::Relaxed);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0);
    format!("job-{millis}-{sequence}")
}

/// Registers a job and returns its cancel flag.
pub fn register(table: &JobTable, job_id: &str) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    match table.lock() {
        Ok(mut jobs) => {
            jobs.insert(String::from(job_id), Arc::clone(&flag));
        }
        Err(_) => {
            // A poisoned registry must not stop the work: the flag is simply not
            // cancellable, and the job still reports its own completion.
        }
    }
    flag
}

/// Requests cancellation. Unknown ids are ignored rather than reported, because
/// a job that already finished is not an error.
pub fn cancel(table: &JobTable, job_id: &str) -> bool {
    let flag = match table.lock() {
        Ok(jobs) => jobs.get(job_id).map(Arc::clone),
        Err(_) => None,
    };
    match flag {
        Some(flag) => {
            flag.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
}

/// Removes a job from the registry once it has finished.
pub fn retire(table: &JobTable, job_id: &str) {
    if let Ok(mut jobs) = table.lock() {
        jobs.remove(job_id);
    }
}

/// `job:progress` payload. Mirrors `JobProgress` in types.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub job_id: String,
    pub phase: String,
    pub done: u32,
    pub total: u32,
}

/// `job:done` payload. Mirrors `JobDone` in types.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobDone {
    pub job_id: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Emits throttled progress for one job and its terminal event.
pub struct Progress {
    app: AppHandle,
    job_id: String,
    total: u32,
    last_emit: Option<Instant>,
    finished: bool,
}

impl Progress {
    pub fn new(app: AppHandle, job_id: &str, total: u32) -> Self {
        Progress {
            app,
            job_id: String::from(job_id),
            total,
            last_emit: None,
            finished: false,
        }
    }

    pub fn job_id(&self) -> &str {
        &self.job_id
    }

    /// Reports `done` of `total`. The final step is always emitted; intermediate
    /// steps are throttled.
    pub fn report(&mut self, phase: &str, done: u32) {
        let is_final = done >= self.total;
        if !is_final {
            if let Some(last) = self.last_emit {
                if last.elapsed().as_millis() < THROTTLE_MS {
                    return;
                }
            }
        }
        self.last_emit = Some(Instant::now());
        let payload = JobProgress {
            job_id: self.job_id.clone(),
            phase: String::from(phase),
            done,
            total: self.total,
        };
        let _ = self.app.emit(EVENT_PROGRESS, payload);
    }

    /// Emits the terminal event exactly once, whatever the outcome.
    pub fn finish(&mut self, outcome: &Result<(), AppError>) {
        if self.finished {
            return;
        }
        self.finished = true;

        let payload = match outcome {
            Ok(()) => JobDone {
                job_id: self.job_id.clone(),
                ok: true,
                code: None,
                message: None,
            },
            Err(error) => JobDone {
                job_id: self.job_id.clone(),
                ok: false,
                code: Some(String::from(error.code.as_str())),
                message: Some(error.message.clone()),
            },
        };
        let _ = self.app.emit(EVENT_DONE, payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_ids_are_unique() {
        let first = new_job_id();
        let second = new_job_id();
        assert_ne!(first, second);
        assert!(first.starts_with("job-"));
    }

    #[test]
    fn cancelling_an_unknown_job_is_not_an_error() {
        let table: JobTable = Mutex::new(HashMap::new());
        assert!(!cancel(&table, "job-does-not-exist"));
    }

    #[test]
    fn a_registered_job_can_be_cancelled_and_retired() {
        let table: JobTable = Mutex::new(HashMap::new());
        let id = new_job_id();
        let flag = register(&table, &id);
        assert!(!flag.load(Ordering::SeqCst));
        assert!(cancel(&table, &id));
        assert!(flag.load(Ordering::SeqCst));
        retire(&table, &id);
        assert!(!cancel(&table, &id));
    }
}
