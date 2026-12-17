//! The full-window panel for a renderer that cannot start.
//!
//! This screen exists because of one decision, `native/docs/ADR.md` ADR-14: the
//! pdfium binary is never in the repository, so a fresh clone has no renderer, and
//! the app must still open. A blank window or a silent exit leaves the user with no
//! way to learn that placing a library in one directory fixes it, which is why this
//! panel names the cause, every path that was searched, and the one directory the
//! library belongs in.
//!
//! **It names the fetch script.** ADR-14's scripts are owned by T-47 and exist
//! as of that task: `native/scripts/fetch-pdfium.sh` on macOS and Linux and
//! `native/scripts/fetch-pdfium.ps1` on Windows. The panel shows the one
//! command for this machine, because the earlier build's error text told users
//! to "run the fetch script named in the startup panel", which named nothing.
//! Until the scripts landed the panel named only paths a person could create;
//! now it names a command that installs into the canonical directory.
//! `RenderUnavailableReason::LibraryMissing`'s `hint` field is not printed here:
//! `libellus-core/src/error.rs` fills the equivalent sentence for
//! `ErrorCode::PdfiumMissing` with the same advice, and this panel's own copy
//! is the authoritative one.
//!
//! The panel is reachable with no document open, and it is the *only* screen while
//! it is up — `AppState::screen` checks the renderer before it checks for tabs.

use std::path::PathBuf;

use eframe::egui;
use libellus_core::message::RenderUnavailableReason;

use crate::theme;

/// The one-line cause, as a heading.
pub fn cause_heading(reason: &RenderUnavailableReason) -> &'static str {
    match reason {
        RenderUnavailableReason::LibraryMissing { .. } => "The PDF renderer was not found.",
        RenderUnavailableReason::Incompatible { .. } => {
            "The PDF renderer is not the one this build expects."
        }
        RenderUnavailableReason::Other(_) => "The PDF renderer could not start.",
    }
}

/// Every path that was searched, in the order it was tried.
///
/// Empty for the two reasons that did not search: an incompatible library was
/// found, and a generic failure has its own sentence. The panel prints the list in
/// this order rather than sorted, because ADR-14's order is the diagnostic — the
/// first entry is the one an override would replace.
pub fn searched(reason: &RenderUnavailableReason) -> Vec<String> {
    match reason {
        RenderUnavailableReason::LibraryMissing { searched, .. } => searched
            .iter()
            .map(|path: &PathBuf| path.to_string_lossy().to_string())
            .collect(),
        _ => Vec::new(),
    }
}

/// The canonical vendor directory for a target, as ADR-14 names it.
///
/// `vendor/pdfium/<platform>/` uses the platform tags the pinned pdfium release
/// uses, so the directory a person creates here is the one the fetch scripts will
/// fill. An unlisted pair falls back to `<os>-<arch>`, which is a directory that
/// will not match a release asset — but it is a directory a person can create, and
/// the alternative is an empty string in the one sentence that has to be actionable.
pub fn platform_dir(os: &str, arch: &str) -> String {
    match (os, arch) {
        ("windows", "x86_64") => "win-x64".to_string(),
        ("windows", "aarch64") => "win-arm64".to_string(),
        ("linux", "x86_64") => "linux-x64".to_string(),
        ("linux", "aarch64") => "linux-arm64".to_string(),
        ("macos", "x86_64") => "mac-x64".to_string(),
        ("macos", "aarch64") => "mac-arm64".to_string(),
        _ => format!("{os}-{arch}"),
    }
}

/// The directory for the machine this binary was built for.
pub fn host_platform_dir() -> String {
    platform_dir(std::env::consts::OS, std::env::consts::ARCH)
}

/// The copyable fetch command for a host OS.
///
/// Both scripts live in `native/scripts/` and install the pinned pdfium build
/// into `vendor/pdfium/<platform>/` beside the executable — the same directory
/// this panel names — so the command and the directory cannot disagree.
pub fn fetch_command(os: &str) -> &'static str {
    match os {
        "windows" => {
            "powershell -NoProfile -ExecutionPolicy Bypass -File native\\scripts\\fetch-pdfium.ps1"
        }
        _ => "sh native/scripts/fetch-pdfium.sh",
    }
}

/// The fetch command for the machine this binary runs on.
pub fn host_fetch_command() -> &'static str {
    fetch_command(std::env::consts::OS)
}

