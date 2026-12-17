//! `import --from docx <file.docx> --converter <path> -o <out.pdf>` — FR-109.
//!
//! The converter is the user's. This module only resolves what was asked for,
//! hands the binary to the core with a scratch directory, and prints what the
//! converter did: its exit code, its stderr and the page count of the PDF it
//! produced. With no `--converter` the core's own refusal is printed, which
//! names the `import.converter` setting.

use libellus_core::pdf::atomic::CollisionPolicy;
use libellus_core::{ConverterSpec, ImportRefusal, IMPORT_LIMITATION};

use crate::args::ImportArgs;
use crate::context::Context;
use crate::output::{emit_json, emit_text, Failure, OfficeImportRunReport, REPORT_SCHEMA_VERSION};
use crate::CommandResult;

pub fn run(args: &ImportArgs) -> CommandResult {
    let converter = match &args.converter {
        Some(path) => ConverterSpec::new(path)?,
        None => return Err(Failure::engine(ImportRefusal::ConverterNotConfigured.error())),
    };
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let context = Context::new()?;
    let outcome = libellus_core::convert_office(
        &args.input,
        args.format,
        &converter,
        &args.output,
        policy,
        context.scratch(),
    )?;
    let report = OfficeImportRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: outcome.report.input,
        output: outcome.written.path.to_string_lossy().into_owned(),
        format: outcome.report.format,
        converter: outcome.report.converter,
        exit_code: outcome.report.exit_code,
        stderr: outcome.report.stderr,
        pages: outcome.report.pages,
        bytes: u64::try_from(outcome.report.bytes).unwrap_or(u64::MAX),
        written: true,
        limitation: IMPORT_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
