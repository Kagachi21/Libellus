//! Batch runs: one operation across a list of files (FR-70).
//!
//! The loop belongs to the surface that runs it — the CLI's `batch` command and
//! the app's Batch dialog each own their loop — because the two differ in what
//! they can batch (the CLI also batches OCR and watermark) and in how they stop
//! (the CLI runs one process over every file; the app drives one file per job so
//! a failed file can be reported and the next still runs). What must not be
//! written twice lives here: which formats a batch convert has a writer for, how
//! an output name is derived from an input, and the sentences a refusal and a
//! finished batch carry.

use std::path::Path;

use crate::compress::CompressSpec;
use crate::export::job::ExportFormat;
use crate::limits::{EXPORT_DPI_MAX, EXPORT_DPI_MIN};

/// The formats the batch converter has a writer for.
///
/// Text wrappers and per-page images stay out: a batch converts one document
/// into one other document, and a format that writes one file per page would
/// turn one input row into many files with no single destination to report.
pub const BATCH_CONVERT_FORMATS: [ExportFormat; 4] = [
    ExportFormat::Docx,
    ExportFormat::Xlsx,
    ExportFormat::Tiff,
    ExportFormat::Pptx,
];

/// The sentence a batch surface carries.
pub const BATCH_LIMITATION: &str = "A batch runs one operation across every listed file. Each input gets its own result row and a failed file does not stop the files after it. Cancel stops after the file in progress; files already written are left in place. Existing files at the destination are kept under a new name, never overwritten.";

/// One operation a batch runs on each input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchOp {
    Convert { format: ExportFormat, dpi: u16 },
    Compress { spec: CompressSpec },
}

impl BatchOp {
    /// Validates a convert operation.
    ///
    /// The sentence for a format with no writer is the one the CLI's batch
    /// prints, so a user who tries `txt` in either surface is told the same
    /// thing.
    pub fn convert(format: ExportFormat, dpi: u16) -> Result<Self, String> {
        if !BATCH_CONVERT_FORMATS.contains(&format) {
            return Err(format!(
                "The batch converter has no writer for {}.",
                format.label()
            ));
        }
        if !(EXPORT_DPI_MIN..=EXPORT_DPI_MAX).contains(&dpi) {
            return Err(format!(
                "{dpi} is not a raster resolution. Use {EXPORT_DPI_MIN} to {EXPORT_DPI_MAX} DPI."
            ));
        }
        Ok(BatchOp::Convert { format, dpi })
    }

    /// Validates a compress operation through the same `CompressSpec::validate`
    /// the Tools dialog uses.
    pub fn compress(spec: CompressSpec) -> Result<Self, String> {
        spec.validate().map_err(|error| error.message)?;
        Ok(BatchOp::Compress { spec })
    }

    /// The CLI spelling of the operation.
    pub fn name(self) -> &'static str {
        match self {
            BatchOp::Convert { .. } => "convert",
            BatchOp::Compress { .. } => "compress",
        }
    }

    /// The extension each output file takes.
    pub fn extension(self) -> &'static str {
        match self {
            BatchOp::Convert { format, .. } => format.extension(),
            BatchOp::Compress { .. } => "pdf",
        }
    }

    /// The one line a surface shows for the chosen operation.
    pub fn label(self) -> String {
        match self {
            BatchOp::Convert { format, dpi } => format!("{} at {dpi} DPI", format.label()),
            BatchOp::Compress { spec } => format!(
                "Compress, {} preset, quality {}",
                spec.preset.as_str(),
                spec.quality()
            ),
        }
    }
}

/// The file name an operation gives `input` inside an output folder.
///
/// Same rule as the CLI's batch: the input's stem with the operation's
/// extension, and `output` when the input has no stem to offer.
pub fn output_name(input: &Path, extension: &str) -> String {
    let stem = input
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "output".to_string());
    format!("{stem}.{extension}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::CompressPreset;

    #[test]
    fn a_batch_convert_accepts_only_formats_with_a_writer() {
        assert!(BatchOp::convert(ExportFormat::Docx, 150).is_ok());
        assert!(BatchOp::convert(ExportFormat::Xlsx, 150).is_ok());
        assert!(BatchOp::convert(ExportFormat::Tiff, 150).is_ok());
        assert!(BatchOp::convert(ExportFormat::Pptx, 150).is_ok());

        let refused = BatchOp::convert(ExportFormat::Txt, 150).expect_err("no text batch writer");
        assert_eq!(refused, "The batch converter has no writer for Plain text.");
        assert!(BatchOp::convert(ExportFormat::Png, 150).is_err());
        assert!(BatchOp::convert(ExportFormat::Docx, 20).is_err());
        assert!(BatchOp::convert(ExportFormat::Docx, 601).is_err());
    }

    #[test]
    fn a_batch_compress_uses_the_same_validation_as_the_tools_dialog() {
        let valid = CompressSpec {
            preset: CompressPreset::Web,
            image_quality: Some(60),
        };
        assert!(BatchOp::compress(valid).is_ok());
        assert!(BatchOp::compress(CompressSpec::new(CompressPreset::Archive)).is_ok());

        let refused = CompressSpec {
            preset: CompressPreset::Web,
            image_quality: Some(0),
        };
        assert!(BatchOp::compress(refused).is_err());
    }

    #[test]
    fn an_output_name_keeps_the_stem_and_takes_the_extension() {
        assert_eq!(output_name(Path::new("dir/report.pdf"), "pptx"), "report.pptx");
        assert_eq!(output_name(Path::new("report"), "pdf"), "report.pdf");
        assert_eq!(output_name(Path::new(""), "pdf"), "output.pdf");
    }

    #[test]
    fn an_operation_names_itself_and_its_extension() {
        let convert = BatchOp::convert(ExportFormat::Pptx, 150).expect("valid");
        assert_eq!(convert.name(), "convert");
        assert_eq!(convert.extension(), "pptx");
        assert_eq!(convert.label(), "Presentation at 150 DPI");

        let compress = BatchOp::compress(CompressSpec {
            preset: CompressPreset::Print,
            image_quality: None,
        })
        .expect("valid");
        assert_eq!(compress.name(), "compress");
        assert_eq!(compress.extension(), "pdf");
        assert_eq!(compress.label(), "Compress, print preset, quality 80");
    }
}
