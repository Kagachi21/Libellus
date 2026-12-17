//! The exit-code contract, the report shapes, and the two renderers.
//!
//! The invariant this module protects: **one function maps an `ErrorCode` to an
//! exit status.** `ADR-12` makes those numbers a contract, and a contract with two
//! implementations is a contract that will disagree with itself the first time a
//! variant is added — the second copy is always the one that goes stale. So
//! [`exit_code_for`] is the only `match` on `ErrorCode` in this crate that
//! produces a number, and no command module contains the word `exit`.
//!
//! The second invariant: **the JSON shape is stable.** Every report is a struct
//! with named fields and a `schemaVersion`, never a map assembled at the call
//! site, and every field is always present — a consumer must not have to tell
//! "absent" from "null" from "false". `inspect` is the acceptance instrument for
//! every structural claim in `ARCHITECTURE.md`, so its shape is the one shape in
//! this binary that other code is allowed to depend on.
//!
//! The mapping, with the reasoning for each row, because three of them are
//! judgement calls rather than transcription:
//!
//! | Code | Status | Why |
//! |---|---|---|
//! | `NotAPdf`, `Damaged`, `InvalidPlan`, `PageIndexOutOfRange`, `SourceChanged` | 65 | The input is not in the state the operation needs. |
//! | `SourceMissing` | 66 | The input the plan names is not there. |
//! | `ReadOnly`, `DiskFull` | 73 | The target cannot be written. |
//! | `Io` | 74 | The operating system failed and nothing else describes it. |
//! | `Unsupported`, `NeedsPassword`, `WrongPassword`, `Permissions`, `TooLarge`, `NoReduction` | 76 | `ADR-12` names 76 "unsupported/encrypted". This build refuses to edit an encrypted source at all (`DEVIATIONS.md` V9), so encrypted is a kind of unsupported. |
//! | `PdfiumMissing`, `PdfiumIncompatible`, `OcrModelMissing`, `OcrUnavailable`, `AiModelMissing` | 78 | `ADR-12`: a renderer or a model pack is missing. |
//! | `EmptyPlan` | 65 | A plan with no pages comes from a document with no pages — an input problem, not a command line one. **64 is reserved for what the parser refuses**, so a caller can tell a typo from a bad file. |
//! | `Cancelled` | 0 | Nothing failed and nothing was written. Unreachable in the CLI, which has no cancel gesture, but a wrong number here would be a silent lie in the one place a lie is expensive. |
//! | `Internal` | 70 | **The one code `ADR-12` does not name.** 65 would report a bug as damaged input and send the reader to inspect a file that is fine. `70` is `EX_SOFTWARE` in `sysexits.h`, which is exactly what this is. Recorded in the report for this task rather than hidden. |

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use libellus_core::error::ErrorCode;
use libellus_core::geom::PdfRect;
use libellus_core::pdf::encrypt::PermissionSet;
use libellus_core::plan::PlanPayload;

use crate::EngineError;

// ---------------------------------------------------------------------------
// Exit statuses
// ---------------------------------------------------------------------------

pub const EXIT_OK: u8 = 0;
pub const EXIT_USAGE: u8 = 64;
pub const EXIT_DAMAGED: u8 = 65;
pub const EXIT_MISSING_INPUT: u8 = 66;
pub const EXIT_SOFTWARE: u8 = 70;
pub const EXIT_UNWRITABLE: u8 = 73;
pub const EXIT_IO: u8 = 74;
pub const EXIT_UNSUPPORTED: u8 = 76;
pub const EXIT_RENDERER_MISSING: u8 = 78;

/// The version of every report shape below. Bumped when a field is removed or
/// changes meaning; adding a field does not bump it.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// The only mapping from a code to a status in this binary.
pub fn exit_code_for(code: ErrorCode) -> u8 {
    match code {
        ErrorCode::NotAPdf
        | ErrorCode::Damaged
        | ErrorCode::InvalidPlan
        | ErrorCode::PageIndexOutOfRange
        | ErrorCode::SourceChanged
        | ErrorCode::EmptyPlan => EXIT_DAMAGED,

        ErrorCode::SourceMissing => EXIT_MISSING_INPUT,

        ErrorCode::ReadOnly | ErrorCode::DiskFull => EXIT_UNWRITABLE,

        ErrorCode::Io => EXIT_IO,

        ErrorCode::Unsupported
        | ErrorCode::NeedsPassword
        | ErrorCode::WrongPassword
        | ErrorCode::Permissions
        | ErrorCode::TooLarge
        | ErrorCode::NoReduction => EXIT_UNSUPPORTED,

        ErrorCode::PdfiumMissing
        | ErrorCode::PdfiumIncompatible
        | ErrorCode::OcrModelMissing
        | ErrorCode::OcrUnavailable
        | ErrorCode::AiModelMissing => EXIT_RENDERER_MISSING,

        ErrorCode::Cancelled => EXIT_OK,

        ErrorCode::Internal => EXIT_SOFTWARE,
    }
}

// ---------------------------------------------------------------------------
// Failure
// ---------------------------------------------------------------------------

/// Everything a command can fail with.
///
/// Three variants because they have three different statuses and three different
/// destinations: help is not a failure at all and goes to stdout, a usage error
/// is the parser's own and never came from the engine, and an engine error is the
/// engine's sentence shown with the action it offers.
pub enum Failure {
    /// Print this to stdout and exit 0. `--help` reached a subcommand.
    Help(String),
    /// The command line was wrong. Exit 64.
    Usage(String),
    /// The engine refused. The status comes from [`exit_code_for`].
    Engine(EngineError),
}

impl Failure {
    pub fn help(text: impl Into<String>) -> Self {
        Failure::Help(text.into())
    }

    pub fn usage(text: impl Into<String>) -> Self {
        Failure::Usage(text.into())
    }

    pub fn engine(error: EngineError) -> Self {
        Failure::Engine(error)
    }

    /// The status this failure produces. The only reader of [`exit_code_for`].
    pub fn exit_code(&self) -> u8 {
        match self {
            Failure::Help(_) => EXIT_OK,
            Failure::Usage(_) => EXIT_USAGE,
            Failure::Engine(error) => exit_code_for(error.code),
        }
    }

    /// Prints the failure where it belongs. Errors are never silent except a
    /// cancellation, which `CoreError::is_cancelled` documents as the one code
    /// with nothing to say.
    pub fn report(&self) {
        match self {
            Failure::Help(text) => {
                let _ = emit_text(text);
            }
            Failure::Usage(text) => {
                let mut stderr = std::io::stderr();
                let _ = writeln!(stderr, "libellus-cli: {text}");
            }
            Failure::Engine(error) => {
                if error.is_cancelled() {
                    return;
                }
                let mut stderr = std::io::stderr();
                let _ = writeln!(stderr, "libellus-cli: {}", error.user_message());
                if let Some(detail) = &error.detail {
                    let _ = writeln!(stderr, "  detail: {detail}");
                }
            }
        }
    }
}

impl From<EngineError> for Failure {
    fn from(error: EngineError) -> Self {
        Failure::Engine(error)
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        // The engine owns the mapping from an `io::ErrorKind` to a code, so the
        // CLI does not grow a second one.
        Failure::Engine(EngineError::from(error))
    }
}

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Help(text) => write!(f, "Failure::Help({text:?})"),
            Failure::Usage(text) => write!(f, "Failure::Usage({text:?})"),
            Failure::Engine(error) => write!(f, "Failure::Engine({error})"),
        }
    }
}

// ---------------------------------------------------------------------------
// Emitting
// ---------------------------------------------------------------------------

/// Writes to stdout and flushes.
///
/// `print!` is not used: it panics if stdout is closed, and a report is not worth
/// a panic. A closed pipe is an ordinary I/O failure and gets an ordinary code.
pub fn emit_text(text: &str) -> Result<(), Failure> {
    let mut stdout = std::io::stdout();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()?;
    Ok(())
}

/// Writes one JSON object on stdout, with a trailing newline.
pub fn emit_json<T: Serialize>(value: &T) -> Result<(), Failure> {
    let text = match serde_json::to_string_pretty(value) {
        Ok(text) => text,
        Err(error) => {
            return Err(Failure::engine(
                EngineError::new(ErrorCode::Internal)
                    .with_message("The report could not be written as JSON.")
                    .with_detail(error.to_string()),
            ))
        }
    };
    emit_text(&format!("{text}\n"))
}

// ---------------------------------------------------------------------------
// Shared report pieces
// ---------------------------------------------------------------------------

/// A rectangle as four numbers plus the two the reader actually wants.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RectReport {
    pub llx: f64,
    pub lly: f64,
    pub urx: f64,
    pub ury: f64,
    pub width: f64,
    pub height: f64,
}

impl RectReport {
    pub fn of(rect: PdfRect) -> Self {
        Self {
            llx: rect.llx,
            lly: rect.lly,
            urx: rect.urx,
            ury: rect.ury,
            width: rect.width(),
            height: rect.height(),
        }
    }
}

impl fmt::Display for RectReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{:.2} {:.2} {:.2} {:.2}]",
            self.llx, self.lly, self.urx, self.ury
        )
    }
}

/// The information dictionary, decoded. `producer` is read-only everywhere in the
/// product; here it is shown because "was this file modified" is a question a
/// reader answers by looking at it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InfoReport {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Vec<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
}

impl InfoReport {
    /// True when the document declared nothing at all.
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.author.is_none()
            && self.subject.is_none()
            && self.keywords.is_empty()
            && self.creator.is_none()
            && self.producer.is_none()
    }
}

// ---------------------------------------------------------------------------
// probe
// ---------------------------------------------------------------------------

/// One page's geometry as the file declares it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbePage {
    /// 1-based, because every page number a person types is 1-based.
    pub index: u32,
    /// The raw `/Rotate` the resolver found, unnormalised — a source may say
    /// `-90` or `450` and the report says so rather than quietly fixing it.
    pub rotate: i32,
    /// The same value normalised into `0..360`, which is what a viewer shows.
    pub rotate_normalised: u16,
    /// False when no node in the `/Parent` chain declares `/Rotate` at all, which
    /// is a different fact from declaring `0`.
    pub rotate_declared: bool,
    pub media_box: Option<RectReport>,
    /// `None` when no node declares `/CropBox`. Deliberately not defaulted to
    /// `media_box`: "no crop" and "cropped to the full page" are different, and
    /// the crop tool needs to tell them apart.
    pub crop_box: Option<RectReport>,
    pub user_unit: f64,
}

/// The `probe` payload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReport {
    pub schema_version: u32,
    pub path: String,
    /// `major.minor` from the header, even when the body could not be parsed.
    pub version: String,
    pub encrypted: bool,
    /// False when the header was readable but the body was not: an encrypted
    /// file, or a damaged one. Everything below `pages` is then a statement about
    /// the header only.
    pub readable: bool,
    /// True when a non-empty user password stands between the reader and the
    /// body. An empty user password leaves the file openable and only the
    /// permissions apply.
    pub needs_password: bool,
    /// The security handler's name, or `"none"` when the file is not encrypted.
    pub handler: String,
    pub key_bits: u32,
    /// Present only when `--permissions` was asked for on an encrypted file.
    pub permissions: Option<PermissionSet>,
    pub page_count: Option<u32>,
    pub info: InfoReport,
    pub pages: Vec<ProbePage>,
}

impl ProbeReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}", self.path);
        let _ = writeln!(out, "  header      {}", self.version);
        match self.page_count {
            Some(count) => {
                let _ = writeln!(out, "  pages       {count}");
            }
            None => {
                let _ = writeln!(out, "  pages       unknown");
            }
        }
        let _ = writeln!(
            out,
            "  encrypted   {}",
            if self.encrypted { "yes" } else { "no" }
        );
        if self.encrypted {
            let _ = writeln!(out, "  handler     {}", self.handler);
            let _ = writeln!(
                out,
                "  password    {}",
                if self.needs_password {
                    "needed"
                } else {
                    "not needed"
                }
            );
        }
        if let Some(permissions) = &self.permissions {
            let allowed = |value: bool| if value { "allowed" } else { "denied" };
            let _ = writeln!(
                out,
                "  permissions print {}, copy {}, edit {}, annotate {}",
                allowed(permissions.print),
                allowed(permissions.copy),
                allowed(permissions.edit),
                allowed(permissions.annotate)
            );
        }

        if !self.info.is_empty() {
            let _ = writeln!(out, "  metadata");
            push_optional(&mut out, "    title     ", self.info.title.as_deref());
            push_optional(&mut out, "    author    ", self.info.author.as_deref());
            push_optional(&mut out, "    subject   ", self.info.subject.as_deref());
            push_optional(&mut out, "    creator   ", self.info.creator.as_deref());
            push_optional(&mut out, "    producer  ", self.info.producer.as_deref());
            if !self.info.keywords.is_empty() {
                let _ = writeln!(out, "    keywords  {}", self.info.keywords.join(", "));
            }
        }

        if !self.readable {
            let _ = writeln!(
                out,
                "  note        the header was read but the body was not, so there is no per-page detail"
            );
            return out;
        }

        for page in &self.pages {
            let media = match &page.media_box {
                Some(rect) => rect.to_string(),
                None => "none".to_string(),
            };
            let crop = match &page.crop_box {
                Some(rect) => rect.to_string(),
                None => "none".to_string(),
            };
            let declared = if page.rotate_declared { "" } else { " (absent)" };
            let _ = writeln!(
                out,
                "  page {:<5} /Rotate {}{}  /MediaBox {}  /CropBox {}  /UserUnit {}",
                page.index, page.rotate, declared, media, crop, page.user_unit
            );
        }

        out
    }
}

fn push_optional(out: &mut String, label: &str, value: Option<&str>) {
    if let Some(value) = value {
        let _ = writeln!(out, "{label}{value}");
    }
}

// ---------------------------------------------------------------------------
// inspect
// ---------------------------------------------------------------------------

/// One annotation, as the file carries it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotReport {
    /// The `/Subtype` name, or `"Unknown"` when the dictionary has none.
    pub subtype: String,
    /// Whether the annotation carries an `/AP` appearance dictionary at all. This
    /// is the single most useful bit in the whole report: an annotation without
    /// `/AP` renders in some readers and not in others, and `T-18` exists because
    /// of it.
    pub has_ap: bool,
    /// The keys of `/AP`: normally `N`, and sometimes `R` and `D`.
    pub ap_keys: Vec<String>,
    pub rect: Option<RectReport>,
    /// The `/F` annotation flags, when present.
    pub flags: Option<i64>,
}

/// The operator histogram of one page's decoded content stream.
///
/// Counts are of *operator tokens*: the lexer skips comments, literal strings,
/// hex strings, names, arrays and numbers, so the `Tj` inside a string literal is
/// not counted as an operator. An inline image's binary payload is skipped whole,
/// because its bytes are not operators and would otherwise produce a hundred
/// nonsense tokens per image.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentReport {
    /// How many streams `/Contents` resolves to. A page may carry an array.
    pub streams: u32,
    /// False when at least one stream could not be decoded, in which case the
    /// histogram describes the bytes as they are stored and is not trustworthy.
    pub decoded: bool,
    /// Bytes actually scanned, after decoding and after the size cap.
    pub bytes: u64,
    /// True when the size cap cut the scan short.
    pub truncated: bool,
    /// Operator token → count, in name order so the JSON is diffable.
    pub operators: BTreeMap<String, u32>,
    /// The sum of every count, so a reader can tell a page with one `q` from a
    /// page with none without adding the map up.
    pub operator_total: u32,
}

