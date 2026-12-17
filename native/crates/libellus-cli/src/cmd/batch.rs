//! `batch --job convert|compress|watermark|ocr --files … --out <dir/>` — FR-70.
//!
//! One operation runs across a list of files. Every input gets exactly one
//! record in the report, whether it succeeded or failed, and a failed file does
//! not stop the files after it. The per-file work is a [`BatchJob`], and that is
//! also what `action run` replays (FR-71), so a recorded plan and a batch share
//! one executor rather than two copies that could drift.
//!
//! Every write still goes through the single write path: the PDF jobs build a
//! `Materialisation` and call `write_model`; convert builds its package and
//! hands the bytes to `pdf::atomic::write`. Nothing here assembles a PDF.
//!
//! Cancel is checked at each file boundary. A cancelled batch removes the files
//! this run created — tracked from each write's `created` flag, so a file that
//! already existed is never deleted (QA-03) — and still reports every file it
//! processed before stopping.

use std::path::{Path, PathBuf};

use libellus_core::compress::{CompressPreset, CompressSpec};
use libellus_core::docx;
use libellus_core::error::ErrorCode;
use libellus_core::font_subset::FontFace;
use libellus_core::geom::Rotation;
use libellus_core::job::CancelToken;
use libellus_core::layout as model;
use libellus_core::ocr::{self, OcrLayerSpec};
use libellus_core::overlay;
use libellus_core::pdf::atomic::{write as write_bytes, CollisionPolicy};
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::pptx;
use libellus_core::source::SourceKey;
use libellus_core::table;
use libellus_core::traits::PageRasterizer;
use libellus_core::ExportFormat;
use libellus_core::xlsx;
use libellus_core::TextProvider;
use libellus_render::Renderer;

use crate::args::{BatchArgs, WatermarkContent, WatermarkJobSpec, CONVERT_FORMATS};
use crate::cmd::{
    at_page, parse, parse_page_spec, read_bytes, render_unavailable_error, write_model,
};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, BatchFileReport, BatchReport, Failure, BATCH_LIMITATION,
    REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, CommandResult, EngineError};

/// One operation a batch or a recorded action can run.
///
/// The constructors are the single validation site: the argument parser, the
/// action-plan reader and the batch runner all build a `BatchJob` through them,
/// so "a DPI of 20 is refused" is stated once rather than three times.
#[derive(Debug, Clone)]
pub enum BatchJob {
    Convert {
        format: String,
        dpi: u16,
    },
    Compress {
        preset: String,
        image_quality: Option<u8>,
    },
    Watermark(WatermarkJobSpec),
    Ocr {
        page: u32,
        font_file: PathBuf,
        font: String,
        show_layer: bool,
    },
}

impl BatchJob {
    pub(crate) fn convert(format: &str, dpi: u16) -> Result<Self, String> {
        let format = format.to_ascii_lowercase();
        let parsed = ExportFormat::parse(&format)
            .filter(|candidate| CONVERT_FORMATS.contains(candidate))
            .ok_or_else(|| {
                let supported = CONVERT_FORMATS
                    .iter()
                    .map(|candidate| candidate.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("`{format}` is not an export format. Supported: {supported}.")
            })?;
        let format = parsed.as_str().to_string();
        if !(libellus_core::limits::EXPORT_DPI_MIN..=libellus_core::limits::EXPORT_DPI_MAX)
            .contains(&dpi)
        {
            return Err(format!(
                "`{dpi}` is not a raster resolution. Use {} to {} DPI.",
                libellus_core::limits::EXPORT_DPI_MIN,
                libellus_core::limits::EXPORT_DPI_MAX
            ));
        }
        Ok(BatchJob::Convert { format, dpi })
    }

    pub(crate) fn compress(preset: &str, image_quality: Option<u8>) -> Result<Self, String> {
        let parsed = CompressPreset::parse(preset).ok_or_else(|| {
            format!("`{preset}` is not a compression preset. Use web, print or archive.")
        })?;
        let spec = CompressSpec {
            preset: parsed,
            image_quality,
        };
        spec.validate().map_err(|error| error.message)?;
        Ok(BatchJob::Compress {
            preset: parsed.as_str().to_string(),
            image_quality,
        })
    }

    pub(crate) fn watermark(spec: WatermarkJobSpec) -> Result<Self, String> {
        spec.validate()?;
        Ok(BatchJob::Watermark(spec))
    }

    pub(crate) fn ocr(
        page: u32,
        font_file: PathBuf,
        font: &str,
        show_layer: bool,
    ) -> Result<Self, String> {
        if page == 0 {
            return Err("page numbers start at 1, and 0 was given.".to_string());
        }
        if font.trim().is_empty() {
            return Err("--font cannot be empty.".to_string());
        }
        if font_file.as_os_str().is_empty() {
            return Err("--font-file cannot be empty.".to_string());
        }
        Ok(BatchJob::Ocr {
            page,
            font_file,
            font: font.to_string(),
            show_layer,
        })
    }

    pub(crate) fn name(&self) -> &'static str {
        match self {
            BatchJob::Convert { .. } => "convert",
            BatchJob::Compress { .. } => "compress",
            BatchJob::Watermark(_) => "watermark",
            BatchJob::Ocr { .. } => "ocr",
        }
    }

