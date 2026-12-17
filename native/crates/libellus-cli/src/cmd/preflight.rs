//! `preflight <file> --profile offset [--min-dpi 150] [--json]` — FR-111 and
//! FR-69.
//!
//! Read-only: the command parses the file, hands the document and its page
//! ids to core, and prints what core found. It writes nothing and binds no
//! renderer, because every check reads the page tree or a resource dictionary.

use libellus_core::{preflight, PREFLIGHT_LIMITATION};

use crate::args::PreflightArgs;
use crate::cmd::{parse, read_bytes};
use crate::output::{
    emit_json, emit_text, PreflightRunReport, REPORT_SCHEMA_VERSION,
};
use crate::CommandResult;

pub fn run(args: &PreflightArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let context = parse(&bytes)?;
    let options = preflight::PreflightOptions {
        min_dpi: args.min_dpi,
    };
    let report = preflight::run_with_options(&context.doc, &context.pages, &args.profile, &options)?;

    let report = PreflightRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        path: args.input.to_string_lossy().into_owned(),
        profile: report.profile,
        min_dpi: args.min_dpi,
        pages_checked: report.pages_checked,
        findings: report.findings,
        unavailable: report.unavailable,
        limitation: PREFLIGHT_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
