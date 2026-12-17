//! FR-109: run the user's converter and write its PDF through the atomic
//! write path.
//!
//! One process, one argument vector, no shell. The converter writes into the
//! caller's scratch directory rather than the destination, so a converter that
//! fails or writes something that is not a PDF never touches a file the user
//! already has. Only after the output parses as a PDF with at least one page
//! does [`atomic::write`] place it at the destination under the caller's
//! collision policy.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use super::office::{ConverterSpec, ImportRefusal, OfficeFormat};
use crate::error::{io_error, CoreResult};
use crate::pdf::atomic::{self, CollisionPolicy, Written};
use crate::pdf::load;

static WORK_SERIAL: AtomicU64 = AtomicU64::new(0);

/// How much of the converter's stderr reaches the report.
const STDERR_LIMIT: usize = 4000;

/// What the import did. One report per run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeImportReport {
    pub format: String,
    pub input: String,
    pub converter: String,
    /// The converter's own exit code, when it had one.
    pub exit_code: Option<i32>,
    /// The converter's stderr, trimmed and capped at [`STDERR_LIMIT`] chars.
    pub stderr: String,
    pub pages: u32,
    pub bytes: usize,
}

/// The report and the file that was actually written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOutcome {
    pub report: OfficeImportReport,
    pub written: Written,
}

/// Converts `input` with `converter` and writes the result at `dest`.
///
/// `work_root` is a scratch directory the caller owns; the intermediate file
/// the converter writes lives there and is removed before this returns.
pub fn convert_office(
    input: &Path,
    format: OfficeFormat,
    converter: &ConverterSpec,
    dest: &Path,
    policy: CollisionPolicy,
    work_root: &Path,
) -> CoreResult<ImportOutcome> {
    if !input.is_file() {
        return Err(ImportRefusal::InputMissing {
            path: input.display().to_string(),
        }
        .error());
    }

    std::fs::create_dir_all(work_root).map_err(|error| io_error(error, work_root))?;
    let intermediate = intermediate_path(work_root);
    // A stale file from a killed run would look like converter output.
    let _ = std::fs::remove_file(&intermediate);

    let output = Command::new(converter.program())
        .arg(input)
        .arg(&intermediate)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    let output = match output {
        Ok(output) => output,
        Err(error) => {
            let _ = std::fs::remove_file(&intermediate);
            return Err(ImportRefusal::ConverterNotRunnable {
                path: converter.program().display().to_string(),
                reason: error.to_string(),
            }
            .error());
        }
    };

    let stderr = capped(&String::from_utf8_lossy(&output.stderr), STDERR_LIMIT);
    if !output.status.success() {
        let _ = std::fs::remove_file(&intermediate);
        return Err(ImportRefusal::ConverterFailed {
            exit_code: output.status.code(),
            stderr,
        }
        .error());
    }

    let bytes = match std::fs::read(&intermediate) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ImportRefusal::ConverterNoOutput.error());
        }
        Err(error) => {
            let _ = std::fs::remove_file(&intermediate);
            return Err(io_error(error, &intermediate));
        }
    };
    let _ = std::fs::remove_file(&intermediate);

    if let Err(error) = load::sniff(&bytes) {
        return Err(ImportRefusal::ConverterOutputNotPdf {
            reason: error.message,
        }
        .error());
    }
    let pages = match load::load_bytes(&bytes, None) {
        Ok(context) => context.page_count(),
        Err(error) => {
            return Err(ImportRefusal::ConverterOutputNotPdf {
                reason: error.message,
            }
            .error());
        }
    };
    if pages == 0 {
        return Err(ImportRefusal::ConverterOutputEmpty.error());
    }
    let pages = u32::try_from(pages).unwrap_or(u32::MAX);

    let written = atomic::write(dest, &bytes, policy)?.ok_or_else(|| {
        ImportRefusal::DestinationSkipped {
            path: dest.display().to_string(),
        }
        .error()
    })?;

    let report = OfficeImportReport {
        format: format.as_str().to_string(),
        input: input.display().to_string(),
        converter: converter.program().display().to_string(),
        exit_code: output.status.code(),
        stderr,
        pages,
        bytes: bytes.len(),
    };
    Ok(ImportOutcome { report, written })
}

fn intermediate_path(root: &Path) -> PathBuf {
    let serial = WORK_SERIAL.fetch_add(1, Ordering::Relaxed);
    root.join(format!(
        "office-import-{}-{serial}.pdf",
        std::process::id()
    ))
}

/// Trims `text` and caps it at `limit` characters without splitting one.
pub fn capped(text: &str, limit: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= limit {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(limit).collect();
    out.push_str("... (truncated)");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "libellus-core-import-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        dir
    }

    #[test]
    fn stderr_is_trimmed_and_capped_on_a_character_boundary() {
        assert_eq!(capped("  hello \n", 10), "hello");
        let long = "é".repeat(20);
        let cut = capped(&long, 5);
        assert!(cut.starts_with("ééééé"));
        assert!(cut.ends_with("(truncated)"));
    }

    #[test]
    fn a_missing_input_is_refused_before_anything_is_spawned() {
        let dir = temp_dir("input");
        let converter_path = dir.join("converter.txt");
        std::fs::write(&converter_path, b"x").expect("temp file");
        let spec = ConverterSpec::new(&converter_path).expect("accepted");

        let error = convert_office(
            &dir.join("absent.docx"),
            OfficeFormat::Docx,
            &spec,
            &dir.join("out.pdf"),
            CollisionPolicy::KeepBoth,
            &dir.join("work"),
        )
        .err()
        .expect("refused");

        assert_eq!(error.detail.as_deref(), Some("input_missing"));
        assert!(!dir.join("out.pdf").exists());
    }

    #[test]
    fn a_converter_that_cannot_start_is_refused_and_writes_nothing() {
        let dir = temp_dir("notrunnable");
        let input = dir.join("report.docx");
        std::fs::write(&input, b"not really a docx").expect("temp input");
        // A text file is accepted as an existing path but is not an executable
        // image, so the OS refuses to start it on every supported platform.
        let converter_path = dir.join("converter.txt");
        std::fs::write(&converter_path, b"not a binary").expect("temp file");
        let spec = ConverterSpec::new(&converter_path).expect("accepted");

        let error = convert_office(
            &input,
            OfficeFormat::Docx,
            &spec,
            &dir.join("out.pdf"),
            CollisionPolicy::KeepBoth,
            &dir.join("work"),
        )
        .err()
        .expect("refused");

        assert_eq!(error.detail.as_deref(), Some("converter_not_runnable"));
        assert!(!dir.join("out.pdf").exists());
    }
}
