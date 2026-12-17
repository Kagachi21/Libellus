//! Dispatch and the helpers every subcommand shares.
//!
//! The invariant this module protects: **a page number typed by a person is
//! 1-based, and it becomes 0-based exactly once.** `parse_page_spec` and
//! `parse_ranges` are the only two places in this crate that subtract one, so the
//! whole class of "off by one page" defects has one place to live. The engine
//! speaks 0-based indices everywhere — `PdfCtx::pages[0]` is page 1, and
//! `PageEntry::source_index` is 0-based — so the conversion belongs at the
//! boundary, which is here.
//!
//! Two more rules:
//!
//! - **A range must not overlap an earlier one.** Two ranges covering page 5 both
//!   produce a file containing page 5, which is a silent duplicate in a folder the
//!   user then has to sort out by hand. It is refused as a usage error naming the
//!   offending token, because the token is what the user has to edit.
//! - **A gap is allowed.** Splitting `1-10,15-20` is a legitimate request: the
//!   user wants two files and does not want page 11. Only overlap is refused.
//!
//! `at_page` exists because acceptance criterion 7 of `T-04` says a damaged input
//! must be reported as 65 *with the page reached named*. A bare "the file is
//! damaged" tells a user nothing about a 400-page proof; "damaged past page 37"
//! tells them where to look.

mod action;
mod ai;
mod annot;
mod annotations;
mod attach;
mod background;
pub(crate) mod batch;
mod bookmarks;
mod compare;
mod compress;
mod convert;
mod crop;
mod edit;
mod encrypt;
mod form;
mod handoff;
mod image;
mod import;
mod inspect;
mod layers;
mod layout;
mod links;
mod merge;
mod new;
mod ocr;
mod pages;
mod pagenum;
mod preflight;
mod print;
mod probe;
mod redact;
mod repair;
mod rotate;
mod sanitise;
mod scan;
mod sign;
mod spell;
mod split;
mod text;
mod watermark;

use std::collections::BTreeSet;
use std::path::Path;

use libellus_core::error::ErrorCode;
use libellus_render::RenderUnavailableReason;
use libellus_core::job::{CancelToken, Progress};
use libellus_core::pdf::atomic::CollisionPolicy;
use libellus_core::pdf::save::{write_document, Materialisation};
use libellus_core::pdf::{load, PdfCtx, PdfVersion};
use libellus_core::plan::DocumentModel;
use libellus_core::split::parse_ranges as core_parse_ranges;
use libellus_core::store::SourceStore;

use crate::args::Command;
use crate::output::{Failure, WrittenReport};
use crate::{CommandResult, EngineError};

