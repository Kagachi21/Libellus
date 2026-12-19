//! FR-109: the converter contract for Office import.
//!
//! Libellus does not convert Office files itself. The user names a converter
//! binary, and this module decides what a valid name is. Two rules are
//! enforced here and nowhere else: the name is a path, not a command line, and
//! the binary must exist before anything is spawned. Spawning itself lives in
//! [`super::convert`], which passes an argument vector and never a shell.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, CoreResult, ErrorCode};

/// The settings key that names the converter binary. A surface that reports
/// "no converter" quotes this key so the reader knows where to set it.
pub const CONVERTER_SETTING_KEY: &str = "import.converter";

pub const OFFICE_FORMATS: [&str; 3] = ["docx", "xlsx", "pptx"];

/// The supported list as a sentence fragment, derived from [`OFFICE_FORMATS`]
/// so a format added there is named here without a second edit.
fn supported_sentence() -> String {
    let upper: Vec<String> = OFFICE_FORMATS
        .iter()
        .map(|format| format.to_ascii_uppercase())
        .collect();
    match upper.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// The one honest statement about what an Office import is.
pub const IMPORT_LIMITATION: &str = "Libellus does not convert Office files itself. The converter is a binary the user names, run as `<converter> <input> <output.pdf>` with an argument vector and no shell. The file it writes is checked to be a PDF with at least one page and then written through the same atomic write path as every other output. No converter is bundled and none is downloaded; the converter's own fidelity is its own.";

/// Characters that would turn a path into a command line in a shell. A path
/// containing one is refused rather than quoted, because quoting is what a
/// shell does and this product does not use one.
///
/// Parentheses are allowed: `C:\Program Files (x86)\…` is a real Windows path
/// and cannot be mistaken for a command there when nothing invokes a shell.
pub const REFUSED_CONVERTER_CHARACTERS: [char; 13] = [
    '&', '|', ';', '<', '>', '`', '$', '^', '%', '!', '"', '\'', '\n',
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeFormat {
    Docx,
    Xlsx,
    Pptx,
}

impl OfficeFormat {
    /// The three formats FR-109 converts, in the order a dialog lists them.
    pub const ALL: [OfficeFormat; 3] = [Self::Docx, Self::Xlsx, Self::Pptx];

    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim().trim_start_matches('.');
        if trimmed.eq_ignore_ascii_case("docx") {
            Some(Self::Docx)
        } else if trimmed.eq_ignore_ascii_case("xlsx") {
            Some(Self::Xlsx)
        } else if trimmed.eq_ignore_ascii_case("pptx") {
            Some(Self::Pptx)
        } else {
            None
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
        }
    }

    /// The format's name as a person reads it: the application and the
    /// extension a file of this format carries.
    pub fn label(self) -> &'static str {
        match self {
            Self::Docx => "Word document (.docx)",
            Self::Xlsx => "Excel workbook (.xlsx)",
            Self::Pptx => "PowerPoint presentation (.pptx)",
        }
    }

    /// Resolves the format of `path` from its extension.
    ///
    /// A supported extension yields the format. A known Office extension this
    /// build does not convert — legacy binary formats, macro-enabled formats,
    /// OpenDocument and RTF — is refused with a sentence naming what the file
    /// is and which supported extension to save it as. Anything else is
    /// refused as not an Office file. Nothing is opened or read here.
    pub fn from_path(path: &Path) -> Result<Self, ImportRefusal> {
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .trim_start_matches('.')
            .to_ascii_lowercase();
        if let Some(format) = Self::parse(&extension) {
            return Ok(format);
        }
        if let Some(kind) = UnsupportedOfficeKind::from_extension(&extension) {
            return Err(ImportRefusal::UnsupportedOfficeFormat {
                path: path.display().to_string(),
                kind,
            });
        }
        Err(ImportRefusal::NotAnOfficeFile {
            path: path.display().to_string(),
            extension,
        })
    }
}