/// One image XObject reachable from a page's resources, including one inside a
/// form the page draws (a watermark or image stamp lives there).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceImageReport {
    pub name: String,
    pub object: u32,
    pub width: u32,
    pub height: u32,
    pub filter: String,
    /// `"page"` or the name of the form XObject that owns the resource.
    pub source: String,
}

/// One `/ExtGState` entry, with the alpha keys a reader applies.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtGStateReport {
    pub name: String,
    /// `/ca`, non-stroking alpha, when present.
    pub ca: Option<f64>,
    /// `/CA`, stroking alpha, when present.
    #[serde(rename = "caStroke")]
    pub ca_stroke: Option<f64>,
    /// `"page"` or the name of the form XObject that owns the resource.
    pub source: String,
}

/// The resources a page's drawn marks name: image XObjects and alpha states.
///
/// This is what makes an image stamp checkable from `inspect`: the image and the
/// `/ExtGState` that carries its opacity sit in the form the page draws, and a
/// walk that stopped at the page's own resource dictionary would report neither.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageResourcesReport {
    pub images: Vec<ResourceImageReport>,
    pub ext_g_state: Vec<ExtGStateReport>,
}

/// One page's decoded content stream as text, for `inspect --content`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageContentText {
    pub index: u32,
    pub streams: u32,
    pub bytes: u64,
    pub decoded: bool,
    pub truncated: bool,
    /// The decoded stream bytes, lossily decoded as UTF-8. A text-showing
    /// operator such as `(APPROVED 2026-12-11) Tj` appears verbatim.
    pub text: String,
}

/// The `inspect --content` payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectContentReport {
    pub schema_version: u32,
    pub path: String,
    pub pages: Vec<PageContentText>,
}

impl InspectContentReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}  {} page(s)", self.path, self.pages.len());
        for page in &self.pages {
            let _ = writeln!(
                out,
                "page {}  {} stream(s), {} byte(s){}{}",
                page.index,
                page.streams,
                page.bytes,
                if page.decoded { "" } else { ", NOT decoded" },
                if page.truncated { ", truncated" } else { "" }
            );
            if page.text.is_empty() {
                let _ = writeln!(out, "  (no content)");
            } else {
                out.push_str(&page.text);
                if !page.text.ends_with('\n') {
                    out.push('\n');
                }
            }
        }
        out
    }
}

/// One page, as `inspect` reports it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectPage {
    pub index: u32,
    pub rotate: i32,
    pub rotate_normalised: u16,
    pub rotate_declared: bool,
    pub media_box: Option<RectReport>,
    pub crop_box: Option<RectReport>,
    pub user_unit: f64,
    pub annots: Vec<AnnotReport>,
    /// How many `/Annots` entries the page has, which may exceed `annots.len()`
    /// when the list was capped.
    pub annots_total: u32,
    pub annots_truncated: bool,
    pub content: ContentReport,
    pub resources: PageResourcesReport,
}

/// The `inspect` payload: the acceptance instrument for every structural claim
/// the architecture makes.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectReport {
    pub schema_version: u32,
    pub path: String,
    pub version: String,
    pub encrypted: bool,
    pub page_count: u32,
    pub pages: Vec<InspectPage>,
}

impl InspectReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{}  header {}  {} page(s)",
            self.path, self.version, self.page_count
        );

        for page in &self.pages {
            let _ = writeln!(out, "page {}", page.index);
            let declared = if page.rotate_declared { "" } else { " (absent)" };
            let _ = writeln!(
                out,
                "  /Rotate {}{}  (normalised {})",
                page.rotate, declared, page.rotate_normalised
            );
            let _ = writeln!(
                out,
                "  /MediaBox {}",
                match &page.media_box {
                    Some(rect) => rect.to_string(),
                    None => "none".to_string(),
                }
            );
            let _ = writeln!(
                out,
                "  /CropBox {}",
                match &page.crop_box {
                    Some(rect) => rect.to_string(),
                    None => "none".to_string(),
                }
            );

            if page.annots.is_empty() {
                let _ = writeln!(out, "  /Annots none");
            } else {
                let with_ap = page.annots.iter().filter(|annot| annot.has_ap).count();
                let _ = writeln!(
                    out,
                    "  /Annots {} ({} with /AP){}",
                    page.annots_total,
                    with_ap,
                    if page.annots_truncated {
                        ", list truncated"
                    } else {
                        ""
                    }
                );
                for annot in &page.annots {
                    let ap = if annot.has_ap {
                        format!("/AP yes ({})", annot.ap_keys.join(" "))
                    } else {
                        "/AP MISSING".to_string()
                    };
                    let rect = match &annot.rect {
                        Some(rect) => rect.to_string(),
                        None => "no /Rect".to_string(),
                    };
                    let _ = writeln!(
                        out,
                        "    {:<12} {:<22} {}",
                        annot.subtype, ap, rect
                    );
                }
            }

            let content = &page.content;
            let _ = writeln!(
                out,
                "  content {} stream(s), {} byte(s){}{}",
                content.streams,
                content.bytes,
                if content.decoded { "" } else { ", NOT decoded" },
                if content.truncated { ", truncated" } else { "" }
            );
            if content.operators.is_empty() {
                let _ = writeln!(out, "    no operators");
            } else {
                let mut line = String::new();
                for (operator, count) in &content.operators {
                    let _ = write!(line, "{operator} {count}  ");
                }
                let _ = writeln!(out, "    {}", line.trim_end());
            }

            let resources = &page.resources;
            if !resources.images.is_empty() || !resources.ext_g_state.is_empty() {
                for image in &resources.images {
                    let _ = writeln!(
                        out,
                        "  /XObject /Subtype /Image {} (obj {}) {} x {} {} from {}",
                        image.name, image.object, image.width, image.height, image.filter, image.source
                    );
                }
                for state in &resources.ext_g_state {
                    let _ = writeln!(
                        out,
                        "  /ExtGState {} ca {} CA {} from {}",
                        state.name,
                        state
                            .ca
                            .map(|value| value.to_string())
                            .unwrap_or_else(|| "none".to_string()),
                        state
                            .ca_stroke
                            .map(|value| value.to_string())
                            .unwrap_or_else(|| "none".to_string()),
                        state.source
                    );
                }
            }
        }

        out
    }
}

// ---------------------------------------------------------------------------
// Optional-content layers
// ---------------------------------------------------------------------------

/// One layer in a `layers` report.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerReport {
    pub name: String,
    pub visible: bool,
}

/// What `layers --list`, `--hide` or `--show` found and did.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayersReport {
    pub schema_version: u32,
    pub path: String,
    pub output: Option<String>,
    /// `list`, `hide` or `show`.
    pub action: String,
    /// Every layer for `list`; the one changed layer for `hide` and `show`.
    pub layers: Vec<LayerReport>,
    /// 1-based pages whose decoded content has no `/OC` operator.
    pub pages_without_oc: Vec<u32>,
    pub written: bool,
}

impl LayersReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{}  {}  {} layer(s)",
            self.path,
            self.action,
            self.layers.len()
        );
        if let Some(output) = &self.output {
            let _ = writeln!(out, "output: {}", output);
        }
        for layer in &self.layers {
            let _ = writeln!(
                out,
                "  {:<24} {}",
                layer.name,
                if layer.visible { "visible" } else { "hidden" }
            );
        }
        if !self.pages_without_oc.is_empty() {
            let _ = writeln!(
                out,
                "pages without /OC marked content: {}",
                join_pages(&self.pages_without_oc)
            );
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Multimedia inventory
// ---------------------------------------------------------------------------

/// One object from `inspect --media`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaItemReport {
    pub page: u32,
    pub subtype: String,
    pub rect: Option<RectReport>,
    pub label: String,
}

/// What `inspect --media` found. An empty `items` list is a result, not a failure:
/// a document with no multimedia is the common case and should say so.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaReport {
    pub schema_version: u32,
    pub path: String,
    pub items: Vec<MediaItemReport>,
}

impl MediaReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}  {} multimedia object(s)", self.path, self.items.len());
        if self.items.is_empty() {
            let _ = writeln!(out, "none");
        }
        for item in &self.items {
            let rect = match &item.rect {
                Some(rect) => rect.to_string(),
                None => "no /Rect".to_string(),
            };
            let _ = writeln!(
                out,
                "  page {:<4} {:<11} {}  {}",
                item.page, item.subtype, rect, item.label
            );
        }
        out
    }
}

// ---------------------------------------------------------------------------
// pages
// ---------------------------------------------------------------------------

/// Renders a plan payload as a table.
///
/// The payload itself is `libellus_core::plan::PlanPayload` and is serialised as
/// it comes: the CLI does not invent a second plan shape, because the whole point
/// of `to_plan_payload` is that the app and the CLI describe a plan the same way.
pub fn render_plan(payload: &PlanPayload) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}  {} page(s)  {} source(s)  schema {}",
        payload.title,
        payload.pages.len(),
        payload.sources.len(),
        payload.schema_version
    );

    for source in &payload.sources {
        let _ = writeln!(
            out,
            "  source {}  {} page(s)  {}",
            source.key, source.page_count, source.path
        );
    }

    if !payload.metadata.is_empty() {
        let _ = writeln!(out, "  metadata");
        push_optional(&mut out, "    title     ", payload.metadata.title.as_deref());
        push_optional(&mut out, "    author    ", payload.metadata.author.as_deref());
        push_optional(&mut out, "    subject   ", payload.metadata.subject.as_deref());
        push_optional(&mut out, "    creator   ", payload.metadata.creator.as_deref());
        // `/Keywords` is the one metadata field with three states, and the table
        // has to show all three. `None` is "the dialog never touched it", so the
        // source's own keywords are what the file will keep and there is nothing
        // to report. `Some(vec![])` is an instruction to clear them — a plan that
        // erases a document's keywords must not look identical to one that leaves
        // them alone, which is what printing nothing for both would do.
        match &payload.metadata.keywords {
            None => {}
            Some(list) if list.is_empty() => {
                let _ = writeln!(out, "    keywords  (cleared)");
            }
            Some(list) => {
                let _ = writeln!(out, "    keywords  {}", list.join(", "));
            }
        }
    }

    let _ = writeln!(out, "  #     uid   rotation  source index  source key");
    for (position, page) in payload.pages.iter().enumerate() {
        let _ = writeln!(
            out,
            "  {:<5} {:<5} {:<9} {:<13} {}",
            position + 1,
            page.uid,
            page.rotation,
            page.source_index,
            page.source_key
        );
    }

    out
}

// ---------------------------------------------------------------------------
// write reports
// ---------------------------------------------------------------------------

/// What one write produced.
///
/// `path` is the path that was actually written, not the one that was asked for.
/// Under `KeepBoth` those differ, and reporting the requested path is `QA-03` —
/// the defect that told a user about `a.pdf` when the file on disk was
/// `a_2.pdf`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WrittenReport {
    pub path: String,
    pub created: bool,
}

/// The `merge` payload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeReport {
    pub schema_version: u32,
    pub output: Option<WrittenReport>,
    pub page_count: u32,
    pub sources: Vec<MergeSource>,
}

/// One input of a merge, with the page count it contributed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeSource {
    pub path: String,
    pub page_count: u32,
}

impl MergeReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        match &self.output {
            Some(written) => {
                let _ = writeln!(
                    out,
                    "{}  {} page(s) from {} file(s)",
                    written.path,
                    self.page_count,
                    self.sources.len()
                );
            }
            None => {
                let _ = writeln!(out, "nothing was written");
            }
        }
        for source in &self.sources {
            let _ = writeln!(out, "  {:<6} {}", source.page_count, source.path);
        }
        out
    }
}

/// The `split` payload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitReport {
    pub schema_version: u32,
    pub source: String,
    pub dir: String,
    pub files: Vec<SplitFile>,
}

/// One output file of a split.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitFile {
    /// The range as the user wrote it: `1-10`, `25`. For a bookmark split, the
    /// outline entry's title.
    pub range: String,
    pub first: u32,
    pub last: u32,
    pub pages: u32,
    /// The path actually written, or the requested one when nothing was written.
    pub path: String,
    pub written: bool,
    pub created: bool,
    /// Outline entry title for `--by-bookmark`; absent for the other modes.
    pub title: Option<String>,
    /// Measured output size for `--by-size`; absent for the other modes.
    pub bytes: Option<u64>,
    /// True when one page alone exceeds the target size (FR-42).
    pub oversized: bool,
}

impl SplitReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{} → {} file(s) in {}",
            self.source,
            self.files.len(),
            self.dir
        );
        for file in &self.files {
            let label = match &file.title {
                Some(title) => title.as_str(),
                None => file.range.as_str(),
            };
            let size = match file.bytes {
                Some(bytes) => {
                    if file.oversized {
                        format!("  {} bytes (oversized)", bytes)
                    } else {
                        format!("  {} bytes", bytes)
                    }
                }
                None => String::new(),
            };
            let _ = writeln!(
                out,
                "  {:<8} {:>6} page(s)  {}{}",
                label,
                file.pages,
                if file.written {
                    file.path.as_str()
                } else {
                    "(not written)"
                },
                size
            );
        }
        out
    }
}

/// The `rotate` payload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RotateReport {
    pub schema_version: u32,
    pub input: String,
    pub output: Option<WrittenReport>,
    /// The pages asked for, 1-based.
    pub pages: Vec<u32>,
    /// Degrees applied on top of each page's own `/Rotate`.
    pub by: i32,
    pub page_count: u32,
}

impl RotateReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        match &self.output {
            Some(written) => {
                let _ = writeln!(
                    out,
                    "{}  {} page(s), rotated page(s) {} by {}°",
                    written.path,
                    self.page_count,
                    join_pages(&self.pages),
                    self.by
                );
            }
            None => {
                let _ = writeln!(out, "nothing was written");
            }
        }
        let _ = writeln!(out, "  from {}", self.input);
        out
    }
}

/// `3`, `1, 3, 7`, `1-4`. Collapses runs so a 40-page rotation prints one line.
pub(crate) fn join_pages(pages: &[u32]) -> String {
    if pages.is_empty() {
        return "none".to_string();
    }
    let mut out = String::new();
    let mut index = 0usize;
    while index < pages.len() {
        let first = match pages.get(index) {
            Some(value) => *value,
            None => break,
        };
        let mut last = first;
        let mut cursor = index + 1;
        while let Some(next) = pages.get(cursor) {
            if *next == last.saturating_add(1) {
                last = *next;
                cursor += 1;
            } else {
                break;
            }
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        if first == last {
            let _ = write!(out, "{first}");
        } else {
            let _ = write!(out, "{first}-{last}");
        }
        index = cursor;
    }
    out
}

// ---------------------------------------------------------------------------
// Watermarks
// ---------------------------------------------------------------------------

/// The header/footer slots a watermark run wrote, echoed for the report.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderFooterReport {
    pub header_left: Option<String>,
    pub header_centre: Option<String>,
    pub header_right: Option<String>,
    pub footer_left: Option<String>,
    pub footer_centre: Option<String>,
    pub footer_right: Option<String>,
    pub margin_mm: f64,
}