/// Runs one parsed command.
pub fn run(command: Command) -> CommandResult {
    match command {
        Command::Probe(args) => probe::run(&args),
        Command::Pages(args) => pages::run(&args),
        Command::Merge(args) => merge::run(&args),
        Command::Split(args) => split::run(&args),
        Command::Rotate(args) => rotate::run(&args),
        Command::Crop(args) => crop::run(&args),
        Command::Background(args) => background::run(&args),
        Command::Convert(args) => convert::run(&args),
        Command::Layout(args) => layout::run(&args),
        Command::Edit(args) => edit::run(&args),
        Command::Redact(args) => redact::run(&args),
        Command::Image(args) => image::run(&args),
        Command::Handoff(args) => handoff::run(&args),
        Command::Form(args) => form::run(&args),
        Command::Preflight(args) => preflight::run(&args),
        Command::Import(args) => import::run(&args),
        Command::Scan(args) => scan::run(&args),
        Command::Inspect(args) => inspect::run(&args),
        Command::Annotations(args) => annotations::run(&args),
        Command::Annot(args) => annot::run(&args),
        Command::AnnotDelete(args) => annot::delete(&args),
        Command::AnnotRead(args) => annot::read(&args),
        Command::Watermark(args) => watermark::run(&args),
        Command::Pagenum(args) => pagenum::run(&args),
        Command::Spell(args) => spell::run(&args),
        Command::Layers(args) => layers::run(&args),
        Command::Sign(args) => sign::run(&args),
        Command::Print(args) => print::run(&args),
        Command::Ocr(args) => ocr::run(&args),
        Command::Ai(args) => ai::run(&args),
        Command::Sanitise(args) => sanitise::run(&args),
        Command::Bookmarks(args) => bookmarks::run(&args),
        Command::Links(args) => links::run(&args),
        Command::Text(args) => text::run(&args),
        Command::New(args) => new::run(&args),
        Command::Attach(args) => attach::run(&args),
        Command::Compress(args) => compress::run(&args),
        Command::Encrypt(args) => encrypt::run(&args),
        Command::Repair(args) => repair::run(&args),
        Command::Compare(args) => compare::run(&args),
        Command::Batch(args) => batch::run(&args),
        Command::ActionRun(args) => action::run(&args),
        Command::ActionRecord(args) => action::record(&args),
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Reads a file into memory.
///
/// A directory, a permission problem and a missing file all become the engine's
/// own codes through `io_error`, so the CLI does not grow a second opinion about
/// what `NotFound` means.
pub fn read_bytes(path: &Path) -> Result<Vec<u8>, Failure> {
    Ok(std::fs::read(path)?)
}

/// The `%PDF-x.y` header, without parsing the body.
pub fn sniff(bytes: &[u8]) -> Result<PdfVersion, Failure> {
    Ok(load::sniff(bytes)?)
}

/// Parses the bytes into a document.
///
/// No password is offered: this build refuses to edit an encrypted source and
/// says so (`DEVIATIONS.md` V9). `load_bytes` turns that into `NeedsPassword` with
/// a message that states the file can still be viewed, which is the honest answer
/// from a tool that cannot view anything.
pub fn parse(bytes: &[u8]) -> Result<PdfCtx, Failure> {
    Ok(PdfCtx::from_bytes(bytes, None)?)
}

/// Adds the page reached to a damaged-input error.
pub fn at_page(error: EngineError, index: usize) -> EngineError {
    let page = index.saturating_add(1);
    let wrapped = EngineError::new(error.code).with_message(format!(
        "The file could not be read past page {page}: {}",
        error.message
    ));
    match error.detail {
        Some(detail) => wrapped.with_detail(detail),
        None => wrapped,
    }
}

// ---------------------------------------------------------------------------
// Page specs
// ---------------------------------------------------------------------------

/// A 1-based, inclusive page range as the user typed it.
pub type PageRange = libellus_core::split::PageRange;

/// Parses `3`, `1-3,7` into 0-based page indices, in the order given, deduplicated.
///
/// Deduplication matters for `rotate`: a page listed twice must turn once, or the
/// user who typed `3,3` gets a page at 180° instead of 90°. Order is preserved
/// because the report prints it back and the user should recognise what they
/// typed.
///
/// Overlap is deliberately **not** refused here. `1-3,2-4` is a clumsy way of
/// saying `1-4` and it selects the same pages, so it is accepted; the overlap rule
/// belongs to `split`, where an overlap really does produce two files containing
/// the same page.
pub fn parse_page_spec(text: &str, page_count: u32) -> Result<Vec<u32>, Failure> {
    if text.trim().is_empty() {
        return Err(Failure::usage(
            "No pages were given. Write 3, or 1-3, or 1-3,7.",
        ));
    }

    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut indices: Vec<u32> = Vec::new();

    for token in text.split(',') {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err(Failure::usage(format!(
                "The page list contains an empty entry: `{text}` has two commas in a row or a trailing comma."
            )));
        }

        let (first, last) = parse_one_range(trimmed, page_count)?;

        // An inclusive range iterator, so a page count of `u32::MAX` cannot
        // overflow the counter on its way out of the loop.
        for page in first..=last {
            let index = page.saturating_sub(1);
            if seen.insert(index) {
                indices.push(index);
            }
        }
    }

    Ok(indices)
}

/// Parses `1-10,11-24,25` into ranges, refusing an overlap or an out-of-range page.
///
/// The grammar belongs to core so the Tools dialog and this CLI answer the same
/// way. This wrapper only changes the error into the CLI's usage failure.
pub fn parse_ranges(text: &str, page_count: u32) -> Result<Vec<PageRange>, Failure> {
    core_parse_ranges(text, page_count).map_err(|error| Failure::usage(error.user_message()))
}

/// `12` → `(12, 12)`, `1-10` → `(1, 10)`.
fn parse_one_range(token: &str, page_count: u32) -> Result<(u32, u32), Failure> {
    let (first_text, last_text) = match token.split_once('-') {
        Some((first, last)) => (first.trim(), Some(last.trim())),
        None => (token, None),
    };

    let first = parse_page_number(first_text, token)?;
    let last = match last_text {
        Some(text) => parse_page_number(text, token)?,
        None => first,
    };

    if first == 0 || last == 0 {
        return Err(Failure::usage(format!(
            "Page numbers start at 1, and `{token}` asks for page 0."
        )));
    }
    if last < first {
        return Err(Failure::usage(format!(
            "The range `{token}` ends before it begins."
        )));
    }
    if last > page_count {
        return Err(Failure::usage(format!(
            "The range `{token}` asks for page {last}, but the document has {page_count} page(s)."
        )));
    }

    Ok((first, last))
}

fn parse_page_number(text: &str, token: &str) -> Result<u32, Failure> {
    match text.parse::<u32>() {
        Ok(value) => Ok(value),
        Err(_) => Err(Failure::usage(format!(
            "`{token}` is not a page number or a page range. Write 3, or 1-10, or 1-10,11-24,25."
        ))),
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Materialises `model` into `dest` through the engine's single write path.
///
/// The collision policy is `KeepBoth` unless `--force` was given, so a mistyped
/// output name writes `out_2.pdf` rather than destroying a file the user already
/// had. `KeepBoth` is the default because the destructive choice has to be asked
/// for; `Replace` is what `--force` means.
pub fn write_model(
    model: &DocumentModel,
    store: &mut SourceStore,
    dest: &Path,
    force: bool,
    materialisation: &Materialisation,
) -> Result<Option<WrittenReport>, Failure> {
    let policy = if force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };

    // The CLI has no cancel gesture and no signal handling, so this token is never
    // set. It is passed anyway because `write_document` requires it and because a
    // future Ctrl-C handler should have somewhere to write.
    let cancel = CancelToken::new();
    let mut progress = |_progress: Progress| {};

    let written = write_document(
        model,
        store,
        dest,
        policy,
        &cancel,
        &mut progress,
        materialisation,
    )?;

    Ok(written.map(|written| WrittenReport {
        path: written.path.to_string_lossy().to_string(),
        created: written.created,
    }))
}

/// Refuses a page count of zero before a write, with the engine's own code.
pub fn require_pages(model: &DocumentModel) -> Result<(), Failure> {
    if model.pages.is_empty() {
        return Err(Failure::engine(EngineError::new(ErrorCode::EmptyPlan).with_message(
            "The document has no pages, so there is nothing to write.",
        )));
    }
    Ok(())
}

/// Turns the renderer's startup reason into the engine's error contract.
///
/// The exit status is a CLI concern, so this mapping lives here rather than in
/// `libellus-render`. Every raster command uses it, which keeps the searched
/// paths and the incompatibility detail identical across commands.
pub fn render_unavailable_error(reason: RenderUnavailableReason) -> EngineError {
    match reason {
        RenderUnavailableReason::LibraryMissing { searched, hint } => {
            let mut detail = String::new();
            detail.push_str(&hint);
            detail.push_str("\nSearched, in order:");
            for (index, path) in searched.iter().enumerate() {
                detail.push_str(&format!("\n  {}. {}", index + 1, path.display()));
            }
            EngineError::new(ErrorCode::PdfiumMissing)
                .with_message("The PDF renderer library was not found.")
                .with_detail(detail)
        }
        RenderUnavailableReason::Incompatible { expected, loaded } => {
            EngineError::new(ErrorCode::PdfiumIncompatible)
                .with_message("The PDF renderer library was found but cannot be used.")
                .with_detail(format!("expected {expected}; loaded {loaded}"))
        }
        RenderUnavailableReason::Other(text) => {
            EngineError::new(ErrorCode::Internal)
                .with_message("The PDF renderer could not start.")
                .with_detail(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_page_spec_becomes_one_zero_based_index() {
        assert_eq!(parse_page_spec("3", 10).ok(), Some(vec![2]));
    }

    #[test]
    fn a_page_spec_accepts_a_range_and_a_list() {
        assert_eq!(parse_page_spec("1-3,7", 10).ok(), Some(vec![0, 1, 2, 6]));
    }

    #[test]
    fn a_page_spec_deduplicates_so_a_page_turns_once() {
        assert_eq!(parse_page_spec("3,3", 10).ok(), Some(vec![2]));
        assert_eq!(parse_page_spec("1-3,2-4", 10).ok(), Some(vec![0, 1, 2, 3]));
    }

    #[test]
    fn a_page_beyond_the_document_is_a_usage_failure_naming_the_token() {
        let failure = parse_page_spec("9-12", 10).err();
        match failure {
            Some(Failure::Usage(text)) => assert!(text.contains("9-12")),
            _ => panic!("an out-of-range page must be a usage failure"),
        }
    }

    #[test]
    fn page_zero_is_a_usage_failure() {
        assert!(parse_page_spec("0", 10).is_err());
    }

    #[test]
    fn ranges_split_on_commas_and_keep_their_tokens() {
        let ranges = parse_ranges("1-10,11-24,25", 30).expect("three ranges");
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0], PageRange { first: 1, last: 10, token: "1-10".to_string() });
        assert_eq!(ranges[1], PageRange { first: 11, last: 24, token: "11-24".to_string() });
        assert_eq!(ranges[2], PageRange { first: 25, last: 25, token: "25".to_string() });
    }

    #[test]
    fn an_overlapping_range_is_refused_and_the_offending_token_is_named() {
        let failure = parse_ranges("1-10,5-8", 30).err();
        match failure {
            Some(Failure::Usage(text)) => {
                assert!(text.contains("5-8"), "the message must quote the token: {text}");
            }
            _ => panic!("an overlap must be a usage failure"),
        }
    }

    #[test]
    fn a_gap_between_ranges_is_allowed() {
        let ranges = parse_ranges("1-10,15-20", 30).expect("a gap is legal");
        assert_eq!(ranges.len(), 2);
    }

    #[test]
    fn an_inverted_range_is_refused() {
        assert!(parse_ranges("10-1", 30).is_err());
    }

    #[test]
    fn a_trailing_comma_is_refused_rather_than_ignored() {
        assert!(parse_ranges("1-10,", 30).is_err());
    }

    #[test]
    fn a_non_numeric_token_is_refused() {
        assert!(parse_ranges("one-ten", 30).is_err());
    }

    #[test]
    fn a_damaged_page_is_named_in_the_message() {
        let wrapped = at_page(EngineError::new(ErrorCode::Damaged), 36);
        assert_eq!(wrapped.code, ErrorCode::Damaged);
        assert!(wrapped.message.contains("page 37"));
    }

    #[test]
    fn a_missing_library_names_every_searched_path_in_order() {
        let error = render_unavailable_error(RenderUnavailableReason::LibraryMissing {
            searched: vec![
                std::path::PathBuf::from("first"),
                std::path::PathBuf::from("second"),
            ],
            hint: "install it".to_string(),
        });

        assert_eq!(error.code, ErrorCode::PdfiumMissing);
        let detail = error.detail.expect("the searched paths must survive");
        assert!(detail.contains("install it"));
        let first = detail.find("first").expect("first path");
        let second = detail.find("second").expect("second path");
        assert!(first < second, "the search order must be preserved: {detail}");
    }

    #[test]
    fn an_incompatible_library_names_both_sides() {
        let error = render_unavailable_error(RenderUnavailableReason::Incompatible {
            expected: "win-x64".to_string(),
            loaded: "win-x86".to_string(),
        });
        assert_eq!(error.code, ErrorCode::PdfiumIncompatible);
        let detail = error.detail.expect("both sides must be named");
        assert!(detail.contains("win-x64"));
        assert!(detail.contains("win-x86"));
    }

    #[test]
    fn any_other_renderer_reason_is_an_internal_failure() {
        let error = render_unavailable_error(RenderUnavailableReason::Other("boom".to_string()));
        assert_eq!(error.code, ErrorCode::Internal);
        assert_eq!(error.detail.as_deref(), Some("boom"));
    }
}