/// An Office-family format this build does not convert.
///
/// One variant per family and era so the refusal sentence can say what the
/// file actually is, and which supported extension to save it as, rather than
/// a generic "unsupported".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsupportedOfficeKind {
    /// `.doc`, `.dot` — Word 97-2003 binary.
    WordLegacy,
    /// `.docm`, `.dotm` — macro-enabled Word.
    WordMacro,
    /// `.xls`, `.xlt` — Excel 97-2003 binary.
    ExcelLegacy,
    /// `.xlsm`, `.xltm`, `.xlsb` — macro-enabled or binary Excel.
    ExcelMacro,
    /// `.ppt`, `.pot`, `.pps` — PowerPoint 97-2003 binary.
    PowerPointLegacy,
    /// `.pptm`, `.potm`, `.ppsm` — macro-enabled PowerPoint.
    PowerPointMacro,
    /// `.odt`, `.ott` — OpenDocument text.
    OpenDocumentText,
    /// `.ods`, `.ots` — OpenDocument spreadsheet.
    OpenDocumentSheet,
    /// `.odp`, `.otp` — OpenDocument presentation.
    OpenDocumentPresentation,
    /// `.rtf` — Rich Text Format.
    RichText,
}

impl UnsupportedOfficeKind {
    /// The kind a lower-case extension names, or `None` when it is not a known
    /// Office extension.
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "doc" | "dot" => Some(Self::WordLegacy),
            "docm" | "dotm" => Some(Self::WordMacro),
            "xls" | "xlt" => Some(Self::ExcelLegacy),
            "xlsm" | "xltm" | "xlsb" => Some(Self::ExcelMacro),
            "ppt" | "pot" | "pps" => Some(Self::PowerPointLegacy),
            "pptm" | "potm" | "ppsm" => Some(Self::PowerPointMacro),
            "odt" | "ott" => Some(Self::OpenDocumentText),
            "ods" | "ots" => Some(Self::OpenDocumentSheet),
            "odp" | "otp" => Some(Self::OpenDocumentPresentation),
            "rtf" => Some(Self::RichText),
            _ => None,
        }
    }

    /// What the file is, in a phrase the refusal sentence can carry.
    pub fn description(self) -> &'static str {
        match self {
            Self::WordLegacy => "a Word 97-2003 document",
            Self::WordMacro => "a macro-enabled Word document",
            Self::ExcelLegacy => "an Excel 97-2003 workbook",
            Self::ExcelMacro => "a macro-enabled Excel workbook",
            Self::PowerPointLegacy => "a PowerPoint 97-2003 presentation",
            Self::PowerPointMacro => "a macro-enabled PowerPoint presentation",
            Self::OpenDocumentText => "an OpenDocument text file",
            Self::OpenDocumentSheet => "an OpenDocument spreadsheet",
            Self::OpenDocumentPresentation => "an OpenDocument presentation",
            Self::RichText => "a Rich Text Format file",
        }
    }

    /// The supported format the file should be saved as before importing.
    pub fn target(self) -> OfficeFormat {
        match self {
            Self::WordLegacy
            | Self::WordMacro
            | Self::OpenDocumentText
            | Self::RichText => OfficeFormat::Docx,
            Self::ExcelLegacy | Self::ExcelMacro | Self::OpenDocumentSheet => OfficeFormat::Xlsx,
            Self::PowerPointLegacy
            | Self::PowerPointMacro
            | Self::OpenDocumentPresentation => OfficeFormat::Pptx,
        }
    }
}

/// The state of the converter for one format, phrased as a sentence a dialog
/// shows beside that format's name.
///
/// The sentence names the format every time. A dialog that lists all three
/// formats therefore says which one lacks a converter instead of showing one
/// banner that could be read as applying to all or none.
pub fn format_converter_sentence(format: OfficeFormat, converter: Option<&Path>) -> String {
    let Some(path) = converter.filter(|path| !path.as_os_str().is_empty()) else {
        return format!(
            "{}: no converter binary is named. Set `{CONVERTER_SETTING_KEY}` or type its path here.",
            format.label()
        );
    };
    match ConverterSpec::new(path) {
        Ok(spec) => format!(
            "{}: ready through {}.",
            format.label(),
            spec.program().display()
        ),
        Err(error) => format!("{}: {}", format.label(), error.message),
    }
}

