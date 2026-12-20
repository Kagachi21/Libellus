//! The modal shell: one title, one line of scope, a body and a footer.
//!
//! Every overlay in the product goes through this function, which is what makes
//! "Escape closes the top layer and focus goes back to the control that opened it"
//! one rule instead of one rule per dialog (`native/docs/ARCHITECTURE.md` §2.4,
//! `docs/PRD.md` §6.4).
//!
//! Escape is not read here. It is read once per frame in `app.rs` and resolved by
//! `AppState::escape`, which knows the layer order — palette, modal, selection,
//! mode. A dialog that also read the key would close itself *and* let the state
//! close something else, so one press would dismiss two layers.
//!
//! **The focus trap is not enforced.** Tab can still leave the window and reach the
//! shell behind it. `docs/PRD.md` §6.4 asks for a trap and this build does not have
//! one; `native/docs/ACCESSIBILITY.md` records it rather than claiming otherwise.

use eframe::egui;

use crate::state::ui::Modal;
use crate::state::AppState;
use crate::theme;

pub mod annotate;
pub mod assistant;
pub mod attachments;
pub mod batch;
pub mod capture;
pub mod connections;
pub mod compare;
pub mod convert;
pub mod crop;
pub mod document_tools;
pub mod image_edit;
pub mod import;
pub mod insert_pages;
pub mod new_doc;
pub mod notifications;
pub mod ocr;
pub mod office;
pub mod open;
pub mod password;
pub mod overlay;
pub mod preflight;
pub mod protect;
pub mod print;
pub mod save;
pub mod scan;
pub mod settings;
pub mod shortcuts;
pub mod text_edit;
pub mod tools;
pub mod ua;

