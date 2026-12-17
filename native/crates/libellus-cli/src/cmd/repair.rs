//! `repair <file> -o <out>` — rebuild a damaged xref or page tree (FR-67).
//!
//! Repair runs in the core, which scans the raw bytes for parseable objects
//! when the cross-reference table is gone and rebuilds the page tree from the
//! `/Type /Page` objects when the tree does not walk. The CLI only reads the
//! input, hands the bytes over and writes the result through the shared atomic
//! byte writer with the usual collision policy. The report comes from the pass
//! itself, so the counts describe the file that was written.

use libellus_core::pdf::atomic::{write as write_bytes, CollisionPolicy};
use libellus_core::{repair_bytes, REPAIR_LIMITATION};

use crate::args::RepairArgs;
use crate::cmd::read_bytes;
use crate::output::{emit_json, emit_text, Failure, RepairRunReport, REPORT_SCHEMA_VERSION};
use crate::CommandResult;

pub fn run(args: &RepairArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let (repaired, report) = repair_bytes(&bytes)?;

    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let written = write_bytes(&args.output, &repaired, policy)?;
    let output = match &written {
        Some(written) => written.path.to_string_lossy().to_string(),
        None => args.output.to_string_lossy().to_string(),
    };

    let run_report = RepairRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        objects_rebuilt: report.objects_rebuilt,
        objects_dropped: report.objects_dropped,
        pages_recovered: report.pages_recovered,
        catalog_rebuilt: report.catalog_rebuilt,
        page_tree_rebuilt: report.page_tree_rebuilt,
        xref_rebuilt: report.xref_rebuilt,
        written: written.is_some(),
        limitation: REPAIR_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&run_report)
    } else {
        emit_text(&run_report.human())
    }
}
