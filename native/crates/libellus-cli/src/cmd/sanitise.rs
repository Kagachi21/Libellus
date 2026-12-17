//! `sanitise <file> -o <out> [--json] [--force]` — FR-46.
//!
//! A read-only pre-pass decides whether anything would be removed. When nothing
//! would, no file is written and the report says so (T-38 acceptance 6). When
//! something would, the same spec goes through the single write path, which runs
//! the pass after metadata and immediately before serialisation, and the report
//! is read back from the write path rather than assembled here.

use libellus_core::pdf::save::Materialisation;
use libellus_core::{identity, SanitiseReport, SanitiseSpec, SANITISE_LIMITATION};

use crate::args::SanitiseArgs;
use crate::cmd::write_model;
use crate::context::Context;
use crate::output::{emit_json, emit_text, SanitiseRunReport, REPORT_SCHEMA_VERSION};
use crate::CommandResult;

pub fn run(args: &SanitiseArgs) -> CommandResult {
    let spec = SanitiseSpec::all();
    let mut context = Context::new()?;
    let (source, mut pdf) = context.open_with_context(&args.input)?;
    let model = identity(&[source]);

    // Pre-pass on the parsed pin. It answers one question — would anything be
    // removed — without touching the user's file or the write path; the parse is
    // dropped after this and the writer re-parses from the same pinned bytes.
    let probe = libellus_core::pdf::sanitise::apply(&mut pdf.doc, &pdf.pages, &spec)?;

    if !probe.changed {
        let report = SanitiseRunReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: args.input.to_string_lossy().to_string(),
            output: args.output.to_string_lossy().to_string(),
            metadata_fields_removed: 0,
            xmp_removed: false,
            producer_preserved: probe.producer_preserved,
            scripts_removed: 0,
            layers_removed: 0,
            embedded_files_removed: 0,
            changed: false,
            written: false,
            limitation: SANITISE_LIMITATION.to_string(),
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    let materialisation = Materialisation {
        sanitise: Some(spec),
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
    let applied: SanitiseReport = materialisation
        .sanitise_reports
        .borrow()
        .first()
        .cloned()
        .unwrap_or(probe);

    let report = SanitiseRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        metadata_fields_removed: applied.metadata_fields_removed,
        xmp_removed: applied.xmp_removed,
        producer_preserved: applied.producer_preserved,
        scripts_removed: applied.scripts_removed,
        layers_removed: applied.layers_removed,
        embedded_files_removed: applied.embedded_files_removed,
        changed: applied.changed,
        written: written.is_some(),
        limitation: SANITISE_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
