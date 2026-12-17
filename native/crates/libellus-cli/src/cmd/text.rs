//! `text <file> --format txt|md|rtf|html -o <out> [--pages 1-3]` — FR-20,
//! FR-21, FR-58, FR-59.
//!
//! Extraction goes through the renderer's `TextProvider` seam; the formatting
//! goes through `libellus_core::export::text`, which holds the only copy of the
//! RTF/HTML/Markdown wrappers. The bytes are written through the shared atomic
//! byte writer with the usual collision policy, so a mistyped output name never
//! destroys a file the user already had.

use libellus_core::export::text::{self, TextFormat};
use libellus_core::pdf::atomic::{write as write_bytes, CollisionPolicy};
use libellus_core::source::SourceKey;
use libellus_core::TEXT_EXPORT_LIMITATION;
use libellus_core::TextProvider;
use libellus_render::Renderer;

use crate::args::TextArgs;
use crate::cmd::{at_page, parse, parse_page_spec, read_bytes, render_unavailable_error};
use crate::output::{emit_json, emit_text, Failure, TextExportReport, REPORT_SCHEMA_VERSION};
use crate::{one_based, CommandResult, EngineError};

pub fn run(args: &TextArgs) -> CommandResult {
    let format = match TextFormat::parse(&args.format) {
        Some(format) => format,
        None => {
            return Err(Failure::usage(format!(
                "`{}` is not a text export format. Use txt, md, rtf or html.",
                args.format
            )))
        }
    };

    let bytes = read_bytes(&args.input)?;
    let page_count = crate::count_as_u32(parse(&bytes)?.page_count());
    let selection = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };
    if selection.is_empty() {
        return Err(Failure::engine(EngineError::new(
            libellus_core::error::ErrorCode::EmptyPlan,
        )
        .with_message("The document has no pages, so there is nothing to export.")));
    }

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), &bytes, None)?;

    let mut pages: Vec<String> = Vec::with_capacity(selection.len());
    for index in &selection {
        let lines = renderer
            .extract(&key, *index)
            .map_err(|error| Failure::engine(at_page(error, *index as usize)))?;
        let text: String = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        pages.push(text);
    }

    let rendered = text::render(&pages, format);
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let written = write_bytes(&args.output, rendered.as_bytes(), policy)?
        .ok_or_else(|| Failure::engine(EngineError::new(
            libellus_core::error::ErrorCode::Internal,
        )
        .with_message("No output path was resolved for the text export.")))?;

    let report = TextExportReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output: written.path.to_string_lossy().to_string(),
        format: format.as_str().to_string(),
        pages: selection
            .iter()
            .map(|index| one_based(*index as usize))
            .collect(),
        characters: crate::count_as_u32(rendered.chars().count()),
        bytes: crate::count_as_u32(rendered.len()),
        written: true,
        limitation: TEXT_EXPORT_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
