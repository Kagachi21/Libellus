//! `links <file> --add --page 1 --rect "20,30,400,50" (--target-page 5 | --uri …) -o <out>`
//! — FR-56 and FR-57.
//!
//! The link is appended through the single write path as a `/Subtype /Link`
//! annotation on the chosen page. An internal link names the output page object
//! directly; an external link carries a `/URI` action.

use libellus_core::pdf::link::{LinkSpec, LinkTarget};
use libellus_core::pdf::save::Materialisation;
use libellus_core::{identity, PdfRect, LINK_LIMITATION};

use crate::args::LinksArgs;
use crate::cmd::write_model;
use crate::context::Context;
use crate::output::{emit_json, emit_text, Failure, LinkReport, RectReport, REPORT_SCHEMA_VERSION};
use crate::CommandResult;

pub fn run(args: &LinksArgs) -> CommandResult {
    let target = match (&args.target_page, &args.uri) {
        (Some(page), None) => LinkTarget::Page(*page),
        (None, Some(uri)) => LinkTarget::Uri(uri.clone()),
        _ => {
            return Err(Failure::usage(
                "links --add needs exactly one of --target-page <n> or --uri <address>.",
            ))
        }
    };

    let [llx, lly, urx, ury] = args.rect;
    let rect = PdfRect::new(llx, lly, urx, ury);

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);

    let materialisation = Materialisation {
        links: vec![LinkSpec {
            page: args.page,
            rect,
            target,
        }],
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

    let report = LinkReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        page: args.page,
        rect: RectReport::of(rect),
        target_page: args.target_page,
        uri: args.uri.clone(),
        subtype: "Link".to_string(),
        written: written.is_some(),
        limitation: LINK_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