/// The first shell metacharacter in `text`, if any.
pub fn first_shell_metacharacter(text: &str) -> Option<char> {
    text.chars()
        .find(|ch| *ch == '\r' || REFUSED_CONVERTER_CHARACTERS.contains(ch))
}

/// A validated converter binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConverterSpec {
    program: PathBuf,
}

impl ConverterSpec {
    /// Accepts a path to an existing file whose name carries no shell
    /// metacharacter. Nothing else is accepted, so a caller cannot smuggle a
    /// command line in through the converter setting.
    pub fn new(program: &Path) -> CoreResult<Self> {
        let text = program.to_string_lossy();
        if text.trim().is_empty() {
            return Err(ImportRefusal::ConverterNotConfigured.error());
        }
        if let Some(ch) = first_shell_metacharacter(&text) {
            return Err(ImportRefusal::ConverterNotAPath {
                path: text.into_owned(),
                character: ch,
            }
            .error());
        }
        if !program.is_file() {
            return Err(ImportRefusal::ConverterMissing {
                path: text.into_owned(),
            }
            .error());
        }
        Ok(Self {
            program: program.to_path_buf(),
        })
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    /// The argument vector the converter is spawned with: the input path and
    /// the output path, in that order, each one argument.
    pub fn argument_vector(&self, input: &Path, output: &Path) -> Vec<OsString> {
        vec![
            input.as_os_str().to_os_string(),
            output.as_os_str().to_os_string(),
        ]
    }
}

/// Why an Office import did not produce a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportRefusal {
    /// No converter was named. The message quotes the settings key.
    ConverterNotConfigured,
    /// The named binary is not on disk.
    ConverterMissing { path: String },
    /// The name contains a shell metacharacter, so it is a command line rather
    /// than a path.
    ConverterNotAPath { path: String, character: char },
    /// The binary exists but the OS refused to start it.
    ConverterNotRunnable { path: String, reason: String },
    /// The converter ran and exited non-zero.
    ConverterFailed { exit_code: Option<i32>, stderr: String },
    /// The converter exited zero and wrote no output file.
    ConverterNoOutput,
    /// The converter wrote a file that is not a readable PDF.
    ConverterOutputNotPdf { reason: String },
    /// The converter wrote a PDF with no pages.
    ConverterOutputEmpty,
    /// The input file is not there.
    InputMissing { path: String },
    /// The destination exists and the collision policy asked to skip it.
    DestinationSkipped { path: String },
    /// The path is not an Office file at all.
    NotAnOfficeFile { path: String, extension: String },
    /// A known Office format this build does not convert. The message names
    /// what the file is and the supported extension to save it as.
    UnsupportedOfficeFormat {
        path: String,
        kind: UnsupportedOfficeKind,
    },
}