/// The Bates parameters a run used.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatesReport {
    pub prefix: String,
    pub suffix: String,
    pub width: u8,
    pub start_at: u32,
}

/// What one watermark run wrote.
///
/// `output` is the path actually written, not the one asked for: under
/// `KeepBoth` the two differ, and QA-03 is the rule that stops a report from
/// naming a file the user did not get.
///
/// `mode` names which content was baked: `text`, `stamp`, `image`,
/// `header-footer` or `bates`. The fields that belong to other modes are `None`
/// rather than an empty string, so a report cannot be read as "an image with no
/// file" when it was a text stamp.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatermarkReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub mode: String,
    pub text: String,
    pub anchor: String,
    pub opacity_percent: f64,
    pub font_size: f64,
    pub pages: Vec<u32>,
    pub stamp: Option<String>,
    pub image: Option<String>,
    pub image_width_pt: Option<f64>,
    pub image_height_pt: Option<f64>,
    pub bates: Option<BatesReport>,
    pub header_footer: Option<HeaderFooterReport>,
    /// The date baked into a stamp or substituted for `{date}`.
    pub date: Option<String>,
    /// True when the CLI read the clock for `date` instead of using `--date`.
    pub date_from_clock: bool,
    pub written: bool,
}

impl WatermarkReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "mode:   {}", self.mode);
        if !self.text.is_empty() {
            let _ = writeln!(out, "text:   {}", self.text);
        }
        if let Some(stamp) = &self.stamp {
            let _ = writeln!(out, "stamp:  {stamp}");
        }
        if let Some(image) = &self.image {
            let _ = writeln!(
                out,
                "image:  {} ({} x {} pt)",
                image,
                self.image_width_pt.unwrap_or(0.0),
                self.image_height_pt.unwrap_or(0.0)
            );
        }
        if let Some(bates) = &self.bates {
            let _ = writeln!(
                out,
                "bates:  prefix \"{}\" suffix \"{}\" width {} start {}",
                bates.prefix, bates.suffix, bates.width, bates.start_at
            );
        }
        if let Some(block) = &self.header_footer {
            let _ = writeln!(
                out,
                "header: left {}  centre {}  right {}",
                block.header_left.as_deref().unwrap_or("-"),
                block.header_centre.as_deref().unwrap_or("-"),
                block.header_right.as_deref().unwrap_or("-")
            );
            let _ = writeln!(
                out,
                "footer: left {}  centre {}  right {}  margin {} mm",
                block.footer_left.as_deref().unwrap_or("-"),
                block.footer_centre.as_deref().unwrap_or("-"),
                block.footer_right.as_deref().unwrap_or("-"),
                block.margin_mm
            );
        }
        let _ = writeln!(
            out,
            "anchor: {}  opacity: {}%  size: {} pt",
            self.anchor, self.opacity_percent, self.font_size
        );
        if let Some(date) = &self.date {
            let _ = writeln!(
                out,
                "date:   {}{}",
                date,
                if self.date_from_clock {
                    " (system clock, YYYY-MM-DD)"
                } else {
                    ""
                }
            );
        }
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        out
    }
}

// ---------------------------------------------------------------------------
// Crops
// ---------------------------------------------------------------------------

/// What one `crop` run wrote.
///
/// `rect` is `None` for a reset, because "no rectangle was given" and "a zero
/// rectangle was stamped" are different facts. `output` is the path actually
/// written, so a `KeepBoth` rename is not hidden from the caller (QA-03).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CropReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    /// `rect` or `reset`.
    pub mode: String,
    pub rect: Option<RectReport>,
    /// The pages cropped, 1-based and in ascending order.
    pub pages: Vec<u32>,
    pub written: bool,
}

impl CropReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "mode:   {}", self.mode);
        if let Some(rect) = &self.rect {
            let _ = writeln!(out, "rect:   {rect}");
        }
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        out
    }
}

// ---------------------------------------------------------------------------
// Page backgrounds
// ---------------------------------------------------------------------------

/// The one sentence that states what a background cannot do.
///
/// It is shown by every surface before the user applies a background: an
/// opaque full-page rectangle in the source paints over anything prepended to
/// the page, and rewriting that rectangle would be a different, destructive
/// operation.
pub const BACKGROUND_LIMITATION: &str = "Background is painted behind existing content; a page that draws an opaque full-page rectangle may hide it.";

/// What one `background` run wrote.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    /// `colour` or `jpeg`.
    pub mode: String,
    pub colour: Option<String>,
    pub image: Option<String>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    /// The pages backed, 1-based and in ascending order.
    pub pages: Vec<u32>,
    pub written: bool,
    pub limitation: String,
}

impl BackgroundReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "mode:   {}", self.mode);
        if let Some(colour) = &self.colour {
            let _ = writeln!(out, "colour: {colour}");
        }
        if let Some(image) = &self.image {
            let _ = writeln!(out, "image:  {} ({} x {})", image, self.image_width.unwrap_or(0), self.image_height.unwrap_or(0));
        }
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Print
// ---------------------------------------------------------------------------

/// The one sentence that states where printing ends.
pub const PRINT_HANDOFF: &str = "Libellus imposes the sheet and writes a print-ready PDF; the OS print dialog sends it to the printer.";

/// What one `print` run produced.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub sheet: String,
    pub orientation: String,
    pub nup: String,
    pub booklet: bool,
    pub marks: String,
    /// 1-based source pages selected for imposition.
    pub pages: Vec<u32>,
    pub source_pages: u32,
    pub sheet_count: u32,
    pub pages_per_sheet: u32,
    pub warnings: Vec<String>,
    pub written: bool,
    pub handoff: String,
}

impl PrintReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "sheet:  {} {}  {}  marks {}",
            self.sheet, self.orientation, self.nup, self.marks
        );
        if self.booklet {
            let _ = writeln!(out, "mode:   booklet fold");
        }
        let _ = writeln!(
            out,
            "pages:  {} source page(s) -> {} sheet(s), up to {} per sheet",
            self.source_pages, self.sheet_count, self.pages_per_sheet
        );
        if !self.pages.is_empty() {
            let _ = writeln!(out, "selected: {}", join_pages(&self.pages));
        }
        for warning in &self.warnings {
            let _ = writeln!(out, "warning: {warning}");
        }
        let _ = writeln!(out, "note:   {}", self.handoff);
        out
    }
}

// ---------------------------------------------------------------------------
// PPTX export
// ---------------------------------------------------------------------------

/// What one `convert --format pptx` run produced.
///
/// `text_not_editable` is the core sentence by value. A report that paraphrased
/// it would create a second copy of the limitation that a dialog also has to
/// show before the export runs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PptxReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub format: String,
    pub dpi: u16,
    pub slide_count: u32,
    pub slide_width_px: u32,
    pub slide_height_px: u32,
    /// 1-based pages selected by the caller.
    pub pages: Vec<u32>,
    pub warnings: Vec<String>,
    pub written: bool,
    pub text_not_editable: String,
}

impl PptxReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "format: {}  {} dpi  {} slide(s)  {} x {} px",
            self.format, self.dpi, self.slide_count, self.slide_width_px, self.slide_height_px
        );
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        for warning in &self.warnings {
            let _ = writeln!(out, "warning: {warning}");
        }
        let _ = writeln!(out, "note:   {}", self.text_not_editable);
        out
    }
}

/// What one `convert --format docx` run produced.
///
/// `layout_not_reconstructed` is the core sentence by value, the same rule as
/// PPTX's `text_not_editable`: a second spelling in a report would drift from
/// the one shown in the export dialog.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocxReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub format: String,
    pub page_count: u32,
    pub block_count: u32,
    pub paragraph_count: u32,
    /// 1-based pages selected by the caller.
    pub pages: Vec<u32>,
    pub written: bool,
    pub layout_not_reconstructed: String,
}

impl DocxReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "format: {}  {} page(s)  {} block(s)  {} paragraph(s)",
            self.format, self.page_count, self.block_count, self.paragraph_count
        );
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        let _ = writeln!(out, "note:   {}", self.layout_not_reconstructed);
        out
    }
}

/// What one `convert --format xlsx` run proposed and wrote.
///
/// The counts are proposals, not an accuracy result; `detection_is_a_suggestion`
/// carries the core sentence by value so the report cannot reword the claim.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct XlsxReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub format: String,
    pub page_count: u32,
    pub table_count: u32,
    pub row_count: u32,
    pub column_count: u32,
    pub untabulated_blocks: u32,
    /// 1-based pages selected by the caller.
    pub pages: Vec<u32>,
    pub written: bool,
    pub detection_is_a_suggestion: String,
}

impl XlsxReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "format: {}  {} page(s)  {} table(s)  {} row(s)  {} column(s)",
            self.format, self.page_count, self.table_count, self.row_count, self.column_count
        );
        let _ = writeln!(
            out,
            "untabulated blocks: {}",
            self.untabulated_blocks
        );
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        let _ = writeln!(out, "note:   {}", self.detection_is_a_suggestion);
        out
    }
}

// ---------------------------------------------------------------------------
// Quick signatures
// ---------------------------------------------------------------------------

/// What one `sign --quick` run wrote.
///
/// `permanence` is the FR-14 sentence by value, not a second spelling of it:
/// the string comes from `libellus_core::overlay::STAMP_PERMANENCE`, the same
/// constant the app dialog will show before applying a baked mark.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub image: String,
    pub image_format: String,
    pub image_width: u32,
    pub image_height: u32,
    pub name: String,
    pub date: String,
    pub anchor: String,
    pub width_mm: f64,
    pub height_mm: f64,
    pub pages: Vec<u32>,
    pub written: bool,
    pub permanence: String,
}

impl SignReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "image:  {} ({} image, {} x {} px)",
            self.image, self.image_format, self.image_width, self.image_height
        );
        let _ = writeln!(out, "signer: {}", self.name);
        let _ = writeln!(out, "date:   {}", self.date);
        let _ = writeln!(
            out,
            "anchor: {}  size: {} x {} mm",
            self.anchor, self.width_mm, self.height_mm
        );
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        let _ = writeln!(out, "note:   {}", self.permanence);
        out
    }
}

// ---------------------------------------------------------------------------
// Certificate signatures (FR-105)
// ---------------------------------------------------------------------------

/// What one `sign --cert` run wrote.
///
/// `limitation` is the core sentence by value: verification answers whether
/// the digest matches and which certificate signed, and never claims the
/// certificate is trusted, because no trust store is bundled.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateSignReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub certificate: String,
    pub field: String,
    pub page: u32,
    pub byte_range: [i64; 4],
    pub contents_bytes: usize,
    pub cms_bytes: usize,
    pub digest_algorithm: String,
    pub subject: String,
    pub serial_hex: String,
    pub signing_time: String,
    pub subfilter: String,
    pub written: bool,
    pub limitation: String,
}

impl CertificateSignReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:       {}", self.input);
        let _ = writeln!(out, "output:      {}", self.output);
        let _ = writeln!(out, "certificate: {}", self.certificate);
        let _ = writeln!(out, "field:       {} (page {})", self.field, self.page);
        let _ = writeln!(
            out,
            "byte range:  [{}, {}, {}, {}]",
            self.byte_range[0],
            self.byte_range[1],
            self.byte_range[2],
            self.byte_range[3]
        );
        let _ = writeln!(
            out,
            "signature:   {} bytes of CMS in a {} byte hole, {}",
            self.cms_bytes, self.contents_bytes, self.digest_algorithm
        );
        let _ = writeln!(out, "subject:     {}", self.subject);
        let _ = writeln!(out, "serial:      {}", self.serial_hex);
        if !self.signing_time.is_empty() {
            let _ = writeln!(out, "signed at:   {}", self.signing_time);
        }
        let _ = writeln!(out, "subfilter:   {}", self.subfilter);
        let _ = writeln!(out, "note:        {}", self.limitation);
        out
    }
}

/// What one `sign --verify` run read.
///
/// The report says "the signature matches" or "the signature does not match"
/// and never "valid": trust needs a trust anchor this product does not ship.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureVerifyReport {
    pub schema_version: u32,
    pub input: String,
    pub matches: bool,
    pub subject: String,
    pub serial_hex: String,
    pub signing_time: Option<String>,
    pub digest_algorithm: String,
    pub byte_range: [i64; 4],
    pub has_signed_attributes: bool,
    pub subfilter: Option<String>,
    pub reason: Option<String>,
    pub limitation: String,
}

impl SignatureVerifyReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:    {}", self.input);
        if self.matches {
            let _ = writeln!(out, "digest:   the signature matches the signed bytes");
        } else {
            let _ = writeln!(out, "digest:   the signature does not match the signed bytes");
        }
        let _ = writeln!(out, "subject:  {}", self.subject);
        let _ = writeln!(out, "serial:   {}", self.serial_hex);
        if let Some(time) = &self.signing_time {
            let _ = writeln!(out, "signed:   {time}");
        }
        let _ = writeln!(
            out,
            "algorithm: {} (signed attributes: {})",
            self.digest_algorithm,
            if self.has_signed_attributes { "yes" } else { "no" }
        );
        let _ = writeln!(
            out,
            "range:    [{}, {}, {}, {}]",
            self.byte_range[0],
            self.byte_range[1],
            self.byte_range[2],
            self.byte_range[3]
        );
        if let Some(subfilter) = &self.subfilter {
            let _ = writeln!(out, "subfilter: {subfilter}");
        }
        if let Some(reason) = &self.reason {
            let _ = writeln!(out, "reason:   {reason}");
        }
        let _ = writeln!(out, "note:     {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Page numbers and Bates stamps
// ---------------------------------------------------------------------------

/// What one `pagenum` run wrote.
///
/// `output` is the path actually written, not the one asked for. Under
/// `KeepBoth` those differ, and QA-03 is the rule that stops a report from
/// naming a file the user did not get. `date` stays optional because a format
/// without `{date}` does not ask the caller for one; a report that printed an
/// empty string there would make "no date given" look like "an empty date was
/// stamped".
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PagenumReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub format: String,
    pub prefix: String,
    pub suffix: String,
    pub start_at: u32,
    pub skip_first: bool,
    pub anchor: String,
    pub opacity_percent: f64,
    pub font_size: f64,
    /// The selected pages, 1-based and in ascending order.
    pub pages: Vec<u32>,
    pub date: Option<String>,
    pub written: bool,
}

impl PagenumReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "format: {}{}{}", self.prefix, self.format, self.suffix);
        let _ = writeln!(
            out,
            "numbering: starts at {}  first page {}",
            self.start_at,
            if self.skip_first { "skipped" } else { "numbered" }
        );
        let _ = writeln!(
            out,
            "anchor: {}  opacity: {}%  size: {} pt",
            self.anchor, self.opacity_percent, self.font_size
        );
        if let Some(date) = &self.date {
            let _ = writeln!(out, "date:   {date}");
        }
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        out
    }
}

// ---------------------------------------------------------------------------
// Deleted annotations
// ---------------------------------------------------------------------------

