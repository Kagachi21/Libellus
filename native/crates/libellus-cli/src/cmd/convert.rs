//! `convert <file> --format pptx|docx|xlsx|tiff -o <out>` — one raster slide
//! per page, editable text flow, proposed table structure from the FR-92 model,
//! or one multi-page TIFF. `convert --image <file.png> -o <out.pdf>` is the
//! other direction (FR-62): a saved image becomes a one-page PDF.
//!
//! The renderer is required for all four document formats, unlike structural
//! commands: a slide is pixels and a paragraph model needs extracted glyph boxes,
//! so a machine without pdfium gets the shared exit-78 reason instead of an
//! empty package. The core package writers never see pdfium; they receive
//! `RasterImage` values or `Block` values through the renderer's traits.
//! `--image` needs no renderer: the PNG is decoded by the core and written
//! through `images_to_pdf`, the same entry point scanner pages use.

use std::path::Path;

use libellus_core::docx;
use libellus_core::error::ErrorCode;
use libellus_core::geom::Rotation;
use libellus_core::layout as model;
use libellus_core::pdf::atomic::{write as write_bytes, CollisionPolicy};
use libellus_core::pdf::xobject::InputImage;
use libellus_core::pptx;
use libellus_core::source::SourceKey;
use libellus_core::table;
use libellus_core::traits::PageRasterizer;
use libellus_core::ExportFormat;
use libellus_core::xlsx;
use libellus_render::Renderer;

use crate::args::ConvertArgs;
use crate::cmd::{
    at_page, parse, parse_page_spec, read_bytes, render_unavailable_error,
};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, join_pages, ConvertImageReport, DocxReport, Failure, PptxReport,
    TiffReport, XlsxReport, REPORT_SCHEMA_VERSION,
};
use crate::{one_based, CommandResult, EngineError};

pub fn run(args: &ConvertArgs) -> CommandResult {
    if let Some(image) = &args.image {
        return image_run(args, image);
    }

    let bytes = read_bytes(&args.input)?;
    let page_count = crate::count_as_u32(parse(&bytes)?.page_count());
    let selection = match &args.pages {
        Some(text) => parse_page_spec(text, page_count)?,
        None => (0..page_count).collect(),
    };
    if selection.is_empty() {
        return Err(Failure::engine(
            EngineError::new(ErrorCode::EmptyPlan)
                .with_message("The document has no pages, so there is nothing to export."),
        ));
    }

    let renderer = Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), &bytes, None)?;

    // The parser validated this against core's format list, so the spellings
    // here are variants rather than a second set of string literals.
    let format = ExportFormat::parse(&args.format).ok_or_else(|| {
        Failure::engine(EngineError::new(ErrorCode::InvalidPlan).with_message(
            "The export format was not recognised after parsing, so nothing was written.",
        ))
    })?;
    match format {
        ExportFormat::Docx => return docx_run(args, &renderer, &key, &selection),
        ExportFormat::Xlsx => return xlsx_run(args, &renderer, &key, &selection),
        ExportFormat::Tiff => return tiff_run(args, &renderer, &key, &selection),
        ExportFormat::Pptx => {}
        other => {
            return Err(Failure::engine(EngineError::new(ErrorCode::Unsupported).with_message(
                format!("`convert` has no CLI report for {}.", other.label()),
            )))
        }
    }

    let mut images = Vec::with_capacity(selection.len());
    for index in &selection {
        let image = renderer
            .rasterize(&key, *index, args.dpi, Rotation::R0)
            .map_err(|error| at_page(error, *index as usize))?;
        images.push(image);
    }

    let export = pptx::write(&images, args.dpi)?;
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let written = write_bytes(&args.output, &export.bytes, policy)?
        .ok_or_else(|| Failure::engine(EngineError::new(ErrorCode::Internal)
            .with_message("No output path was resolved for the PPTX export.")))?;

    let mut warnings = Vec::new();
    if !export.slides_with_other_size.is_empty() {
        warnings.push(format!(
            "Slides {} have a different raster size and are stretched to the first slide.",
            join_pages(&export.slides_with_other_size)
        ));
    }

    let report = PptxReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: written.path.to_string_lossy().into_owned(),
        format: args.format.clone(),
        dpi: args.dpi,
        slide_count: crate::count_as_u32(images.len()),
        slide_width_px: export.slide_width_px,
        slide_height_px: export.slide_height_px,
        pages: selection.iter().map(|index| one_based(*index as usize)).collect(),
        warnings,
        written: true,
        text_not_editable: pptx::TEXT_NOT_EDITABLE.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

