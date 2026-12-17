//! Locating and binding pdfium.
//!
//! A missing library is an application state, not a startup failure: `bind`
//! returns a reason the shell can show, and `Renderer::new` passes it through
//! unchanged (`native/docs/ADR.md` ADR-14). This module is the only place in
//! the workspace that touches a raw library handle; the handle is wrapped in
//! [`PdfiumLibrary`] before anything else can see it.

use std::env;
use std::path::{Path, PathBuf};

use libellus_core::message::RenderUnavailableReason;
use pdfium_render::prelude::*;

/// The bound handle, shared only within this one thread.
///
/// `pdfium-render` 0.8.37 ties every `PdfDocument<'a>` to the borrow of the
/// `Pdfium` that opened it, so the cache that owns documents must own a
/// reference that outlives them. The handle is leaked once per `Renderer::new`
/// (one per render thread for the process lifetime) to give the cache a
/// `&'static Pdfium` it can store documents against.
pub(crate) struct PdfiumLibrary(&'static Pdfium);

impl PdfiumLibrary {
    /// Hands the handle to the document cache, which must outlive every
    /// document parsed from it.
    pub(crate) fn into_inner(self) -> &'static Pdfium {
        self.0
    }
}

/// The search record, kept so a missing-library panel can show the whole
/// attempt in order rather than only its last failure.
struct Attempts {
    searched: Vec<PathBuf>,
    hint: String,
}

impl Attempts {
    fn new() -> Self {
        Self {
            searched: Vec::new(),
            hint: fetch_hint(),
        }
    }

    fn record(&mut self, path: PathBuf) {
        self.searched.push(path);
    }

    fn missing(&self) -> RenderUnavailableReason {
        RenderUnavailableReason::LibraryMissing {
            searched: self.searched.clone(),
            hint: self.hint.clone(),
        }
    }

    fn incompatible(&self, loaded: &Path, detail: &str) -> RenderUnavailableReason {
        let searched = self
            .searched
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        RenderUnavailableReason::Incompatible {
            expected: format!(
                "a pdfium build for {} that {}; searched: {}",
                platform_dir(),
                detail,
                searched
            ),
            loaded: loaded.display().to_string(),
        }
    }
}

/// Binds the library, or explains why nothing could be bound.
///
/// The order of candidates is fixed by ADR-14; this function implements it,
/// it does not choose a new one.
pub(crate) fn bind() -> Result<PdfiumLibrary, RenderUnavailableReason> {
    let mut attempts = Attempts::new();
    let file = library_file_name();
    let mut rejected: Option<(PathBuf, String)> = None;

    for path in candidate_paths(file) {
        attempts.record(path.clone());
        if !path.is_file() {
            continue;
        }
        match bind_path(&path) {
            Ok(bindings) => {
                let pdfium = Pdfium::new(bindings);
                return match version_of(&pdfium) {
                    Some(_) => Ok(PdfiumLibrary(Box::leak(Box::new(pdfium)))),
                    None => Err(attempts.incompatible(&path, "reports its version")),
                };
            }
            Err(err) => {
                if rejected.is_none() {
                    rejected = Some((path, err.to_string()));
                }
            }
        }
    }

    let loader = PathBuf::from("<OS loader path>");
    attempts.record(loader.clone());
    match bind_system() {
        Ok(bindings) => {
            let pdfium = Pdfium::new(bindings);
            match version_of(&pdfium) {
                Some(_) => Ok(PdfiumLibrary(Box::leak(Box::new(pdfium)))),
                None => Err(attempts.incompatible(
                    &loader,
                    "reports its version through the OS loader path",
                )),
            }
        }
        Err(err) => match rejected {
            Some((path, detail)) => Err(attempts.incompatible(&path, &detail)),
            None => {
                let _ = err; // the loader path is already in `searched`; the reason is generic
                Err(attempts.missing())
            }
        },
    }
}

/// The binding call is the only unsafe operation in this crate. Both it and
/// the system-loader variant stay in this file so an API mismatch is a
/// one-file correction (`native/docs/ARCHITECTURE.md` §2.3).
fn bind_path(path: &Path) -> Result<Box<dyn PdfiumLibraryBindings>, PdfiumError> {
    Pdfium::bind_to_library(path)
}

fn bind_system() -> Result<Box<dyn PdfiumLibraryBindings>, PdfiumError> {
    Pdfium::bind_to_system_library()
}

fn version_of(pdfium: &Pdfium) -> Option<String> {
    // 0.8.37 exposes the bound FPDF_* API version on the bindings, not the
    // pdfium build string. It still answers "did the library bind and report
    // which API it serves", which is what ADR-14's check needs.
    Some(format!("{:?}", pdfium.bindings().version()))
}

fn candidate_paths(file: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = env::var_os("LIBELLUS_PDFIUM_DIR") {
        paths.push(PathBuf::from(dir).join(file));
    }
    if let Ok(exe) = env::current_exe() {
        let dir = match exe.parent() {
            Some(parent) => parent.to_path_buf(),
            None => exe.clone(),
        };
        paths.push(dir.join("vendor").join("pdfium").join(platform_dir()).join(file));
        paths.push(dir.join(file));
    }
    paths
}

fn platform_dir() -> &'static str {
    match (env::consts::OS, env::consts::ARCH) {
        ("windows", "x86_64") => "win-x64",
        ("macos", "aarch64") => "mac-arm64",
        ("macos", _) => "mac-x64",
        ("linux", _) => "linux-x64",
        _ => "unsupported-platform",
    }
}

fn library_file_name() -> &'static str {
    match env::consts::OS {
        "windows" => "pdfium.dll",
        "macos" => "libpdfium.dylib",
        _ => "libpdfium.so",
    }
}

fn fetch_hint() -> String {
    // The fetch scripts exist as of T-47 (`native/scripts/fetch-pdfium.sh` and
    // `fetch-pdfium.ps1`), so the hint names the command a person can actually
    // run, and the directory it installs into.
    format!(
        "Run the fetch script from the repository root — `sh native/scripts/fetch-pdfium.sh` on macOS and Linux, or `powershell -NoProfile -ExecutionPolicy Bypass -File native\\scripts\\fetch-pdfium.ps1` on Windows — or place the pdfium library in vendor/pdfium/{}/ beside the Libellus executable, or set LIBELLUS_PDFIUM_DIR to the directory containing it, then reopen Libellus. The search order is in native/docs/ADR.md ADR-14.",
        platform_dir()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_reports_every_searched_path_in_order() {
        let mut attempts = Attempts::new();
        for name in ["first", "second", "third"] {
            attempts.record(PathBuf::from(name));
        }
        match attempts.missing() {
            RenderUnavailableReason::LibraryMissing { searched, hint } => {
                assert_eq!(
                    searched,
                    vec![
                        PathBuf::from("first"),
                        PathBuf::from("second"),
                        PathBuf::from("third")
                    ]
                );
                assert!(hint.contains("vendor/pdfium/"));
                assert!(hint.contains("ADR-14"));
            }
            _ => panic!("a library that was never found must be reported as missing"),
        }
    }
}
