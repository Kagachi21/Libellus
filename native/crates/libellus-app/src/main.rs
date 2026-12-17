#![forbid(unsafe_code)]
//! The desktop binary.
//!
//! `main` does four things and nothing else: install a panic hook, read
//! `settings.json`, build the window options from the stored geometry, and hand the
//! rest to `eframe`. It never constructs a `Renderer` and never names pdfium — the
//! library is bound on the render thread, after the window exists, so a missing
//! library is an application state with a designed panel rather than a startup crash
//! (`native/docs/ADR.md` ADR-14).
//!
//! That property is load-bearing for a build that cannot be run: a fresh clone has
//! no pdfium binary, so a `main` that bound it would mean the only way to see this
//! window is to find a native library first. `libellus-render` is a dependency of
//! this crate and is not called from it.

mod a11y;
mod app;
mod format;
mod input;
mod platform;
mod render;
mod state;
mod theme;
mod ui;

use std::sync::OnceLock;

#[cfg(not(target_arch = "wasm32"))]
use eframe::egui;

#[cfg(not(target_arch = "wasm32"))]
use crate::state::prefs::Settings;

/// The message a caught panic left behind, if any.
///
/// `OnceLock` rather than a mutex: a panic hook runs once per process in practice,
/// and the first message is the one worth showing. A second panic while the panel is
/// up would otherwise overwrite the cause with the consequence.
static PANIC_MESSAGE: OnceLock<String> = OnceLock::new();

/// The panic's message, for the panel `app.rs` draws.
pub fn panic_message() -> Option<&'static str> {
    PANIC_MESSAGE.get().map(String::as_str)
}

// [VERIFY] `eframe::run_native` takes an `AppCreator` whose closure returns
// `Result<Box<dyn App>, _>` in 0.28 and later, and `eframe::Result<()>` is the alias
// for its error type. If the pinned version predates both, the two changes are: the
// closure returns `Box::new(...)` without the `Ok`, and this signature becomes
// `Result<(), eframe::Error>`. Both are in this file.
//
// FR-115: the desktop entry is compiled for every target except `wasm32`; the
// web build's entry is `platform::web::start`, and nothing else in this file
// differs between the two.
#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result<()> {
    install_panic_hook();

    let prefs = Settings::load();
    let options = native_options(&prefs);
    let startup = startup_path();

    eframe::run_native(
        "Libellus",
        options,
        Box::new(move |cc| Ok(Box::new(app::LibellusApp::new(cc, prefs, startup)))),
    )
}

/// The file named on the command line, if one was given.
///
/// `libellus-app.exe some.pdf` opens that document at launch. A flag (an
/// argument starting with `-`) is ignored rather than treated as a path, so an
/// unrecognised option does not turn into a "no file exists at -x" notice.
fn startup_path() -> Option<std::path::PathBuf> {
    std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .find(|arg| !arg.to_string_lossy().starts_with('-'))
}

/// The window, sized from the stored geometry when there is a usable one.
///
/// The default is 1280×800 with a 960×600 minimum. The minimum is not decoration:
/// the shell has a tab strip, a toolbar and a status bar, and below that width the
/// toolbar's controls would overlap rather than overflow (`docs/PRD.md` §6).
#[cfg(not(target_arch = "wasm32"))]
fn native_options(prefs: &Settings) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Libellus")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([960.0, 600.0]);

    if let Some(window) = prefs.window {
        viewport = viewport
            .with_inner_size([window.width, window.height])
            .with_position([window.x, window.y]);
    }

    eframe::NativeOptions {
        viewport,
        ..Default::default()
    }
}

/// Writes a panic to stderr and keeps it for the window to show.
///
/// The alternative — `panic = "abort"`, or a hook that only prints — is the outcome
/// ADR-14 forbids for a different failure: a window that vanishes with no
/// explanation. The message is printed *and* stored, because the two audiences are
/// different: stderr is for a developer with a terminal, and the panel is for
/// everyone else.
///
/// A panic before the window exists has nowhere to be shown, so it reaches stderr
/// only. That is stated rather than solved: showing a native message box would need a
/// second dialog dependency, and this crate has no file-dialog dependency yet.
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = format!("{info}");
        eprintln!("libellus: stopped by a panic: {message}");
        let _ = PANIC_MESSAGE.set(message);
        default_hook(info);
    }));
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::state::prefs::WindowGeometry;

    #[test]
    fn a_stored_geometry_becomes_the_window_size_and_position() {
        let mut prefs = Settings::default();
        prefs.window = Some(WindowGeometry {
            x: 40.0,
            y: 60.0,
            width: 1024.0,
            height: 720.0,
            maximised: false,
        });
        let options = native_options(&prefs);
        assert_eq!(options.viewport.inner_size, Some(egui::vec2(1024.0, 720.0)));
        assert_eq!(options.viewport.position, Some(egui::pos2(40.0, 60.0)));
    }

    #[test]
    fn no_stored_geometry_falls_back_to_the_default_size() {
        let options = native_options(&Settings::default());
        assert_eq!(options.viewport.inner_size, Some(egui::vec2(1280.0, 800.0)));
        assert_eq!(options.viewport.position, None);
        // The minimum is what keeps the toolbar from overlapping.
        assert_eq!(
            options.viewport.min_inner_size,
            Some(egui::vec2(960.0, 600.0))
        );
    }
}
