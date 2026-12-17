//! `merge <a> <b> … -o <out>` — concatenation through the single write path.
//!
//! The invariant this module protects: **a merge is one plan, not a sequence of
//! appended files.** Every page of every input becomes a `PageEntry` naming a
//! pinned source and a 0-based index, and the writer grafts that plan into a fresh
//! object graph. Nothing is concatenated at the byte level, so a merged document is
//! as structurally correct as a single-source one: each page carries its own
//! `/Resources`, its inherited boxes are materialised, and the first source's
//! bookmarks and name tree come across through the graft's remap.
//!
//! Two decisions that are easy to get wrong:
//!
//! - **Pages are built per input, not per distinct source.** `merge a.pdf a.pdf`
//!   must produce twice `a.pdf`'s pages. A naive "one entry per source in the
//!   model" loop would deduplicate the source and quietly drop half the document,
//!   so the loop below appends pages for every input in the order given and
//!   deduplicates only the `sources` list, which is a set by definition.
//! - **A zero-page input contributes nothing and is not an error.** Some generators
//!   emit a page-tree with `Count 0`; refusing the whole merge because one of five
//!   files is empty would be a worse answer than merging the four that are not.
//!   If *every* input is empty the plan is empty and the write path refuses it with
//!   `EmptyPlan`, which is the accurate code.
//!
//! Every input is pinned before anything is written. A merge that fails on the
//! fourth file therefore writes nothing at all, rather than leaving a half-merged
//! output beside a user's document.

use libellus_core::geom::Rotation;
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::{next_uid, DocumentModel, MetadataDraft, PageEntry};
use libellus_core::source::SourceRef;

use crate::args::MergeArgs;
use crate::cmd::{require_pages, write_model};
use crate::context::Context;
use crate::output::{emit_json, emit_text, MergeReport, MergeSource, REPORT_SCHEMA_VERSION};
use crate::{count_as_u32, CommandResult};

pub fn run(args: &MergeArgs) -> CommandResult {
    let mut context = Context::new()?;

    // Pin and parse everything first. Nothing reaches disk until every input has
    // been read, so a failure here leaves the destination untouched.
    let mut opened: Vec<SourceRef> = Vec::with_capacity(args.inputs.len());
    for path in &args.inputs {
        opened.push(context.open(path)?);
    }

    let mut sources: Vec<SourceRef> = Vec::new();
    let mut pages: Vec<PageEntry> = Vec::new();
    let mut reported: Vec<MergeSource> = Vec::with_capacity(opened.len());

    for input in &opened {
        if !sources.iter().any(|known| known.key == input.key) {
            sources.push(input.clone());
        }

        for index in 0..input.page_count {
            pages.push(PageEntry::new(
                next_uid(),
                input.key.clone(),
                index,
                Rotation::R0,
            ));
        }

        reported.push(MergeSource {
            path: input.path.to_string_lossy().to_string(),
            page_count: input.page_count,
        });
    }

    let title = match sources.first() {
        Some(source) => source.stem(),
        None => String::new(),
    };

    let model = DocumentModel {
        id: format!("cli-merge-{}", std::process::id()),
        title,
        sources,
        pages,
        // Stated rather than left to `..Default`, because `MetadataDraft` now has a
        // three-state `keywords` field (`plan.rs:165-179`) and "absent from this
        // literal" would be ambiguous between "the CLI forgot" and "the CLI
        // deliberately does not edit metadata". `default()` is `keywords: None`,
        // which `metadata::apply` reads as "leave the source's keywords alone"
        // (`pdf/metadata.rs:127-130`) — the only correct instruction for a merge,
        // whose Info dictionary comes from the first source.
        metadata: MetadataDraft::default(),
        ..DocumentModel::default()
    };

    require_pages(&model)?;

    let written = write_model(
        &model,
        context.store_mut(),
        &args.output,
        args.force,
        &Materialisation::default(),
    )?;

    let report = MergeReport {
        schema_version: REPORT_SCHEMA_VERSION,
        output: written,
        page_count: count_as_u32(model.page_count()),
        sources: reported,
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
