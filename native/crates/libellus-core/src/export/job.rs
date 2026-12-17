//! The export job model shared by the GUI and the headless CLI.
//!
//! One [`ExportSpec`] names the pages, the format and the destination. The
//! renderer is not named here: [`prepare`] takes the two core seams, so the GUI
//! can run it on its pdfium-owning worker and the CLI can run it on its own
//! renderer. Nothing in this module opens a file. Encoding ends in memory and
//! the caller hands the resulting files to the one atomic byte writer.
//!
//! Formats live here rather than in two dialogs for the same reason dates and
//! page ranges do: a second list is a list that drifts. `TextFormat` stays the
//! owner of the four text wrappers; this enum is the outer selector.

use std::path::{Path, PathBuf};

use jpeg_encoder::{ColorType, Encoder as JpegEncoder};

use crate::docx;
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::export::text::{render as render_text, TextFormat, TEXT_EXPORT_LIMITATION};
use crate::export::tiff::{write as write_tiff, TIFF_LIMITATION};
use crate::job::{CancelToken, JobId, Phase, Progress};
use crate::limits::{EXPORT_DPI_MAX, EXPORT_DPI_MIN};
use crate::pdf::atomic::CollisionPolicy;
use crate::pptx;
use crate::source::SourceKey;
use crate::table;
use crate::traits::{PageRasterizer, RasterImage, TextProvider};
use crate::xlsx;
use crate::{layout, Rotation};

/// The sentence a PNG export result carries.
pub const PNG_EXPORT_LIMITATION: &str = "PNG export writes one RGBA8 PNG file per selected page at the requested DPI. The page's transparency is kept in the alpha channel.";

/// The sentence a JPEG export result carries.
pub const JPEG_EXPORT_LIMITATION: &str = "JPEG export writes one baseline JPEG file per selected page at the requested DPI and quality. Transparency is flattened onto white because JPEG has no alpha channel.";

/// One output format the conversion dialog can queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Txt,
    Markdown,
    Rtf,
    Html,
    Png,
    Jpeg,
    Tiff,
    Docx,
    Xlsx,
    Pptx,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 10] = [
        ExportFormat::Txt,
        ExportFormat::Markdown,
        ExportFormat::Rtf,
        ExportFormat::Html,
        ExportFormat::Png,
        ExportFormat::Jpeg,
        ExportFormat::Tiff,
        ExportFormat::Docx,
        ExportFormat::Xlsx,
        ExportFormat::Pptx,
    ];

    /// Parses the spelling used by the CLI, so a typed value means the same in
    /// both surfaces.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "txt" | "text" => Some(Self::Txt),
            "md" | "markdown" => Some(Self::Markdown),
            "rtf" => Some(Self::Rtf),
            "html" | "htm" => Some(Self::Html),
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "tiff" => Some(Self::Tiff),
            "docx" => Some(Self::Docx),
            "xlsx" => Some(Self::Xlsx),
            "pptx" => Some(Self::Pptx),
            _ => None,
        }
    }

    /// The CLI spelling. `const` so the CLI's supported-format array is built
    /// from these names rather than repeating them as string literals.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Markdown => "md",
            Self::Rtf => "rtf",
            Self::Html => "html",
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Tiff => "tiff",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
        }
    }

    pub fn extension(self) -> &'static str {
        self.as_str()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Txt => "Plain text",
            Self::Markdown => "Markdown",
            Self::Rtf => "Rich text",
            Self::Html => "HTML",
            Self::Png => "PNG images",
            Self::Jpeg => "JPEG images",
            Self::Tiff => "Multi-page TIFF",
            Self::Docx => "Word document",
            Self::Xlsx => "Spreadsheet",
            Self::Pptx => "Presentation",
        }
    }

    /// True when one page becomes one file in a destination folder.
    pub fn is_per_page(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg)
    }

    /// True when the format needs rendered pixels rather than extracted text.
    pub fn needs_raster(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg | Self::Tiff | Self::Pptx)
    }

    /// The limitation sentence shown before the export runs.
    pub fn limitation(self) -> &'static str {
        match self {
            Self::Txt | Self::Markdown | Self::Rtf | Self::Html => TEXT_EXPORT_LIMITATION,
            Self::Png => PNG_EXPORT_LIMITATION,
            Self::Jpeg => JPEG_EXPORT_LIMITATION,
            Self::Tiff => TIFF_LIMITATION,
            Self::Docx => docx::LAYOUT_NOT_RECONSTRUCTED,
            Self::Xlsx => table::TABLE_DETECTION_LIMITATION,
            Self::Pptx => pptx::TEXT_NOT_EDITABLE,
        }
    }

    fn text_format(self) -> Option<TextFormat> {
        match self {
            Self::Txt => Some(TextFormat::Txt),
            Self::Markdown => Some(TextFormat::Markdown),
            Self::Rtf => Some(TextFormat::Rtf),
            Self::Html => Some(TextFormat::Html),
            _ => None,
        }
    }
}

