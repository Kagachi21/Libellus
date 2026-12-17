//! Libellus: a PDF workspace that runs entirely on this machine.
//!
//! Two engines share one document. pdf.js renders in the WebView; lopdf parses
//! and mutates in this process. They never need to agree on document state, only
//! on bytes: the source store pins the bytes the viewer rendered, and every write
//! materialises the whole plan from those bytes through a single atomic path.
//!
//! There is no network capability, no filesystem capability exposed to the
//! WebView, and no external binary. Thirteen commands are the entire surface.

mod commands;
mod config;
mod error;
mod jobs;
mod pdf;
mod source_store;
mod state;

use tauri::Manager;

use crate::config::{ConfigStore, WindowGeometry, geometry_is_sane};
use crate::source_store::SourceStore;
use crate::state::AppState;

/// Builds the app and runs it.
pub fn run() {
    let outcome = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            install_state(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::document::probe_document,
            commands::document::read_file_bytes,
            commands::document::verify_sources,
            commands::document::read_metadata,
            commands::plan::apply_plan,
            commands::tools::compress_pdf,
            commands::tools::split_plan_to_dir,
            commands::system::load_recents,
            commands::system::store_recents,
            commands::system::load_prefs,
            commands::system::store_prefs,
            commands::system::reveal_in_folder,
            commands::system::cancel_job,
        ])
        .run(tauri::generate_context!());

    if let Err(error) = outcome {
        // Nothing can be reported to a UI that failed to start, and a silent exit
        // would look like a crash with no cause.
        eprintln!("Libellus could not start: {error}");
        std::process::exit(1);
    }
}

/// Creates the directories, sweeps last run's debris, manages the state and shows
/// the window at its restored geometry.
///
/// Every step is non-fatal: a cache directory that cannot be created costs the
/// hard-link guarantee, not the launch.
fn install_state(app: &mut tauri::App) {
    let handle = app.handle().clone();

    let cache_root = handle
        .path()
        .app_cache_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("libellus-cache"));
    let config_root = handle
        .path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("libellus-config"));

    let source_dir = cache_root.join("sources");
    let _ = std::fs::create_dir_all(&source_dir);
    let _ = std::fs::create_dir_all(&config_root);

    // Order matters: orphan sources first, then any half-written temp files, so a
    // crash during a save does not leave a stray `*.libellus-tmp` beside a user's
    // document the next time that folder is written to.
    SourceStore::sweep_orphans(&source_dir);
    pdf::atomic::sweep_stale(&source_dir);
    pdf::atomic::sweep_stale(&cache_root);

    let config_store = ConfigStore::new(config_root);
    let prefs = config_store.load_prefs();

    app.manage(AppState::new(SourceStore::new(source_dir), config_store));

    restore_window(&handle, prefs.window);
}

/// Applies the persisted geometry before the window is shown, so it never flashes
/// at the default size first.
///
/// [VERIFY] `tauri::LogicalSize` / `tauri::LogicalPosition` are re-exported at the
/// crate root in the pinned tauri 2 release. If they are not, the import moves to
/// `tauri::dpi::{LogicalSize, LogicalPosition}` and nothing else changes.
fn restore_window(handle: &tauri::AppHandle, geometry: Option<WindowGeometry>) {
    let window = match handle.get_webview_window("main") {
        Some(window) => window,
        None => return,
    };

    if let Some(geometry) = geometry {
        if geometry_is_sane(&geometry) {
            let _ = window.set_size(tauri::LogicalSize::new(geometry.width, geometry.height));
            let _ = window.set_position(tauri::LogicalPosition::new(geometry.x, geometry.y));
        }
    }

    let _ = window.show();
}