/// What one `annot delete` run removed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotDeleteReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    /// The `/NM` the caller asked to delete, echoed exactly.
    pub nm: String,
    /// Pages that carried the footprint, 1-based and in ascending order.
    pub pages: Vec<u32>,
    pub written: bool,
}

impl AnnotDeleteReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "deleted: {}", self.nm);
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        out
    }
}

// ---------------------------------------------------------------------------
// Added annotations
// ---------------------------------------------------------------------------

/// What one `annot` run added.
///
/// `kind` is the PDF `/Subtype`, not the CLI spelling, so a report can be checked
/// against `inspect` without a translation table. `nm` is the identity the
/// writer used; it is the only safe way to find the mark again after a save.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotAddReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub kind: String,
    pub nm: String,
    pub rect: RectReport,
    /// The pages that received the footprint, 1-based and in ascending order.
    pub pages: Vec<u32>,
    pub written: bool,
}

impl AnnotAddReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "mark:   {} {} {}", self.nm, self.kind, self.rect);
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        out
    }
}

// ---------------------------------------------------------------------------
// Imported annotations
// ---------------------------------------------------------------------------

/// One Libellus mark read back from a file.
///
/// `nm` and `subtype` are always present because a report that only counted
/// marks could not tell a highlight from a note, and the whole point of this
/// command is to prove the round trip kept the right kind of mark.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationReport {
    pub page: u32,
    pub uid: u64,
    pub nm: String,
    pub subtype: String,
    pub rect: RectReport,
    pub contents: String,
}

/// What one file's annotations contributed to the model.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationsReport {
    pub schema_version: u32,
    pub source: String,
    pub adopted: usize,
    pub skipped: usize,
    pub annotations: Vec<AnnotationReport>,
}

impl AnnotationsReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.source);
        let _ = writeln!(
            out,
            "{} adopted, {} skipped, {} mark(s) in the plan",
            self.adopted,
            self.skipped,
            self.annotations.len()
        );
        for mark in &self.annotations {
            let body = if mark.contents.is_empty() {
                String::new()
            } else {
                format!("  {}", mark.contents.replace('\n', " "))
            };
            let _ = writeln!(
                out,
                "  page {}  uid {}  {}  {}  {}{}",
                mark.page, mark.uid, mark.nm, mark.subtype, mark.rect, body
            );
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Annotation list and summary (FR-49, FR-50)
// ---------------------------------------------------------------------------

/// One `/Annots` entry as `annot --list` reports it: the same fields
/// `inspect` prints for the page, plus the identity and body a reader needs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedAnnotReport {
    pub page: u32,
    pub subtype: String,
    pub has_ap: bool,
    pub ap_keys: Vec<String>,
    pub rect: Option<RectReport>,
    pub flags: Option<i64>,
    /// `/NM`; absent on an annotation that carries no name.
    pub nm: Option<String>,
    pub author: String,
    pub contents: String,
    pub created: String,
    /// True only for a Libellus mark this build may edit. A foreign
    /// annotation is listed with `false`, never dropped.
    pub editable: bool,
    pub resolved: bool,
}

impl ListedAnnotReport {
    pub fn of(item: &libellus_core::annot::ScannedAnnotation) -> Self {
        Self {
            page: item.page,
            subtype: item.subtype.clone(),
            has_ap: item.has_ap,
            ap_keys: item.ap_keys.clone(),
            rect: item.rect.map(RectReport::of),
            flags: item.flags,
            nm: item.nm.clone(),
            author: item.author.clone(),
            contents: item.contents.clone(),
            created: item.created.clone(),
            editable: item.editable,
            resolved: item.resolved,
        }
    }
}

/// What `annot --list` read from one file.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotListReport {
    pub schema_version: u32,
    pub source: String,
    /// The page filter, 1-based, or absent when every page was scanned.
    pub page: Option<u32>,
    /// Every `/Annots` entry in scope, including ones past the cap.
    pub total: u32,
    pub truncated: bool,
    pub annotations: Vec<ListedAnnotReport>,
}

impl AnnotListReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.source);
        let scope = match self.page {
            Some(page) => format!("page {page}"),
            None => "all pages".to_string(),
        };
        let _ = writeln!(
            out,
            "scope:  {}  {} annotation(s){}",
            scope,
            self.total,
            if self.truncated { " (truncated)" } else { "" }
        );
        for item in &self.annotations {
            let nm = item.nm.as_deref().unwrap_or("(no /NM)");
            let _ = writeln!(
                out,
                "  page {}  {}  nm {}  author {}  editable {}  resolved {}  /AP [{}]{}",
                item.page,
                item.subtype,
                nm,
                if item.author.is_empty() { "-" } else { &item.author },
                if item.editable { "yes" } else { "no" },
                if item.resolved { "yes" } else { "no" },
                item.ap_keys.join(","),
                if item.contents.is_empty() {
                    String::new()
                } else {
                    format!("  {}", item.contents.replace('\n', " "))
                }
            );
        }
        out
    }
}

/// One comment in `annot --summary`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentReport {
    pub page: u32,
    pub nm: String,
    pub subtype: String,
    pub author: String,
    pub date: String,
    pub body: String,
    pub resolved: bool,
    pub editable: bool,
}

impl CommentReport {
    pub fn of(record: &libellus_core::annot::CommentRecord) -> Self {
        Self {
            page: record.page,
            nm: record.nm.clone(),
            subtype: record.subtype.clone(),
            author: record.author.clone(),
            date: record.date.clone(),
            body: record.body.clone(),
            resolved: record.resolved,
            editable: record.editable,
        }
    }
}

/// What `annot --summary` read from one file.
///
/// `total` is the set before any filter and `shown` is the set after it, so a
/// filtered run states both counts rather than leaving the reader to wonder
/// whether a short list means few comments or a narrow filter.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotSummaryReport {
    pub schema_version: u32,
    pub source: String,
    pub total: u32,
    pub shown: u32,
    pub filter_author: Option<String>,
    pub resolved: Option<bool>,
    pub sort: String,
    pub comments: Vec<CommentReport>,
}

impl AnnotSummaryReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.source);
        let _ = writeln!(
            out,
            "comments: {} of {}  (sorted by {})",
            self.shown, self.total, self.sort
        );
        if let Some(author) = &self.filter_author {
            let _ = writeln!(out, "author filter: {author}");
        }
        for comment in &self.comments {
            let _ = writeln!(
                out,
                "  page {}  {}  {}  {}  {}{}",
                comment.page,
                if comment.author.is_empty() { "-" } else { &comment.author },
                if comment.date.is_empty() { "-" } else { &comment.date },
                comment.subtype,
                if comment.resolved { "[resolved] " } else { "" },
                comment.body.replace('\n', " ")
            );
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Paragraph layout
// ---------------------------------------------------------------------------

/// A font as FR-92 reports it. The size is always in points.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FontReport {
    pub name: String,
    pub size_pt: f64,
}

impl FontReport {
    pub fn of(font: &libellus_core::layout::Font) -> Self {
        Self {
            name: font.name.clone(),
            size_pt: font.size_pt,
        }
    }
}

/// One line inside a block, kept so a consumer does not re-cluster glyphs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutLineReport {
    pub box_: RectReport,
    pub font: FontReport,
    pub text: String,
    pub char_count: u32,
}

impl LayoutLineReport {
    pub fn of(line: &libellus_core::layout::LayoutLine) -> Self {
        Self {
            box_: RectReport::of(line.box_),
            font: FontReport::of(&line.font),
            text: line.text.clone(),
            char_count: line.char_count,
        }
    }
}

/// One paragraph block from the single FR-92 model.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockReport {
    pub index: u32,
    pub box_: RectReport,
    pub font: FontReport,
    pub line_count: u32,
    pub text: String,
    pub lines: Vec<LayoutLineReport>,
}

impl BlockReport {
    pub fn of(block: &libellus_core::layout::Block) -> Self {
        Self {
            index: block.index,
            box_: RectReport::of(block.box_),
            font: FontReport::of(&block.font),
            line_count: block.line_count,
            text: block.text.clone(),
            lines: block.lines.iter().map(LayoutLineReport::of).collect(),
        }
    }
}

/// What one `layout` run emitted for a page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutReport {
    pub schema_version: u32,
    pub source: String,
    pub page: u32,
    pub blocks: Vec<BlockReport>,
}

impl LayoutReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.source);
        let _ = writeln!(out, "page:   {}", self.page);
        let _ = writeln!(out, "{} block(s)", self.blocks.len());
        for block in &self.blocks {
            let _ = writeln!(
                out,
                "  {} {}  {} {:.2} pt  {} line(s)",
                block.index + 1,
                block.box_,
                block.font.name,
                block.font.size_pt,
                block.line_count
            );
            for line in &block.lines {
                let _ = writeln!(out, "      {}", line.text.replace('\n', " "));
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Text editing
// ---------------------------------------------------------------------------

/// What one `edit` run wrote.
///
/// `output` is the path actually written, not the one asked for: under
/// `KeepBoth` those differ. `origin_x`, `origin_y` and `width_pt` are the
/// dimensions the criterion says must not move by more than half a point.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditRunReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub page: u32,
    pub block: u32,
    pub removed_operators: u32,
    pub lines_written: u32,
    pub origin_x: f64,
    pub origin_y: f64,
    pub width_pt: f64,
    /// FR-94: `/BaseFont` when a face was subset and embedded.
    pub font_name: Option<String>,
    pub glyphs_embedded: u32,
    pub written: bool,
}

impl EditRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "target: page {} block {}",
            self.page, self.block
        );
        let _ = writeln!(
            out,
            "glyph operators removed: {}  lines written: {}",
            self.removed_operators, self.lines_written
        );
        let _ = writeln!(
            out,
            "origin: {:.2}, {:.2} pt  width: {:.2} pt",
            self.origin_x, self.origin_y, self.width_pt
        );
        if let Some(name) = &self.font_name {
            let _ = writeln!(
                out,
                "embedded face: {name}  glyphs: {}",
                self.glyphs_embedded
            );
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Text redaction
// ---------------------------------------------------------------------------

/// What one `--apply` run removed.
///
/// `removed_rect` is the region the writer actually scanned: the union of the
/// glyph boxes found inside the caller's rectangle. Printing both keeps the
/// answer to "why did it remove that glyph just outside my line" available
/// without reading the source.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactApplyReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub page: u32,
    pub requested_rect: RectReport,
    pub removed_rect: RectReport,
    pub removed_operators: u32,
    pub written: bool,
    pub limitation: String,
}

impl RedactApplyReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:   {}", self.input);
        let _ = writeln!(out, "output:  {}", self.output);
        let _ = writeln!(out, "page:    {}", self.page);
        let _ = writeln!(out, "rect:    {} (requested {})", self.removed_rect, self.requested_rect);
        let _ = writeln!(out, "removed: {} glyph-showing operator(s)", self.removed_operators);
        let _ = writeln!(out, "note:    {}", self.limitation);
        out
    }
}

/// What re-extraction found on a saved file.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactVerifyReport {
    pub schema_version: u32,
    pub source: String,
    pub page: u32,
    pub rect: RectReport,
    pub survivor_count: u32,
    pub survivors: Vec<libellus_core::Survivor>,
    pub verified: bool,
    pub limitation: String,
}

impl RedactVerifyReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.source);
        let _ = writeln!(out, "page:   {}  rect {}", self.page, self.rect);
        if self.verified {
            let _ = writeln!(out, "status: verified - no glyphs remain in the region");
        } else {
            let _ = writeln!(out, "status: FAILED - {} glyph(s) remain in the region", self.survivor_count);
            for survivor in &self.survivors {
                let box_ = RectReport::of(survivor.box_);
                let _ = writeln!(out, "  {:?} at {}", survivor.ch, box_);
            }
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Image redaction
// ---------------------------------------------------------------------------

/// One image XObject as read back from the file.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageItemReport {
    pub page: u32,
    pub name: String,
    pub object: u32,
    pub width: u32,
    pub height: u32,
    pub filter: String,
    pub stored_len: u32,
}

impl ImageItemReport {
    pub fn of(item: &libellus_core::ImageInfo) -> Self {
        Self {
            page: item.page,
            name: item.name.clone(),
            object: item.object,
            width: item.width,
            height: item.height,
            filter: item.filter.clone(),
            stored_len: item.stored_len,
        }
    }
}

/// The image inventory, so a caller can see the stream length that was written.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagesReport {
    pub schema_version: u32,
    pub path: String,
    pub items: Vec<ImageItemReport>,
}

impl ImagesReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.path);
        let _ = writeln!(out, "{} image XObject(s)", self.items.len());
        for item in &self.items {
            let _ = writeln!(
                out,
                "  page {}  /{}  obj {}  {}x{}  /{}  {} stored byte(s)",
                item.page,
                item.name,
                item.object,
                item.width,
                item.height,
                item.filter,
                item.stored_len
            );
        }
        out
    }
}

/// What one `--image-pixels --apply` run changed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactImageApplyReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub page: u32,
    pub requested_rect: RectReport,
    pub name: String,
    pub object: u32,
    pub width: u32,
    pub height: u32,
    pub painted_pixels: u32,
    pub stored_before: u32,
    pub stored_after: u32,
    pub resolution: String,
    pub written: bool,
    pub limitation: String,
}

impl RedactImageApplyReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:   {}", self.input);
        let _ = writeln!(out, "output:  {}", self.output);
        let _ = writeln!(out, "page:    {}", self.page);
        let _ = writeln!(out, "rect:    {}", self.requested_rect);
        let _ = writeln!(
            out,
            "image:   /{} obj {}  {}x{}",
            self.name, self.object, self.width, self.height
        );
        let _ = writeln!(out, "cleared: {} pixel(s)", self.painted_pixels);
        let _ = writeln!(
            out,
            "stream:  {} -> {} stored byte(s)",
            self.stored_before, self.stored_after
        );
        let _ = writeln!(out, "resolution: {}", self.resolution);
        let _ = writeln!(out, "note:    {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Image editing
// ---------------------------------------------------------------------------

/// What one `image` run changed on the placed image.
///
/// `placement_matrix_unchanged` is true when the existing `cm` before `Do` was
/// kept as-is (replace only); a rotate or resize composes into the draw
/// operator instead, which `stream_rewritten` records.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRunReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub page: u32,
    pub name: String,
    pub object: u32,
    pub placements: u32,
    pub replaced: bool,
    pub width_before: u32,
    pub height_before: u32,
    pub width_after: u32,
    pub height_after: u32,
    pub rotate_degrees: i32,
    pub resized_to: Option<[f64; 2]>,
    pub cropped_to: Option<[f64; 4]>,
    pub opacity: Option<f64>,
    pub ext_gstate: Option<String>,
    pub placement_matrix_unchanged: bool,
    pub stream_rewritten: bool,
    pub written: bool,
    pub limitation: String,
}

