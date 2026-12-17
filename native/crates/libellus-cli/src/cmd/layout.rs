//! `layout <file> --page 3 --json`: FR-92's paragraph model, as a report.
//!
//! This command binds the renderer because font names and sizes are properties
//! of extracted glyphs. It writes nothing and never builds a second model: the
//! blocks it prints come from `libellus_core::layout`.

use libellus_core::layout as model;
use libellus_core::source::SourceKey;
use libellus_render::Renderer;

use crate::args::LayoutArgs;
use crate::cmd::{at_page, parse, parse_page_spec, read_bytes, render_unavailable_error};
use crate::output::{emit_json, emit_text, BlockReport, Failure, LayoutReport, REPORT_SCHEMA_VERSION};
use crate::CommandResult;

pub fn run(args: &LayoutArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let page_count = crate::count_as_u32(parse(&bytes)?.page_count());
    let index = parse_page_spec(&args.page.to_string(), page_count)?
        .first()
        .copied()
        .ok_or_else(|| Failure::usage("layout needs exactly one page."))?;

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), &bytes, None)?;

    let page =
        model::page(&renderer, &key, index).map_err(|error| at_page(error, index as usize))?;
    let report = LayoutReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: args.input.to_string_lossy().into_owned(),
        page: page.page,
        blocks: page.blocks.iter().map(BlockReport::of).collect(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
