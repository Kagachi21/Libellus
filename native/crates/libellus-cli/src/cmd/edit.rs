//! `edit <file> --page 3 --block 2 --text "…" -o <out>` — FR-93 reflow.
//!
//! The renderer is bound only to obtain FR-92's block model. The command does
//! not group glyphs again and does not write a PDF of its own: the chosen block
//! becomes an `EditSpec` on the single write path. A refusal from core is passed
//! through with the condition's code in the detail line.

use libellus_core::edit::EditSpec;
use libellus_core::layout as model;
use libellus_core::FontFace;
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::source::SourceKey;
use libellus_render::Renderer;

use crate::args::EditArgs;
use crate::cmd::{
    at_page, parse, parse_page_spec, read_bytes, render_unavailable_error, write_model,
};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, EditRunReport, Failure, REPORT_SCHEMA_VERSION,
};
use crate::CommandResult;

pub fn run(args: &EditArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let page_count = crate::count_as_u32(parse(&bytes)?.page_count());
    let index = parse_page_spec(&args.page.to_string(), page_count)?
        .first()
        .copied()
        .ok_or_else(|| Failure::usage("edit needs exactly one page."))?;

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), &bytes, None)?;

    let page =
        model::page(&renderer, &key, index).map_err(|error| at_page(error, index as usize))?;
    let chosen = page
        .blocks
        .iter()
        .find(|block| block.index.saturating_add(1) == args.block)
        .ok_or_else(|| {
            Failure::usage(format!(
                "Page {} has {} block(s), so --block {} does not name one. Run `layout --page {}` to see the numbers.",
                args.page,
                page.blocks.len(),
                args.block,
                args.page
            ))
        })?
        .clone();

    let face = match (&args.font_file, &args.font) {
        (Some(path), Some(name)) => Some(FontFace {
            name: name.clone(),
            path: path.clone(),
        }),
        _ => None,
    };
    let spec = EditSpec {
        page: args.page,
        block: args.block,
        text: args.text.clone(),
        block_model: chosen,
        font_face: face,
        font_size: None,
        fill: None,
        align: libellus_core::edit::TextAlign::Left,
    };
    let materialisation = Materialisation {
        edits: vec![spec],
        ..Materialisation::default()
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let written = write_model(
        &model,
        context.store_mut(),
        &args.output,
        args.force,
        &materialisation,
    )?;

    let report = materialisation
        .edit_reports
        .borrow()
        .first()
        .cloned()
        .ok_or_else(|| {
            Failure::engine(crate::EngineError::new(
                libellus_core::ErrorCode::Internal,
            )
            .with_message("The write did not report the applied edit."))
        })?;
    let output = written
        .as_ref()
        .map(|written| written.path.clone())
        .unwrap_or_else(|| args.output.to_string_lossy().into_owned());

    let report = EditRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output,
        page: report.page,
        block: report.block,
        removed_operators: report.removed_operators,
        lines_written: report.lines_written,
        origin_x: report.origin_x,
        origin_y: report.origin_y,
        width_pt: report.width_pt,
        font_name: report.font_name,
        glyphs_embedded: report.glyphs_embedded,
        written: written.is_some(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