pub fn show(ctx: &egui::Context, state: &mut AppState) {
    let Some(modal) = state.ui.modal else {
        return;
    };

    let (title, scope) = match modal {
        Modal::Open => (
            "Open a PDF",
            "The file stays on this machine. No network access.",
        ),
        Modal::Save if state.ui.save_copy => (
            "Save a copy",
            "One write, one collision choice, and no change to the original file.",
        ),
        Modal::Save => (
            "Save document",
            "One write through the same path every save uses.",
        ),
        Modal::Crop => (
            "Crop pages",
            "Stage a CropBox change. It is written when you save, not when you close this dialog.",
        ),
        Modal::InsertPages => (
            "Insert pages",
            "Append pages from another PDF to the plan. Nothing is written until you Save.",
        ),
        Modal::Protect => (
            "Protect document",
            "Encrypt a copy with a password and permissions. The original file is not changed.",
        ),
        Modal::NewDoc => (
            "New document",
            "Create a blank PDF from a standard page size and a page count.",
        ),
        Modal::Password => (
            "Password required",
            "This file is encrypted. The password is used to decrypt it in memory and is never stored.",
        ),
        Modal::Annotate => (
            "Add markup",
            "Stage a mark in the plan. Save writes it with the rest of the document.",
        ),
        Modal::Overlay => (
            "Watermark and stamps",
            "Stage a baked mark for the next Save. The dialog never writes the PDF.",
        ),
        Modal::EditText => (
            "Edit text",
            "Pick a paragraph block and replace its text, font, size, colour or alignment. Staged for the next Save.",
        ),
        Modal::ImageEdit => (
            "Edit image",
            "Pick an image on the page and replace, crop, rotate, resize or fade it. Staged for the next Save.",
        ),
        Modal::Attachments => (
            "Attachments",
            "Files embedded in this PDF: list them, extract one, or attach another for the next Save.",
        ),
        Modal::Tools => (
            "Tools",
            "Merge, split, compress, metadata and sanitise. Each button queues one or more new files.",
        ),
        Modal::Import => (
            "Import image",
            "A saved PNG or a clipboard image becomes one PDF page through the same pixel entry point as scanner pages.",
        ),
        Modal::Office => (
            "Office to PDF",
            "DOCX, XLSX and PPTX through a converter binary you name. No converter is bundled and nothing is downloaded.",
        ),
        Modal::Notifications => (
            "Notifications",
            "Job results, refusals and messages from this session. Newest first; kept in memory only.",
        ),
        Modal::Scan => (
            "Scan a page",
            "The scanner API belongs to the operating system. One page becomes a PNG and then one PDF page.",
        ),
        Modal::Export => (
            "Export",
            "Text, raster and Office files are encoded on the render worker and written by one job.",
        ),
        Modal::Batch => (
            "Batch convert and compress",
            "One operation across a list of files. Each input gets its own result row; a failed file does not stop the rest.",
        ),
        Modal::Ocr => (
            "Make searchable (OCR)",
            "Recognise scanned pages with a local language pack and write an invisible text layer into a copy. Nothing is downloaded.",
        ),
        Modal::Ua => (
            "Make accessible (PDF/UA)",
            "Write a tagged copy with a structure tree, alt text and the document language. Reading order follows the order the producer drew the page.",
        ),
        Modal::Print => (
            "Print",
            "Impose pages onto sheets and write a print-ready PDF. The operating system's print dialog is the handoff.",
        ),
        Modal::Preflight => (
            "Preflight for offset",
            "Read-only checks over the page tree. Nothing is changed and no image is rasterised.",
        ),
        Modal::Compare => (
            "Compare documents",
            "Two files are read on the render worker. Neither file is changed.",
        ),
        Modal::DocumentTools => (
            "Document tools",
            "Layers, bookmarks, links, fields, redaction and signatures are staged. Save writes them through the one write path.",
        ),
        Modal::Assistant => (
            "Document assistant",
            "Summaries, questions and translation use extracted text and a pack you imported. No document is uploaded.",
        ),
        Modal::Connections => (
            "Cloud and services",
            "Configure a provider, sign in with PKCE, browse and transfer files, then see which service-backed clients still need a service. Nothing is sent until you approve it.",
        ),
        Modal::Shortcuts => (
            "Keyboard shortcuts",
            "Every command, and the key that runs it.",
        ),
        Modal::Settings => ("Settings", "Theme, motion and where files go."),
        Modal::Capture => (
            "Capture screen",
            "Add a captured image as a new page or document.",
        ),
    };

    let mut close = false;
    let mut open_shortcuts = false;

    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_min_width(460.0);
            ui.label(egui::RichText::new(scope).size(theme::TYPE_SMALL));
            ui.separator();

            match modal {
                Modal::Open => open::show(ui, state),
                Modal::Save => save::show(ui, state),
                Modal::Crop => crop::show(ui, state),
                Modal::InsertPages => insert_pages::show(ui, state),
                Modal::Protect => protect::show(ui, state),
                Modal::NewDoc => new_doc::show(ui, state),
                Modal::Password => password::show(ui, state),
                Modal::Annotate => annotate::show(ui, state),
                Modal::Overlay => overlay::show(ui, state),
                Modal::EditText => text_edit::show(ui, state),
                Modal::ImageEdit => image_edit::show(ui, state),
                Modal::Attachments => attachments::show(ui, state),
                Modal::Tools => tools::show(ui, state),
                Modal::Import => import::show(ui, state),
                Modal::Office => office::show(ui, state),
                Modal::Notifications => notifications::show(ui, state),
                Modal::Scan => scan::show(ui, state),
                Modal::Export => convert::show(ui, state),
                Modal::Batch => batch::show(ui, state),
                Modal::Ocr => ocr::show(ui, state),
                Modal::Ua => ua::show(ui, state),
                Modal::Print => print::show(ui, state),
                Modal::Preflight => preflight::show(ui, state),
                Modal::Compare => compare::show(ui, state),
                Modal::DocumentTools => document_tools::show(ui, state),
                Modal::Assistant => assistant::show(ui, state),
                Modal::Connections => connections::show(ui, state),
                Modal::Shortcuts => shortcuts::show(ui),
                Modal::Settings => settings::show(ui, &mut state.prefs, &mut open_shortcuts),
                Modal::Capture => capture::show(ui, state),
            }

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Close").clicked() {
                    close = true;
                }
                if modal == Modal::Settings && ui.button("Keyboard shortcuts").clicked() {
                    open_shortcuts = true;
                }
            });
        });

    if open_shortcuts {
        let return_focus = state.ui.return_focus;
        state.ui.open_modal(Modal::Shortcuts, return_focus);
    }

    if close {
        if let Some(focus) = state.ui.close_modal() {
            ctx.memory_mut(|memory| memory.request_focus(focus));
        }
    }
}
