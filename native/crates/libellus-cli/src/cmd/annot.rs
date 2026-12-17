//! `annot <kind> <in> --rect "…" -o <out> …` — add a Libellus mark in a copy.
//!
//! The command imports the file's existing Libellus marks before allocating a
//! new serial. That is not optional: without the import, a new `libellus:1`
//! would replace an old `libellus:1` on save because `/NM`, not list position,
//! is annotation identity. The full mark goes in `AnnotationStore` and only an
//! id-and-rectangle footprint goes in `DocumentModel`, which keeps the plan
//! cheap for undo and leaves one write path to materialise both.
//!
//! The rectangle is in unrotated page space. I8's containment check in the
//! writer refuses a mark outside the page's crop box, so a CLI typo produces an
//! error naming the page rather than a mark no reader can see.

use std::collections::BTreeSet;

use libellus_core::annot::{
    scan as annot_scan, summary, Annotation, AnnotationId, AnnotationStore, NoteIcon,
    DEFAULT_FREE_TEXT_FONT_SIZE,
};
use libellus_core::pdf::save::Materialisation;
use libellus_core::{identity, import_source, AnnotFootprint, PdfRect};

use crate::args::{
    AnnotArgs, AnnotDeleteArgs, AnnotKindArg, AnnotReadArgs, AnnotReadMode,
};
use crate::cmd::{parse as parse_pdf, parse_page_spec, read_bytes, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, AnnotAddReport, AnnotDeleteReport, AnnotListReport,
    AnnotSummaryReport, CommentReport, Failure, ListedAnnotReport, RectReport,
    REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, CommandResult};