impl ImageRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:   {}", self.input);
        let _ = writeln!(out, "output:  {}", self.output);
        let _ = writeln!(
            out,
            "image:   page {} /{} obj {}  drawn {} time(s)",
            self.page, self.name, self.object, self.placements
        );
        if self.replaced {
            let _ = writeln!(
                out,
                "replace: {}x{} -> {}x{} pixel(s)",
                self.width_before, self.height_before, self.width_after, self.height_after
            );
        }
        if let Some([width, height]) = self.resized_to {
            let _ = writeln!(out, "resize:  {width:.2} x {height:.2} pt");
        }
        if let Some([left, top, right, bottom]) = self.cropped_to {
            let _ = writeln!(
                out,
                "crop:    left {left:.0}, top {top:.0}, right {right:.0}, bottom {bottom:.0} px"
            );
        }
        if self.rotate_degrees != 0 {
            let _ = writeln!(out, "rotate:  {} degrees clockwise", self.rotate_degrees);
        }
        if let Some(opacity) = self.opacity {
            let name = self.ext_gstate.as_deref().unwrap_or("?");
            let _ = writeln!(out, "opacity: {:.0}% via /{} gs", opacity * 100.0, name);
        }
        let _ = writeln!(
            out,
            "stream:  {}",
            if self.stream_rewritten {
                "content stream rewritten at the draw operator"
            } else {
                "content stream unchanged"
            }
        );
        let _ = writeln!(out, "note:    {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// External editor handoff
// ---------------------------------------------------------------------------

/// What one `handoff` export wrote: the region PNG and the sidecar beside it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffExportReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub sidecar: String,
    pub page: u32,
    pub rect: RectReport,
    pub dpi: u16,
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    pub rotation: u16,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub written: bool,
    pub limitation: String,
}

impl HandoffExportReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:   {}", self.input);
        let _ = writeln!(out, "region:  {}", self.output);
        let _ = writeln!(out, "sidecar: {}", self.sidecar);
        let _ = writeln!(
            out,
            "page:    {}  rect {}  {} dpi  rotation {}",
            self.page, self.rect, self.dpi, self.rotation
        );
        let _ = writeln!(
            out,
            "pixels:  {}x{}  page {:.2}x{:.2} pt",
            self.pixel_width, self.pixel_height, self.page_width_pt, self.page_height_pt
        );
        let _ = writeln!(out, "note:    {}", self.limitation);
        out
    }
}

/// What one `handoff --place` run put back on the page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffPlaceReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub page: u32,
    pub rect: RectReport,
    pub dpi: u16,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub image_object: u32,
    pub resource_name: String,
    pub format: String,
    pub written: bool,
    pub limitation: String,
}

impl HandoffPlaceReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:   {}", self.input);
        let _ = writeln!(out, "output:  {}", self.output);
        let _ = writeln!(
            out,
            "placed:  page {}  rect {}  {} dpi  {}x{} pixel(s)  {}",
            self.page, self.rect, self.dpi, self.pixel_width, self.pixel_height, self.format
        );
        let _ = writeln!(
            out,
            "image:   obj {} as /{}",
            self.image_object, self.resource_name
        );
        let _ = writeln!(out, "note:    {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Forms
// ---------------------------------------------------------------------------

/// One field this run added, filled or calculated.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormFieldReport {
    /// `add`, `fill` or `calc`.
    pub action: String,
    pub page: u32,
    pub name: String,
    pub kind: String,
    pub object: u32,
    pub rect: RectReport,
    pub value: String,
    pub checked: Option<bool>,
    pub appearance: bool,
    pub notation: Option<String>,
}

impl FormFieldReport {
    pub fn of(report: &libellus_core::FieldReport) -> Self {
        Self {
            action: report.action.clone(),
            page: report.page,
            name: report.name.clone(),
            kind: report.kind.clone(),
            object: report.object,
            rect: RectReport::of(libellus_core::PdfRect::new(
                report.rect[0],
                report.rect[1],
                report.rect[2],
                report.rect[3],
            )),
            value: report.value.clone(),
            checked: report.checked,
            appearance: report.appearance,
            notation: report.notation.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormRunReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub fields: Vec<FormFieldReport>,
    pub written: bool,
    pub limitation: String,
}

impl FormRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        for field in &self.fields {
            let _ = writeln!(
                out,
                "  {} page {} {} `{}` obj {} value {:?}",
                field.action, field.page, field.kind, field.name, field.object, field.value
            );
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

/// One proposed field from FR-103.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCandidateReport {
    pub id: u32,
    pub page: u32,
    #[serde(rename = "box")]
    pub box_: RectReport,
    pub proposed_type: String,
    pub label: String,
    pub basis: String,
}

impl FieldCandidateReport {
    pub fn of(candidate: &libellus_core::FieldCandidate) -> Self {
        Self {
            id: candidate.id,
            page: candidate.page,
            box_: RectReport::of(candidate.box_),
            proposed_type: candidate.proposed_type.clone(),
            label: candidate.label.clone(),
            basis: candidate.basis.clone(),
        }
    }
}

/// Detection lists `candidates`; applying also lists the `selected` subset.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormDetectReport {
    pub schema_version: u32,
    pub source: String,
    /// `dry-run` or `apply`.
    pub mode: String,
    pub output: Option<String>,
    pub pages: Vec<u32>,
    pub candidates: Vec<FieldCandidateReport>,
    pub selected: Vec<FieldCandidateReport>,
    pub limitation: String,
}

impl FormDetectReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.source);
        let _ = writeln!(
            out,
            "{} candidate(s) on page(s) {}",
            self.candidates.len(),
            self.pages
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        );
        for candidate in &self.candidates {
            let _ = writeln!(
                out,
                "  {}  page {}  {}  box {}  label {:?}  ({})",
                candidate.id,
                candidate.page,
                candidate.proposed_type,
                candidate.box_,
                candidate.label,
                candidate.basis
            );
        }
        if let Some(output) = &self.output {
            let _ = writeln!(
                out,
                "created: {} field(s) in {}",
                self.selected.len(),
                output
            );
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

/// The form fields read back by `inspect --fields`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldsReport {
    pub schema_version: u32,
    pub path: String,
    pub fields: Vec<libellus_core::FieldInfo>,
}

impl FieldsReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.path);
        let _ = writeln!(out, "{} field(s)", self.fields.len());
        for field in &self.fields {
            let _ = writeln!(
                out,
                "  page {}  `{}`  /FT /{}  /T present  /AP {}  /V {:?}{}",
                field.page,
                field.name,
                field.ft,
                if field.has_appearance { "present" } else { "missing" },
                field.value,
                if field.calculated { "  /AA /C" } else { "" }
            );
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Preflight
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightRunReport {
    pub schema_version: u32,
    pub path: String,
    pub profile: String,
    /// The image-resolution threshold that was asked for, if any.
    pub min_dpi: Option<u32>,
    pub pages_checked: u32,
    pub findings: Vec<libellus_core::Finding>,
    pub unavailable: Vec<libellus_core::Unavailable>,
    pub limitation: String,
}

impl PreflightRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source:  {}", self.path);
        let _ = writeln!(
            out,
            "profile: {}  ({} page(s))",
            self.profile, self.pages_checked
        );
        let _ = writeln!(out, "{} finding(s)", self.findings.len());
        for finding in &self.findings {
            let page = finding
                .page
                .map(|page| format!("page {page}  "))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "  [{}] {}  {}: {}",
                finding.severity.as_str(),
                finding.check,
                page,
                finding.message
            );
        }
        for item in &self.unavailable {
            let page = item
                .page
                .map(|page| format!("page {page}  "))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "  [unavailable] {}  {}: {}",
                item.check, page, item.reason
            );
        }
        let _ = writeln!(out, "note:    {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Office import
// ---------------------------------------------------------------------------

/// What one `import` run converted and wrote.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeImportRunReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub format: String,
    pub converter: String,
    pub exit_code: Option<i32>,
    pub stderr: String,
    pub pages: u32,
    pub bytes: u64,
    pub written: bool,
    pub limitation: String,
}

impl OfficeImportRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:     {}", self.input);
        let _ = writeln!(out, "output:    {}", self.output);
        let _ = writeln!(
            out,
            "format:    {}  ({} page(s), {} bytes)",
            self.format, self.pages, self.bytes
        );
        let _ = writeln!(
            out,
            "converter: {}  (exit {})",
            self.converter,
            self.exit_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "none".to_string())
        );
        if !self.stderr.is_empty() {
            let _ = writeln!(out, "stderr:    {}", self.stderr);
        }
        let _ = writeln!(out, "note:      {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Scanners
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDeviceReport {
    pub id: String,
    pub name: String,
}

impl ScanDeviceReport {
    pub fn of(device: &libellus_core::ScanDevice) -> Self {
        Self {
            id: device.id.clone(),
            name: device.name.clone(),
        }
    }
}

/// What `scan --device` listed: the platform API asked and the devices it
/// reported.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDevicesReport {
    pub schema_version: u32,
    pub platform_api: String,
    pub devices: Vec<ScanDeviceReport>,
    pub limitation: String,
}

impl ScanDevicesReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "api:     {}", self.platform_api);
        let _ = writeln!(out, "{} device(s)", self.devices.len());
        for device in &self.devices {
            let _ = writeln!(out, "  {}  {}", device.id, device.name);
        }
        let _ = writeln!(out, "note:    {}", self.limitation);
        out
    }
}

/// What one `scan --scanner` run acquired and wrote.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRunReport {
    pub schema_version: u32,
    pub scanner: String,
    pub platform_api: String,
    pub dpi: u16,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub output: String,
    pub written: bool,
    pub limitation: String,
}

impl ScanRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "scanner: {}", self.scanner);
        let _ = writeln!(
            out,
            "api:     {}  {} dpi  {}x{} pixel(s)",
            self.platform_api, self.dpi, self.pixel_width, self.pixel_height
        );
        let _ = writeln!(out, "output:  {}", self.output);
        let _ = writeln!(out, "note:    {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Redaction candidates
// ---------------------------------------------------------------------------

/// One proposed redaction from FR-101.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateReport {
    pub id: u32,
    pub page: u32,
    pub kind: String,
    pub text: String,
    pub box_: RectReport,
}

impl CandidateReport {
    pub fn of(candidate: &libellus_core::Candidate) -> Self {
        Self {
            id: candidate.id,
            page: candidate.page,
            kind: candidate.kind.as_str().to_string(),
            text: candidate.text.clone(),
            box_: RectReport::of(candidate.box_),
        }
    }
}

/// A dry run lists `candidates`; an apply also lists the `confirmed` subset.
///
/// `candidates` is always the full scan, so a reader can tell a candidate that
/// was rejected from one that was never found. `output` stays `None` on a dry
/// run instead of being filled with the name the user might have chosen later.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactCandidatesReport {
    pub schema_version: u32,
    pub source: String,
    /// `dry-run` or `apply`.
    pub mode: String,
    pub output: Option<String>,
    pub kinds: Vec<String>,
    pub pages: Vec<u32>,
    pub candidates: Vec<CandidateReport>,
    pub confirmed: Vec<CandidateReport>,
    pub pages_without_text: Vec<u32>,
    pub removed_operators: u32,
    pub written: bool,
    pub limitation: String,
}

impl RedactCandidatesReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "source: {}", self.source);
        let _ = writeln!(out, "mode:   {}", self.mode);
        let _ = writeln!(out, "kinds:  {}", self.kinds.join(", "));
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        let _ = writeln!(
            out,
            "{} candidate(s) proposed, {} confirmed",
            self.candidates.len(),
            self.confirmed.len()
        );
        if self.candidates.is_empty() {
            let _ = writeln!(out, "  none");
        } else {
            for candidate in &self.candidates {
                let _ = writeln!(
                    out,
                    "  [{}] page {} {} {:?} {}",
                    candidate.id,
                    candidate.page,
                    candidate.kind,
                    candidate.text,
                    candidate.box_
                );
            }
        }
        if !self.pages_without_text.is_empty() {
            let _ = writeln!(
                out,
                "pages without a text layer: {} (no candidates produced)",
                join_pages(&self.pages_without_text)
            );
        }
        if let Some(output) = &self.output {
            let _ = writeln!(out, "output: {}", output);
            let _ = writeln!(
                out,
                "removed: {} glyph-showing operator(s)",
                self.removed_operators
            );
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Spelling
// ---------------------------------------------------------------------------

/// The result of one `spell` run.
///
/// `words_checked` counts the tokens the checker looked at, not the ones it
/// rejected. "0 misspellings" means nothing without knowing how much text
/// produced it, and a report that omits the denominator invites a pass to be read
/// into a run that checked nothing.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpellReport {
    pub schema_version: u32,
    pub pack: String,
    /// `None` for `--text`, the checked PDF's path for `--file`.
    pub source: Option<String>,
    /// The 1-based pages checked, empty for `--text`.
    pub pages: Vec<u32>,
    pub words_checked: u32,
    pub misspellings: Vec<MisspellingReport>,
}

/// Where one finding came from in a document check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpellOriginReport {
    pub page: u32,
    /// `text` or `annotation`.
    pub kind: String,
    pub name: Option<String>,
    pub subtype: Option<String>,
}

/// One misspelling: the word, where it sits, and what the pack would accept
/// instead.
///
/// `start` and `end` are byte offsets into the text that was checked, which is
/// what a caller needs to place a mark in a `&str`. They are always present, even
/// with `--suggest` off, because the position is the finding and the suggestions
/// are an extra.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MisspellingReport {
    pub word: String,
    pub start: u32,
    pub end: u32,
    /// `None` for a finding in the `--text` argument.
    pub origin: Option<SpellOriginReport>,
    pub suggestions: Vec<String>,
}

impl SpellReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "pack: {}", self.pack);
        if let Some(source) = &self.source {
            let _ = writeln!(out, "file: {}", source);
            let _ = writeln!(out, "pages: {}", join_pages(&self.pages));
        }
        let _ = writeln!(
            out,
            "{} word(s) checked, {} misspelling(s)",
            self.words_checked,
            self.misspellings.len()
        );
        for found in &self.misspellings {
            let place = match &found.origin {
                Some(origin) if origin.kind == "annotation" => format!(
                    "page {} annotation {} ",
                    origin.page,
                    origin.name.as_deref().unwrap_or("unnamed")
                ),
                Some(origin) => format!("page {} text ", origin.page),
                None => String::new(),
            };
            if found.suggestions.is_empty() {
                let _ = writeln!(
                    out,
                    "  {}{}..{}  {}",
                    place, found.start, found.end, found.word
                );
            } else {
                let _ = writeln!(
                    out,
                    "  {}{}..{}  {}  ({})",
                    place,
                    found.start,
                    found.end,
                    found.word,
                    found.suggestions.join(", ")
                );
            }
        }
        out
    }
}

/// One language the OCR detector considered, with the evidence behind it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLanguageCandidateReport {
    pub language: String,
    pub name: String,
    pub score: u32,
    pub evidence: Vec<String>,
}

impl OcrLanguageCandidateReport {
    pub fn of(score: &libellus_core::ocr::LanguageScore) -> Self {
        Self {
            language: score.language.clone(),
            name: score.name.clone(),
            score: score.score,
            evidence: score.evidence.clone(),
        }
    }
}

