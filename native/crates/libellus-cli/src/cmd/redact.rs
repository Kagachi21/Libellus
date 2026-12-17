//! `redact <file> --page 4 --rect "…" --apply -o <out>` — FR-99.
//!
//! The caller draws a rectangle in page space. Rasterised glyph boxes are the
//! only way to know which text that rectangle actually covers, so the command
//! binds the renderer to select the region and then hands the union of those
//! boxes to core. Core removes the operators and proves the edited bytes are
//! clean before the single write path paints the rectangle.
//!
//! `--verify` does the same re-extraction on a saved file and fails when a
//! glyph still enters the rectangle. It writes nothing.
//!
//! `--image-pixels` is a different operation: the region is matched against
//! image placements read from the PDF object graph, so no renderer is bound.
//! Core replaces the image samples under the same object id and reports the
//! stored stream length before and after.
//!
//! FR-101's `--find` scans extracted text with the same renderer seam. It only
//! proposes; `--confirm` resolves ids back to boxes and sends those boxes to
//! FR-99. An id is therefore a confirmation of a scan result, never a box the
//! command line invented.

use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::source::SourceKey;
use libellus_core::traits::TextProvider;
use libellus_core::{
    covering_rect, scan_candidates, select_candidates, verify, ErrorCode, ImageRedactionRefusal,
    ImageRedactionSpec, PdfRect, RedactionRefusal, RedactionSpec, IMAGE_REDACTION_LIMITATION,
    REDACTION_LIMITATION, CANDIDATE_LIMITATION,
};
use libellus_render::Renderer;

use crate::args::RedactArgs;
use crate::cmd::{
    at_page, parse, parse_page_spec, read_bytes, render_unavailable_error, write_model,
};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, CandidateReport, RedactApplyReport, RedactCandidatesReport,
    RedactImageApplyReport, RedactVerifyReport, RectReport, Failure, REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, EngineError, CommandResult};

pub fn run(args: &RedactArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let page_count = count_as_u32(parse(&bytes)?.page_count());

    if args.find.is_some() {
        return find_run(args, page_count, &bytes);
    }

    let page = args
        .page
        .ok_or_else(|| Failure::usage("redact needs --page <number>."))?;
    let index = parse_page_spec(&page.to_string(), page_count)?
        .first()
        .copied()
        .ok_or_else(|| Failure::usage("redact needs exactly one page."))?;
    let rect = args
        .rect
        .ok_or_else(|| Failure::usage("redact needs --rect \"llx,lly,urx,ury\"."))?;
    let requested = PdfRect::new(rect[0], rect[1], rect[2], rect[3]);
    if !requested.is_finite() || !requested.is_normalized() || requested.width() <= 0.0 || requested.height() <= 0.0 {
        let refusal = if args.image_pixels {
            ImageRedactionRefusal::InvalidRect
        } else {
            RedactionRefusal::InvalidRect
        };
        return Err(Failure::engine(
            EngineError::new(ErrorCode::Unsupported)
                .with_message(refusal.message())
                .with_detail(refusal.code()),
        ));
    }

    if args.image_pixels {
        return image_run(args, page, requested);
    }

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), &bytes, None)?;

    if args.verify {
        return verify_run(args, page, &renderer, &key, requested);
    }
    apply_run(args, &renderer, &key, index, page, requested)
}

