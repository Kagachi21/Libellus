//! `handoff <file> --page 2 --rect … --dpi 300 -o region.png` — FR-98.
//!
//! Export binds the renderer to rasterise the page, then hands the raster and
//! the page's box to core, which maps the page-space rectangle through
//! `PageTransform`, crops the region and writes the sidecar beside the PNG.
//!
//! `--place sidecar.json --file edited.png` reads the sidecar, decodes the
//! edited file through the shared input-image codec and sends one
//! `HandoffPlacement` through the single write path. Core refuses a sidecar
//! whose page changed size or rotation, and refuses a file whose pixel size
//! differs from the sidecar's rather than scaling it.

use libellus_core::handoff::{self, HandoffPlacement};
use libellus_core::pdf::atomic::{write as write_bytes, CollisionPolicy};
use libellus_core::pdf::save::Materialisation;
use libellus_core::pdf::xobject::{encode_png, InputImage};
use libellus_core::plan::identity;
use libellus_core::source::SourceKey;
use libellus_core::traits::PageRasterizer;
use libellus_core::{ErrorCode, PdfRect, Rotation, HANDOFF_LIMITATION};
use libellus_render::Renderer;

use crate::args::{HandoffArgs, HandoffMode};
use crate::cmd::{
    parse, parse_page_spec, read_bytes, render_unavailable_error, write_model,
};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, Failure, HandoffExportReport, HandoffPlaceReport, RectReport,
    REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, CommandResult, EngineError};

pub fn run(args: &HandoffArgs) -> CommandResult {
    match &args.mode {
        HandoffMode::Export { page, rect, dpi } => {
            export_run(args, *page, *rect, *dpi)
        }
        HandoffMode::Place { sidecar, file } => place_run(args, sidecar, file),
    }
}

fn export_run(args: &HandoffArgs, page: u32, rect: [f64; 4], dpi: u16) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let context = parse(&bytes)?;
    let page_count = count_as_u32(context.page_count());
    let index = parse_page_spec(&page.to_string(), page_count)?
        .first()
        .copied()
        .ok_or_else(|| Failure::usage("handoff needs exactly one page."))?;
    let inherited = context.inherited(index as usize).ok_or_else(|| {
        Failure::engine(
            EngineError::new(ErrorCode::Damaged)
                .with_message("The page could not be read, so no region was exported."),
        )
    })?;
    let source_box = inherited.crop_box.or(inherited.media_box).ok_or_else(|| {
        Failure::engine(
            EngineError::new(ErrorCode::Damaged)
                .with_message("The page has no box, so no region was exported."),
        )
    })?;

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), &bytes, None)?;
    let info = renderer.page_box(&key, index)?;
    if (info.user_unit - 1.0).abs() > 1e-9 {
        return Err(Failure::engine(
            EngineError::new(ErrorCode::Unsupported)
                .with_message("The page declares a /UserUnit other than 1, which this build does not scale for.")
                .with_detail("user_unit"),
        ));
    }
    let page_box = PdfRect::new(
        source_box.llx,
        source_box.lly,
        source_box.llx + info.width_pt,
        source_box.lly + info.height_pt,
    );
    let requested = PdfRect::new(rect[0], rect[1], rect[2], rect[3]);
    let raster = renderer.rasterize(&key, index, dpi, Rotation::R0)?;
    let exported = handoff::export(page, requested, dpi, page_box, info.rotation, &raster)?;

    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let png = encode_png(&exported.image)?;
    let written_png = write_bytes(&args.output, &png, policy)?.ok_or_else(|| {
        Failure::engine(
            EngineError::new(ErrorCode::Internal)
                .with_message("No output path was resolved for the handoff region."),
        )
    })?;
    let sidecar_path = written_png.path.with_extension("json");
    let sidecar_text = handoff::sidecar_json(&exported.sidecar)?;
    let written_sidecar = write_bytes(&sidecar_path, sidecar_text.as_bytes(), policy)?
        .ok_or_else(|| {
            Failure::engine(
                EngineError::new(ErrorCode::Internal)
                    .with_message("No output path was resolved for the handoff sidecar."),
            )
        })?;

    let report = HandoffExportReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: written_png.path.to_string_lossy().into_owned(),
        sidecar: written_sidecar.path.to_string_lossy().into_owned(),
        page: exported.sidecar.page,
        rect: RectReport::of(requested),
        dpi: exported.sidecar.dpi,
        page_width_pt: exported.sidecar.page_width_pt,
        page_height_pt: exported.sidecar.page_height_pt,
        rotation: exported.sidecar.rotation,
        pixel_width: exported.sidecar.pixel_width,
        pixel_height: exported.sidecar.pixel_height,
        written: true,
        limitation: HANDOFF_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn place_run(
    args: &HandoffArgs,
    sidecar_path: &std::path::Path,
    file: &std::path::Path,
) -> CommandResult {
    let sidecar_text = std::fs::read_to_string(sidecar_path)?;
    let sidecar = handoff::parse_sidecar(&sidecar_text)?;
    let image = InputImage::from_bytes(read_bytes(file)?)?;
    let materialisation = Materialisation {
        handoffs: vec![HandoffPlacement { sidecar, image }],
        ..Materialisation::default()
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let written = write_model(
        &model,
        context.store_mut(),
        &args.output,
        args.force,
        &materialisation,
    )?;
    let report = materialisation
        .handoff_reports
        .borrow()
        .first()
        .cloned()
        .ok_or_else(|| {
            Failure::engine(
                EngineError::new(ErrorCode::Internal)
                    .with_message("The write did not report the placed handoff image."),
            )
        })?;
    let output = written
        .as_ref()
        .map(|written| written.path.clone())
        .unwrap_or_else(|| args.output.to_string_lossy().into_owned());

    let report = HandoffPlaceReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output,
        page: report.page,
        rect: RectReport::of(PdfRect::new(
            report.rect[0],
            report.rect[1],
            report.rect[2],
            report.rect[3],
        )),
        dpi: report.dpi,
        pixel_width: report.pixel_width,
        pixel_height: report.pixel_height,
        image_object: report.image_object,
        resource_name: report.resource_name,
        format: report.format,
        written: written.is_some(),
        limitation: HANDOFF_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