/// What `ocr --detect` found on one page: the suggestion, its evidence, and
/// the pack that matched the suggestion (if any was installed).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrDetectReport {
    pub schema_version: u32,
    pub source: String,
    pub page: u32,
    pub characters: u32,
    pub script: Option<String>,
    pub language: Option<String>,
    pub language_name: Option<String>,
    pub ambiguous: bool,
    pub evidence: Vec<String>,
    pub candidates: Vec<OcrLanguageCandidateReport>,
    /// The pack directory that matched the suggestion, or null when none was
    /// installed. Detection is a suggestion; this is what a run would use.
    pub pack: Option<String>,
    pub pack_searched: Vec<String>,
    pub limitation: String,
}

impl OcrDetectReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "file:     {}", self.source);
        let _ = writeln!(out, "page:     {}", self.page);
        let _ = writeln!(out, "letters:  {}", self.characters);
        let script = self.script.as_deref().unwrap_or("none");
        let _ = writeln!(out, "script:   {script}");
        if self.ambiguous {
            let _ = writeln!(out, "language: ambiguous (not guessed)");
        } else if let (Some(code), Some(name)) = (&self.language, &self.language_name) {
            let _ = writeln!(out, "language: {code} ({name})");
        } else {
            let _ = writeln!(out, "language: none suggested");
        }
        for line in &self.evidence {
            let _ = writeln!(out, "  evidence: {line}");
        }
        match &self.pack {
            Some(pack) => {
                let _ = writeln!(out, "pack:     {pack}");
            }
            None => {
                let _ = writeln!(out, "pack:     none installed for this suggestion");
            }
        }
        for path in &self.pack_searched {
            let _ = writeln!(out, "  searched: {path}");
        }
        let _ = writeln!(out, "note:     {}", self.limitation);
        out
    }
}

/// What `ocr --rebuild-font` wrote: the substitute face, the render mode and
/// the largest deviation between a fitted word box and the recognised box.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrFontFitReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub page: u32,
    pub words: u32,
    pub substitute_face: String,
    pub base_font: String,
    pub substitute: bool,
    pub render_mode: u8,
    pub resource: String,
    pub glyphs_embedded: u32,
    pub max_deviation_pt: f64,
    pub within_tolerance: bool,
    pub written: bool,
    pub note: String,
}

impl OcrFontFitReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "file:      {}", self.input);
        let _ = writeln!(out, "page:      {}", self.page);
        let _ = writeln!(out, "words:     {}", self.words);
        let _ = writeln!(
            out,
            "face:      {} ({}), a substitute face, not the scanned typeface",
            self.substitute_face, self.base_font
        );
        let _ = writeln!(
            out,
            "layer:     render mode {} ({})",
            self.render_mode,
            if self.render_mode == 3 {
                "invisible, extractable"
            } else {
                "visible"
            }
        );
        let _ = writeln!(
            out,
            "fit:       max deviation {:.3} pt ({} 1 pt tolerance)",
            self.max_deviation_pt,
            if self.within_tolerance { "within" } else { "outside" }
        );
        let _ = writeln!(out, "output:    {}", self.output);
        let _ = writeln!(out, "note:      {}", self.note);
        out
    }
}

/// What one `ocr --recognize` run wrote.
///
/// This report is only emitted when an engine returned word boxes. A build with
/// no pixel recogniser fails before a report exists, so a report can never
/// claim recognition happened when it did not.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrRecognizeReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub page: u32,
    pub language: String,
    pub pack: String,
    pub dpi: u16,
    pub words: u32,
    pub render_mode: u8,
    pub written: bool,
    /// The font fitter's own note about the substitute face.
    pub note: String,
    /// The core sentence about what word boxes do not carry.
    pub limitation: String,
}

impl OcrRecognizeReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "file:      {}", self.input);
        let _ = writeln!(out, "page:      {}", self.page);
        let _ = writeln!(
            out,
            "pack:      {} ({}) at {} dpi",
            self.language, self.pack, self.dpi
        );
        let _ = writeln!(out, "words:     {}", self.words);
        let _ = writeln!(
            out,
            "layer:     render mode {} ({})",
            self.render_mode,
            if self.render_mode == 3 {
                "invisible, extractable"
            } else {
                "visible"
            }
        );
        let _ = writeln!(out, "output:    {}", self.output);
        let _ = writeln!(out, "fit:       {}", self.note);
        let _ = writeln!(out, "note:      {}", self.limitation);
        out
    }
}

/// One summary sentence with the page it was taken from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSummarySentenceReport {
    pub page: u32,
    pub text: String,
}

/// What `ai summarize` found: extractive sentences, each cited by page, and
/// the pack and pairs the run worked from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSummaryReport {
    pub schema_version: u32,
    pub source: String,
    /// The pack's name and directory.
    pub pack: String,
    /// The pack's own language pairs, as it lists them.
    pub languages: Vec<String>,
    /// `extractive`: no generative model is linked in this build.
    pub method: String,
    pub summary: Vec<AiSummarySentenceReport>,
    pub citations: Vec<u32>,
    pub limitation: String,
}

impl AiSummaryReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "file:      {}", self.source);
        let _ = writeln!(out, "pack:      {}", self.pack);
        let _ = writeln!(out, "pairs:     {}", self.languages.join(", "));
        let _ = writeln!(
            out,
            "method:    {} (sentences selected from the document)",
            self.method
        );
        for sentence in &self.summary {
            let _ = writeln!(out, "  [page {}] {}", sentence.page, sentence.text);
        }
        let _ = writeln!(out, "citations: page {}", join_pages(&self.citations));
        let _ = writeln!(out, "note:      {}", self.limitation);
        out
    }
}

/// What `ai ask` answered and where the answer came from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAskReport {
    pub schema_version: u32,
    pub source: String,
    pub pack: String,
    pub question: String,
    pub answer: String,
    /// Pages the answer cites. Never empty.
    pub citations: Vec<u32>,
    pub pages_searched: Vec<u32>,
    pub limitation: String,
}

impl AiAskReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "file:      {}", self.source);
        let _ = writeln!(out, "pack:      {}", self.pack);
        let _ = writeln!(out, "question:  {}", self.question);
        let _ = writeln!(out, "answer:    {}", self.answer);
        let _ = writeln!(out, "citations: page {}", join_pages(&self.citations));
        let _ = writeln!(out, "searched:  page {}", join_pages(&self.pages_searched));
        let _ = writeln!(out, "note:      {}", self.limitation);
        out
    }
}

/// One translated page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTranslatePageReport {
    pub page: u32,
    pub text: String,
}

/// What `ai translate` produced: the pack, the pair, and each page cited.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTranslateReport {
    pub schema_version: u32,
    pub source: String,
    pub pack: String,
    pub pair: String,
    pub source_language: String,
    pub target_language: String,
    pub pages: Vec<AiTranslatePageReport>,
    pub citations: Vec<u32>,
    pub limitation: String,
}

impl AiTranslateReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "file:      {}", self.source);
        let _ = writeln!(out, "pack:      {}", self.pack);
        let _ = writeln!(out, "pair:      {}", self.pair);
        for page in &self.pages {
            let _ = writeln!(out, "[page {}]", page.page);
            let _ = writeln!(out, "{}", page.text);
        }
        let _ = writeln!(out, "citations: page {}", join_pages(&self.citations));
        let _ = writeln!(out, "note:      {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Sanitise, bookmarks, links and text export
// ---------------------------------------------------------------------------

/// What one `sanitise` run removed (FR-46).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitiseRunReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub metadata_fields_removed: u32,
    pub xmp_removed: bool,
    pub producer_preserved: Option<String>,
    pub scripts_removed: u32,
    pub layers_removed: u32,
    pub embedded_files_removed: u32,
    pub changed: bool,
    pub written: bool,
    pub limitation: String,
}

impl SanitiseRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "removed: {} metadata field(s), {} script(s), {} hidden layer(s), {} embedded file(s)",
            self.metadata_fields_removed,
            self.scripts_removed,
            self.layers_removed,
            self.embedded_files_removed
        );
        if self.xmp_removed {
            let _ = writeln!(out, "xmp:    removed");
        }
        match &self.producer_preserved {
            Some(producer) => {
                let _ = writeln!(out, "producer: {producer} (preserved verbatim)");
            }
            None => {
                let _ = writeln!(out, "producer: none in the source");
            }
        }
        if !self.changed {
            let _ = writeln!(out, "note:   nothing to remove; no file was written");
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

/// One bookmark entry in a report, with its nesting depth.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineNodeReport {
    pub title: String,
    pub page: Option<u32>,
    pub depth: u32,
    pub children: Vec<OutlineNodeReport>,
}

impl OutlineNodeReport {
    pub fn of(node: &libellus_core::pdf::outline::OutlineNode, depth: u32) -> Self {
        Self {
            title: node.title.clone(),
            page: node.page,
            depth,
            children: node
                .children
                .iter()
                .map(|child| Self::of(child, depth.saturating_add(1)))
                .collect(),
        }
    }

    fn push_human(&self, out: &mut String) {
        let indent = "  ".repeat(self.depth as usize);
        match self.page {
            Some(page) => {
                let _ = writeln!(out, "{indent}{} -> page {page}", self.title);
            }
            None => {
                let _ = writeln!(out, "{indent}{}", self.title);
            }
        }
        for child in &self.children {
            child.push_human(out);
        }
    }
}

/// The `inspect --outline` payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineReport {
    pub schema_version: u32,
    pub path: String,
    pub entries: Vec<OutlineNodeReport>,
    pub limitation: String,
}

impl OutlineReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}", self.path);
        if self.entries.is_empty() {
            let _ = writeln!(out, "  no bookmarks");
        } else {
            for entry in &self.entries {
                entry.push_human(&mut out);
            }
        }
        let _ = writeln!(out, "note: {}", self.limitation);
        out
    }
}

/// What one `bookmarks` edit wrote (FR-55).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkEditReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub action: String,
    pub title: String,
    pub page: Option<u32>,
    pub parent: Option<String>,
    pub entries: Vec<OutlineNodeReport>,
    pub written: bool,
    pub limitation: String,
}

impl BookmarkEditReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        match self.page {
            Some(page) => {
                let _ = writeln!(out, "{}: {} (page {page})", self.action, self.title);
            }
            None => {
                let _ = writeln!(out, "{}: {}", self.action, self.title);
            }
        }
        if let Some(parent) = &self.parent {
            let _ = writeln!(out, "under:  {parent}");
        }
        let _ = writeln!(out, "bookmarks:");
        for entry in &self.entries {
            entry.push_human(&mut out);
        }
        let _ = writeln!(out, "note: {}", self.limitation);
        out
    }
}

/// What one `links --add` run wrote (FR-56, FR-57).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub page: u32,
    pub rect: RectReport,
    pub target_page: Option<u32>,
    pub uri: Option<String>,
    pub subtype: String,
    pub written: bool,
    pub limitation: String,
}

impl LinkReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "page:   {}  rect {}", self.page, self.rect);
        match (&self.target_page, &self.uri) {
            (Some(page), _) => {
                let _ = writeln!(out, "target: page {page}");
            }
            (_, Some(uri)) => {
                let _ = writeln!(out, "target: {uri}");
            }
            _ => {}
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

/// What one `text` export wrote (FR-20, FR-21, FR-58, FR-59).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextExportReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub format: String,
    pub pages: Vec<u32>,
    pub characters: u32,
    pub bytes: u32,
    pub written: bool,
    pub limitation: String,
}

impl TextExportReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "format: {}", self.format);
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        let _ = writeln!(out, "text:   {} character(s), {} byte(s)", self.characters, self.bytes);
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

/// What `new` wrote (FR-61).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewReport {
    pub schema_version: u32,
    pub output: String,
    pub pages: u32,
    pub size: String,
    pub width_pt: f64,
    pub height_pt: f64,
    pub written: bool,
    pub created: bool,
}

impl NewReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "pages:  {}", self.pages);
        let _ = writeln!(
            out,
            "size:   {} ({} x {} pt)",
            self.size, self.width_pt, self.height_pt
        );
        if !self.created {
            let _ = writeln!(out, "note:   the destination already existed; wrote alongside it");
        }
        out
    }
}

/// One embedded attachment in a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentItemReport {
    pub name: String,
    pub size: u64,
    pub readable: bool,
}

impl AttachmentItemReport {
    pub fn of(info: &libellus_core::AttachmentInfo) -> Self {
        Self {
            name: info.name.clone(),
            size: info.size,
            readable: info.readable,
        }
    }
}

/// The `inspect --attachments` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentsReport {
    pub schema_version: u32,
    pub path: String,
    pub items: Vec<AttachmentItemReport>,
    pub limitation: String,
}

impl AttachmentsReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}", self.path);
        if self.items.is_empty() {
            let _ = writeln!(out, "  no attachments");
        } else {
            for item in &self.items {
                let state = if item.readable { "readable" } else { "unreadable" };
                let _ = writeln!(out, "  {} ({} bytes, {state})", item.name, item.size);
            }
        }
        let _ = writeln!(out, "note: {}", self.limitation);
        out
    }
}

/// What one `attach` operation wrote or extracted (FR-63).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachRunReport {
    pub schema_version: u32,
    pub action: String,
    pub input: String,
    pub output: String,
    pub name: String,
    pub bytes: u64,
    pub written: bool,
    pub attachments: Vec<AttachmentItemReport>,
    pub limitation: String,
}

impl AttachRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "action: {}", self.action);
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "name:   {}", self.name);
        let _ = writeln!(out, "bytes:  {}", self.bytes);
        if !self.attachments.is_empty() {
            let _ = writeln!(out, "attachments:");
            for item in &self.attachments {
                let _ = writeln!(out, "  {} ({} bytes)", item.name, item.size);
            }
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

/// What one `compress` run wrote (FR-44, FR-45).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressRunReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub preset: String,
    pub policy: String,
    pub quality: u8,
    pub dpi_cap: Option<u32>,
    pub images_seen: u32,
    pub images_reencoded: u32,
    pub images_downsampled: u32,
    pub images_skipped: u32,
    pub streams_recompressed: u32,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub bytes_saved: u64,
    pub written: bool,
    pub limitation: String,
}

impl CompressRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(out, "preset: {} (quality {})", self.preset, self.quality);
        let _ = writeln!(out, "policy: {}", self.policy);
        let _ = writeln!(
            out,
            "images: {} seen, {} re-encoded, {} downsampled, {} skipped",
            self.images_seen,
            self.images_reencoded,
            self.images_downsampled,
            self.images_skipped
        );
        let _ = writeln!(
            out,
            "streams: {} recompressed",
            self.streams_recompressed
        );
        let _ = writeln!(
            out,
            "size:   {} -> {} bytes ({} saved)",
            self.input_bytes, self.output_bytes, self.bytes_saved
        );
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

/// The `encrypt` payload — FR-64, FR-65 and FR-66.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptRunReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub handler: String,
    pub revision: i32,
    pub key_bits: u32,
    pub user_password_set: bool,
    pub owner_password_set: bool,
    pub permissions: PermissionSet,
    pub written: bool,
    pub limitation: String,
}