pub fn run(args: &AnnotArgs) -> CommandResult {
    let mut context = Context::new()?;
    let (source, pdf) = context.open_with_context(&args.input)?;
    let key = source.key.clone();
    let mut model = identity(&[source]);
    let mut store = AnnotationStore::new();
    let imported = import_source(&key, &pdf, &mut model, &mut store)?;

    let page_count = count_as_u32(model.page_count());
    let selected: Vec<u32> = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => vec![0],
    };

    let [llx, lly, urx, ury] = args.rect;
    let rect = PdfRect::new(llx, lly, urx, ury);
    let id = store.next_id_after(imported.highest_serial);
    let mut mark = match args.kind {
        AnnotKindArg::Note => Annotation::note(id, rect, NoteIcon::Comment),
        AnnotKindArg::Highlight => Annotation::highlight(id, &[rect])?,
        AnnotKindArg::StrikeOut => Annotation::strikeout(id, &[rect])?,
        AnnotKindArg::Underline => Annotation::underline(id, &[rect])?,
        AnnotKindArg::FreeText => Annotation::free_text(
            id,
            rect,
            args.font_size.unwrap_or(DEFAULT_FREE_TEXT_FONT_SIZE),
        ),
    };
    mark.contents = args.contents.clone();
    mark.author = args.author.clone();
    mark.validate()?;

    let footprint = AnnotFootprint {
        id: mark.id.nm(),
        rect: mark.rect,
    };
    for index in &selected {
        let page = match model.pages.get(*index as usize) {
            Some(page) => page,
            None => continue,
        };
        model.annots.entry(page.uid).or_default().push(footprint.clone());
    }
    store.insert(mark.clone());

    let materialisation = Materialisation {
        annotations: store,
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

    let report = AnnotAddReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        kind: mark.subtype().to_string(),
        nm: footprint.id.clone(),
        rect: RectReport::of(mark.rect),
        pages,
        written: written.is_some(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

/// Reads annotations without writing anything — FR-49 and FR-50.
///
/// `--list` and `inspect` project from the same `annot::scan`, so the set a
/// page reports cannot differ between the two commands; `--summary` sorts and
/// filters the same records a comment panel would show.
pub fn read(args: &AnnotReadArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let pdf = parse_pdf(&bytes)?;
    let source = args.input.to_string_lossy().to_string();

    match &args.mode {
        AnnotReadMode::List { page } => {
            let (items, total, truncated) = match page {
                Some(number) => {
                    let count = count_as_u32(pdf.pages.len());
                    let index = usize::try_from(number.saturating_sub(1)).unwrap_or(usize::MAX);
                    let Some(page_id) = pdf.pages.get(index) else {
                        return Err(Failure::usage(format!(
                            "Page {number} does not exist; the document has {count} page(s)."
                        )));
                    };
                    let scan = annot_scan::page(&pdf.doc, *page_id, *number);
                    (scan.items, scan.total, scan.truncated)
                }
                None => {
                    let items = annot_scan::document(&pdf.doc, &pdf.pages);
                    let total = count_as_u32(items.len());
                    (items, total, false)
                }
            };
            let report = AnnotListReport {
                schema_version: REPORT_SCHEMA_VERSION,
                source,
                page: *page,
                total,
                truncated,
                annotations: items.iter().map(ListedAnnotReport::of).collect(),
            };
            if args.json {
                emit_json(&report)
            } else {
                emit_text(&report.human())
            }
        }
        AnnotReadMode::Summary {
            filter_author,
            sort,
            resolved,
        } => {
            let scanned = annot_scan::document(&pdf.doc, &pdf.pages);
            let total = count_as_u32(scanned.len());
            let mut comments = summary::records(&scanned);
            if let Some(author) = filter_author {
                comments = summary::filter_author(&comments, author);
            }
            if let Some(state) = resolved {
                comments = summary::filter_resolved(&comments, *state);
            }
            summary::sort(&mut comments, *sort);
            let shown = count_as_u32(comments.len());
            let report = AnnotSummaryReport {
                schema_version: REPORT_SCHEMA_VERSION,
                source,
                total,
                shown,
                filter_author: filter_author.clone(),
                resolved: *resolved,
                sort: sort.as_str().to_string(),
                comments: comments.iter().map(CommentReport::of).collect(),
            };
            if args.json {
                emit_json(&report)
            } else {
                emit_text(&report.human())
            }
        }
    }
}

/// Deletes one Libellus mark by `/NM`.
///
/// The plan loses its footprints and the store loses the full mark, but that
/// alone would not delete the object: the graft copied the old `/Annots` entry
/// into the output page. `Materialisation.removed_annots` is what makes the
/// writer strip that entry before serialisation.
pub fn delete(args: &AnnotDeleteArgs) -> CommandResult {
    let mut context = Context::new()?;
    let (source, pdf) = context.open_with_context(&args.input)?;
    let key = source.key.clone();
    let mut model = identity(&[source]);
    let mut store = AnnotationStore::new();
    import_source(&key, &pdf, &mut model, &mut store)?;

    let id = AnnotationId(args.serial);
    let in_plan = model
        .annots
        .values()
        .any(|list| list.iter().any(|footprint| footprint.id == args.nm));
    if store.get(id).is_none() && !in_plan {
        return Err(Failure::usage(format!(
            "`{}` is not a Libellus mark in this file. Run `annotations --json` to see the marks that can be deleted.",
            args.nm
        )));
    }

    let mut pages = Vec::new();
    for (position, entry) in model.pages.iter().enumerate() {
        let touched = model
            .annots
            .get(&entry.uid)
            .map(|list| list.iter().any(|footprint| footprint.id == args.nm))
            .unwrap_or(false);
        if touched {
            pages.push(one_based(position));
        }
    }
    for list in model.annots.values_mut() {
        list.retain(|footprint| footprint.id != args.nm);
    }
    store.remove(id);
    pages.sort_unstable();

    let materialisation = Materialisation {
        removed_annots: BTreeSet::from([id]),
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
    let report = AnnotDeleteReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        nm: args.nm.clone(),
        pages,
        written: written.is_some(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
