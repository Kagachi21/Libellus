//! `print <in> -o job.pdf [--sheet …] [--nup …] [--marks crop]` — impose sheets.
//!
//! The command builds one `PrintJob`, checks the preflight findings that can be
//! decided from the source page dictionaries, and lets the single write path
//! replace the page tree with sheets. It never opens a printer. The report
//! states the handoff boundary in the same sentence the app dialog will show.

use std::collections::BTreeSet;

use libellus_core::overlay::PageSelection;
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::print::{self, PrintJob, Severity};

use crate::args::PrintArgs;
use crate::cmd::{parse_page_spec, write_model};
use crate::context::Context;
use crate::output::{emit_json, emit_text, Failure, PrintReport, PRINT_HANDOFF, REPORT_SCHEMA_VERSION};
use crate::{count_as_u32, one_based, CommandResult};

pub fn run(args: &PrintArgs) -> CommandResult {
    let mut context = Context::new()?;
    let (source, document) = context.open_with_context(&args.input)?;
    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());

    let selected: Vec<u32> = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };
    let selection: BTreeSet<u32> = selected.iter().copied().collect();

    let job = PrintJob {
        sheet: args.sheet,
        orientation: args.orientation,
        nup: args.nup,
        booklet: args.booklet,
        marks: args.marks,
        pages: PageSelection::Indices(selection),
    };

    let findings = print::preflight(&document.doc, &document.pages, &job)?;
    if let Some(error) = findings
        .iter()
        .find(|finding| finding.severity == Severity::Error)
    {
        return Err(Failure::engine(
            libellus_core::CoreError::new(libellus_core::ErrorCode::Unsupported)
                .with_message(error.message.clone())
                .with_detail(
                    error
                        .page
                        .map(|index| format!("page {}", index.saturating_add(1)))
                        .unwrap_or_else(|| "document".to_string()),
                ),
        ));
    }
    let warnings: Vec<String> = findings
        .into_iter()
        .filter(|finding| finding.severity == Severity::Warning)
        .map(|finding| {
            finding
                .page
                .map(|index| format!("page {}: {}", index.saturating_add(1), finding.message))
                .unwrap_or(finding.message)
        })
        .collect();

    let materialisation = Materialisation {
        print: Some(job.clone()),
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
    let mut pages: Vec<u32> = selected.iter().map(|index| one_based(*index as usize)).collect();
    pages.sort_unstable();

    let source_pages = selected.len() as u32;
    let imposed_pages = if args.booklet {
        print::PrintJob::booklet_order(selected.len()).len()
    } else {
        selected.len()
    };
    let per_sheet = job.grid().per_sheet() as usize;
    let sheet_count = imposed_pages.div_ceil(per_sheet).max(1) as u32;

    let report = PrintReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        sheet: args.sheet.as_str().to_string(),
        orientation: args.orientation.as_str().to_string(),
        nup: format!("{}x{}", args.nup.columns, args.nup.rows),
        booklet: args.booklet,
        marks: args.marks.as_str().to_string(),
        pages,
        source_pages,
        sheet_count,
        pages_per_sheet: per_sheet as u32,
        warnings,
        written: written.is_some(),
        handoff: PRINT_HANDOFF.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