impl EncryptRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "handler: {} (revision {}, {} bits)",
            self.handler, self.revision, self.key_bits
        );
        let _ = writeln!(
            out,
            "passwords: user {}, owner {}",
            if self.user_password_set { "set" } else { "empty" },
            if self.owner_password_set { "set" } else { "empty" }
        );
        let allowed = |value: bool| if value { "allowed" } else { "denied" };
        let _ = writeln!(
            out,
            "permissions: print {}, copy {}, edit {}, annotate {}",
            allowed(self.permissions.print),
            allowed(self.permissions.copy),
            allowed(self.permissions.edit),
            allowed(self.permissions.annotate)
        );
        let _ = writeln!(out, "note: {}", self.limitation);
        out
    }
}

/// The `repair` payload — FR-67.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairRunReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub objects_rebuilt: u32,
    pub objects_dropped: u32,
    pub pages_recovered: u32,
    pub catalog_rebuilt: bool,
    pub page_tree_rebuilt: bool,
    pub xref_rebuilt: bool,
    pub written: bool,
    pub limitation: String,
}

impl RepairRunReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "objects: {} rebuilt, {} dropped",
            self.objects_rebuilt, self.objects_dropped
        );
        let _ = writeln!(out, "pages:   {} recovered", self.pages_recovered);
        let _ = writeln!(
            out,
            "xref:    {}",
            if self.xref_rebuilt {
                "rebuilt from a raw scan"
            } else {
                "kept"
            }
        );
        let _ = writeln!(
            out,
            "tree:    {}",
            if self.page_tree_rebuilt {
                "rebuilt"
            } else {
                "kept"
            }
        );
        let _ = writeln!(
            out,
            "catalog: {}",
            if self.catalog_rebuilt {
                "rebuilt"
            } else {
                "kept"
            }
        );
        let _ = writeln!(out, "note: {}", self.limitation);
        out
    }
}

/// The `compare` payload — FR-68.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparePageReport {
    pub page: u32,
    pub changed: bool,
    pub text_changed: bool,
    pub text_removed: Vec<String>,
    pub text_added: Vec<String>,
    /// `None` when the page exists in only one file, so nothing was rendered
    /// against anything.
    pub pixel_ratio: Option<f64>,
    pub pixel_differing: u64,
    pub pixel_total: u64,
    pub size_mismatch: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareReport {
    pub schema_version: u32,
    pub first: String,
    pub second: String,
    /// The DPI both files were rendered at for the pixel difference.
    pub dpi: u16,
    pub page_count_first: u32,
    pub page_count_second: u32,
    pub changed_pages: Vec<u32>,
    pub pages: Vec<ComparePageReport>,
    pub limitation: String,
}

impl CompareReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "first:  {}", self.first);
        let _ = writeln!(out, "second: {}", self.second);
        let _ = writeln!(
            out,
            "pages:  {} vs {} at {} DPI",
            self.page_count_first, self.page_count_second, self.dpi
        );
        let _ = writeln!(
            out,
            "changed: {}",
            if self.changed_pages.is_empty() {
                "none".to_string()
            } else {
                join_pages(&self.changed_pages)
            }
        );
        for page in &self.pages {
            if !page.changed {
                continue;
            }
            let ratio = match page.pixel_ratio {
                Some(ratio) => format!("{:.4}", ratio),
                None => "n/a".to_string(),
            };
            let _ = writeln!(
                out,
                "  page {}  text {}  pixels {} ({} of {}{})",
                page.page,
                if page.text_changed { "changed" } else { "same" },
                ratio,
                page.pixel_differing,
                page.pixel_total,
                if page.size_mismatch {
                    ", size mismatch"
                } else {
                    ""
                }
            );
            for line in &page.text_removed {
                let _ = writeln!(out, "    - {line}");
            }
            for line in &page.text_added {
                let _ = writeln!(out, "    + {line}");
            }
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

// ---------------------------------------------------------------------------
// Batch and recorded actions — FR-70 and FR-71
// ---------------------------------------------------------------------------

/// Stated on every batch report: what cancel does and does not do.
pub const BATCH_LIMITATION: &str = "The command line has no cancel gesture, so a batch stops at a file boundary only when the caller's cancel token is set; this binary never sets it. A cancelled batch removes only the files it created and never touches a file that was already there. Each file is handled on its own: one failure does not stop the files after it.";

/// Stated on every recorded action: what a plan may and may not contain.
pub const ACTION_LIMITATION: &str = "An action plan names operations and their parameters only; it carries no absolute path from the recording machine and no secret. A plan replays watermark, compress, convert and OCR steps. Convert produces a non-PDF file, so it can only be the last step.";

/// One input's outcome inside a `batch` run (FR-70) or an `action run` (FR-71).
///
/// One record type serves both commands so a consumer reads either result the
/// same way, and the status vocabulary (`ok`, `failed`, `cancelled`) has one
/// definition. Every field is present on every record; the failure fields are
/// `None` on success rather than omitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFileReport {
    pub input: String,
    pub output: Option<String>,
    /// `ok`, `failed` or `cancelled`.
    pub status: String,
    /// The `ErrorCode::as_str()` of the failure; `None` on success.
    pub error_code: Option<String>,
    pub message: Option<String>,
    pub detail: Option<String>,
    /// A short line about what was written, such as the slide count.
    pub note: Option<String>,
}

impl BatchFileReport {
    pub fn ok(input: &Path, output: String, note: String) -> Self {
        Self {
            input: input.to_string_lossy().into_owned(),
            output: Some(output),
            status: "ok".to_string(),
            error_code: None,
            message: None,
            detail: None,
            note: Some(note),
        }
    }

    pub fn failed(input: &Path, failure: &Failure) -> Self {
        let (code, message, detail) = match failure {
            Failure::Engine(error) => (
                error.code.as_str().to_string(),
                error.message.clone(),
                error.detail.clone(),
            ),
            Failure::Usage(text) => ("usage".to_string(), text.clone(), None),
            Failure::Help(_) => (
                "help".to_string(),
                "help was requested inside a batch".to_string(),
                None,
            ),
        };
        Self {
            input: input.to_string_lossy().into_owned(),
            output: None,
            status: if code == "cancelled" {
                "cancelled".to_string()
            } else {
                "failed".to_string()
            },
            error_code: Some(code),
            message: Some(message),
            detail,
            note: None,
        }
    }

    pub fn is_ok(&self) -> bool {
        self.status == "ok"
    }
}

/// The `batch` payload — FR-70.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchReport {
    pub schema_version: u32,
    pub job: String,
    pub out_dir: String,
    pub total: u32,
    pub succeeded: u32,
    pub failed: u32,
    pub cancelled: bool,
    pub results: Vec<BatchFileReport>,
    pub limitation: String,
}

impl BatchReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "job:   {}", self.job);
        let _ = writeln!(out, "out:   {}", self.out_dir);
        let _ = writeln!(
            out,
            "files: {} total, {} ok, {} failed{}",
            self.total,
            self.succeeded,
            self.failed,
            if self.cancelled { ", cancelled" } else { "" }
        );
        for result in &self.results {
            if result.is_ok() {
                let _ = writeln!(
                    out,
                    "  ok     {} -> {}",
                    result.input,
                    result.output.clone().unwrap_or_default()
                );
            } else {
                let _ = writeln!(
                    out,
                    "  {:<6} {}: {}",
                    result.status,
                    result.input,
                    result.message.clone().unwrap_or_default()
                );
            }
        }
        let _ = writeln!(out, "note:  {}", self.limitation);
        out
    }
}

fn default_action_anchor() -> String {
    "centre".to_string()
}

fn default_action_opacity() -> f64 {
    20.0
}

fn default_action_font_size() -> f64 {
    24.0
}

fn default_action_dpi() -> u16 {
    libellus_core::limits::DEFAULT_EXPORT_DPI
}

/// One recorded operation of an action plan — FR-71.
///
/// The tag is `operation`; multi-word parameters are renamed explicitly so the
/// wire names do not depend on a serde version's `rename_all_fields` support.
/// This is the exact type `action record` serialises and `action run`
/// deserialises, which is what makes the two shapes identical by construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation")]
pub enum ActionOperation {
    Watermark {
        text: String,
        #[serde(default = "default_action_anchor")]
        anchor: String,
        #[serde(default = "default_action_opacity")]
        opacity: f64,
        #[serde(rename = "fontSize", default = "default_action_font_size")]
        font_size: f64,
        #[serde(default)]
        pages: Option<String>,
    },
    Compress {
        preset: String,
        #[serde(rename = "imageQuality", default)]
        image_quality: Option<u8>,
    },
    Convert {
        format: String,
        #[serde(default = "default_action_dpi")]
        dpi: u16,
    },
    Ocr {
        page: u32,
        #[serde(rename = "fontFile")]
        font_file: String,
        font: String,
        #[serde(rename = "showLayer", default)]
        show_layer: bool,
    },
}

impl ActionOperation {
    pub fn name(&self) -> &'static str {
        match self {
            ActionOperation::Watermark { .. } => "watermark",
            ActionOperation::Compress { .. } => "compress",
            ActionOperation::Convert { .. } => "convert",
            ActionOperation::Ocr { .. } => "ocr",
        }
    }

    /// The one string parameter that names a file, if any. It is what the
    /// "no absolute path" rule has to check.
    pub fn file_parameter(&self) -> Option<&str> {
        match self {
            ActionOperation::Ocr { font_file, .. } => Some(font_file),
            _ => None,
        }
    }

    /// True when `text` looks like an absolute path on any platform, so a plan
    /// recorded on one machine cannot name a file on that machine.
    pub fn names_absolute_path(text: &str) -> bool {
        if Path::new(text).is_absolute() {
            return true;
        }
        let bytes = text.as_bytes();
        if matches!(bytes.first(), Some(b'/') | Some(b'\\')) {
            return true;
        }
        bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
    }
}

/// A recorded action: an ordered list of operations with their parameters.
///
/// It carries no file names and no secrets: the files are supplied to
/// `action run --files`, and none of the four operations takes a password.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionPlan {
    pub schema_version: u32,
    pub operations: Vec<ActionOperation>,
}

/// The `action record` payload — FR-71.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionRecordReport {
    pub schema_version: u32,
    pub plan: String,
    pub operations: Vec<String>,
    pub written: bool,
    pub limitation: String,
}

impl ActionRecordReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "plan:       {}", self.plan);
        let _ = writeln!(out, "operations: {}", self.operations.join(", "));
        let _ = writeln!(out, "written:    {}", self.written);
        let _ = writeln!(out, "note:       {}", self.limitation);
        out
    }
}

/// The `action run` payload — FR-71. Per-file records reuse
/// [`BatchFileReport`], so batch and action results are read the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionReport {
    pub schema_version: u32,
    pub plan: String,
    pub operations: Vec<String>,
    pub out_dir: String,
    pub total: u32,
    pub succeeded: u32,
    pub failed: u32,
    pub results: Vec<BatchFileReport>,
    pub limitation: String,
}

impl ActionReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "plan:       {}", self.plan);
        let _ = writeln!(out, "operations: {}", self.operations.join(", "));
        let _ = writeln!(out, "out:        {}", self.out_dir);
        let _ = writeln!(
            out,
            "files:      {} total, {} ok, {} failed",
            self.total, self.succeeded, self.failed
        );
        for result in &self.results {
            if result.is_ok() {
                let _ = writeln!(
                    out,
                    "  ok     {} -> {}",
                    result.input,
                    result.output.clone().unwrap_or_default()
                );
            } else {
                let _ = writeln!(
                    out,
                    "  failed {}: {}",
                    result.input,
                    result.message.clone().unwrap_or_default()
                );
            }
        }
        let _ = writeln!(out, "note:       {}", self.limitation);
        out
    }
}

/// What one `convert --format tiff` run wrote (FR-60).
///
/// `file_count` is always 1: a TIFF export is one multi-page file, not one file
/// per page. `ifd_count` is the number of image directory entries in it, one
/// per exported page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TiffReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub format: String,
    pub dpi: u16,
    pub file_count: u32,
    pub ifd_count: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub pages: Vec<u32>,
    pub warnings: Vec<String>,
    pub written: bool,
    pub limitation: String,
}

impl TiffReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "tiff   {} dpi  {} file(s), {} IFD(s)  {} x {} px",
            self.dpi, self.file_count, self.ifd_count, self.width_px, self.height_px
        );
        let _ = writeln!(out, "pages:  {}", join_pages(&self.pages));
        for warning in &self.warnings {
            let _ = writeln!(out, "warning: {warning}");
        }
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

/// What one `convert --image` run wrote (FR-62).
///
/// The PNG goes through `images_to_pdf` — the same entry point a scanner page
/// or a captured screenshot uses — so the report names the decoded format and
/// the pixel size the page was sized from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertImageReport {
    pub schema_version: u32,
    pub input: String,
    pub output: String,
    pub image_format: String,
    pub dpi: u16,
    pub width_px: u32,
    pub height_px: u32,
    pub page_count: u32,
    pub written: bool,
    pub limitation: String,
}

