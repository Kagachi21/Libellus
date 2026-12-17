//! `split <in> --ranges "1-10,11-24,25" -d <dir>`,
//! `split <in> --by-size 5M -d <dir>`,
//! `split <in> --by-bookmark [--level 2] -d <dir>` — one file per range, per
//! size target, or per bookmark entry (FR-42, FR-43).
//!
//! The invariant this module protects: **a split either produces every file or
//! none of them.** The boundaries are decided and validated against the
//! document's real page count *before* the first byte is written, and
//! `ops::split_segments` builds every output document before any of them is
//! materialised. A split that wrote three good files and then failed on the
//! fourth would leave the user with a directory they cannot tell apart from a
//! complete one — and no way to know which files to delete.
//!
//! The range naming is not invented here: `format::suggest_range_name` produces
//! `<stem>_<first>-<last>.pdf` with both ends always written, so `report_25-25.pdf`
//! sorts beside `report_1-10.pdf` instead of somewhere else. A single-page range
//! spelled `report_25.pdf` would sort differently for no benefit, which is why the
//! both-ends form is the documented shape rather than a preference. A bookmark
//! split names each file `<stem>_<title>.pdf` through
//! `split::unique_bookmark_stem`, which sanitises the title and appends a serial
//! when two entries share one.
//!
//! An overlapping range is a **usage** error (exit 64) naming the offending token,
//! because two ranges covering page 5 produce two files containing page 5 and the
//! token is the thing the user has to edit. A gap is not an error: `1-10,15-20` is
//! a legitimate request for two files.

use std::collections::BTreeSet;

use libellus_core::format::suggest_range_name;
use libellus_core::job::Segment;
use libellus_core::ops::split_segments;
use libellus_core::pdf::outline;
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::split::{plan_by_bookmark, plan_by_size, unique_bookmark_stem};

use crate::args::{SplitArgs, SplitMode};
use crate::cmd::{parse_ranges, write_model};
use crate::context::Context;
use crate::output::{emit_json, emit_text, SplitFile, SplitReport, REPORT_SCHEMA_VERSION};
use crate::{count_as_u32, CommandResult};

/// One planned output, before anything is built or written.
struct Planned {
    range: String,
    title: Option<String>,
    first: u32,
    last: u32,
    filename: String,
    bytes: Option<u64>,
    oversized: bool,
}

pub fn run(args: &SplitArgs) -> CommandResult {
    let mut context = Context::new()?;

    let (model, source_path, planned) = match &args.mode {
        SplitMode::Ranges(text) => {
            let source = context.open(&args.input)?;
            let model = identity(&[source.clone()]);
            let page_count = count_as_u32(model.page_count());

            // Range validation happens against the real page count, so "1-40" on
            // a 24-page file is refused here rather than by a half-finished batch
            // later.
            let ranges = parse_ranges(text, page_count)?;
            let stem = source.stem();
            let planned = ranges
                .into_iter()
                .map(|range| Planned {
                    filename: suggest_range_name(&stem, range.first, range.last),
                    range: range.token,
                    title: None,
                    first: range.first,
                    last: range.last,
                    bytes: None,
                    oversized: false,
                })
                .collect();
            (model, source.path.to_string_lossy().to_string(), planned)
        }
        SplitMode::BySize(target) => {
            let source = context.open(&args.input)?;
            let model = identity(&[source.clone()]);
            let groups = plan_by_size(&model, context.store_mut(), *target)?;
            let stem = source.stem();
            let planned = groups
                .into_iter()
                .map(|group| Planned {
                    filename: suggest_range_name(&stem, group.first, group.last),
                    range: format!("{}-{}", group.first, group.last),
                    title: None,
                    first: group.first,
                    last: group.last,
                    bytes: Some(group.bytes),
                    oversized: group.oversized,
                })
                .collect();
            (model, source.path.to_string_lossy().to_string(), planned)
        }
        SplitMode::ByBookmark(level) => {
            let (source, pdf) = context.open_with_context(&args.input)?;
            let model = identity(&[source.clone()]);
            let nodes = outline::read(&pdf.doc, &pdf.pages);
            let splits = plan_by_bookmark(&nodes, count_as_u32(pdf.page_count()), *level)?;
            let source_path = source.path.to_string_lossy().to_string();
            let stem = source.stem();
            // Release the parse before the write loop; the writer re-parses from
            // the same pinned bytes.
            drop(pdf);
            let mut used = BTreeSet::new();
            let planned = splits
                .into_iter()
                .map(|split| Planned {
                    filename: format!(
                        "{}.pdf",
                        unique_bookmark_stem(&stem, &split.title, &mut used)
                    ),
                    range: split.title.clone(),
                    title: Some(split.title),
                    first: split.first,
                    last: split.last,
                    bytes: None,
                    oversized: false,
                })
                .collect();
            (model, source_path, planned)
        }
    };

    let segments: Vec<Segment> = planned
        .iter()
        .map(|item| Segment::new(item.first, item.last, item.filename.clone()))
        .collect();

    // Every output document exists in memory before anything is written.
    let documents = split_segments(&model, &segments)?;

    std::fs::create_dir_all(&args.dir)?;

    let mut files: Vec<SplitFile> = Vec::with_capacity(planned.len());
    for (item, (segment, document)) in planned
        .iter()
        .zip(segments.iter().zip(documents.iter()))
    {
        let dest = args.dir.join(&segment.filename);
        let written = write_model(
            document,
            context.store_mut(),
            &dest,
            args.force,
            &Materialisation::default(),
        )?;

        files.push(SplitFile {
            // The user's own spelling: `25`, not `25-25`. The file name is
            // normalised because it sorts; the report is not, because it is read
            // back against the command line that produced it.
            range: item.range.clone(),
            first: segment.first,
            last: segment.last,
            pages: segment.page_count(),
            // The path actually written, not the one asked for: under `KeepBoth`
            // those differ, and reporting the requested one is QA-03.
            path: match &written {
                Some(written) => written.path.clone(),
                None => dest.to_string_lossy().to_string(),
            },
            written: written.is_some(),
            created: match &written {
                Some(written) => written.created,
                None => false,
            },
            title: item.title.clone(),
            bytes: item.bytes,
            oversized: item.oversized,
        });
    }

    let report = SplitReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: source_path,
        dir: args.dir.to_string_lossy().to_string(),
        files,
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
