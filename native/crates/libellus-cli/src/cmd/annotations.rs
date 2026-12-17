//! `annotations <file> [--json]` — the annotation round trip as a headless report.
//!
//! The command reads the file, adopts our own marks through the same import
//! entry point the app will use, and prints what the plan now holds. It writes
//! nothing, so it needs no pinned store: an import that changed the file it read
//! would be a bug before it was a feature.
//!
//! Foreign annotations are deliberately absent from the report. They remain in
//! the file and the graft preserves them, but they are not Libellus marks and a
//! report that listed them would imply we can edit them.

use libellus_core::annot::parse_nm;
use libellus_core::{identity, import_source, AnnotationId, AnnotationStore, SourceKey, SourceRef};

use crate::args::AnnotationsArgs;
use crate::cmd::{parse as parse_pdf, read_bytes};
use crate::output::{
    emit_json, emit_text, AnnotationReport, AnnotationsReport, RectReport, REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, CommandResult};

pub fn run(args: &AnnotationsArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let context = parse_pdf(&bytes)?;

    let key = SourceKey::of_path(&args.input);
    let mut source = SourceRef::new(
        key.clone(),
        args.input.clone(),
        count_as_u32(context.page_count()),
    );
    source.pdf_version = context.version.to_string();

    let mut model = identity(&[source]);
    let mut store = AnnotationStore::new();
    let imported = import_source(&key, &context, &mut model, &mut store)?;

    let mut marks = Vec::new();
    for (position, entry) in model.pages.iter().enumerate() {
        let Some(footprints) = model.annots.get(&entry.uid) else {
            continue;
        };
        for footprint in footprints {
            let Some(serial) = parse_nm(&footprint.id) else {
                continue;
            };
            let Some(mark) = store.get(AnnotationId(serial)) else {
                continue;
            };
            marks.push(AnnotationReport {
                page: count_as_u32(position.saturating_add(1)),
                uid: entry.uid.raw(),
                nm: footprint.id.clone(),
                subtype: mark.subtype().to_string(),
                rect: RectReport::of(footprint.rect),
                contents: mark.contents.clone(),
            });
        }
    }

    let report = AnnotationsReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: args.input.to_string_lossy().to_string(),
        adopted: imported.adopted,
        skipped: imported.skipped,
        annotations: marks,
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
