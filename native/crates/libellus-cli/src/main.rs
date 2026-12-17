#![forbid(unsafe_code)]
//! The headless command surface.
//!
//! The invariant this crate protects: **a process status is decided in exactly
//! one place.** No command module calls `std::process::exit`, and none writes to
//! `stderr` on its own. A command returns `Result<(), Failure>`; `main` is the
//! only code that turns a failure into an exit status, and
//! [`output::exit_code_for`] is the only code that maps an `ErrorCode` to a
//! number. `ADR-12` makes those numbers a contract, and a contract with two
//! implementations is a contract that will disagree with itself — the second copy
//! is always the one that goes stale when a variant is added.
//!
//! The second invariant is the reason the crate exists (`ADR-12`): **every
//! structural claim the product makes about a PDF is checkable here, with no
//! window.** `probe` reads a header and a page tree, `pages` prints the plan,
//! `merge`/`split`/`rotate`/`crop`/`background`/`annot`/`watermark`/`pagenum`/`layers`/`sign`/`print` write through the one write path, `convert` writes
//! a PPTX raster package, a DOCX text-flow package or an XLSX proposal from
//! detected tables, `layout` prints the FR-92 paragraph model, `edit` writes one
//! reflowed block through the same write path — with `--font-file` and `--font`
//! it subsets and embeds that face under a `/ToUnicode` map — `redact --apply` removes text and
//! paints the region, `redact --image-pixels --apply` re-encodes image samples,
//! `redact --find` proposes candidates from extracted text, `redact --confirm`
//! sends the chosen candidates back through that same text path,
//! `redact --verify` re-extracts a saved file, `image` edits a placed image
//! (replace, crop, rotate, resize, opacity) at its draw operator, `handoff`
//! exports a region to PNG with a sidecar and places an edited file back at
//! that rectangle, `form` creates, fills and calculates fields with a
//! generated appearance and detects candidates from labels, `preflight` reads
//! page boxes and colour-space dictionaries without writing, `import` runs a
//! converter binary the user named (an argument vector, no shell) and writes
//! the PDF it produces through the atomic write path, `scan` lists scanners
//! and scans one page into the images-to-PDF entry point through the
//! platform's own API (unavailable with a reason where that API is not
//! wired), and `inspect`
//! reports what ended up in the file: `/Rotate`, `/CropBox`, the `/Annots`
//! subtype list, whether each annotation carries `/AP`, and a content-stream
//! operator histogram. Nothing in this dependency graph opens a window, and no
//! command binds a native library unless it needs pixels or extracted glyphs:
//! `probe --render` is the one opt-in that binds pdfium, and it reports the
//! failure as status 78 instead of dying. Both `convert` formats, `layout`,
//! `edit`, text `redact`, `redact --find` and `spell --file` bind the renderer
//! because a slide is pixels and the others need extracted text with glyph boxes. Image redaction
//! reads placements from the object graph and binds no renderer, and so does
//! `image`; `handoff --place` reads the object graph too, while `handoff`
//! export binds the renderer for pixels, and `form --detect` binds it for
//! extracted text while `form --add/--fill/--calc` touch only the object graph.
//! Plain `probe`, `pages`, `merge`,
//! `split`, `rotate`, `crop`, `watermark`, `pagenum`, `background`, `layers`,
//! `sign`, `print`, `inspect`, `annotations`, `annot`, `preflight` and `spell --text` never
//! touch the renderer, so the rest of the surface runs on a machine with no
//! display and no pdfium. `import` touches neither the renderer nor a PDF
//! writer of its own: it starts the converter the user named and hands the
//! output to `pdf::atomic`. That is what makes it the
//! acceptance instrument for every later batch rather than a convenience.
//!
//! Three smaller rules hold across the modules below:
//!
//! - **One writer.** `merge`, `split`, `rotate`, `crop`, `background`, `annot`, `watermark`, `pagenum`, `layers`, `sign`, `print`, `edit`, `image`, `handoff --place`, `form`, both `redact --apply` modes and `redact --find --confirm` all reach disk through
//!   `libellus_core::pdf::save::write_document`, which is the engine's single
//!   write path. The CLI never assembles a PDF of its own, and `pdf::atomic` stays
//!   the only code in the workspace that renames over a file. `import` is the
//!   one command whose bytes come from another program: it validates them and
//!   hands them to `pdf::atomic::write`, the same rename, not a second writer. `import` is the
//!   one command whose bytes come from another program: it validates them and
//!   hands them to `pdf::atomic::write`, the same rename, not a second writer.
//! - **stdout is the report, stderr is the failure.** `--json` emits one JSON
//!   object on stdout and nothing else; human output is also stdout. A failure
//!   never pollutes a report, which is what lets a caller pipe the JSON into a
//!   checker without stripping a warning line first.
//! - **No subcommand panics on a file it did not write.** Every read path is
//!   `Option`/`Result`-shaped, no slice is indexed by a value from the file, and a
//!   damaged body is reported as `Damaged` with the page reached in the message.

mod args;
mod clock;
mod cmd;
mod context;
mod output;

use std::ffi::OsString;
use std::process::ExitCode;

use args::Parsed;

/// The engine's error type, named once.
///
/// `libellus-core` renamed `AppError` to `CoreError` while this crate was being
/// written. Every module here refers to the type through this alias, so that rename
/// landed as this one line instead of a sweep across twelve files — which is the
/// reason the alias exists. Nothing else in the crate names the underlying type.
pub type EngineError = libellus_core::error::CoreError;

/// The result every command returns: a success, or something that knows its own
/// exit status.
pub type CommandResult = Result<(), output::Failure>;

/// `usize` as a `u32`, saturating rather than wrapping.
///
/// A damaged file can claim a page count beyond `u32::MAX`, and a truncating cast
/// would turn that into a small number that then passes every range check. The
/// ceiling in `limits::MAX_PAGES` refuses such a plan later; this only makes sure
/// the value it refuses on is not a lie.
pub fn count_as_u32(value: usize) -> u32 {
    match u32::try_from(value) {
        Ok(value) => value,
        Err(_) => u32::MAX,
    }
}

/// A 0-based page index as the 1-based number a person reads.
pub fn one_based(index: usize) -> u32 {
    count_as_u32(index.saturating_add(1))
}


fn main() -> ExitCode {
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    ExitCode::from(run(argv))
}

/// Parses, dispatches, prints. The only place a status is produced.
fn run(argv: Vec<OsString>) -> u8 {
    match args::parse(argv) {
        Ok(Parsed::Help(text)) => {
            let _ = output::emit_text(&text);
            output::EXIT_OK
        }
        Ok(Parsed::Version(text)) => {
            let _ = output::emit_text(&text);
            output::EXIT_OK
        }
        Ok(Parsed::Run(command)) => match cmd::run(command) {
            Ok(()) => output::EXIT_OK,
            Err(failure) => {
                failure.report();
                failure.exit_code()
            }
        },
        Err(failure) => {
            failure.report();
            failure.exit_code()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_arguments_is_a_usage_failure_and_not_a_panic() {
        assert_eq!(run(Vec::new()), output::EXIT_USAGE);
    }

    #[test]
    fn help_exits_zero_and_prints_to_stdout() {
        let argv = vec![OsString::from("--help")];
        assert_eq!(run(argv), output::EXIT_OK);
    }

    #[test]
    fn an_unknown_subcommand_is_a_usage_failure() {
        let argv = vec![OsString::from("frobnicate")];
        assert_eq!(run(argv), output::EXIT_USAGE);
    }
}