    pub(crate) fn extension(&self) -> &str {
        match self {
            BatchJob::Convert { format, .. } => format.as_str(),
            BatchJob::Compress { .. } | BatchJob::Watermark(_) | BatchJob::Ocr { .. } => "pdf",
        }
    }
}

/// The state a batch keeps across its files.
///
/// A Bates counter lives here, not in a job: one job runs on every file, and
/// resetting the counter per file is the obvious wrong answer for an exhibit
/// bundle (PLAN T-40). Nothing else needs cross-file state today.
#[derive(Debug, Default)]
pub(crate) struct BatchState {
    bates: Option<overlay::BatesCounter>,
}

impl BatchState {
    pub(crate) fn for_job(job: &BatchJob) -> Self {
        match job {
            BatchJob::Watermark(spec) => match &spec.content {
                WatermarkContent::Bates { start_at, .. } => Self {
                    bates: Some(overlay::BatesCounter::new(*start_at)),
                },
                _ => Self::default(),
            },
            _ => Self::default(),
        }
    }
}

/// What one file produced: the path actually written, whether this run created
/// it, and a line describing the result.
pub(crate) struct BatchOutcome {
    pub output: String,
    pub created: bool,
    pub note: String,
}

/// The file name a job gives `input` inside an output directory.
pub(crate) fn output_name(input: &Path, extension: &str) -> String {
    let stem = input
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "output".to_string());
    format!("{stem}.{extension}")
}

/// Runs `job` on `input` and writes the result to `dest`.
pub(crate) fn apply(
    job: &BatchJob,
    input: &Path,
    dest: &Path,
    force: bool,
    state: &mut BatchState,
) -> Result<BatchOutcome, Failure> {
    match job {
        BatchJob::Convert { format, dpi } => convert_one(input, dest, force, format, *dpi),
        BatchJob::Compress {
            preset,
            image_quality,
        } => compress_one(input, dest, force, preset, *image_quality),
        BatchJob::Watermark(spec) => watermark_one(input, dest, force, spec, state),
        BatchJob::Ocr {
            page,
            font_file,
            font,
            show_layer,
        } => ocr_one(input, dest, force, *page, font_file, font, *show_layer),
    }
}

pub fn run(args: &BatchArgs) -> CommandResult {
    let cancel = CancelToken::new();
    run_with_cancel(args, &cancel)
}

