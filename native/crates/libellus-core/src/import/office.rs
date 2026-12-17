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
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::ConverterNotConfigured => format!(
                "No Office converter is configured. Name a converter binary in the `{CONVERTER_SETTING_KEY}` setting, or pass --converter <path>."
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
