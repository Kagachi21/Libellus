//! `bookmarks <file> --add "Ch 1" --page 3 [--under "Part 1"] -o <out>`
//! or `bookmarks <file> --remove "Ch 1" -o <out>` — FR-55.
//!
//! The edit goes through the single write path, which applies it before
//! imposition. The report reads the outline back from the file that was written,
//! so it describes the tree in the output rather than the edit that was asked
//! for.

use libellus_core::pdf::outline::{self, BookmarkEdit};
use libellus_core::pdf::save::Materialisation;
use libellus_core::{identity, OUTLINE_LIMITATION};

use crate::args::BookmarksArgs;
use crate::cmd::{parse, read_bytes, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, BookmarkEditReport, Failure, OutlineNodeReport, REPORT_SCHEMA_VERSION,
};
use crate::CommandResult;

pub fn run(args: &BookmarksArgs) -> CommandResult {
    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);

    let (edit, action, title, page, parent) = match (&args.add, &args.remove) {
        (Some(title), None) => {
            let page = match args.page {
                Some(page) => page,
                None => return Err(Failure::usage("bookmarks --add needs --page <n>.")),
            };
            (
                BookmarkEdit::Add {
                    title: title.clone(),
                    page,
                    parent: args.under.clone(),
                },
                "add",
                title.clone(),
                Some(page),
                args.under.clone(),
            )
        }
        (None, Some(title)) => (
            BookmarkEdit::Remove {
                title: title.clone(),
            },
            "remove",
            title.clone(),
            None,
            None,
        ),
        _ => {
            return Err(Failure::usage(
                "bookmarks takes exactly one of --add or --remove.",
            ))
        }
    };

    let materialisation = Materialisation {
        bookmark_edits: vec![edit],
        ..Materialisation::default()
    };
    let written = write_model(
        &model,
        context.store_mut(),
        &args.output,
        args.force,
        &materialisation,
    )?;
    let output = match &written {
        Some(written) => written.path.to_string_lossy().to_string(),
        None => args.output.to_string_lossy().to_string(),
    };

    // Read the tree back out of the written file.
    let entries = match read_bytes(std::path::Path::new(&output)) {
        Ok(bytes) => match parse(&bytes) {
            Ok(context) => outline::read(&context.doc, &context.pages)
                .iter()
                .map(|node| OutlineNodeReport::of(node, 0))
                .collect(),
            Err(_) => Vec::new(),
        },
        Err(_) => Vec::new(),
    };

    let report = BookmarkEditReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        action: action.to_string(),
        title,
        page,
        parent,
        entries,
        written: written.is_some(),
        limitation: OUTLINE_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