/// One source page in the order the reader sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportPage {
    pub key: SourceKey,
    pub index: u32,
    /// Plan rotation. The renderer composes it with the source's own `/Rotate`.
    pub rotation: Rotation,
}

impl ExportPage {
    pub fn new(key: SourceKey, index: u32, rotation: Rotation) -> Self {
        Self {
            key,
            index,
            rotation,
        }
    }
}

/// A validated export request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSpec {
    pub format: ExportFormat,
    /// A file path for single-file formats, a folder for PNG and JPEG.
    pub destination: PathBuf,
    /// Used as the stem of per-page image filenames.
    pub stem: String,
    pub pages: Vec<ExportPage>,
    pub dpi: u16,
    /// Used only by JPEG. `1..=100`, with 85 as the dialog default.
    pub jpeg_quality: u8,
    pub policy: CollisionPolicy,
}

impl ExportSpec {
    /// Checks the values that are independent of the filesystem. The dialog
    /// checks the destination separately, because only the UI owns that text.
    pub fn validate(&self) -> CoreResult<()> {
        if self.pages.is_empty() {
            return Err(CoreError::new(ErrorCode::EmptyPlan).with_message(
                "There are no pages to export, so no output was prepared.",
            ));
        }
        if self.destination.as_os_str().is_empty() {
            return Err(CoreError::new(ErrorCode::InvalidPlan)
                .with_message("Type an export destination."));
        }
        if self.format.needs_raster()
            && !(EXPORT_DPI_MIN..=EXPORT_DPI_MAX).contains(&self.dpi)
        {
            return Err(CoreError::new(ErrorCode::Unsupported).with_message(format!(
                "The DPI must be between {EXPORT_DPI_MIN} and {EXPORT_DPI_MAX}, and {} was given.",
                self.dpi
            )));
        }
        if self.format == ExportFormat::Jpeg && !(1..=100).contains(&self.jpeg_quality) {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("JPEG quality must be a whole number from 1 to 100."));
        }
        Ok(())
    }
}

/// One file the job thread must write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFile {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub policy: CollisionPolicy,
}

/// Encoded output, before any file is touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedExport {
    pub files: Vec<ExportFile>,
    pub pages: u32,
    pub note: Option<String>,
}

