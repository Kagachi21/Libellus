//! `rotate <in> --pages 3 --by 90 -o <out>` — turn the named pages, and only those.
//!
//! The invariant this module protects: **a rotation is a property of the plan, not
//! an edit to a page.** `ops::rotate` adds a `Rotation` to the selected entries and
//! returns a new model; the source page is untouched. The graft then folds the
//! source's own `/Rotate` and the plan's rotation exactly once, which is why a
//! source page already at 270 asked to turn 180 comes out at 90 rather than 450 —
//! and why turning page 3 by 90, saving, and turning it by 90 again lands on 180
//! rather than 270 (`DEVIATIONS.md` T-03, QA-04 lineage).
//!
//! The selection is by page number, 1-based, deduplicated: `--pages 3,3` turns page
//! 3 once, because the user's intent was one page and a double rotation is the
//! least recoverable kind of mistake. A page number beyond the document is a usage
//! error naming it, before anything is written.
//!
//! `--by` is validated by the argument parser to be a multiple of 90 and then
//! normalised through `Rotation::from_degrees`, so `--by -90` and `--by 270` mean
//! the same thing and neither can produce a `/Rotate 450`.

use libellus_core::geom::Rotation;
use libellus_core::ops;
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::{identity, Uid};

use crate::args::RotateArgs;
use crate::cmd::{parse_page_spec, write_model};
use crate::context::Context;
use crate::output::{emit_json, emit_text, Failure, RotateReport, REPORT_SCHEMA_VERSION};
use crate::{count_as_u32, one_based, CommandResult};

pub fn run(args: &RotateArgs) -> CommandResult {
    let mut context = Context::new()?;
    let source = context.open(&args.input)?;

    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());

    let indices = parse_page_spec(&args.pages, page_count)?;

    let mut uids: Vec<Uid> = Vec::with_capacity(indices.len());
    for index in &indices {
        let position = *index as usize;
        match model.pages.get(position) {
            Some(entry) => uids.push(entry.uid),
            None => {
                return Err(Failure::usage(format!(
                    "Page {} is not in the document, which has {page_count} page(s).",
                    one_based(position)
                )))
            }
        }
    }

    // `--by` arrives as degrees because that is what a person types; the plan
    // speaks `Rotation`, which cannot represent anything but a quarter turn.
    let by = Rotation::from_degrees(args.by);
    let rotated = ops::rotate(&model, &uids, by);

    let written = write_model(
        &rotated,
        context.store_mut(),
        &args.output,
        args.force,
        &Materialisation::default(),
    )?;

    let report = RotateReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output: written,
        pages: indices
            .iter()
            .map(|index| one_based(*index as usize))
            .collect(),
        by: args.by,
        page_count,
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
