//! `new --pages 3 --size a4 -o blank.pdf [--json] [--force]` — FR-61.
//!
//! The blank document is built by `libellus_core::import::blank` as an
//! intermediate source and written through the single write path, so this command
//! does no PDF assembly of its own. The scratch root is the context's directory
//! and is removed when the command ends.

use libellus_core::import::{blank_pdf, BlankSpec, PageSize};
use libellus_core::pdf::atomic::CollisionPolicy;

use crate::args::NewArgs;
use crate::context::Context;
use crate::output::{emit_json, emit_text, Failure, NewReport, REPORT_SCHEMA_VERSION};
use crate::CommandResult;

pub fn run(args: &NewArgs) -> CommandResult {
    let size = match PageSize::parse(&args.size) {
        Some(size) => size,
        None => {
            return Err(Failure::usage(format!(
                "`{}` is not a standard page size. Use a4, a3, letter or legal.",
                args.size
            )))
        }
    };
    let spec = BlankSpec {
        pages: args.pages,
        size,
    };
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };

    let context = Context::new()?;
    let written = blank_pdf(&spec, &args.output, policy, context.scratch())?;

    let (output, created) = match &written {
        Some(written) => (written.path.to_string_lossy().to_string(), written.created),
        None => (args.output.to_string_lossy().to_string(), false),
    };
    let report = NewReport {
        schema_version: REPORT_SCHEMA_VERSION,
        output,
        pages: spec.pages,
        size: size.name.to_string(),
        width_pt: size.width_pt,
        height_pt: size.height_pt,
        written: written.is_some(),
        created,
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