/// The batch loop with an explicit cancel token, so a caller (or a test) can
/// stop it at a file boundary without a second implementation of the loop.
pub fn run_with_cancel(args: &BatchArgs, cancel: &CancelToken) -> CommandResult {
    let out_dir = args.out.clone();
    if let Err(error) = std::fs::create_dir_all(&out_dir) {
        return Err(Failure::from(error));
    }

    let mut created: Vec<PathBuf> = Vec::new();
    let mut results: Vec<BatchFileReport> = Vec::new();
    let mut cancelled = false;
    let mut state = BatchState::for_job(&args.job);

    for input in &args.files {
        if cancel.should_stop() {
            cancelled = true;
            break;
        }
        let dest = out_dir.join(output_name(input, args.job.extension()));
        match apply(&args.job, input, &dest, args.force, &mut state) {
            Ok(outcome) => {
                if outcome.created {
                    created.push(PathBuf::from(&outcome.output));
                }
                results.push(BatchFileReport::ok(input, outcome.output, outcome.note));
            }
            Err(failure) => results.push(BatchFileReport::failed(input, &failure)),
        }
    }

    if cancelled {
        // Only paths whose write reported `created`: a file the user already
        // had is never deleted by a cancel (QA-03).
        for path in created.iter().rev() {
            let _ = std::fs::remove_file(path);
        }
    }

    let succeeded = results.iter().filter(|result| result.is_ok()).count();
    let failed = results.len().saturating_sub(succeeded);
    let report = BatchReport {
        schema_version: REPORT_SCHEMA_VERSION,
        job: args.job.name().to_string(),
        out_dir: out_dir.to_string_lossy().into_owned(),
        total: count_as_u32(args.files.len()),
        succeeded: count_as_u32(succeeded),
        failed: count_as_u32(failed),
        cancelled,
        results,
        limitation: BATCH_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn convert_one(
    input: &Path,
    dest: &Path,
    force: bool,
    format: &str,
    dpi: u16,
) -> Result<BatchOutcome, Failure> {
    let bytes = read_bytes(input)?;
    let page_count = count_as_u32(parse(&bytes)?.page_count());
    if page_count == 0 {
        return Err(Failure::engine(
            EngineError::new(ErrorCode::EmptyPlan)
                .with_message("The document has no pages, so there is nothing to export."),
        ));
    }

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(input);
    renderer.open_source(key.clone(), &bytes, None)?;
    let policy = if force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };

    let parsed = ExportFormat::parse(format).ok_or_else(|| {
        Failure::engine(
            EngineError::new(ErrorCode::InvalidPlan)
                .with_message("The batch export format was not recognised, so nothing was written."),
        )
    })?;
    let (export_bytes, note) = match parsed {
        ExportFormat::Docx => {
            let mut layouts = Vec::with_capacity(page_count as usize);
            for index in 0..page_count {
                let page = model::page(&renderer, &key, index)
                    .map_err(|error| at_page(error, index as usize))?;
                layouts.push(page.blocks);
            }
            let export = docx::write(&layouts)?;
            (
                export.bytes,
                format!(
                    "docx, {} page(s), {} paragraph(s)",
                    export.pages, export.paragraphs
                ),
            )
        }
        ExportFormat::Xlsx => {
            let mut layouts = Vec::with_capacity(page_count as usize);
            for index in 0..page_count {
                let page = model::page(&renderer, &key, index)
                    .map_err(|error| at_page(error, index as usize))?;
                layouts.push(page.blocks);
            }
            let found = table::detect(&layouts)?;
            let export = xlsx::write(&found)?;
            (
                export.bytes,
                format!("xlsx, {} table(s), {} row(s)", export.tables, export.rows),
            )
        }
        ExportFormat::Tiff => {
            let mut images = Vec::with_capacity(page_count as usize);
            for index in 0..page_count {
                let image = renderer
                    .rasterize(&key, index, dpi, Rotation::R0)
                    .map_err(|error| at_page(error, index as usize))?;
                images.push(image);
            }
            let export = libellus_core::export::tiff::write(&images, dpi)?;
            (
                export.bytes,
                format!(
                    "tiff, {} file(s), {} IFD(s) at {dpi} DPI",
                    export.file_count, export.ifd_count
                ),
            )
        }
        ExportFormat::Pptx => {
            let mut images = Vec::with_capacity(page_count as usize);
            for index in 0..page_count {
                let image = renderer
                    .rasterize(&key, index, dpi, Rotation::R0)
                    .map_err(|error| at_page(error, index as usize))?;
                images.push(image);
            }
            let export = pptx::write(&images, dpi)?;
            (
                export.bytes,
                format!("pptx, {} slide(s) at {dpi} DPI", images.len()),
            )
        }
        other => {
            return Err(Failure::engine(EngineError::new(ErrorCode::Unsupported).with_message(
                format!("The batch converter has no writer for {}.", other.label()),
            )))
        }
    };

    let written = write_bytes(dest, &export_bytes, policy)?.ok_or_else(|| {
        Failure::engine(
            EngineError::new(ErrorCode::Internal)
                .with_message("No output path was resolved for the converted file."),
        )
    })?;
    Ok(BatchOutcome {
        output: written.path.to_string_lossy().into_owned(),
        created: written.created,
        note,
    })
}

fn compress_one(
    input: &Path,
    dest: &Path,
    force: bool,
    preset: &str,
    image_quality: Option<u8>,
) -> Result<BatchOutcome, Failure> {
    let parsed = CompressPreset::parse(preset).ok_or_else(|| {
        Failure::usage(format!(
            "`{preset}` is not a compression preset. Use web, print or archive."
        ))
    })?;
    let spec = CompressSpec {
        preset: parsed,
        image_quality,
    };
    spec.validate()?;

    let mut context = Context::new()?;
    let source = context.open(input)?;
    let model = identity(&[source]);
    let materialisation = Materialisation {
        compress: Some(spec),
        ..Materialisation::default()
    };
    let written = write_model(&model, context.store_mut(), dest, force, &materialisation)?;

    let (output, created) = match &written {
        Some(written) => (written.path.clone(), written.created),
        None => (dest.to_string_lossy().into_owned(), false),
    };
    let note = match materialisation.compress_reports.borrow().first() {
        Some(report) => format!(
            "{} preset, quality {}, {} image(s) re-encoded, {} downsampled",
            report.preset, report.quality, report.images_reencoded, report.images_downsampled
        ),
        None => format!("{} preset", parsed.as_str()),
    };
    Ok(BatchOutcome {
        output,
        created,
        note,
    })
}

fn watermark_one(
    input: &Path,
    dest: &Path,
    force: bool,
    job: &WatermarkJobSpec,
    state: &mut BatchState,
) -> Result<BatchOutcome, Failure> {
    let mut context = Context::new()?;
    let source = context.open(input)?;
    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());
    let resolved = crate::cmd::watermark::resolve(job, page_count, state.bates.as_ref())?;

    let materialisation = Materialisation {
        overlays: resolved.overlays.clone(),
        date: resolved.date.clone(),
        ..Materialisation::default()
    };
    let written = write_model(&model, context.store_mut(), dest, force, &materialisation)?;

    // A Bates batch advances one counter once per stamped page, so the second
    // file continues where the first stopped (PLAN T-40).
    if let (Some(counter), Some(highest)) = (state.bates.as_mut(), resolved.highest_page) {
        counter.advance_past(highest);
    }

    let (output, created) = match &written {
        Some(written) => (written.path.clone(), written.created),
        None => (dest.to_string_lossy().into_owned(), false),
    };
    let note = match &job.content {
        WatermarkContent::Text(text) => {
            format!("watermark \"{text}\" on {} page(s)", resolved.pages.len())
        }
        WatermarkContent::Stamp { kind, .. } => {
            format!("{kind} stamp \"{}\" on {} page(s)", resolved.text, resolved.pages.len())
        }
        WatermarkContent::Image { .. } => {
            format!("image stamp \"{}\" on {} page(s)", resolved.text, resolved.pages.len())
        }
        WatermarkContent::HeaderFooter { .. } => {
            format!("header/footer block on {} page(s)", resolved.pages.len())
        }
        WatermarkContent::Bates { .. } => {
            format!("bates \"{}\" on {} page(s)", resolved.text, resolved.pages.len())
        }
    };
    Ok(BatchOutcome {
        output,
        created,
        note,
    })
}