impl ConvertImageReport {
    pub fn human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "input:  {}", self.input);
        let _ = writeln!(out, "output: {}", self.output);
        let _ = writeln!(
            out,
            "image  {}  {} x {} px  {} dpi  {} page(s)",
            self.image_format, self.width_px, self.height_px, self.dpi, self.page_count
        );
        let _ = writeln!(out, "note:   {}", self.limitation);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_convert_image_report_names_the_pixels_and_the_limitation() {
        let report = ConvertImageReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "scan.png".to_string(),
            output: "out.pdf".to_string(),
            image_format: "png".to_string(),
            dpi: 150,
            width_px: 1240,
            height_px: 1754,
            page_count: 1,
            written: true,
            limitation: libellus_core::IMAGE_PDF_LIMITATION.to_string(),
        };
        let human = report.human();
        assert!(human.contains("image  png  1240 x 1754 px  150 dpi  1 page(s)"));
        assert!(human.contains(libellus_core::IMAGE_PDF_LIMITATION));
    }

    #[test]
    fn a_tiff_report_reports_the_file_count_and_the_ifd_count() {
        let report = TiffReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out_2.tiff".to_string(),
            format: "tiff".to_string(),
            dpi: 150,
            file_count: 1,
            ifd_count: 3,
            width_px: 1240,
            height_px: 1754,
            pages: vec![1, 2, 3],
            warnings: Vec::new(),
            written: true,
            limitation: libellus_core::TIFF_LIMITATION.to_string(),
        };
        let human = report.human();
        assert!(human.contains("tiff   150 dpi  1 file(s), 3 IFD(s)"));
        assert!(human.contains("pages:  1-3"));
        assert!(human.contains(libellus_core::TIFF_LIMITATION));
    }

    #[test]
    fn every_code_maps_to_a_documented_status() {
        for code in ErrorCode::ALL {
            let status = exit_code_for(code);
            assert!(
                matches!(
                    status,
                    EXIT_OK
                        | EXIT_USAGE
                        | EXIT_DAMAGED
                        | EXIT_MISSING_INPUT
                        | EXIT_SOFTWARE
                        | EXIT_UNWRITABLE
                        | EXIT_IO
                        | EXIT_UNSUPPORTED
                        | EXIT_RENDERER_MISSING
                ),
                "{code:?} produced {status}, which is not a documented status"
            );
        }
    }

    #[test]
    fn a_usage_failure_is_sixty_four_and_help_is_zero() {
        assert_eq!(Failure::usage("x").exit_code(), EXIT_USAGE);
        assert_eq!(Failure::help("x").exit_code(), EXIT_OK);
    }

    #[test]
    fn an_engine_failure_takes_its_status_from_the_one_mapping() {
        let failure = Failure::engine(EngineError::new(ErrorCode::NeedsPassword));
        assert_eq!(failure.exit_code(), EXIT_UNSUPPORTED);
    }

    #[test]
    fn page_runs_collapse() {
        assert_eq!(join_pages(&[]), "none");
        assert_eq!(join_pages(&[3]), "3");
        assert_eq!(join_pages(&[1, 2, 3, 7]), "1-3, 7");
        assert_eq!(join_pages(&[1, 3]), "1, 3");
    }

    #[test]
    fn a_print_report_states_the_handoff_and_the_sheet_count() {
        let report = PrintReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "job.pdf".to_string(),
            sheet: "a4".to_string(),
            orientation: "landscape".to_string(),
            nup: "2x2".to_string(),
            booklet: false,
            marks: "crop".to_string(),
            pages: vec![1, 2, 3],
            source_pages: 3,
            sheet_count: 1,
            pages_per_sheet: 4,
            warnings: Vec::new(),
            written: true,
            handoff: PRINT_HANDOFF.to_string(),
        };
        let human = report.human();
        assert!(human.contains("3 source page(s) -> 1 sheet(s)"));
        assert!(human.contains(PRINT_HANDOFF));
    }

    #[test]
    fn a_sign_report_names_the_signer_and_the_permanence_line() {
        let report = SignReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out_2.pdf".to_string(),
            image: "sig.png".to_string(),
            image_format: "png".to_string(),
            image_width: 300,
            image_height: 100,
            name: "A. Rahman".to_string(),
            date: "14 December 2026".to_string(),
            anchor: "bottom-right".to_string(),
            width_mm: 45.0,
            height_mm: 15.0,
            pages: vec![1, 2],
            written: true,
            permanence: libellus_core::overlay::STAMP_PERMANENCE.to_string(),
        };
        let human = report.human();
        assert!(human.contains("signer: A. Rahman"));
        assert!(human.contains("300 x 100 px"));
        assert!(human.contains(libellus_core::overlay::STAMP_PERMANENCE));
    }

    #[test]
    fn a_deleted_annotation_report_names_the_identity_and_pages() {
        let report = AnnotDeleteReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out_2.pdf".to_string(),
            nm: "libellus:9".to_string(),
            pages: vec![2, 3],
            written: true,
        };
        let human = report.human();
        assert!(human.contains("output: out_2.pdf"));
        assert!(human.contains("deleted: libellus:9"));
        assert!(human.contains("pages:  2-3"));
    }

    #[test]
    fn an_added_annotation_report_names_its_identity_and_pdf_subtype() {
        let report = AnnotAddReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out_2.pdf".to_string(),
            kind: "Highlight".to_string(),
            nm: "libellus:8".to_string(),
            rect: RectReport::of(PdfRect::new(10.0, 20.0, 100.0, 40.0)),
            pages: vec![2, 3],
            written: true,
        };
        let human = report.human();
        assert!(human.contains("output: out_2.pdf"));
        assert!(human.contains("libellus:8 Highlight"));
        assert!(human.contains("pages:  2-3"));
    }

    #[test]
    fn an_annotation_report_names_the_page_and_the_subtype() {
        let report = AnnotationsReport {
            schema_version: REPORT_SCHEMA_VERSION,
            source: "a.pdf".to_string(),
            adopted: 1,
            skipped: 0,
            annotations: vec![AnnotationReport {
                page: 2,
                uid: 9,
                nm: "libellus:7".to_string(),
                subtype: "Highlight".to_string(),
                rect: RectReport::of(PdfRect::new(0.0, 0.0, 10.0, 5.0)),
                contents: String::new(),
            }],
        };
        let human = report.human();
        assert!(human.contains("page 2"));
        assert!(human.contains("libellus:7  Highlight"));
        assert!(human.contains("1 adopted, 0 skipped"));
    }

    #[test]
    fn a_crop_report_distinguishes_a_rectangle_from_a_reset() {
        let report = CropReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out_2.pdf".to_string(),
            mode: "rect".to_string(),
            rect: Some(RectReport::of(PdfRect::new(20.0, 30.0, 400.0, 600.0))),
            pages: vec![1, 2, 3],
            written: true,
        };
        let human = report.human();
        assert!(human.contains("output: out_2.pdf"));
        assert!(human.contains("rect:   [20.00 30.00 400.00 600.00]"));
        assert!(human.contains("pages:  1-3"));

        let reset = CropReport {
            mode: "reset".to_string(),
            rect: None,
            ..report
        };
        assert!(!reset.human().contains("rect:"));
    }

    #[test]
    fn a_layers_report_names_pages_without_marked_content() {
        let report = LayersReport {
            schema_version: REPORT_SCHEMA_VERSION,
            path: "in.pdf".to_string(),
            output: None,
            action: "list".to_string(),
            layers: vec![LayerReport {
                name: "Watermark".to_string(),
                visible: false,
            }],
            pages_without_oc: vec![2, 4, 5],
            written: false,
        };
        let human = report.human();
        assert!(human.contains("Watermark"));
        assert!(human.contains("hidden"));
        assert!(human.contains("pages without /OC marked content: 2, 4-5"));
    }

    #[test]
    fn a_media_report_says_when_a_document_has_no_multimedia() {
        let empty = MediaReport {
            schema_version: REPORT_SCHEMA_VERSION,
            path: "in.pdf".to_string(),
            items: Vec::new(),
        };
        assert!(empty.human().contains("none"));

        let report = MediaReport {
            items: vec![MediaItemReport {
                page: 3,
                subtype: "Screen".to_string(),
                rect: Some(RectReport::of(PdfRect::new(1.0, 2.0, 3.0, 4.0))),
                label: "Screen (not rendered here)".to_string(),
            }],
            ..empty
        };
        let human = report.human();
        assert!(human.contains("page 3"));
        assert!(human.contains("Screen (not rendered here)"));
    }

    #[test]
    fn a_background_report_shows_the_fill_and_the_limitation() {
        let report = BackgroundReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out_2.pdf".to_string(),
            mode: "colour".to_string(),
            colour: Some("#FFF8E1".to_string()),
            image: None,
            image_width: None,
            image_height: None,
            pages: vec![1, 2, 3],
            written: true,
            limitation: BACKGROUND_LIMITATION.to_string(),
        };
        let human = report.human();
        assert!(human.contains("colour: #FFF8E1"));
        assert!(human.contains("pages:  1-3"));
        assert!(human.contains("opaque full-page rectangle"));
        assert_eq!(report.limitation, BACKGROUND_LIMITATION);
    }

    #[test]
    fn a_pagenum_report_shows_the_numbering_and_the_pages_it_touched() {
        let report = PagenumReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out_2.pdf".to_string(),
            format: "ACME-{page:6}".to_string(),
            prefix: "EXHIBIT ".to_string(),
            suffix: String::new(),
            start_at: 3,
            skip_first: true,
            anchor: "bottom-centre".to_string(),
            opacity_percent: 100.0,
            font_size: 10.0,
            pages: vec![1, 2, 3],
            date: None,
            written: true,
        };
        let human = report.human();
        assert!(human.contains("output: out_2.pdf"));
        assert!(human.contains("format: EXHIBIT ACME-{page:6}"));
        assert!(human.contains("starts at 3  first page skipped"));
        assert!(human.contains("pages:  1-3"));
        assert!(!human.contains("date:"));
    }

    #[test]
    fn a_rectangle_reports_its_size_as_well_as_its_corners() {
        let rect = RectReport::of(PdfRect::new(0.0, 0.0, 595.0, 842.0));
        assert_eq!(rect.width, 595.0);
        assert_eq!(rect.height, 842.0);
        assert_eq!(rect.to_string(), "[0.00 0.00 595.00 842.00]");
    }

    #[test]
    fn a_pptx_report_states_the_dpi_and_the_text_limitation() {
        let report = PptxReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out_2.pptx".to_string(),
            format: "pptx".to_string(),
            dpi: 150,
            slide_count: 3,
            slide_width_px: 1240,
            slide_height_px: 1754,
            pages: vec![1, 2, 3],
            warnings: vec!["slide 3 was stretched".to_string()],
            written: true,
            text_not_editable: libellus_core::pptx::TEXT_NOT_EDITABLE.to_string(),
        };
        let human = report.human();
        assert!(human.contains("pptx  150 dpi  3 slide(s)"));
        assert!(human.contains("warning: slide 3 was stretched"));
        assert!(human.contains(libellus_core::pptx::TEXT_NOT_EDITABLE));
    }

    #[test]
    fn a_layout_report_names_the_font_size_and_line_count() {
        use libellus_core::layout::{Block, Font, LayoutLine};

        let font = Font {
            name: "Helvetica".to_string(),
            size_pt: 10.0,
        };
        let rect = PdfRect::new(10.0, 20.0, 110.0, 32.0);
        let line = LayoutLine {
            box_: rect,
            font: font.clone(),
            text: "First".to_string(),
            char_count: 5,
        };
        let block = Block {
            index: 0,
            box_: rect,
            font,
            line_count: 1,
            text: "First".to_string(),
            lines: vec![line],
        };
        let report = LayoutReport {
            schema_version: REPORT_SCHEMA_VERSION,
            source: "in.pdf".to_string(),
            page: 3,
            blocks: vec![block],
        };

        let human = report.human();
        assert!(human.contains("page:   3"));
        assert!(human.contains("Helvetica 10.00 pt  1 line(s)"));
        assert!(human.contains("First"));
    }

    #[test]
    fn a_redaction_report_states_the_text_only_limit() {
        let rect = RectReport::of(PdfRect::new(10.0, 20.0, 110.0, 40.0));
        let apply = RedactApplyReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "in.pdf".to_string(),
            output: "out.pdf".to_string(),
            page: 4,
            requested_rect: rect,
            removed_rect: rect,
            removed_operators: 2,
            written: true,
            limitation: libellus_core::REDACTION_LIMITATION.to_string(),
        };
        assert!(apply.human().contains(libellus_core::REDACTION_LIMITATION));
        assert!(apply.human().contains("2 glyph-showing operator(s)"));

        let verify = RedactVerifyReport {
            schema_version: REPORT_SCHEMA_VERSION,
            source: "out.pdf".to_string(),
            page: 4,
            rect,
            survivor_count: 0,
            survivors: Vec::new(),
            verified: true,
            limitation: libellus_core::REDACTION_LIMITATION.to_string(),
        };
        assert!(verify.human().contains("verified"));
    }

    #[test]
    fn a_recorded_action_and_a_run_action_share_one_json_shape() {
        let plan = ActionPlan {
            schema_version: REPORT_SCHEMA_VERSION,
            operations: vec![
                ActionOperation::Watermark {
                    text: "DRAFT".to_string(),
                    anchor: "centre".to_string(),
                    opacity: 20.0,
                    font_size: 24.0,
                    pages: None,
                },
                ActionOperation::Compress {
                    preset: "web".to_string(),
                    image_quality: Some(60),
                },
                ActionOperation::Ocr {
                    page: 1,
                    font_file: "faces/substitute.ttf".to_string(),
                    font: "Substitute Face".to_string(),
                    show_layer: false,
                },
            ],
        };

        // What `action record` writes is the serialisation of this type, and
        // what `action run` reads is the deserialisation of the same type, so
        // the round trip is the identity the acceptance criterion asks for.
        let json = serde_json::to_string_pretty(&plan).expect("serialise the plan");
        let parsed: ActionPlan = serde_json::from_str(&json).expect("parse the plan");
        assert_eq!(parsed, plan);

        let value: serde_json::Value = serde_json::from_str(&json).expect("json value");
        assert_eq!(value["schemaVersion"], REPORT_SCHEMA_VERSION);
        let operations = value["operations"].as_array().expect("operations array");
        assert_eq!(operations.len(), 3);
        assert_eq!(operations[0]["operation"], "watermark");
        assert_eq!(operations[0]["fontSize"], 24.0);
        assert_eq!(operations[1]["operation"], "compress");
        assert_eq!(operations[1]["imageQuality"], 60);
        assert_eq!(operations[2]["operation"], "ocr");
        assert_eq!(operations[2]["fontFile"], "faces/substitute.ttf");
        assert_eq!(operations[2]["showLayer"], false);
    }

    #[test]
    fn an_action_parameter_that_names_an_absolute_path_is_recognised() {
        assert!(ActionOperation::names_absolute_path("/home/ana/face.ttf"));
        assert!(ActionOperation::names_absolute_path("C:\\faces\\face.ttf"));
        assert!(ActionOperation::names_absolute_path("\\\\server\\share\\face.ttf"));
        assert!(!ActionOperation::names_absolute_path("faces/face.ttf"));
        assert!(!ActionOperation::names_absolute_path("face.ttf"));
        // A font name with a colon in it is a name, not a drive path: only a
        // single letter before the colon is a drive.
        assert!(!ActionOperation::names_absolute_path("Face: Bold"));
    }

    #[test]
    fn a_batch_report_lists_each_file_and_counts_its_outcomes() {
        let report = BatchReport {
            schema_version: REPORT_SCHEMA_VERSION,
            job: "convert".to_string(),
            out_dir: "out/".to_string(),
            total: 2,
            succeeded: 1,
            failed: 1,
            cancelled: false,
            results: vec![
                BatchFileReport::ok(
                    Path::new("a.pdf"),
                    "out/a.pptx".to_string(),
                    "pptx, 3 slides".to_string(),
                ),
                BatchFileReport::failed(
                    Path::new("b.pdf"),
                    &Failure::engine(EngineError::new(ErrorCode::Damaged)),
                ),
            ],
            limitation: BATCH_LIMITATION.to_string(),
        };

        assert_eq!(report.results[0].status, "ok");
        assert_eq!(report.results[1].status, "failed");
        assert_eq!(
            report.results[1].error_code.as_deref(),
            Some("damaged"),
            "the record carries the taxonomy code, not a second vocabulary"
        );
        let human = report.human();
        assert!(human.contains("a.pdf -> out/a.pptx"));
        assert!(human.contains("failed b.pdf"));
    }

    #[test]
    fn an_ocr_recognize_report_names_the_pack_words_and_word_box_limit() {
        let report = OcrRecognizeReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: "scan.pdf".to_string(),
            output: "scan_2.pdf".to_string(),
            page: 2,
            language: "id".to_string(),
            pack: "packs/id".to_string(),
            dpi: 300,
            words: 41,
            render_mode: 3,
            written: true,
            note: "a substitute face was fitted to the recognised boxes".to_string(),
            limitation: libellus_core::ocr::WORD_BOX_LIMITATION.to_string(),
        };
        let human = report.human();
        assert!(human.contains("id (packs/id) at 300 dpi"));
        assert!(human.contains("words:     41"));
        assert!(human.contains("invisible, extractable"));
        assert!(human.contains(libellus_core::ocr::WORD_BOX_LIMITATION));
    }
}