pub fn show(ctx: &egui::Context, reason: &RenderUnavailableReason) {
    egui::CentralPanel::default().show(ctx, |ui| {
        ui.add_space(theme::SPACE_7);
        ui.vertical_centered(|ui| {
            ui.set_max_width(640.0);

            ui.heading(egui::RichText::new(cause_heading(reason)).size(theme::TYPE_HEADING));
            ui.add_space(theme::SPACE_3);

            match reason {
                RenderUnavailableReason::LibraryMissing { .. } => {
                    ui.label(
                        "Libellus looked for the pdfium library on four paths and found it on none \
                         of them, so it cannot draw a page. The window opens; the document cannot.",
                    );
                }
                RenderUnavailableReason::Incompatible { expected, loaded } => {
                    ui.label(format!(
                        "A library was found at {loaded}, but this build needs {expected}."
                    ));
                }
                RenderUnavailableReason::Other(message) => {
                    ui.label(message.as_str());
                }
            }

            let paths = searched(reason);
            if !paths.is_empty() {
                ui.add_space(theme::SPACE_4);
                ui.label(egui::RichText::new("Searched, in this order:").strong());
                for (index, path) in paths.iter().enumerate() {
                    ui.label(format!("{}. {path}", index + 1));
                }
            }

            ui.add_space(theme::SPACE_4);
            ui.label(egui::RichText::new("Where the library goes").strong());
            ui.label(format!(
                "Place the pdfium library in vendor/pdfium/{}/ beside the executable.",
                host_platform_dir()
            ));

            ui.add_space(theme::SPACE_4);
            // The citation, because the next person to read this panel is deciding
            // whether the vendor directory is a mistake.
            ui.label(
                egui::RichText::new(
                    "This is ADR-14 in native/docs/ADR.md: the library is never committed to the \
                     repository, and a missing one is an application state rather than a startup \
                     failure.",
                )
                .size(theme::TYPE_SMALL),
            );

            ui.add_space(theme::SPACE_4);
            ui.label(egui::RichText::new("Or fetch the pinned build").strong());
            ui.label("Run this from the repository root:");
            ui.label(egui::RichText::new(host_fetch_command()).monospace());
            ui.label(
                egui::RichText::new(
                    "The script installs the pinned pdfium release into vendor/pdfium/<platform>/ \
                     beside the executable. A failed download installs nothing.",
                )
                .size(theme::TYPE_SMALL),
            );

            ui.add_space(theme::SPACE_5);
            if ui.button("Quit Libellus").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_platform_directory_is_the_tag_the_release_uses() {
        assert_eq!(platform_dir("windows", "x86_64"), "win-x64");
        assert_eq!(platform_dir("linux", "x86_64"), "linux-x64");
        assert_eq!(platform_dir("macos", "aarch64"), "mac-arm64");
        // An unlisted pair is still a directory rather than an empty string.
        assert_eq!(platform_dir("freebsd", "riscv64"), "freebsd-riscv64");
    }

    #[test]
    fn the_searched_paths_keep_the_order_they_were_tried_in() {
        let reason = RenderUnavailableReason::LibraryMissing {
            searched: vec![
                PathBuf::from("/opt/lib/libpdfium.so"),
                PathBuf::from("vendor/pdfium/linux-x64/libpdfium.so"),
                PathBuf::from("/usr/lib/libpdfium.so"),
                PathBuf::from("./libpdfium.so"),
            ],
            hint: String::new(),
        };
        let paths = searched(&reason);
        assert_eq!(paths.len(), 4);
        assert_eq!(paths[0], "/opt/lib/libpdfium.so");
        assert_eq!(paths[3], "./libpdfium.so");
    }

    #[test]
    fn a_found_but_incompatible_library_has_nothing_to_list() {
        let reason = RenderUnavailableReason::Incompatible {
            expected: "pdfium 6.x, x86_64".to_string(),
            loaded: "pdfium 4.x, aarch64".to_string(),
        };
        assert!(searched(&reason).is_empty());
        assert!(!cause_heading(&reason).is_empty());
    }

    #[test]
    fn the_fetch_command_names_the_script_for_the_host_os() {
        assert!(fetch_command("windows").contains("fetch-pdfium.ps1"));
        assert!(fetch_command("macos").contains("fetch-pdfium.sh"));
        assert!(fetch_command("linux").contains("fetch-pdfium.sh"));
        assert!(!fetch_command("linux").contains("fetch-pdfium.ps1"));
    }

    #[test]
    fn every_reason_gets_a_heading_that_names_the_cause() {
        for reason in [
            RenderUnavailableReason::LibraryMissing {
                searched: Vec::new(),
                hint: String::new(),
            },
            RenderUnavailableReason::Incompatible {
                expected: String::new(),
                loaded: String::new(),
            },
            RenderUnavailableReason::Other("The library stopped responding.".to_string()),
        ] {
            let heading = cause_heading(&reason);
            assert!(!heading.is_empty());
            assert!(heading.starts_with("The PDF renderer"), "{heading}");
        }
    }
}