/// Renders `spec` through the two core seams.
///
/// `text` and `raster` are separate references because no combined trait is
/// needed: DOCX and XLSX read only the first, PPTX and TIFF only the second, and
/// the caller already owns a renderer that implements both.
pub fn prepare(
    text: &dyn TextProvider,
    raster: &dyn PageRasterizer,
    spec: &ExportSpec,
    job: JobId,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> CoreResult<PreparedExport> {
    spec.validate()?;
    let total = spec.pages.len() as u32;
    progress(Progress::new(job, Phase::Reading, 0, total));

    if let Some(format) = spec.format.text_format() {
        return prepare_text(text, spec, job, format, cancel, progress);
    }

    match spec.format {
        ExportFormat::Docx => {
            let layouts = page_layouts(text, spec, job, cancel, progress)?;
            let export = docx::write(&layouts)?;
            Ok(single(spec, export.bytes, docx::LAYOUT_NOT_RECONSTRUCTED))
        }
        ExportFormat::Xlsx => {
            let layouts = page_layouts(text, spec, job, cancel, progress)?;
            let found = table::detect(&layouts)?;
            let export = xlsx::write(&found)?;
            Ok(single(spec, export.bytes, table::TABLE_DETECTION_LIMITATION))
        }
        ExportFormat::Tiff => {
            let images = page_rasters(raster, spec, job, Phase::Rasterising, cancel, progress)?;
            let export = write_tiff(&images, spec.dpi)?;
            Ok(single(spec, export.bytes, TIFF_LIMITATION))
        }
        ExportFormat::Pptx => {
            let images = page_rasters(raster, spec, job, Phase::Rasterising, cancel, progress)?;
            let export = pptx::write(&images, spec.dpi)?;
            Ok(single(spec, export.bytes, pptx::TEXT_NOT_EDITABLE))
        }
        ExportFormat::Png => {
            let mut files = Vec::with_capacity(spec.pages.len());
            for (done, page) in spec.pages.iter().enumerate() {
                check_cancel(cancel)?;
                let image = raster.rasterize(&page.key, page.index, spec.dpi, page.rotation)?;
                let bytes = crate::pdf::xobject::encode_png(&image)?;
                files.push(ExportFile {
                    path: page_path(&spec.destination, &spec.stem, done + 1, total as usize, "png"),
                    bytes,
                    policy: spec.policy,
                });
                progress(Progress::new(
                    job,
                    Phase::Encoding,
                    done as u32 + 1,
                    total,
                ));
            }
            Ok(PreparedExport {
                files,
                pages: total,
                note: Some(PNG_EXPORT_LIMITATION.to_string()),
            })
        }
        ExportFormat::Jpeg => {
            let mut files = Vec::with_capacity(spec.pages.len());
            for (done, page) in spec.pages.iter().enumerate() {
                check_cancel(cancel)?;
                let image = raster.rasterize(&page.key, page.index, spec.dpi, page.rotation)?;
                let bytes = encode_jpeg(&image, spec.jpeg_quality)?;
                files.push(ExportFile {
                    path: page_path(&spec.destination, &spec.stem, done + 1, total as usize, "jpg"),
                    bytes,
                    policy: spec.policy,
                });
                progress(Progress::new(
                    job,
                    Phase::Encoding,
                    done as u32 + 1,
                    total,
                ));
            }
            Ok(PreparedExport {
                files,
                pages: total,
                note: Some(JPEG_EXPORT_LIMITATION.to_string()),
            })
        }
        ExportFormat::Txt
        | ExportFormat::Markdown
        | ExportFormat::Rtf
        | ExportFormat::Html => {
            Err(CoreError::new(ErrorCode::Internal)
                .with_message("A text export did not take the text path."))
        }
    }
}

fn prepare_text(
    provider: &dyn TextProvider,
    spec: &ExportSpec,
    job: JobId,
    format: TextFormat,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> CoreResult<PreparedExport> {
    let mut pages = Vec::with_capacity(spec.pages.len());
    for (done, page) in spec.pages.iter().enumerate() {
        check_cancel(cancel)?;
        let lines = provider.extract(&page.key, page.index)?;
        let text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        pages.push(text);
        progress(Progress::new(
            job,
            Phase::Reading,
            done as u32 + 1,
            spec.pages.len() as u32,
        ));
    }
    let rendered = render_text(&pages, format);
    Ok(single(
        spec,
        rendered.into_bytes(),
        TEXT_EXPORT_LIMITATION,
    ))
}

fn page_layouts(
    provider: &dyn TextProvider,
    spec: &ExportSpec,
    job: JobId,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> CoreResult<Vec<Vec<layout::Block>>> {
    let mut layouts = Vec::with_capacity(spec.pages.len());
    for (done, page) in spec.pages.iter().enumerate() {
        check_cancel(cancel)?;
        layouts.push(layout::page(provider, &page.key, page.index)?.blocks);
        progress(Progress::new(
            job,
            Phase::Reading,
            done as u32 + 1,
            spec.pages.len() as u32,
        ));
    }
    Ok(layouts)
}

fn page_rasters(
    raster: &dyn PageRasterizer,
    spec: &ExportSpec,
    job: JobId,
    phase: Phase,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> CoreResult<Vec<RasterImage>> {
    let mut images = Vec::with_capacity(spec.pages.len());
    for (done, page) in spec.pages.iter().enumerate() {
        check_cancel(cancel)?;
        images.push(raster.rasterize(
            &page.key,
            page.index,
            spec.dpi,
            page.rotation,
        )?);
        progress(Progress::new(
            job,
            phase,
            done as u32 + 1,
            spec.pages.len() as u32,
        ));
    }
    Ok(images)
}

fn single(spec: &ExportSpec, bytes: Vec<u8>, note: &'static str) -> PreparedExport {
    PreparedExport {
        files: vec![ExportFile {
            path: spec.destination.clone(),
            bytes,
            policy: spec.policy,
        }],
        pages: spec.pages.len() as u32,
        note: Some(note.to_string()),
    }
}

fn check_cancel(cancel: &CancelToken) -> CoreResult<()> {
    if cancel.should_stop() {
        return Err(CoreError::new(ErrorCode::Cancelled)
            .with_message("The export was cancelled before any file was written."));
    }
    Ok(())
}

/// `{stem}_p{nnn}.{ext}`, zero-padded to the width of the page count.
pub fn page_path(directory: &Path, stem: &str, page: usize, count: usize, extension: &str) -> PathBuf {
    let width = count.max(1).to_string().len();
    directory.join(format!("{stem}_p{page:0width$}.{extension}"))
}

/// Flattens RGBA onto white and encodes baseline JPEG through the one JPEG
/// encoder in the workspace.
fn encode_jpeg(image: &RasterImage, quality: u8) -> CoreResult<Vec<u8>> {
    if !image.is_consistent() {
        return Err(CoreError::new(ErrorCode::Internal).with_message(
            "A page raster could not be encoded as JPEG because its pixels do not match its dimensions.",
        ));
    }
    let width = u16::try_from(image.width).map_err(|_| {
        CoreError::new(ErrorCode::TooLarge)
            .with_message("A page is wider than a baseline JPEG can address.")
    })?;
    let height = u16::try_from(image.height).map_err(|_| {
        CoreError::new(ErrorCode::TooLarge)
            .with_message("A page is taller than a baseline JPEG can address.")
    })?;
    let mut rgb = Vec::with_capacity(image.width as usize * image.height as usize * 3);
    for pixel in image.pixels.chunks_exact(4) {
        let alpha = u32::from(pixel[3]);
        for channel in pixel[..3].iter() {
            let value = (u32::from(*channel) * alpha + 255 * (255 - alpha)) / 255;
            rgb.push(value as u8);
        }
    }
    let mut out = Vec::new();
    JpegEncoder::new(&mut out, quality)
        .encode(&rgb, width, height, ColorType::Rgb)
        .map_err(|error| {
            CoreError::new(ErrorCode::Unsupported)
                .with_message("A rendered page could not be encoded as JPEG.")
                .with_detail(error.to_string())
        })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_export_format_parses_and_prints_itself() {
        for format in ExportFormat::ALL {
            assert_eq!(ExportFormat::parse(format.as_str()), Some(format));
            assert!(!format.label().is_empty());
            assert!(!format.limitation().is_empty());
        }
        assert_eq!(ExportFormat::parse("jpeg"), Some(ExportFormat::Jpeg));
        assert_eq!(ExportFormat::parse("pdf"), None);
    }

    #[test]
    fn only_image_formats_write_one_file_per_page() {
        for format in ExportFormat::ALL {
            let expected = matches!(format, ExportFormat::Png | ExportFormat::Jpeg);
            assert_eq!(format.is_per_page(), expected, "{format:?}");
        }
    }

    #[test]
    fn page_names_are_zero_padded_to_the_width_of_the_count() {
        assert_eq!(page_path(Path::new("out"), "report", 1, 12, "png"), Path::new("out/report_p01.png"));
        assert_eq!(page_path(Path::new("out"), "report", 12, 12, "jpg"), Path::new("out/report_p12.jpg"));
        assert_eq!(page_path(Path::new("out"), "report", 1, 1, "png"), Path::new("out/report_p1.png"));
    }

    #[test]
    fn a_quality_outside_the_jpeg_range_is_refused() {
        let spec = ExportSpec {
            format: ExportFormat::Jpeg,
            destination: PathBuf::from("out"),
            stem: "report".to_string(),
            pages: vec![ExportPage::new(SourceKey::default(), 0, Rotation::R0)],
            dpi: 150,
            jpeg_quality: 101,
            policy: CollisionPolicy::KeepBoth,
        };
        assert!(spec.validate().is_err());
    }
}