impl ImportRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::ConverterNotConfigured => "converter_not_configured",
            Self::ConverterMissing { .. } => "converter_missing",
            Self::ConverterNotAPath { .. } => "converter_not_a_path",
            Self::ConverterNotRunnable { .. } => "converter_not_runnable",
            Self::ConverterFailed { .. } => "converter_failed",
            Self::ConverterNoOutput => "converter_no_output",
            Self::ConverterOutputNotPdf { .. } => "converter_output_not_pdf",
            Self::ConverterOutputEmpty => "converter_output_empty",
            Self::InputMissing { .. } => "input_missing",
            Self::DestinationSkipped { .. } => "destination_skipped",
            Self::NotAnOfficeFile { .. } => "not_an_office_file",
            Self::UnsupportedOfficeFormat { .. } => "unsupported_office_format",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::ConverterNotConfigured => format!(
                "No Office converter is configured. Name a converter binary in the `{CONVERTER_SETTING_KEY}` setting."
            ),
            Self::ConverterMissing { path } => format!(
                "The converter binary {path} was not found. Set `{CONVERTER_SETTING_KEY}` to a converter that exists on this machine."
            ),
            Self::ConverterNotAPath { path, character } => format!(
                "The converter {path:?} contains the shell character {character:?}, so it reads as a command line rather than a binary path. Name the binary alone; it is started with an argument vector and no shell."
            ),
            Self::ConverterNotRunnable { path, reason } => {
                format!("The converter {path} could not be started: {reason}")
            }
            Self::ConverterFailed { exit_code, stderr } => {
                let code = exit_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "no exit code".to_string());
                format!("The converter exited with {code}. Its stderr was: {stderr}")
            }
            Self::ConverterNoOutput => {
                "The converter exited successfully and wrote no output file.".to_string()
            }
            Self::ConverterOutputNotPdf { reason } => format!(
                "The converter's output is not a readable PDF: {reason}"
            ),
            Self::ConverterOutputEmpty => {
                "The converter's output is a PDF with no pages.".to_string()
            }
            Self::InputMissing { path } => format!("{path} is not there."),
            Self::DestinationSkipped { path } => format!(
                "{path} already exists and the collision policy asked to leave it alone."
            ),
            Self::NotAnOfficeFile { path, extension } => {
                let named = if extension.is_empty() {
                    format!("{path} has no file extension")
                } else {
                    format!("{path} (.{extension})")
                };
                format!(
                    "{named} is not an Office file. Office import accepts {} only.",
                    supported_sentence()
                )
            }
            Self::UnsupportedOfficeFormat { path, kind } => format!(
                "{path} is {}. Libellus converts {} only; save it as .{} first and import that file.",
                kind.description(),
                supported_sentence(),
                kind.target().as_str()
            ),
        }
    }

    pub fn error(&self) -> CoreError {
        let code = match self {
            Self::InputMissing { .. } => ErrorCode::SourceMissing,
            Self::DestinationSkipped { .. } => ErrorCode::ReadOnly,
            _ => ErrorCode::Unsupported,
        };
        CoreError::new(code)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_supported_extension_resolves_to_its_format_in_any_case() {
        assert_eq!(
            OfficeFormat::from_path(Path::new("C:////Docs////report.DOCX")),
            Ok(OfficeFormat::Docx)
        );
        assert_eq!(
            OfficeFormat::from_path(Path::new("sheet.xlsx")),
            Ok(OfficeFormat::Xlsx)
        );
        assert_eq!(
            OfficeFormat::from_path(Path::new("deck.pptx")),
            Ok(OfficeFormat::Pptx)
        );
    }

    #[test]
    fn an_unsupported_office_format_names_what_it_is_and_the_format_to_save_as() {
        let legacy = OfficeFormat::from_path(Path::new("report.doc")).expect_err("refused");
        assert_eq!(legacy.code(), "unsupported_office_format");
        let message = legacy.message();
        assert!(message.contains("Word 97-2003 document"), "{message}");
        assert!(message.contains("save it as .docx"), "{message}");
        assert!(message.contains("DOCX, XLSX and PPTX"), "{message}");

        let macro_excel =
            OfficeFormat::from_path(Path::new("book.xlsm")).expect_err("refused");
        assert!(macro_excel.message().contains("macro-enabled Excel workbook"));
        assert!(macro_excel.message().contains("save it as .xlsx"));

        let odt = OfficeFormat::from_path(Path::new("letter.odt")).expect_err("refused");
        assert!(odt.message().contains("OpenDocument text file"));
        assert!(odt.message().contains("save it as .docx"));

        let odp = OfficeFormat::from_path(Path::new("slides.odp")).expect_err("refused");
        assert!(odp.message().contains("save it as .pptx"));

        let rtf = OfficeFormat::from_path(Path::new("note.rtf")).expect_err("refused");
        assert!(rtf.message().contains("Rich Text Format"));
        assert!(rtf.message().contains("save it as .docx"));

        let legacy_ppt = OfficeFormat::from_path(Path::new("deck.pps")).expect_err("refused");
        assert!(legacy_ppt.message().contains("save it as .pptx"));
    }

    #[test]
    fn a_file_that_is_not_office_is_refused_as_such() {
        let text = OfficeFormat::from_path(Path::new("notes.txt")).expect_err("refused");
        assert_eq!(text.code(), "not_an_office_file");
        assert!(text.message().contains("(.txt) is not an Office file"), "{}", text.message());
        assert!(text.message().contains("DOCX, XLSX and PPTX"));

        let bare = OfficeFormat::from_path(Path::new("README")).expect_err("refused");
        assert!(bare.message().contains("has no file extension"));
    }

    #[test]
    fn every_format_gets_its_own_converter_sentence() {
        for format in OfficeFormat::ALL {
            let none = format_converter_sentence(format, None);
            assert!(none.starts_with(format.label()), "{none}");
            assert!(none.contains(CONVERTER_SETTING_KEY), "{none}");

            let missing = format_converter_sentence(
                format,
                Some(Path::new("definitely-not-a-converter-binary")),
            );
            assert!(missing.starts_with(format.label()), "{missing}");
            assert!(missing.contains("not found"), "{missing}");
        }
    }

    #[test]
    fn a_present_converter_reads_ready_for_each_format() {
        let path = std::env::temp_dir().join(format!(
            "libellus-import-ready-{}.txt",
            std::process::id()
        ));
        std::fs::write(&path, b"x").expect("temp file");
        for format in OfficeFormat::ALL {
            let sentence = format_converter_sentence(format, Some(&path));
            assert!(sentence.starts_with(format.label()), "{sentence}");
            assert!(sentence.contains("ready through"), "{sentence}");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn formats_parse_with_or_without_a_dot_and_in_any_case() {
        assert_eq!(OfficeFormat::parse("docx"), Some(OfficeFormat::Docx));
        assert_eq!(OfficeFormat::parse(".XLSX"), Some(OfficeFormat::Xlsx));
        assert_eq!(OfficeFormat::parse("pptx"), Some(OfficeFormat::Pptx));
        assert_eq!(OfficeFormat::parse("pdf"), None);
    }

    #[test]
    fn a_command_line_is_not_a_path() {
        assert_eq!(first_shell_metacharacter("soffice --convert"), None);
        assert_eq!(first_shell_metacharacter("convert && rm"), Some('&'));
        assert_eq!(first_shell_metacharacter("a | b"), Some('|'));
        assert_eq!(first_shell_metacharacter("a; b"), Some(';'));
        assert_eq!(first_shell_metacharacter("$(which x)"), Some('$'));
        assert_eq!(first_shell_metacharacter("`x`"), Some('`'));
        assert_eq!(first_shell_metacharacter("a\nb"), Some('\n'));
    }

    #[test]
    fn a_metacharacter_in_the_converter_is_refused_with_its_code() {
        let error = ConverterSpec::new(Path::new("converter && del x"))
            .err()
            .expect("refused");
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert_eq!(error.detail.as_deref(), Some("converter_not_a_path"));
    }

    #[test]
    fn a_missing_binary_is_refused_and_names_the_setting() {
        let error = ConverterSpec::new(Path::new("definitely-not-a-converter-binary"))
            .err()
            .expect("refused");
        assert_eq!(error.detail.as_deref(), Some("converter_missing"));
        assert!(error.message.contains(CONVERTER_SETTING_KEY));
    }

    #[test]
    fn no_converter_names_the_setting_key() {
        let error = ImportRefusal::ConverterNotConfigured.error();
        assert_eq!(error.detail.as_deref(), Some("converter_not_configured"));
        assert!(error.message.contains(CONVERTER_SETTING_KEY));
    }

    #[test]
    fn an_existing_file_without_metacharacters_is_accepted() {
        let path = std::env::temp_dir().join(format!(
            "libellus-import-converter-{}.txt",
            std::process::id()
        ));
        std::fs::write(&path, b"not a binary").expect("temp file");
        let spec = ConverterSpec::new(&path).expect("accepted");
        assert_eq!(spec.program(), path.as_path());
        let args = spec.argument_vector(Path::new("in.docx"), Path::new("out.pdf"));
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], OsString::from("in.docx"));
        assert_eq!(args[1], OsString::from("out.pdf"));
        let _ = std::fs::remove_file(&path);
    }
}
