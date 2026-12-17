//! The command set: the only surface the WebView can reach.
//!
//! Invariant this module protects: **the UI thread never blocks.** Every command
//! that touches the filesystem or parses a document is `async` and hands its work
//! to the blocking pool through `run_blocking`; nothing blocking runs on the async
//! runtime. Commands that only read memory (`cancel_job`) stay inline.
//!
//! Thirteen commands, no more:
//!
//! | Command | Module |
//! |---|---|
//! | `probe_document` | `document` |
//! | `read_file_bytes` | `document` |
//! | `verify_sources` | `document` |
//! | `read_metadata` | `document` |
//! | `apply_plan` | `plan` |
//! | `compress_pdf` | `tools` |
//! | `split_plan_to_dir` | `tools` |
//! | `load_recents` | `system` |
//! | `store_recents` | `system` |
//! | `load_prefs` | `system` |
//! | `store_prefs` | `system` |
//! | `reveal_in_folder` | `system` |
//! | `cancel_job` | `system` |
//!
//! `src/lib/ipc.ts` exposes exactly these names and no others.

pub mod document;
pub mod plan;
pub mod system;
pub mod tools;

use crate::error::AppError;

/// Runs `work` on the blocking pool and returns its result.
///
/// The join handle's output is deliberately discarded and the result travels
/// over a channel instead.
///
/// [VERIFY] `tauri::async_runtime::JoinHandle<T>` resolves to `T` in some tauri 2
/// releases and to `Result<T, JoinError>` in others. Binding the awaited value
/// would hard-code one shape. Discarding it compiles under both, and a panic in
/// the worker shows up as an empty channel, which is mapped to `internal` here
/// rather than being silently treated as success.
pub async fn run_blocking<T, F>(work: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    let (sender, receiver) = std::sync::mpsc::channel::<Result<T, AppError>>();

    let handle = tauri::async_runtime::spawn_blocking(move || {
        // A closed receiver means the command was abandoned; the result is
        // dropped, which is correct because nobody is waiting for it.
        let _ = sender.send(work());
    });

    let _ = handle.await;

    receiver.try_recv().unwrap_or_else(|_| {
        Err(AppError::internal(
            "The background task ended without reporting a result.",
            None,
        ))
    })
}
