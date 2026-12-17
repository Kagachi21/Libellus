//! `pages <file> [--json]` — the plan, as a renderer-free payload.
//!
//! The invariant this module protects: **the CLI does not invent a second plan
//! shape.** `DocumentModel::to_plan_payload` already exists, already has a
//! `schema_version`, already carries no renderer types, and is already what the
//! app and any later consumer read. A CLI that assembled its own JSON would drift
//! from it the first time a field was added, and the drift would be invisible
//! because both sides would still "work".
//!
//! The plan printed here is the **identity plan**: every page of the source, in
//! order, with no rotation. That is not a limitation, it is the definition — a
//! document is always the identity plan plus operations, never a mutated file
//! (`plan::identity`), and a file on disk has had no operations applied to it yet.
//! `rotate` and `split` build the same plan and then apply one.

use libellus_core::plan::identity;
use libellus_core::source::{SourceKey, SourceRef};

use crate::args::PagesArgs;
use crate::cmd::{parse as parse_pdf, read_bytes};
use crate::output::{emit_json, emit_text, render_plan};
use crate::{count_as_u32, CommandResult};

pub fn run(args: &PagesArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let context = parse_pdf(&bytes)?;

    // The plan needs a source reference, and a source reference needs a key, a
    // path and a page count. No store is involved because nothing is written:
    // `pages` describes a file, it does not pin one.
    let key = SourceKey::of_path(&args.input);
    let mut source = SourceRef::new(key, args.input.clone(), count_as_u32(context.page_count()));
    source.pdf_version = context.version.to_string();
    // `PdfCtx` cannot be encrypted (`load_bytes` refuses first), so both facts
    // are constants here. Same two lines as `Context::open`, and for the same
    // reason: `editable` is read by the plan's own checks.
    source.encrypted = false;
    source.editable = true;

    let model = identity(&[source]);
    let payload = model.to_plan_payload();

    if args.json {
        emit_json(&payload)
    } else {
        emit_text(&render_plan(&payload))
    }
}