/// FR-101 scan and confirmation path.
fn find_run(args: &RedactArgs, page_count: u32, bytes: &[u8]) -> CommandResult {
    let kinds = args
        .find
        .as_ref()
        .ok_or_else(|| Failure::usage("redact --find needs a kind list."))?;
    let pages: Vec<u32> = match args.pages.as_deref() {
        Some(spec) => parse_page_spec(spec, page_count)?
            .into_iter()
            .map(|index| one_based(index as usize))
            .collect(),
        None => (1..=page_count).collect(),
    };

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), bytes, None)?;
    let scan = scan_candidates(&renderer, &key, &pages, kinds)?;
    let source_path = args.input.to_string_lossy().into_owned();
    let kinds_text: Vec<String> = kinds.iter().map(|kind| kind.as_str().to_string()).collect();

    if args.dry_run {
        let report = RedactCandidatesReport {
            schema_version: REPORT_SCHEMA_VERSION,
            source: source_path,
            mode: "dry-run".to_string(),
            output: None,
            kinds: kinds_text,
            pages,
            candidates: scan.candidates.iter().map(CandidateReport::of).collect(),
            confirmed: Vec::new(),
            pages_without_text: scan.pages_without_text,
            removed_operators: 0,
            written: false,
            limitation: CANDIDATE_LIMITATION.to_string(),
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    let ids = args
        .confirm
        .as_ref()
        .ok_or_else(|| Failure::usage("redact --find needs --dry-run or --confirm <ids>."))?;
    let selected = select_candidates(&scan, ids)?;
    let output = args.output.as_ref().ok_or_else(|| {
        Failure::usage("redact --find --confirm needs -o <out>; it never overwrites its input.")
    })?;
    let materialisation = Materialisation {
        redactions: selected
            .iter()
            .map(|candidate| RedactionSpec {
                page: candidate.page,
                rect: candidate.box_,
            })
            .collect(),
        ..Materialisation::default()
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let written = write_model(
        &model,
        context.store_mut(),
        output,
        args.force,
        &materialisation,
    )?;
    let removed_operators = materialisation
        .redaction_reports
        .borrow()
        .iter()
        .fold(0u32, |total, report| {
            total.saturating_add(report.removed_operators)
        });
    let actual = written
        .as_ref()
        .map(|written| written.path.clone())
        .unwrap_or_else(|| output.to_string_lossy().into_owned());

    let report = RedactCandidatesReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: source_path,
        mode: "apply".to_string(),
        output: Some(actual),
        kinds: kinds_text,
        pages,
        candidates: scan.candidates.iter().map(CandidateReport::of).collect(),
        confirmed: selected.iter().map(CandidateReport::of).collect(),
        pages_without_text: scan.pages_without_text,
        removed_operators,
        written: written.is_some(),
        limitation: CANDIDATE_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

/// FR-100 apply path. It binds no renderer: placement comes from `/Resources`.
fn image_run(args: &RedactArgs, page: u32, requested: PdfRect) -> CommandResult {
    let output = args.output.as_ref().ok_or_else(|| {
        Failure::usage("redact --image-pixels --apply needs -o <out>; it never overwrites its input.")
    })?;

    let materialisation = Materialisation {
        image_redactions: vec![ImageRedactionSpec {
            page,
            rect: requested,
        }],
        ..Materialisation::default()
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let written = write_model(
        &model,
        context.store_mut(),
        output,
        args.force,
        &materialisation,
    )?;
    let report = materialisation
        .image_redaction_reports
        .borrow()
        .first()
        .cloned()
        .ok_or_else(|| {
            Failure::engine(
                EngineError::new(ErrorCode::Internal)
                    .with_message("The write did not report the applied image redaction."),
            )
        })?;
    let actual = written
        .as_ref()
        .map(|written| written.path.clone())
        .unwrap_or_else(|| output.to_string_lossy().into_owned());

    let report = RedactImageApplyReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: actual,
        page: report.page,
        requested_rect: RectReport::of(requested),
        name: report.name,
        object: report.object,
        width: report.width,
        height: report.height,
        painted_pixels: report.painted_pixels,
        stored_before: report.stored_before,
        stored_after: report.stored_after,
        resolution: report.resolution,
        written: written.is_some(),
        limitation: IMAGE_REDACTION_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn apply_run(
    args: &RedactArgs,
    renderer: &Renderer,
    key: &SourceKey,
    index: u32,
    page: u32,
    requested: PdfRect,
) -> CommandResult {
    let lines = renderer
        .extract(key, index)
        .map_err(|error| at_page(error, index as usize))?;
    let removed_rect = covering_rect(requested, &lines).ok_or_else(|| {
        Failure::engine(
            EngineError::new(ErrorCode::Unsupported)
                .with_message(RedactionRefusal::NoText.message())
                .with_detail(RedactionRefusal::NoText.code()),
        )
    })?;

    let output = args.output.as_ref().ok_or_else(|| {
        Failure::usage("redact --apply needs -o <out>; a redaction never overwrites its input.")
    })?;
    let materialisation = Materialisation {
        redactions: vec![RedactionSpec {
            page,
            rect: removed_rect,
        }],
        ..Materialisation::default()
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let written = write_model(
        &model,
        context.store_mut(),
        output,
        args.force,
        &materialisation,
    )?;
    let report = materialisation
        .redaction_reports
        .borrow()
        .first()
        .copied()
        .ok_or_else(|| {
            Failure::engine(
                EngineError::new(ErrorCode::Internal)
                    .with_message("The write did not report the applied redaction."),
            )
        })?;
    let actual = written
        .as_ref()
        .map(|written| written.path.clone())
        .unwrap_or_else(|| output.to_string_lossy().into_owned());

    let report = RedactApplyReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: actual,
        page: report.page,
        requested_rect: RectReport::of(requested),
        removed_rect: RectReport::of(report.rect),
        removed_operators: report.removed_operators,
        written: written.is_some(),
        limitation: REDACTION_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn verify_run(
    args: &RedactArgs,
    page: u32,
    renderer: &Renderer,
    key: &SourceKey,
    requested: PdfRect,
) -> CommandResult {
    let survivors = verify(renderer, key, page, requested)?;
    let survivor_count = u32::try_from(survivors.len()).unwrap_or(u32::MAX);
    let verified = survivors.is_empty();
    let report = RedactVerifyReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: args.input.to_string_lossy().into_owned(),
        page,
        rect: RectReport::of(requested),
        survivor_count,
        survivors,
        verified,
        limitation: REDACTION_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)?;
    } else {
        emit_text(&report.human())?;
    }

    if verified {
        Ok(())
    } else {
        Err(Failure::engine(
            EngineError::new(ErrorCode::Unsupported)
                .with_message(format!(
                    "Re-extraction found {survivor_count} glyph(s) in the redacted region."
                ))
                .with_detail("remaining_text"),
        ))
    }
}