#[allow(clippy::too_many_arguments)]
fn ocr_one(
    input: &Path,
    dest: &Path,
    force: bool,
    page: u32,
    font_file: &Path,
    font: &str,
    show_layer: bool,
) -> Result<BatchOutcome, Failure> {
    let bytes = read_bytes(input)?;
    let page_count = count_as_u32(parse(&bytes)?.page_count());
    let index = parse_page_spec(&page.to_string(), page_count)?
        .first()
        .copied()
        .ok_or_else(|| Failure::usage("ocr needs exactly one page."))?;

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(input);
    renderer.open_source(key.clone(), &bytes, None)?;
    let lines = renderer
        .extract(&key, index)
        .map_err(|error| Failure::engine(at_page(error, index as usize)))?;
    let words = ocr::words_from_lines(&lines);
    let spec = OcrLayerSpec {
        page,
        words,
        face: FontFace {
            name: font.to_string(),
            path: font_file.to_path_buf(),
        },
        show_layer,
    };

    let materialisation = Materialisation {
        ocr_layers: vec![spec],
        ..Materialisation::default()
    };
    let mut context = Context::new()?;
    let source = context.open(input)?;
    let model = identity(&[source]);
    let written = write_model(&model, context.store_mut(), dest, force, &materialisation)?;
    let applied = materialisation
        .ocr_layer_reports
        .borrow()
        .first()
        .cloned()
        .ok_or_else(|| {
            Failure::engine(
                EngineError::new(ErrorCode::Internal)
                    .with_message("The OCR layer was not applied, so there is nothing to report."),
            )
        })?;
    let (output, created) = match &written {
        Some(written) => (written.path.clone(), written.created),
        None => (dest.to_string_lossy().into_owned(), false),
    };
    Ok(BatchOutcome {
        output,
        created,
        note: format!(
            "OCR layer on page {} ({} word(s), {})",
            applied.page,
            applied.words,
            if applied.render_mode == 3 {
                "invisible"
            } else {
                "visible"
            }
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_validates_its_own_parameters_once() {
        assert!(BatchJob::convert("pptx", 150).is_ok());
        assert!(BatchJob::convert("pdf", 150).is_err());
        assert!(BatchJob::convert("pptx", 20).is_err());
        assert!(BatchJob::compress("web", Some(60)).is_ok());
        assert!(BatchJob::compress("fast", None).is_err());
        assert!(BatchJob::compress("web", Some(0)).is_err());
        assert!(BatchJob::watermark(spec("DRAFT", "centre", 20.0, 24.0)).is_ok());
        assert!(BatchJob::watermark(spec("DRAFT", "nowhere", 20.0, 24.0)).is_err());
        assert!(BatchJob::watermark(spec("", "centre", 20.0, 24.0)).is_err());
        assert!(BatchJob::watermark(spec("DRAFT", "centre", 120.0, 24.0)).is_err());
        assert!(BatchJob::ocr(1, PathBuf::from("face.ttf"), "Face", false).is_ok());
        assert!(BatchJob::ocr(0, PathBuf::from("face.ttf"), "Face", false).is_err());
        assert!(BatchJob::ocr(1, PathBuf::from("face.ttf"), "  ", false).is_err());
    }

    fn spec(text: &str, anchor: &str, opacity: f64, font_size: f64) -> WatermarkJobSpec {
        WatermarkJobSpec {
            content: WatermarkContent::Text(text.to_string()),
            anchor: anchor.to_string(),
            opacity,
            font_size,
            pages: None,
            date: None,
        }
    }

    #[test]
    fn a_job_names_its_output_extension() {
        let convert = BatchJob::convert("docx", 150).expect("valid");
        assert_eq!(convert.extension(), "docx");
        assert_eq!(convert.name(), "convert");
        let compress = BatchJob::compress("web", None).expect("valid");
        assert_eq!(compress.extension(), "pdf");
        assert_eq!(compress.name(), "compress");
    }

    #[test]
    fn an_output_name_keeps_the_stem_and_takes_the_extension() {
        assert_eq!(output_name(Path::new("dir/report.pdf"), "pptx"), "report.pptx");
        assert_eq!(output_name(Path::new("report"), "pdf"), "report.pdf");
        assert_eq!(output_name(Path::new(""), "pdf"), "output.pdf");
    }
}
