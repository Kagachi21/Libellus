//! `compare <a.pdf> <b.pdf> [--json]` — FR-68.
//!
//! Both files are opened in one renderer and the comparison itself is the same
//! core function the GUI's render worker calls. This module only drives the
//! renderer, reads the two counts and maps the domain result to the CLI's
//! serialisable report. Nothing is written and neither file is mutated.

use libellus_core::source::SourceKey;
use libellus_core::{PageRasterizer, TextProvider};
use libellus_render::Renderer;

use crate::args::CompareArgs;
use crate::cmd::{parse, read_bytes, render_unavailable_error};
use crate::output::{
    emit_json, emit_text, ComparePageReport, CompareReport, Failure, REPORT_SCHEMA_VERSION,
};
use crate::CommandResult;

pub fn run(args: &CompareArgs) -> CommandResult {
    let first_bytes = read_bytes(&args.first)?;
    let second_bytes = read_bytes(&args.second)?;
    let first_count = parse(&first_bytes)?.page_count();
    let second_count = parse(&second_bytes)?.page_count();

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let first_key = SourceKey::of_path(&args.first);
    let second_key = SourceKey::of_path(&args.second);
    renderer.open_source(first_key.clone(), &first_bytes, None)?;
    renderer.open_source(second_key.clone(), &second_bytes, None)?;

    let compared = libellus_core::compare_documents(
        &renderer as &dyn TextProvider,
        &renderer as &dyn PageRasterizer,
        &first_key,
        &second_key,
        crate::count_as_u32(first_count),
        crate::count_as_u32(second_count),
    )?;

    let changed_pages = compared
        .pages
        .iter()
        .filter(|page| page.changed)
        .map(|page| page.page)
        .collect();
    let pages = compared
        .pages
        .into_iter()
        .map(|page| ComparePageReport {
            page: page.page,
            changed: page.changed,
            text_changed: page.text_changed,
            text_removed: page.removed,
            text_added: page.added,
            pixel_ratio: page.pixel_ratio,
            pixel_differing: page.pixel_differing,
            pixel_total: page.pixel_total,
            size_mismatch: page.size_mismatch,
        })
        .collect();

    let report = CompareReport {
        schema_version: REPORT_SCHEMA_VERSION,
        first: args.first.to_string_lossy().to_string(),
        second: args.second.to_string_lossy().to_string(),
        dpi: libellus_core::COMPARE_DPI,
        page_count_first: crate::count_as_u32(first_count),
        page_count_second: crate::count_as_u32(second_count),
        changed_pages,
        pages,
        limitation: compared.limitation.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