/// FR-95. The renderer is bound only as a `TextProvider`; this function does
/// not group glyphs into lines and does not attempt to restore page geometry.
fn docx_run(
    args: &ConvertArgs,
    renderer: &Renderer,
    key: &SourceKey,
    selection: &[u32],
) -> CommandResult {
    let mut layouts = Vec::with_capacity(selection.len());
    for index in selection {
        let page = model::page(renderer, key, *index)
            .map_err(|error| at_page(error, *index as usize))?;
        layouts.push(page.blocks);
    }

    let export = docx::write(&layouts)?;
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let written = write_bytes(&args.output, &export.bytes, policy)?.ok_or_else(|| {
        Failure::engine(EngineError::new(ErrorCode::Internal)
            .with_message("No output path was resolved for the DOCX export."))
    })?;

    let report = DocxReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: written.path.to_string_lossy().into_owned(),
        format: args.format.clone(),
        page_count: export.pages,
        block_count: export.blocks,
        paragraph_count: export.paragraphs,
        pages: selection.iter().map(|index| one_based(*index as usize)).collect(),
        written: true,
        layout_not_reconstructed: docx::LAYOUT_NOT_RECONSTRUCTED.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

/// FR-62. One saved image becomes one PDF page through `images_to_pdf` — the
/// same entry point scanner pages and captured screenshots use. The PNG is
/// decoded by the core; there is no second PDF writer and no second encoder
/// in this command.
fn image_run(args: &ConvertArgs, image_path: &Path) -> CommandResult {
    let bytes = read_bytes(image_path)?;
    let image = InputImage::from_bytes(bytes)?;
    let image_format = image.format().to_string();
    let width_px = image.width();
    let height_px = image.height();
    let raster = image.to_raster()?;

    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let context = Context::new()?;
    let written = libellus_core::images_to_pdf(
        &[raster],
        args.dpi,
        &args.output,
        policy,
        context.scratch(),
    )?
    .ok_or_else(|| {
        Failure::engine(EngineError::new(ErrorCode::Internal)
            .with_message("No output path was resolved for the image import."))
    })?;

    let report = ConvertImageReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: image_path.to_string_lossy().into_owned(),
        output: written.path.to_string_lossy().into_owned(),
        image_format,
        dpi: args.dpi,
        width_px,
        height_px,
        page_count: 1,
        written: true,
        limitation: libellus_core::IMAGE_PDF_LIMITATION.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

/// FR-60. One multi-page TIFF from the same rasterizer and DPI the PPTX path
/// uses; the encoder is `libellus_core::export::tiff`, not a second renderer.
fn tiff_run(
    args: &ConvertArgs,
    renderer: &Renderer,
    key: &SourceKey,
    selection: &[u32],
) -> CommandResult {
    let mut images = Vec::with_capacity(selection.len());
    for index in selection {
        let image = renderer
            .rasterize(key, *index, args.dpi, Rotation::R0)
            .map_err(|error| at_page(error, *index as usize))?;
        images.push(image);
    }

    let export = libellus_core::export::tiff::write(&images, args.dpi)?;
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let written = write_bytes(&args.output, &export.bytes, policy)?.ok_or_else(|| {
        Failure::engine(EngineError::new(ErrorCode::Internal)
            .with_message("No output path was resolved for the TIFF export."))
    })?;

    let report = TiffReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: written.path.to_string_lossy().into_owned(),
        format: args.format.clone(),
        dpi: args.dpi,
        file_count: export.file_count,
        ifd_count: export.ifd_count,
        width_px: export.width_px,
        height_px: export.height_px,
        pages: selection.iter().map(|index| one_based(*index as usize)).collect(),
        warnings: export.warnings,
        written: true,
        limitation: libellus_core::TIFF_LIMITATION.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

/// FR-96. Detection and XLSX writing are two core functions over the same
/// blocks; this function does no geometry of its own.
fn xlsx_run(
    args: &ConvertArgs,
    renderer: &Renderer,
    key: &SourceKey,
    selection: &[u32],
) -> CommandResult {
    let mut layouts = Vec::with_capacity(selection.len());
    for index in selection {
        let page = model::page(renderer, key, *index)
            .map_err(|error| at_page(error, *index as usize))?;
        layouts.push(page.blocks);
    }

    let found = table::detect(&layouts)?;
    let export = xlsx::write(&found)?;
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let written = write_bytes(&args.output, &export.bytes, policy)?.ok_or_else(|| {
        Failure::engine(EngineError::new(ErrorCode::Internal)
            .with_message("No output path was resolved for the XLSX export."))
    })?;

    let report = XlsxReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: written.path.to_string_lossy().into_owned(),
        format: args.format.clone(),
        page_count: export.sheets,
        table_count: export.tables,
        row_count: export.rows,
        column_count: export.columns,
        untabulated_blocks: export.untabulated_blocks,
        pages: selection.iter().map(|index| one_based(*index as usize)).collect(),
        written: true,
        detection_is_a_suggestion: table::TABLE_DETECTION_LIMITATION.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
