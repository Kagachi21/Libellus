//! The argument surface, parsed by hand.
//!
//! The invariant this module protects: **an argument error is `Failure::Usage`,
//! and nothing else is.** Exit status 64 means "the command line was wrong" and
//! nothing else, so a caller can distinguish a mistyped range from a damaged file
//! without reading the message. That is also why this module never touches the
//! filesystem: it decides what was *asked for*, and whether the file is there is
//! the command's question.
//!
//! `clap` is not used and must not be added. `ARCHITECTURE.md` §2.5 lists it, but
//! the workspace has no `clap` entry in `[workspace.dependencies]` and the
//! dependency surface is audited; hand-rolling six subcommands is ~350 lines and
//! removes an entire dependency tree from a binary that ships at ~1 MB. The
//! `[VERIFY]` note in `PLAN.md` T-01 is the same reasoning applied to `thiserror`.
//!
//! Two details are deliberate rather than incidental:
//!
//! - **Paths are `OsString`.** A filename on Windows or Linux is not required to
//!   be UTF-8, and a tool that refuses to open a file because its name has an
//!   accent in the wrong encoding is a tool that loses the user's work. Only
//!   *flags* are required to be UTF-8, because a flag this build does not
//!   recognise is a mistake either way.
//! - **`--` ends flag parsing.** A file called `-notes.pdf` is reachable, which
//!   it is not in a parser that treats every leading dash as an option.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use libellus_core::annot::{parse_nm, SortKey};
use libellus_core::overlay::parse_anchor;
use libellus_core::print::{Marks, NUp, Orientation, SheetSize};
use libellus_core::{CandidateKind, FieldKind, OfficeFormat, Rgb};

use crate::cmd::batch::BatchJob;
use crate::output::{ActionOperation, Failure};

/// Everything the command line can ask for.
#[derive(Debug, Clone)]
pub enum Command {
    Probe(ProbeArgs),
    Pages(PagesArgs),
    Merge(MergeArgs),
    Split(SplitArgs),
    Rotate(RotateArgs),
    Crop(CropArgs),
    Background(BackgroundArgs),
    Convert(ConvertArgs),
    Layout(LayoutArgs),
    Edit(EditArgs),
    Redact(RedactArgs),
    Image(ImageArgs),
    Handoff(HandoffArgs),
    Form(FormArgs),
    Preflight(PreflightArgs),
    Import(ImportArgs),
    Scan(ScanArgs),
    Inspect(InspectArgs),
    Annotations(AnnotationsArgs),
    Annot(AnnotArgs),
    AnnotDelete(AnnotDeleteArgs),
    AnnotRead(AnnotReadArgs),
    Watermark(WatermarkArgs),
    Pagenum(PagenumArgs),
    Spell(SpellArgs),
    Layers(LayersArgs),
    Sign(SignArgs),
    Print(PrintArgs),
    Ocr(OcrArgs),
    Ai(AiArgs),
    Sanitise(SanitiseArgs),
    Bookmarks(BookmarksArgs),
    Links(LinksArgs),
    Text(TextArgs),
    New(NewArgs),
    Attach(AttachArgs),
    Compress(CompressArgs),
    Encrypt(EncryptArgs),
    Repair(RepairArgs),
    Compare(CompareArgs),
    Batch(BatchArgs),
    ActionRun(ActionRunArgs),
    ActionRecord(ActionRecordArgs),
}

/// What `parse` produced: something to run, or something to print and stop.
#[derive(Debug, Clone)]
pub enum Parsed {
    Help(String),
    Version(String),
    Run(Command),
}

/// `probe <file> [--json] [--render] [--permissions] [--password <pw>]` — page
/// count, header version, encryption, per-page box and rotation.
///
/// `--render` is opt-in: plain `probe` stays a lopdf-only report so the headless
/// harness still runs on a machine with no pdfium (see `cmd/probe.rs`).
#[derive(Debug, Clone)]
pub struct ProbeArgs {
    pub input: PathBuf,
    pub json: bool,
    pub render: bool,
    /// Report the document's permission bits (FR-66).
    pub permissions: bool,
    /// The open password for an encrypted file (FR-65).
    pub password: Option<String>,
}

/// `pages <file> [--json]` — the plan payload for a document.
#[derive(Debug, Clone)]
pub struct PagesArgs {
    pub input: PathBuf,
    pub json: bool,
}

/// `merge <a> <b> … -o <out>` — concatenate through the single write path.
#[derive(Debug, Clone)]
pub struct MergeArgs {
    pub inputs: Vec<PathBuf>,
    pub output: PathBuf,
    pub json: bool,
    pub force: bool,
}

/// `split <in> --ranges "1-10,11-24,25" -d <dir>` — one file per range.
#[derive(Debug, Clone)]
pub struct SplitArgs {
    pub input: PathBuf,
    pub mode: SplitMode,
    pub dir: PathBuf,
    pub json: bool,
    pub force: bool,
}

/// How `split` decides its boundaries (FR-42, FR-43).
#[derive(Debug, Clone)]
pub enum SplitMode {
    /// Explicit 1-based ranges, as the user wrote them.
    Ranges(String),
    /// Largest page range per file that fits this many bytes.
    BySize(u64),
    /// One file per outline entry at this level (1 = top level).
    ByBookmark(u32),
}

/// `rotate <in> --pages 3 --by 90 -o <out>` — rotate the named pages only.
#[derive(Debug, Clone)]
pub struct RotateArgs {
    pub input: PathBuf,
    pub pages: String,
    pub by: i32,
    pub output: PathBuf,
    pub json: bool,
    pub force: bool,
}

/// `crop <in> --rect "20,30,400,600" -o <out> [--pages 1-3]`
///
/// The rectangle is in unrotated point coordinates and is validated against the
/// page at write time. `--reset` writes a `/CropBox` equal to the media box.
#[derive(Debug, Clone)]
pub struct CropArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    /// Four page-space numbers: `llx,lly,urx,ury`, parsed once here.
    pub rect: Option<[f64; 4]>,
    pub reset: bool,
    pub pages: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `background <in> --colour RRGGBB -o <out> [--pages 1-3]`
///
/// `--image <file.jpg>` is accepted for JPEG files only: PDF can carry JPEG
/// bytes directly, and re-encoding a caller-supplied colour would change it.
/// The `sign` command does accept PNG because a signature must be decoded to
/// become an image XObject. The parser keeps the CLI spelling; the command
/// reads the file and hands its validated bytes to the shared image writer.
#[derive(Debug, Clone)]
pub struct BackgroundArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub colour: Option<Rgb>,
    pub image: Option<PathBuf>,
    pub pages: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// The CLI's `convert` subset of [`ExportFormat`]. The spellings come from core
/// so a rename in the dialog cannot leave the parser answering to an old name.
/// Text exports have their own `text` command, and PNG/JPEG files are written
/// only by the GUI's export dialog; neither belongs in this subset.
pub const CONVERT_FORMATS: [libellus_core::ExportFormat; 4] = [
    libellus_core::ExportFormat::Pptx,
    libellus_core::ExportFormat::Docx,
    libellus_core::ExportFormat::Xlsx,
    libellus_core::ExportFormat::Tiff,
];
pub const DEFAULT_CONVERT_FORMAT: libellus_core::ExportFormat = libellus_core::ExportFormat::Pptx;
pub const DEFAULT_CONVERT_DPI: u16 = libellus_core::limits::DEFAULT_EXPORT_DPI;

/// `convert <in> --format pptx --dpi 150 -o <out.pptx> [--pages 1-3]`, or
/// `convert --image <file.png> -o <out.pdf> [--dpi 150]` (FR-62).
///
/// PPTX is one full-bleed page raster per slide, so its report states that the
/// text is not editable. DOCX is editable text flow and XLSX is proposed table
/// structure, both from the FR-92 paragraph model; neither takes a DPI, since
/// accepting a resolution it cannot use would imply a layout reconstruction
/// the export does not perform. The DPI belongs to the command line because
/// the core and the CLI read no clock and guess no resolution.
///
/// `--image` is the other direction: a saved PNG becomes a one-page PDF
/// through `images_to_pdf`, the same entry point a scanner page or a captured
/// screenshot uses. It reads no PDF and takes no `--format` or `--pages`.
#[derive(Debug, Clone)]
pub struct ConvertArgs {
    /// The PDF to export. Empty when `image` is set: `--image` is then the
    /// only input the run reads.
    pub input: PathBuf,
    /// FR-62: a PNG turned into a one-page PDF.
    pub image: Option<PathBuf>,
    pub output: PathBuf,
    /// Export format. Empty when `image` is set: the image run writes a PDF.
    pub format: String,
    pub dpi: u16,
    pub pages: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `layout <file> --page 3 --json`: FR-92's paragraph model.
///
/// The command reads no clock, writes no file and binds the renderer because
/// font names and sizes come from extracted glyphs. `--page` is singular: the
/// model is one page's blocks, and a second page would need a second report.
#[derive(Debug, Clone)]
pub struct LayoutArgs {
    pub input: PathBuf,
    pub page: u32,
    pub json: bool,
}

/// `edit <file> --page 3 --block 2 --text "…" -o <out>` — FR-93 reflow.
///
/// `page` and `block` are both 1-based: they are the numbers `layout` prints.
/// The command binds the renderer to obtain that model, then sends the chosen
/// block to the core writer; it never builds a second paragraph model.
///
/// FR-94 adds `--font-file` and `--font`. They are one decision and must be
/// given together: a face name without a file has nothing to subset, and a file
/// without a name has nothing to put in `/BaseFont`.
#[derive(Debug, Clone)]
pub struct EditArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub page: u32,
    pub block: u32,
    pub text: String,
    pub font_file: Option<PathBuf>,
    pub font: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `redact <file> --page 4 --rect "…" --apply -o <out>`
///
/// The same flags with `--verify` read a saved file instead and report glyphs
/// that re-extraction still finds in the region.
///
/// FR-101 uses the same subcommand with `--find nik,email,card`. `--dry-run`
/// only reports candidates; `--confirm 1,3 -o <out>` sends exactly those boxes
/// through FR-99. A --find run never takes --page, --rect, --apply or --verify,
/// so a candidate id cannot be confused with a hand-drawn rectangle.
#[derive(Debug, Clone)]
pub struct RedactArgs {
    pub input: PathBuf,
    /// Only present in a write mode.
    pub output: Option<PathBuf>,
    /// Required by the hand-drawn modes, absent in a --find run.
    pub page: Option<u32>,
    /// Four page-space numbers: `llx,lly,urx,ury`, parsed once here.
    pub rect: Option<[f64; 4]>,
    pub apply: bool,
    pub verify: bool,
    /// FR-100: clear the image samples under the region, not the text glyphs.
    pub image_pixels: bool,
    /// FR-101: candidate kinds to propose from extracted text.
    pub find: Option<Vec<CandidateKind>>,
    pub dry_run: bool,
    /// Candidate ids from a previous --dry-run report.
    pub confirm: Option<Vec<u32>>,
    /// Page spec for a candidate scan. Absent means every page.
    pub pages: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `image <file> --page 2 --name Im1 --replace new.png -o <out>` — FR-97.
///
/// The image is named either by its resource name (`--name`, printed by
/// `inspect --images` without the slash) or by its object number (`--object`,
/// the `obj` column of the same report); exactly one of the two is required.
/// At least one operation is required. `crop` is in image pixels
/// (`left,top,right,bottom`), `rotate` is clockwise degrees, `resize` is
/// `width,height` in points and `opacity` is percent like the other commands;
/// the command turns it into the fraction core expects. The parser only checks
/// the shape; the pixel-grid and matrix checks belong to the writer.
#[derive(Debug, Clone)]
pub struct ImageArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub page: u32,
    pub name: Option<String>,
    pub object: Option<u32>,
    pub replace: Option<PathBuf>,
    pub crop: Option<[f64; 4]>,
    pub rotate: Option<i32>,
    pub resize: Option<[f64; 2]>,
    /// Percent, `0.0..=100.0`. Core receives the fraction.
    pub opacity: Option<f64>,
    pub json: bool,
    pub force: bool,
}

/// Which direction a `handoff` run takes.
#[derive(Debug, Clone, PartialEq)]
pub enum HandoffMode {
    /// Render a region at a DPI to PNG plus a JSON sidecar.
    Export {
        page: u32,
        /// Four page-space numbers: `llx,lly,urx,ury`.
        rect: [f64; 4],
        dpi: u16,
    },
    /// Place an edited file back at the sidecar's rectangle.
    Place {
        sidecar: PathBuf,
        file: PathBuf,
    },
}

pub const DEFAULT_HANDOFF_DPI: u16 = 300;

/// `handoff <in> --page 2 --rect "…" --dpi 300 -o region.png` — FR-98.
///
/// `handoff <in> --place region.json --file edited.png -o <out.pdf>` is the
/// return leg. The two directions are exclusive: `--place` refuses `--page`,
/// `--rect` and `--dpi`, and export refuses `--file`. The sidecar is written
/// beside the PNG with a `.json` extension.
#[derive(Debug, Clone)]
pub struct HandoffArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub mode: HandoffMode,
    pub json: bool,
    pub force: bool,
}

/// One field to create with `form --add`.
#[derive(Debug, Clone)]
pub struct FormAddArgs {
    pub kind: FieldKind,
    pub page: u32,
    pub rect: [f64; 4],
    pub name: String,
    pub value: Option<String>,
    pub options: Vec<String>,
    pub font_size: f64,
    /// Push button only: the http/https URL its /SubmitForm action posts to.
    pub submit_url: Option<String>,
}

pub const DEFAULT_FORM_FONT_SIZE: f64 = 10.0;

/// `form <in> --add text --page 2 --rect "…" --name total -o <out>` — FR-102.
///
/// `--fill total=1200` writes `/V` and regenerates the appearance; `--calc
/// total=A+B` evaluates simplified field notation (FR-104). `--detect` lists
/// FR-103 candidates, and `--select 1,3 -o <out>` creates exactly those.
/// Detection and creation are exclusive, and a detection run without
/// `--select` writes nothing.
#[derive(Debug, Clone)]
pub struct FormArgs {
    pub input: PathBuf,
    pub output: Option<PathBuf>,
    pub add: Option<FormAddArgs>,
    /// `name=value` pairs from repeated `--fill`.
    pub fills: Vec<(String, String)>,
    /// `target=expression` from repeated `--calc`.
    pub calcs: Vec<String>,
    pub detect: bool,
    pub pages: Option<String>,
    pub select: Option<Vec<u32>>,
    pub json: bool,
    pub force: bool,
}

pub const DEFAULT_PREFLIGHT_PROFILE: &str = "offset";

/// `preflight <file> --profile offset [--json]` — FR-111.
///
/// Read-only: preflight reports findings and writes nothing. The profile is
/// checked by the core, not here, so an unknown profile fails with the core's
/// own code instead of a second list of names in the parser.
#[derive(Debug, Clone)]
pub struct PreflightArgs {
    pub input: PathBuf,
    pub profile: String,
    /// Image resolution threshold in DPI (FR-69). `None` skips the image check.
    pub min_dpi: Option<u32>,
    pub json: bool,
}

/// `import --from docx <file.docx> --converter <path> -o <out.pdf>` — FR-109.
///
/// The format is `--from` when given and otherwise read from the file name.
/// `--converter` is optional at parse time: with none the command is
/// unavailable and says which setting names one, which is the core's refusal
/// rather than a second wording here.
#[derive(Debug, Clone)]
pub struct ImportArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub format: OfficeFormat,
    pub converter: Option<PathBuf>,
    pub json: bool,
    pub force: bool,
}

/// `scan --device [--json]` lists scanners; `scan --scanner <id> [--dpi 300]
/// -o <out.pdf>` scans one page — FR-110.
///
/// `--device` is the listing flag and takes no value, as the criterion spells
/// it. `--scanner` names the device id that listing printed. One call scans
/// one page; the page becomes a one-page PDF through the images-to-PDF entry
/// point. On a platform whose scanner API is not wired the core's refusal is
/// printed, naming the API and stating that no third-party driver is bundled.
#[derive(Debug, Clone)]
pub struct ScanArgs {
    pub list: bool,
    pub scanner: Option<String>,
    pub dpi: u16,
    pub output: Option<PathBuf>,
    pub json: bool,
    pub force: bool,
}

pub const DEFAULT_SCAN_DPI: u16 = libellus_core::DEFAULT_SCAN_DPI;

/// `ocr` has three modes: recognise pixels (FR-15…FR-19), suggest a language
/// from recognised characters (FR-107), or rewrite the invisible text layer
/// with a substitute face fitted to the recognised boxes (FR-108).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    Detect,
    RebuildFont,
    Recognize,
}

pub const DEFAULT_OCR_DPI: u16 = libellus_core::limits::DEFAULT_OCR_DPI;

/// `ocr --recognize <file> --page 3 --lang en --font-file <face.ttf>
/// --font <name> -o <out> [--pack <root>] [--dpi 300] [--show-layer] [--json]
/// [--force]`
/// or `ocr --detect <file> --page 3 [--pack <root>] [--json]`
/// or `ocr --rebuild-font <file> --page 3 --font-file <face.ttf> --font <name>
/// -o <out> [--show-layer] [--json] [--force]`
///
/// Recognition reads pixels through the renderer, loads a local pack and hands
/// word boxes to the same text-layer writer `--rebuild-font` uses. This build
/// has no pixel recogniser linked in, so a recognise run fails with an
/// actionable reason instead of inventing words. Detection is a suggestion from
/// characters already in the page; an ambiguous page is reported ambiguous,
/// never guessed. `--show-layer` writes the layer in render mode 0 instead of
/// the invisible mode 3, so a person can see the alignment.
#[derive(Debug, Clone)]
pub struct OcrArgs {
    pub mode: OcrMode,
    pub input: PathBuf,
    pub page: u32,
    pub output: Option<PathBuf>,
    pub font_file: Option<PathBuf>,
    pub font: Option<String>,
    /// The pack language code for `--recognize`.
    pub language: Option<String>,
    /// Raster resolution for `--recognize`. The CLI owns the default; core owns
    /// the range through `limits`.
    pub dpi: u16,
    pub show_layer: bool,
    pub pack: Option<PathBuf>,
    pub json: bool,
    pub force: bool,
}

/// `ai` has three modes: summarise the extracted text (FR-78), answer a
/// question from it (FR-79), or translate it through an imported pack
/// (FR-114).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiMode {
    Summarize,
    Ask,
    Translate,
}

/// `ai summarize <file> [--pages 1-3] [--max-sentences 5] [--pack <dir>] [--json]`
/// or `ai ask <file> --question "…" [--pages 1-3] [--pack <dir>] [--json]`
/// or `ai translate <file> --to <lang> [--pages 1-3] [--pack <dir>] [--json]`
///
/// The pack is searched under `--pack` when given and otherwise in the
/// default roots; with none found the run fails with `AiModelMissing` naming
/// every searched path. The command reads the document and writes nothing.
#[derive(Debug, Clone)]
pub struct AiArgs {
    pub mode: AiMode,
    pub input: PathBuf,
    pub pack: Option<PathBuf>,
    pub pages: Option<String>,
    pub question: Option<String>,
    pub to: Option<String>,
    pub max_sentences: usize,
    pub json: bool,
}

/// `sanitise <in> -o <out> [--json] [--force]` — remove sharing hazards (FR-46).
#[derive(Debug, Clone)]
pub struct SanitiseArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub json: bool,
    pub force: bool,
}

/// `bookmarks <file> --add "Ch 1" --page 3 [--under "Part 1"] -o <out>`
/// or `bookmarks <file> --remove "Ch 1" -o <out>` — edit the outline tree (FR-55).
#[derive(Debug, Clone)]
pub struct BookmarksArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub add: Option<String>,
    pub remove: Option<String>,
    pub page: Option<u32>,
    pub under: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `links <file> --add --page 1 --rect "…" (--target-page 5 | --uri …) -o <out>`
/// — add an internal or external link annotation (FR-56, FR-57).
#[derive(Debug, Clone)]
pub struct LinksArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub page: u32,
    pub rect: [f64; 4],
    pub target_page: Option<u32>,
    pub uri: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `text <file> --format txt|md|rtf|html -o <out> [--pages 1-3]`
/// — export the extracted text (FR-20, FR-21, FR-58, FR-59).
#[derive(Debug, Clone)]
pub struct TextArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub format: String,
    pub pages: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `new --pages 3 --size a4 -o blank.pdf` — a blank document (FR-61).
#[derive(Debug, Clone)]
pub struct NewArgs {
    pub pages: u32,
    pub size: String,
    pub output: PathBuf,
    pub json: bool,
    pub force: bool,
}

/// What an `attach` command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachMode {
    Add,
    Extract,
    List,
}

/// `attach add <file> --file <path> -o <out>`
/// or `attach extract <file> --name <name> -o <out>`
/// or `attach list <file>` — portfolio attachments (FR-63).
#[derive(Debug, Clone)]
pub struct AttachArgs {
    pub mode: AttachMode,
    pub input: PathBuf,
    pub file: Option<PathBuf>,
    pub name: Option<String>,
    pub output: Option<PathBuf>,
    pub json: bool,
    pub force: bool,
}

/// `compress <file> --preset web|print|archive [--image-quality 60] -o <out>`
/// — FR-44 and FR-45.
#[derive(Debug, Clone)]
pub struct CompressArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub preset: String,
    pub image_quality: Option<u8>,
    pub json: bool,
    pub force: bool,
}

/// `encrypt <file> --aes256 --user-password <pw> [--owner-password <pw>]
/// [--no-print] [--no-copy] [--no-edit] -o <out>` — FR-64, FR-65 and FR-66.
#[derive(Debug, Clone)]
pub struct EncryptArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub user_password: String,
    pub owner_password: Option<String>,
    pub no_print: bool,
    pub no_copy: bool,
    pub no_edit: bool,
    pub json: bool,
    pub force: bool,
}

/// `repair <file> -o <out>` — rebuild a damaged xref or page tree (FR-67).
#[derive(Debug, Clone)]
pub struct RepairArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub json: bool,
    pub force: bool,
}

/// `compare <a.pdf> <b.pdf> [--json]` — text and visual difference (FR-68).
#[derive(Debug, Clone)]
pub struct CompareArgs {
    pub first: PathBuf,
    pub second: PathBuf,
    pub json: bool,
}

/// `batch --job convert|compress|watermark|ocr --files a.pdf b.pdf --out <dir/>`
/// — one operation across many files with one result record per input (FR-70).
///
/// The job is already a validated [`BatchJob`]: the parser, the action-plan
/// reader and the batch runner all build it through the same constructors, so
/// "which formats convert accepts" has one definition.
#[derive(Debug, Clone)]
pub struct BatchArgs {
    pub job: BatchJob,
    pub files: Vec<PathBuf>,
    pub out: PathBuf,
    pub json: bool,
    pub force: bool,
}

/// `action run plan.json --files a.pdf b.pdf [--out <dir/>]` — replay a
/// recorded action on other files (FR-71). Without `--out` the results land in
/// the current directory.
#[derive(Debug, Clone)]
pub struct ActionRunArgs {
    pub plan: PathBuf,
    pub files: Vec<PathBuf>,
    pub out: Option<PathBuf>,
    pub json: bool,
    pub force: bool,
}

/// `action record plan.json --step watermark --text "DRAFT" [--step …]` — write
/// a plan in the shape `action run` reads (FR-71).
#[derive(Debug, Clone)]
pub struct ActionRecordArgs {
    pub plan: PathBuf,
    pub operations: Vec<ActionOperation>,
    pub json: bool,
    pub force: bool,
}

/// `inspect <file> [--json] [--media | --images | --fields | --outline | --attachments]` — the acceptance instrument.
#[derive(Debug, Clone)]
pub struct InspectArgs {
    pub input: PathBuf,
    pub json: bool,
    /// Report multimedia annotations and 3D streams instead of pages.
    pub media: bool,
    /// Report image XObjects and their stored stream lengths instead of pages.
    pub images: bool,
    /// Report form fields with their `/FT`, `/T`, `/V` and `/AP` presence.
    pub fields: bool,
    /// Report the `/Outlines` bookmark tree instead of pages.
    pub outline: bool,
    /// Report embedded portfolio attachments instead of pages.
    pub attachments: bool,
    /// Report each page's decoded content stream as text instead of pages.
    pub content: bool,
}

/// `annotations <file> [--json]` — the Libellus marks in a file, read back into
/// the plan without writing anything.
#[derive(Debug, Clone)]
pub struct AnnotationsArgs {
    pub input: PathBuf,
    pub json: bool,
}

/// The mark an `annot` command creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotKindArg {
    Note,
    Highlight,
    StrikeOut,
    Underline,
    FreeText,
}

impl AnnotKindArg {
    pub fn as_str(self) -> &'static str {
        match self {
            AnnotKindArg::Note => "note",
            AnnotKindArg::Highlight => "highlight",
            AnnotKindArg::StrikeOut => "strikeout",
            AnnotKindArg::Underline => "underline",
            AnnotKindArg::FreeText => "freetext",
        }
    }
}

fn parse_annot_kind(text: &str) -> Option<AnnotKindArg> {
    match text.trim().to_ascii_lowercase().as_str() {
        "note" => Some(AnnotKindArg::Note),
        "highlight" => Some(AnnotKindArg::Highlight),
        "strikeout" => Some(AnnotKindArg::StrikeOut),
        "underline" => Some(AnnotKindArg::Underline),
        "freetext" | "free-text" => Some(AnnotKindArg::FreeText),
        _ => None,
    }
}

/// `annot <kind> <in> --rect "…" -o <out> [--contents "…"] [--pages 1-3]`
#[derive(Debug, Clone)]
pub struct AnnotArgs {
    pub kind: AnnotKindArg,
    pub input: PathBuf,
    pub output: PathBuf,
    /// Four page-space numbers: `llx,lly,urx,ury`.
    pub rect: [f64; 4],
    pub contents: String,
    pub author: String,
    pub font_size: Option<f64>,
    pub pages: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `annot delete <in> --nm "libellus:3" -o <out> …`
#[derive(Debug, Clone)]
pub struct AnnotDeleteArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    /// A Libellus `/NM` value, parsed once here so the command cannot invent a
    /// second definition of our annotation identity.
    pub nm: String,
    pub serial: u64,
    pub json: bool,
    pub force: bool,
}

/// What a read-only `annot` run asks for (FR-49, FR-50).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotReadMode {
    /// Every `/Annots` entry on one page, or on every page.
    List { page: Option<u32> },
    /// One comment record per annotation, filtered and sorted.
    Summary {
        filter_author: Option<String>,
        sort: SortKey,
        /// `Some(true)` keeps resolved comments, `Some(false)` unresolved.
        resolved: Option<bool>,
    },
}

/// `annot --list [--page 3] [--json]` or
/// `annot --summary [--filter-author "…"] [--sort page|author|date]
/// [--resolved|--unresolved] [--json]` — read annotations without writing.
#[derive(Debug, Clone)]
pub struct AnnotReadArgs {
    pub input: PathBuf,
    pub mode: AnnotReadMode,
    pub json: bool,
}

/// The watermark job model lives in core so the CLI, the batch runner and the
/// GUI validate one spec rather than three copies of one.
pub use libellus_core::overlay::{
    WatermarkContent, WatermarkJobSpec, DEFAULT_WATERMARK_ANCHOR, DEFAULT_WATERMARK_FONT_SIZE,
    DEFAULT_WATERMARK_OPACITY,
};

/// `watermark <in> (--text "…" | --stamp … | --image … | --header-… | --bates …) -o <out>`
#[derive(Debug, Clone)]
pub struct WatermarkArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub content: WatermarkContent,
    pub anchor: String,
    /// Percent, `0.0..=100.0`. The core sees the fraction.
    pub opacity: f64,
    pub font_size: f64,
    pub pages: Option<String>,
    /// The `{date}` token's value or a stamp's date. No clock is read by core.
    pub date: Option<String>,
    pub json: bool,
    pub force: bool,
}

impl WatermarkArgs {
    pub fn job(&self) -> WatermarkJobSpec {
        WatermarkJobSpec {
            content: self.content.clone(),
            anchor: self.anchor.clone(),
            opacity: self.opacity,
            font_size: self.font_size,
            pages: self.pages.clone(),
            date: self.date.clone(),
        }
    }
}

pub const DEFAULT_PAGE_NUMBER_FORMAT: &str = "{page} / {total}";
pub const DEFAULT_PAGE_NUMBER_ANCHOR: &str = "bottom-centre";
pub const DEFAULT_PAGE_NUMBER_OPACITY: f64 = 100.0;
pub const DEFAULT_PAGE_NUMBER_FONT_SIZE: f64 =
    libellus_core::overlay::DEFAULT_PAGE_NUMBER_FONT_SIZE;

/// `pagenum <in> -o <out> [--format …] [--start-at 1] [--skip-first]`
#[derive(Debug, Clone)]
pub struct PagenumArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub format: String,
    pub prefix: String,
    pub suffix: String,
    pub start_at: u32,
    pub skip_first: bool,
    pub anchor: String,
    pub opacity: f64,
    pub font_size: f64,
    pub pages: Option<String>,
    /// The `{date}` token's value. No clock is read by the core or by this parser.
    pub date: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// One action of the `layers` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayersAction {
    List,
    Hide(String),
    Show(String),
}

/// `layers <file> --list [--json]`
/// `layers <file> --hide "Watermark" -o <out> [--pages 1-3]`
#[derive(Debug, Clone)]
pub struct LayersArgs {
    pub input: PathBuf,
    pub action: LayersAction,
    pub output: Option<PathBuf>,
    pub pages: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// `spell --pack <dir> --text "…" [--json] [--suggest]`
/// `spell --pack <dir> --file <pdf> [--pages 1-3] [--json] [--suggest]`
///
/// `pack` is a path to either the `.aff` file or a directory holding exactly one
/// `.aff` and its `.dic`. It is never discovered from an environment variable or
/// a home directory: a spell checker that silently picks a dictionary is a spell
/// checker whose answers cannot be explained. `--file` checks extracted page
/// text and annotation bodies with the same dictionary; `--text` stays available
/// for a string that did not come from a document.
#[derive(Debug, Clone)]
pub struct SpellArgs {
    pub pack: PathBuf,
    pub text: String,
    /// A PDF whose extracted text and annotation bodies are checked through the
    /// same dictionary as `--text`.
    pub file: Option<PathBuf>,
    pub pages: Option<String>,
    pub json: bool,
    pub suggest: bool,
}

pub const DEFAULT_SIGN_ANCHOR: &str = "bottom-right";
pub const DEFAULT_SIGN_WIDTH_MM: f64 = 45.0;
pub const DEFAULT_SIGN_HEIGHT_MM: f64 = 15.0;
pub const DEFAULT_SIGN_FIELD_NAME: &str = "Signature1";
pub const DEFAULT_SIGN_FIELD_PAGE: u32 = 1;
/// 200 x 60 pt at the lower-left of the page, the conventional size of a
/// visible signature field.
pub const DEFAULT_SIGN_FIELD_RECT: [f64; 4] = [36.0, 36.0, 236.0, 96.0];

/// Which of the three `sign` modes was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignMode {
    /// `--quick`: a visual image, name and date baked into the page.
    Quick,
    /// `--cert`: a certificate signature in a `/Sig` field (FR-105).
    Certificate,
    /// `--verify`: read a saved file and report the signature's digest match.
    Verify,
}

/// `sign --quick <in> --image sig.png --name "A. Rahman" --date "…" -o <out>`
/// or `sign --cert <in> --cert signer.p12 [--reason …] -o <out>`
/// or `sign --verify <in>`
///
/// Quick signing is visual only; it is not a certificate and carries no `/Sig`.
/// The certificate mode signs with a PKCS#12 signer and writes a `/Sig` field
/// with `/ByteRange` and a detached PKCS#7. The verify mode reads a file and
/// writes nothing. The date is required for `--quick` and optional for
/// `--cert`: the CLI reads no clock, so nothing is invented when it is absent.
#[derive(Debug, Clone)]
pub struct SignArgs {
    pub mode: SignMode,
    pub input: PathBuf,
    pub output: PathBuf,
    pub image: PathBuf,
    /// The caption name for `--quick`, or `/Name` for `--cert`. Empty in
    /// certificate mode means the certificate's subject is used.
    pub name: String,
    pub date: String,
    pub anchor: String,
    pub width_mm: f64,
    pub height_mm: f64,
    pub pages: Option<String>,
    /// `--cert`: the PKCS#12 file holding the signer's certificate and key.
    pub cert: Option<PathBuf>,
    /// `--password`: the PKCS#12 password. Empty when not given.
    pub password: String,
    pub reason: Option<String>,
    pub location: Option<String>,
    /// 1-based page that receives the `/Sig` field.
    pub page: u32,
    /// The `/Sig` field rectangle, in points.
    pub rect: [f64; 4],
    pub field_name: String,
    pub json: bool,
    pub force: bool,
}

pub const DEFAULT_PRINT_SHEET: &str = "a4";
pub const DEFAULT_PRINT_NUP: &str = "1x1";
pub const DEFAULT_PRINT_ORIENTATION: &str = "portrait";
pub const DEFAULT_PRINT_MARKS: &str = "none";

/// `print <in> --nup 2x2 --sheet a4 --marks crop -o job.pdf`
///
/// The file is a print-ready PDF, not a spooler job. The app's Print command
/// writes this file and opens the OS dialog for it; this headless command does
/// neither, and its report says so.
#[derive(Debug, Clone)]
pub struct PrintArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub sheet: SheetSize,
    pub orientation: Orientation,
    pub nup: NUp,
    pub booklet: bool,
    pub marks: Marks,
    pub pages: Option<String>,
    pub json: bool,
    pub force: bool,
}

/// The whole surface, in one string, printed by `--help` and appended to every
/// usage failure so the reader never has to run a second command to find out what
/// was expected.
pub const USAGE: &str = "\
libellus-cli — the headless Libellus command surface

USAGE
  libellus-cli probe   <file> [--json] [--render] [--permissions]
                          [--password <pw>]
  libellus-cli pages   <file> [--json]
  libellus-cli merge   <file> <file> [<file> ...] -o <out> [--json] [--force]
  libellus-cli split   <file> --ranges \"1-10,11-24,25\" -d <dir> [--json] [--force]
                          or --by-size 5M -d <dir> [--json] [--force]
                          or --by-bookmark [--level 2] -d <dir> [--json] [--force]
  libellus-cli rotate  <file> --pages 3 --by 90 -o <out> [--json] [--force]
  libellus-cli crop    <file> --rect "20,30,400,600" -o <out> [--pages 1-3] [--json] [--force]
                          or --reset -o <out> [--pages 1-3] [--json] [--force]
  libellus-cli background <file> --colour FFF8E1 -o <out> [--pages 1-3] [--json] [--force]
                          or --image <file.jpg> -o <out> [--pages 1-3] [--json] [--force]
  libellus-cli convert  <file> --format pptx -o <out.pptx> [--dpi 150]
                          [--pages 1-3] [--json] [--force]
                          or --format docx -o <out.docx> [--pages 1-3]
                          [--json] [--force]
                          or --format xlsx -o <out.xlsx> [--pages 1-3]
                          [--json] [--force]
                          or --format tiff -o <out.tiff> [--dpi 150]
                          [--pages 1-3] [--json] [--force]
                          or --image <file.png> -o <out.pdf> [--dpi 150]
                          [--json] [--force]
  libellus-cli layout   <file> --page 3 [--json]
  libellus-cli edit     <file> --page 3 --block 2 --text "replacement" -o <out>
                          [--font-file <face.ttf> --font "Source Sans 3"]
                          [--json] [--force]
  libellus-cli redact   <file> --page 4 --rect "20,300,400,320" --apply -o <out>
                          [--json] [--force]
                          or --image-pixels --apply -o <out> [--json] [--force]
                          or --verify [--json]
                          or --find nik,email,card --dry-run [--pages 1-3] [--json]
                          or --find nik,email,card --confirm 1,3 -o <out>
                             [--pages 1-3] [--json] [--force]
  libellus-cli image   <file> --page 2 (--name Im1 | --object 7)
                          [--replace <file.png|jpg>]
                          [--crop \"left,top,right,bottom\"] [--rotate 90]
                          [--resize \"120,80\"] [--opacity 50] -o <out>
                          [--json] [--force]
  libellus-cli handoff <file> --page 2 --rect \"llx,lly,urx,ury\" [--dpi 300]
                          -o <region.png> [--json] [--force]
                          or --place <region.json> --file <edited.png>
                          -o <out.pdf> [--json] [--force]
  libellus-cli form    <file> --add text --page 2 --rect \"…\" --name total
                          [--value \"…\"] [--option \"…\"] [--url \"https://…\"]
                          [--font-size 10] -o <out> [--json] [--force]
                          or --fill total=1200 [--fill …] -o <out> [--json] [--force]
                          or --calc total=A+B [--calc …] -o <out> [--json] [--force]
                          or --detect [--pages 1-3] [--json]
                          or --detect --select 1,3 -o <out> [--pages 1-3] [--json] [--force]
  libellus-cli preflight <file> [--profile offset] [--min-dpi 150] [--json]
  libellus-cli import  --from docx <file.docx> --converter <path> -o <out.pdf>
                          [--json] [--force]
  libellus-cli scan    --device [--json]
                          or --scanner <id> [--dpi 300] -o <out.pdf>
                          [--json] [--force]
  libellus-cli inspect <file> [--json] [--media | --images | --fields | --outline | --attachments | --content]
  libellus-cli sanitise <file> -o <out> [--json] [--force]
  libellus-cli bookmarks <file> --add "Ch 1" --page 3 [--under "Part 1"]
                          -o <out> [--json] [--force]
                          or --remove "Ch 1" -o <out> [--json] [--force]
  libellus-cli links   <file> --add --page 1 --rect "20,30,400,50"
                          (--target-page 5 | --uri https://example.org/)
                          -o <out> [--json] [--force]
  libellus-cli text    <file> --format txt|md|rtf|html -o <out>
                          [--pages 1-3] [--json] [--force]
  libellus-cli new     --pages 3 --size a4 -o blank.pdf [--json] [--force]
  libellus-cli attach  add <file> --file <path> -o <out> [--json] [--force]
                          or extract <file> --name <name> -o <out> [--json] [--force]
                          or list <file> [--json]
  libellus-cli compress <file> --preset web|print|archive [--image-quality 60]
                          -o <out> [--json] [--force]
  libellus-cli encrypt <file> --aes256 --user-password <pw>
                          [--owner-password <pw>] [--no-print] [--no-copy]
                          [--no-edit] -o <out> [--json] [--force]
  libellus-cli repair  <file> -o <out> [--json] [--force]
  libellus-cli compare <a.pdf> <b.pdf> [--json]
  libellus-cli batch   --job convert|compress|watermark|ocr
                          --files a.pdf b.pdf --out <dir/>
                          [--format pptx|docx|xlsx|tiff] [--dpi 150]
                          [--preset web|print|archive] [--image-quality 60]
                          [--text "DRAFT"] [--stamp approved|draft|custom]
                          [--image <file.png|jpg>] [--width 40] [--height 20]
                          [--header-left "…"] [--header-centre "…"]
                          [--header-right "…"] [--footer-left "…"]
                          [--footer-centre "…"] [--footer-right "…"]
                          [--margin 12] [--bates "ACME-"] [--bates-suffix ""]
                          [--start 1] [--date "…"]
                          [--anchor centre] [--opacity 20]
                          [--font-size 24] [--pages 1-3]
                          [--page 1 --font-file <face.ttf> --font "<name>"]
                          [--show-layer] [--json] [--force]
  libellus-cli action  run plan.json --files a.pdf b.pdf [--out <dir/>]
                          [--json] [--force]
                          or record plan.json --step watermark --text "DRAFT"
                             [--step compress --preset web]
                             [--step convert --format pptx]
                             [--step ocr --page 1 --font-file <face.ttf>
                                --font "<name>"]
                             [--json] [--force]
  libellus-cli annotations <file> [--json]
  libellus-cli annot    <kind> <file> --rect "20,30,400,40" -o <out>
                          [--contents "…"] [--author "…"] [--font-size 10]
                          [--pages 1-3] [--json] [--force]
  libellus-cli annot    delete <file> --nm "libellus:3" -o <out> [--json] [--force]
  libellus-cli annot    --list <file> [--page 3] [--json]
                          or --summary <file> [--filter-author "…"]
                             [--sort page|author|date] [--resolved|--unresolved]
                             [--json]
  libellus-cli watermark <file> --text \"DRAFT\" -o <out> [--anchor centre]
                          [--opacity 20] [--font-size 24] [--pages 1-3]
                          [--date \"…\"] [--json] [--force]
                          or --stamp approved|draft|custom [--text "…"]
                          or --image <file.png|jpg> [--width 40] [--height 20]
                          or --header-left "…" … --footer-right "…" [--margin 12]
                          or --bates "ACME-" [--bates-suffix "…"] [--width 6]
                             [--start 1]
  libellus-cli pagenum  <file> -o <out> [--format \"{page} / {total}\"]
                          [--prefix …] [--suffix …] [--start-at 1] [--skip-first]
                          [--anchor bottom-centre] [--opacity 100] [--font-size 10]
                          [--pages 1-3] [--date \"…\"] [--json] [--force]
  libellus-cli layers  <file> --list [--json]
                          or --hide \"Watermark\" -o <out> [--pages 1-3] [--json] [--force]
                          or --show \"Watermark\" -o <out> [--pages 1-3] [--json] [--force]
  libellus-cli spell   --pack <dir> --text \"teh cat\" [--json] [--suggest]
                          or --pack <dir> --file <pdf> [--pages 1-3] [--json] [--suggest]
  libellus-cli print   <file> -o <out> [--sheet a4|letter|a3] [--nup 2x2]
                          [--orientation portrait|landscape] [--booklet]
                          [--marks crop|none] [--pages 1-3] [--json] [--force]
  libellus-cli sign    --quick <file> --image <file.png> --name \"A. Rahman\"
                          --date \"14 December 2026\" -o <out> [--anchor bottom-right]
                          [--width 45] [--height 15] [--pages 1-3] [--json] [--force]
                          or --cert <file.p12> [--password <pw>] [--reason <text>]
                          [--location <text>] [--name <text>] [--date <date>]
                          [--page 1] [--rect \"llx,lly,urx,ury\"]
                          [--field-name Signature1] -o <out> [--json] [--force]
                          or --verify <file> [--json]
  libellus-cli ocr     --recognize <file> --page 3 --lang en
                          --font-file <face.ttf> --font <name> -o <out>
                          [--pack <root>] [--dpi 300] [--show-layer]
                          [--json] [--force]
                          or --detect <file> --page 3 [--pack <root>] [--json]
                          or --rebuild-font <file> --page 3 --font-file <face.ttf>
                             --font \"Substitute Face\" -o <out> [--show-layer]
                             [--json] [--force]
  libellus-cli ai      summarize <file> [--pages 1-3] [--max-sentences 5]
                          [--pack <dir>] [--json]
                          or ask <file> --question \"…\" [--pages 1-3]
                          [--pack <dir>] [--json]
                          or translate <file> --to <lang> [--pages 1-3]
                          [--pack <dir>] [--json]

OPTIONS
  --json          Print one JSON object on stdout instead of human text.
  --media         List multimedia annotations and 3D streams with their page.
  --images        List image XObjects with their stored stream lengths.
  --fields        List form fields with /FT, /T, /V and whether /AP is present.
  --hide          Hide the named optional-content layer by writing /D /OFF.
  --show          Show the named optional-content layer by removing it from /D /OFF.
  --list          List layers and their default state, or with `annot` list
                  every /Annots entry on a page, ours or foreign.
  --render        Probe the renderer as well as the file: fail with status 78
                  and name the searched paths when pdfium is absent. Plain
                  `probe` never loads the library.
  --force         Replace an existing output file. Without it a free name
                  beside the target is written (out_2.pdf), so a file already
                  on disk is never lost by a mistyped command.
  -o, --output    The output file. Required by merge, rotate, crop, background,
                  convert, edit, redact --apply, image, handoff, form, watermark,
                  pagenum, sign and print.
  --out           The output directory for batch and action run. Created when
                  absent; each input keeps its own stem inside it.
  --job           The batch operation: convert, compress, watermark or ocr.
  --files         The input files for batch and action run, given as a list
                  after the flag. Each input gets one result record.
  --step          Starts one operation in an action record: watermark,
                  compress, convert or ocr. Repeat it for a sequence; each
                  operation's flags follow its --step.
  -d, --dir       The output directory. Required by split.
  --by-size       Target size per split output, e.g. 5M (binary multiples).
                  Used by split instead of --ranges.
  --by-bookmark   Split at the pages the outline entries at --level point at.
                  Used by split instead of --ranges.
  --level         Outline level for --by-bookmark, 1 = top level. Default 1.
  --preset        Compression preset for compress: web, print or archive.
  --image-quality Image quality 1-100 for compress. Overrides the preset's
                  default; 100 re-encodes no image.
  --aes256        Encrypt with the PDF Standard Security Handler revision 6
                  and AES-256. Required by encrypt; no other handler is written.
  --user-password The open password for encrypt. Empty means the file opens
                  without a password and only permissions restrict it.
  --owner-password The owner password for encrypt. Optional; defaults to the
                  user password as the specification prescribes.
  --no-print      Deny printing in the encrypted file's permissions.
  --no-copy       Deny copying text and images in the encrypted file's permissions.
  --no-edit       Deny editing in the encrypted file's permissions.
  --permissions   Probe reports the document's permission bits. Used by probe.
  --min-dpi       Image resolution threshold in DPI, 36 to 2400, for preflight.
                  Images placed below it are reported; without it the image
                  check is skipped.
  -r, --ranges    Page ranges, 1-based and inclusive: 1-10,11-24,25
  -p, --pages     Pages to act on, 1-based: 3 or 1-3,7
  --page          One 1-based page number. Required by layout, edit, redact,
                  image, links and bookmarks --add.
  --block         The 1-based block number printed by layout. Required by edit.
  --text          Replacement text for edit, or quoted text for spell.
  --font-file     TrueType file to subset and embed for an edit. Needs --font.
  --font          Face name written to /BaseFont. Needs --font-file.
  --rect          Rectangle in page points: llx,lly,urx,ury. Used by crop,
                  annot and redact; redact removes the text or image pixels inside it.
  --image-pixels  Redact image samples instead of text. Requires --apply.
  --find          Comma list of candidate kinds: nik, email, card. Reports
                  matches with page, box and text; redacts nothing by itself.
  --dry-run       Report --find candidates only. Takes no output file.
  --confirm       Comma list of candidate ids to redact, from a --dry-run
                  report. Needs --find and -o <out>. An empty set is refused.
  --apply         Write a redacted copy. Requires -o <out>.
  --verify        Re-extract a saved file and report surviving glyphs; no write.
  --reset         Write a /CropBox equal to the page's /MediaBox
  --name          The image's resource name in the page, as printed by
                  `inspect --images` without its slash. Used by image.
  --object        The image's object number, as printed by `inspect --images`
                  in the obj column. Used by image instead of --name.
  --replace       PNG or JPEG file written over the image object under the same
                  object id. Used by image.
  --crop          Image-pixel crop left,top,right,bottom inside the pixel grid.
                  Used by image; refuses a rectangle outside the image.
  --rotate        Clockwise degrees composed into the placement matrix, a
                  multiple of 90. Used by image.
  --resize        Displayed width,height in points composed into the placement
                  matrix. Used by image.
  --place         A handoff sidecar JSON. Places --file back at the sidecar's
                  page, rectangle and DPI; refuses a changed page or pixel size.
  --file          The edited image (PNG or JPEG) to place back for handoff
                  --place, or the file to attach for `attach add`.
  --add           Field type to create for form: text, checkbox, dropdown,
                  radio or pushbutton. Needs --page, --rect and --name. For
                  bookmarks, adds an entry. For links, adds a link annotation.
  --value         Initial value for form --add. Checkbox takes on or off.
                  Radio takes the button's option value; pushbutton takes its
                  caption.
  --option        One dropdown option; repeat for each option. Used with
                  form --add dropdown.
  --url           http:// or https:// URL a pushbutton's /SubmitForm action
                  posts to. Used with form --add pushbutton; nothing is sent
                  by Libellus.
  --fill          name=value for an existing field; repeat for several. Writes
                  /V and regenerates the appearance. Used by form.
  --calc          target=expression in simplified field notation, such as
                  total=A+B or t=SUM(A,B)*0.11; repeat for several. Functions
                  are limited to SUM, AVG, MIN, MAX, ABS and ROUND. Used by form.
  --detect        List form field candidates from text labels ending with a
                  colon. Detection is a suggestion; nothing is written.
  --select        Comma list of candidate ids from form --detect to create.
                  Needs --detect and -o <out>.
  --profile       Preflight profile. Only `offset` is defined. Read-only;
                  findings never change the file.
  --from          Input format for import: docx, xlsx or pptx. Inferred from
                  the file name when omitted.
  --converter     Path to the converter binary for import. Started with an
                  argument vector and no shell; refused when it contains a
                  shell character or is not a file. With none, the command is
                  unavailable and names the `import.converter` setting.
  --device        List scanners through the platform API. Takes no value and
                  writes nothing. Used by scan.
  --scanner       Device id from `scan --device` to scan one page from. Used by
                  scan with -o <out.pdf>.
  --colour        A solid background as six hex digits, with or without #.
  --image         A JPEG background, a PNG/JPEG signature image for `sign`, a
                  PNG/JPEG stamp for `watermark --image`, or a PNG turned into
                  a one-page PDF by `convert --image`. Backgrounds take JPEG
                  only: a decoder is not used to re-encode a colour the caller
                  already supplied. Nothing is downloaded.
  --format        Export format: pptx (one raster slide per page), docx
                  (editable text flow), xlsx (proposed table structure), or
                  tiff (one multi-page TIFF, one IFD per page). For `text`:
                  txt, md, rtf or html. For pagenum: the token template.
  --dpi           Raster resolution: 72 to 600. Default 150 for convert --format
                  pptx, convert --format tiff and convert --image, 300 for
                  handoff and ocr --recognize. Refused with docx and xlsx.
  -b, --by        Degrees to rotate by: a multiple of 90, clockwise.
  --anchor        One of the nine positions: top-left, top-centre, top-right,
                  middle-left, centre, middle-right, bottom-left, bottom-centre,
                  bottom-right. Watermark default centre; pagenum bottom-centre.
  --opacity       Percent, 0 to 100. Watermark default 20; pagenum default 100.
                  For image, sets the placement's /ca as a fraction of this.
  --font-size     Point size, 6 to 96 for watermark. Default 24 for text and
                  stamps, 9 for header/footer, 10 for Bates. Page numbers
                  default 10. Freetext annotations: 4 to 72, default 10.
  --format        Page-number tokens: {page}, {page:03}, {total}, {date}.
                  Unknown tokens are refused, not printed literally.
  --prefix        Text before a page number. Default empty.
  --suffix        Text after a page number. Default empty.
  --start-at      Number printed on the first page. Default 1.
  --skip-first    Leave the first page of the document unnumbered.
  --date          The value of {date} or a stamp's date. Required when a
                  page-number or header/footer template uses {date}. For a
                  stamp, --stamp or a header/footer slot with {date}, the CLI
                  reads the system clock as YYYY-MM-DD when --date is absent
                  and says so in the report. The core has no clock.
  --stamp         A dynamic stamp: approved, draft, or custom with --text.
                  The date is appended to the stamp's own text.
  --header-left   Header slot text: --header-left, --header-centre and
  --header-centre --header-right (same for --footer-*). Tokens {page},
  --header-right  {page:03}, {total} and {date} resolve per page.
  --footer-left   Footer slots, same three positions as the header.
  --footer-centre
  --footer-right
  --margin        Header/footer margin from the page edge in millimetres.
                  Default 12.
  --bates         Bates prefix for watermark: a fixed-width counter label
                  with --width, --bates-suffix and --start. In a batch the
                  counter continues across files.
  --bates-suffix  Text after a Bates number. Default empty.
  --start         Bates number printed on the first stamped page. Default 1.
  --quick         A visual signature: an image, name and date baked into the
                  page. No certificate is created and no /Sig field is written.
  --cert          Sign with a certificate from a PKCS#12 file: a /Sig field,
                  /ByteRange, and a detached PKCS#7 with /SubFilter
                  /adbe.pkcs7.detached, applied as the last step of the write
                  path. RC2-encrypted PKCS#12 files and non-RSA keys are
                  refused by name.
  --password      The PKCS#12 password for sign --cert, or the open password
                  probe uses to read an encrypted file. Empty when not given.
  --reason        The signature dictionary's /Reason text. Optional.
  --location      The signature dictionary's /Location text. Optional.
  --page          The 1-based page that receives the /Sig field. Default 1.
  --rect          The /Sig field rectangle: llx,lly,urx,ury in points.
                  Default 36,36,236,96.
  --field-name    The /Sig field's /T name. Default Signature1.
  --recognize     OCR from pixels: rasterise the page, load a local language
                  pack and write recognised word boxes as a Tr 3 layer. This
                  build has no pixel recogniser and refuses instead of inventing
                  words. Needs --lang, -o, --font-file and --font.
  --detect        OCR language detection: suggest a language from the page's
                  recognised characters and report the evidence. Suggestion
                  only; an ambiguous page is reported ambiguous. Used by ocr.
  --rebuild-font  OCR font reconstruction: fit a substitute face to the
                  recognised word boxes and write a Tr 3 layer. Names the
                  substitute face and states that it is a substitute. Used by
                  ocr with -o <out>, --font-file and --font.
  --lang          Language code for ocr --recognize. It names a directory under
                  the pack root; nothing is downloaded or guessed.
  --show-layer    Write the OCR layer in render mode 0 so it is visible.
                  Requires ocr --recognize or --rebuild-font.
  --verify        Read a saved file and report whether the signature's digest
                  matches the signed range and which certificate signed it.
                  Never says valid: no trust store is bundled.
  --name          The signer's name shown under the signature image, or /Name
                  for --cert (default: the certificate subject).
  --width         Signature width in millimetres (default 45), or an image
                  stamp's width in millimetres, or the Bates digit count
                  (1 to 12, default 6).
  --height        Signature height in millimetres (default 15), or an image
                  stamp's height in millimetres. Refused with --bates.
  --sheet         Print sheet: a4, letter or a3. Default a4.
  --nup           Source pages per sheet, columns x rows: 1x1 to 4x4. Default 1x1.
  --orientation   portrait or landscape. Default portrait. A booklet is always
                  landscape on two columns, whatever --nup says.
  --booklet       Fold order: [last, first], [second, last-1], with a blank half
                  when the page count is odd. Overrides --nup.
  --marks         crop or none. Default none. Crop marks are drawn outside the
                  placed page rectangle, not over it.
  -h, --help      Print this text and exit 0.
  -V, --version   Print the version and exit 0.
  --pack          A spelling pack: a directory holding one .aff and its .dic, or
                  the .aff path itself. For ocr --detect and --recognize, the
                  root that holds language pack directories named by language
                  code. For ai, a
                  model pack directory or a root holding packs (each with a
                  pack.json). Nothing is bundled and nothing is fetched.
  --question      The question for `ai ask`. The answer is extractive and cites
                  the page each sentence came from.
  --to            Target language code for `ai translate`, one of the pairs the
                  imported pack names.
  --max-sentences Sentences in an `ai summarize` summary. Default 5.
  --outline       Report the /Outlines bookmark tree with title, page and depth.
                  Used by inspect.
  --attachments   Report embedded portfolio attachments with name and size.
  --content       Report each page's decoded content stream as text. A
                  text-showing operator such as `(APPROVED 2026-12-11) Tj`
                  appears verbatim, so a stamp can be found with a search.
                  Used by inspect.
  --size          Standard page size for `new`: a4, a3, letter or legal.
                  Default a4.
  --remove        Title of a bookmark entry to remove, with its children. Used
                  by bookmarks instead of --add.
  --under         Title of an existing bookmark to nest --add under. Used by
                  bookmarks with --add.
  --target-page   Destination page of an internal link, 1-based. Used by links
                  instead of --uri.
  --uri           Destination address of an external link. Used by links
                  instead of --target-page.
  --contents      Annotation body. Required by note and freetext.
  --author        Annotation author (/T). Empty when not given.
  --summary       Report one comment record per annotation with author, page,
                  date, body and resolved state. Used by annot.
  --filter-author Keep only comments whose author matches, ignoring case.
                  Used by annot --summary; the report states both counts.
  --sort          Comment order for annot --summary: page, author or date.
                  Default page.
  --resolved      Keep only resolved comments. Used by annot --summary.
  --unresolved    Keep only unresolved comments. Used by annot --summary.
  --suggest       Add up to five replacement candidates per misspelling.
  --              Everything after this is a file name, even if it starts -.

EXIT CODES (ADR-12)
  0 ok   64 usage   65 damaged input   66 missing input
  73 unwritable target   74 I/O   76 unsupported or encrypted
  78 pdfium or OCR models missing
";

/// Parses `argv` (already stripped of the program name).
pub fn parse(argv: Vec<OsString>) -> Result<Parsed, Failure> {
    let first = match argv.first() {
        Some(first) => first,
        None => {
            return Err(Failure::usage(format!(
                "No subcommand was given.\n\n{USAGE}"
            )))
        }
    };

    let name = match first.to_str() {
        Some(name) => name,
        None => {
            return Err(Failure::usage(format!(
                "The subcommand name is not valid UTF-8.\n\n{USAGE}"
            )))
        }
    };

    let rest: &[OsString] = argv.get(1..).unwrap_or(&[]);

    match name {
        "-h" | "--help" | "help" => Ok(Parsed::Help(USAGE.to_string())),
        "-V" | "--version" | "version" => Ok(Parsed::Version(version_line())),
        "probe" => parse_probe(rest).map(Command::Probe).map(Parsed::Run),
        "pages" => parse_pages(rest).map(Command::Pages).map(Parsed::Run),
        "merge" => parse_merge(rest).map(Command::Merge).map(Parsed::Run),
        "split" => parse_split(rest).map(Command::Split).map(Parsed::Run),
        "rotate" => parse_rotate(rest).map(Command::Rotate).map(Parsed::Run),
        "crop" => parse_crop(rest).map(Command::Crop).map(Parsed::Run),
        "background" => parse_background(rest)
            .map(Command::Background)
            .map(Parsed::Run),
        "convert" => parse_convert(rest).map(Command::Convert).map(Parsed::Run),
        "layout" => parse_layout(rest).map(Command::Layout).map(Parsed::Run),
        "edit" => parse_edit(rest).map(Command::Edit).map(Parsed::Run),
        "redact" => parse_redact(rest).map(Command::Redact).map(Parsed::Run),
        "image" => parse_image(rest).map(Command::Image).map(Parsed::Run),
        "handoff" => parse_handoff(rest)
            .map(Command::Handoff)
            .map(Parsed::Run),
        "form" => parse_form(rest).map(Command::Form).map(Parsed::Run),
        "preflight" => parse_preflight(rest)
            .map(Command::Preflight)
            .map(Parsed::Run),
        "import" => parse_import(rest).map(Command::Import).map(Parsed::Run),
        "scan" => parse_scan(rest).map(Command::Scan).map(Parsed::Run),
        "inspect" => parse_inspect(rest).map(Command::Inspect).map(Parsed::Run),
        "annotations" => parse_annotations(rest)
            .map(Command::Annotations)
            .map(Parsed::Run),
        "annot" => {
            let first = rest.first().and_then(|token| token.to_str());
            let is_read = match first {
                Some(token) if token == "--list" || token == "--summary" => true,
                Some(token) if parse_annot_kind(token).is_some() => false,
                _ => rest
                    .iter()
                    .any(|token| token == "--list" || token == "--summary"),
            };
            if is_read {
                parse_annot_read(rest).map(Command::AnnotRead).map(Parsed::Run)
            } else {
                match rest.split_first() {
                    Some((first, tail)) if first.as_os_str() == OsStr::new("delete") => {
                        parse_annot_delete(tail)
                            .map(Command::AnnotDelete)
                            .map(Parsed::Run)
                    }
                    _ => parse_annot(rest).map(Command::Annot).map(Parsed::Run),
                }
            }
        }
        "watermark" => parse_watermark(rest)
            .map(Command::Watermark)
            .map(Parsed::Run),
        "pagenum" => parse_pagenum(rest).map(Command::Pagenum).map(Parsed::Run),
        "spell" => parse_spell(rest).map(Command::Spell).map(Parsed::Run),
        "layers" => parse_layers(rest).map(Command::Layers).map(Parsed::Run),
        "sign" => parse_sign(rest).map(Command::Sign).map(Parsed::Run),
        "print" => parse_print(rest).map(Command::Print).map(Parsed::Run),
        "ocr" => parse_ocr(rest).map(Command::Ocr).map(Parsed::Run),
        "ai" => parse_ai(rest).map(Command::Ai).map(Parsed::Run),
        "sanitise" => parse_sanitise(rest).map(Command::Sanitise).map(Parsed::Run),
        "bookmarks" => parse_bookmarks(rest).map(Command::Bookmarks).map(Parsed::Run),
        "links" => parse_links(rest).map(Command::Links).map(Parsed::Run),
        "text" => parse_text(rest).map(Command::Text).map(Parsed::Run),
        "new" => parse_new(rest).map(Command::New).map(Parsed::Run),
        "attach" => parse_attach(rest).map(Command::Attach).map(Parsed::Run),
        "compress" => parse_compress(rest).map(Command::Compress).map(Parsed::Run),
        "encrypt" => parse_encrypt(rest).map(Command::Encrypt).map(Parsed::Run),
        "repair" => parse_repair(rest).map(Command::Repair).map(Parsed::Run),
        "compare" => parse_compare(rest).map(Command::Compare).map(Parsed::Run),
        "batch" => parse_batch(rest).map(Command::Batch).map(Parsed::Run),
        "action" => parse_action(rest).map(Parsed::Run),
        other => Err(Failure::usage(format!(
            "`{other}` is not a subcommand.\n\n{USAGE}"
        ))),
    }
}

fn version_line() -> String {
    format!("libellus-cli {}\n", env!("CARGO_PKG_VERSION"))
}

// ---------------------------------------------------------------------------
// Subcommand parsers
// ---------------------------------------------------------------------------

fn parse_probe(tokens: &[OsString]) -> Result<ProbeArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut render = false;
    let mut permissions = false;
    let mut password: Option<String> = None;
    let mut input: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--render") => render = true,
            Token::Flag("--permissions") => permissions = true,
            Token::Flag("--password") => {
                password = Some(utf8_after(&mut scanner, "--password")?)
            }
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("probe", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "probe reads one file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("probe needs a file to read.")),
    };
    Ok(ProbeArgs {
        input,
        json,
        render,
        permissions,
        password,
    })
}

fn parse_pages(tokens: &[OsString]) -> Result<PagesArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut input: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("pages", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "pages reads one file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("pages needs a file to read.")),
    };
    Ok(PagesArgs { input, json })
}

fn parse_merge(tokens: &[OsString]) -> Result<MergeArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut output: Option<PathBuf> = None;
    let mut inputs: Vec<PathBuf> = Vec::new();

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o")?));
            }
            Token::Flag(flag) => return Err(unknown_option("merge", flag)),
            Token::Value(value) => inputs.push(PathBuf::from(value)),
        }
    }

    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("merge needs an output path: -o <out>.")),
    };
    if inputs.len() < 2 {
        return Err(Failure::usage(format!(
            "merge needs at least two input files, and {} was given.",
            inputs.len()
        )));
    }
    Ok(MergeArgs {
        inputs,
        output,
        json,
        force,
    })
}

fn parse_split(tokens: &[OsString]) -> Result<SplitArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut ranges: Option<String> = None;
    let mut by_size: Option<u64> = None;
    let mut by_bookmark = false;
    let mut level: Option<u32> = None;
    let mut dir: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-r") | Token::Flag("--ranges") => {
                let value = scanner.value_after("--ranges")?;
                match value.into_string() {
                    Ok(text) => ranges = Some(text),
                    Err(_) => {
                        return Err(Failure::usage(
                            "--ranges takes page numbers, and the value given is not valid UTF-8.",
                        ))
                    }
                }
            }
            Token::Flag("--by-size") => {
                let value = utf8_after(&mut scanner, "--by-size")?;
                match libellus_core::split::parse_size(&value) {
                    Some(bytes) => by_size = Some(bytes),
                    None => {
                        return Err(Failure::usage(format!(
                            "`{value}` is not a size. Use a byte count or a K/M/G suffix, e.g. 5M."
                        )))
                    }
                }
            }
            Token::Flag("--by-bookmark") => by_bookmark = true,
            Token::Flag("--level") => level = Some(u32_after(&mut scanner, "--level", 1)?),
            Token::Flag("-d") | Token::Flag("--dir") => {
                dir = Some(PathBuf::from(scanner.value_after("-d")?));
            }
            Token::Flag(flag) => return Err(unknown_option("split", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "split reads one file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("split needs a file to read.")),
    };
    let modes = u8::from(ranges.is_some()) + u8::from(by_size.is_some()) + u8::from(by_bookmark);
    if modes != 1 {
        return Err(Failure::usage(
            "split takes exactly one of --ranges, --by-size or --by-bookmark.",
        ));
    }
    if level.is_some() && !by_bookmark {
        return Err(Failure::usage(
            "--level belongs to --by-bookmark; the other split modes take no level.",
        ));
    }
    let mode = if let Some(ranges) = ranges {
        SplitMode::Ranges(ranges)
    } else if let Some(bytes) = by_size {
        SplitMode::BySize(bytes)
    } else {
        SplitMode::ByBookmark(level.unwrap_or(1))
    };
    let dir = match dir {
        Some(dir) => dir,
        None => return Err(Failure::usage("split needs an output directory: -d <dir>.")),
    };

    Ok(SplitArgs {
        input,
        mode,
        dir,
        json,
        force,
    })
}

fn parse_rotate(tokens: &[OsString]) -> Result<RotateArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut pages: Option<String> = None;
    let mut by: Option<i32> = None;
    let mut output: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                let value = scanner.value_after("--pages")?;
                match value.into_string() {
                    Ok(text) => pages = Some(text),
                    Err(_) => {
                        return Err(Failure::usage(
                            "--pages takes page numbers, and the value given is not valid UTF-8.",
                        ))
                    }
                }
            }
            Token::Flag("-b") | Token::Flag("--by") => {
                let value = scanner.value_after("--by")?;
                let text = match value.to_str() {
                    Some(text) => text,
                    None => {
                        return Err(Failure::usage(
                            "--by takes a number of degrees, and the value given is not valid UTF-8.",
                        ))
                    }
                };
                let degrees: i32 = match text.parse() {
                    Ok(degrees) => degrees,
                    Err(_) => {
                        return Err(Failure::usage(format!(
                            "--by takes a whole number of degrees, and `{text}` is not one."
                        )))
                    }
                };
                if degrees % 90 != 0 {
                    return Err(Failure::usage(format!(
                        "--by must be a multiple of 90, and {degrees} is not."
                    )));
                }
                by = Some(degrees);
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o")?));
            }
            Token::Flag(flag) => return Err(unknown_option("rotate", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "rotate reads one file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("rotate needs a file to read.")),
    };
    let pages = match pages {
        Some(pages) => pages,
        None => {
            return Err(Failure::usage(
                "rotate needs the pages to turn: --pages 3 or --pages 1-3,7.",
            ))
        }
    };
    let by = match by {
        Some(by) => by,
        None => return Err(Failure::usage("rotate needs an angle: --by 90.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("rotate needs an output path: -o <out>.")),
    };

    Ok(RotateArgs {
        input,
        pages,
        by,
        output,
        json,
        force,
    })
}

fn parse_crop(tokens: &[OsString]) -> Result<CropArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut reset = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut rect: Option<[f64; 4]> = None;
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("--reset") => reset = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--rect") => rect = Some(rect_after(&mut scanner, "--rect")?),
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("crop", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "crop reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("crop needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("crop needs -o <out>.")),
    };
    match (&rect, reset) {
        (Some(_), true) => {
            return Err(Failure::usage(
                "crop takes either --rect or --reset, not both.",
            ))
        }
        (None, false) => {
            return Err(Failure::usage(
                "crop needs --rect \"llx,lly,urx,ury\" or --reset.",
            ))
        }
        _ => {}
    }

    Ok(CropArgs {
        input,
        output,
        rect,
        reset,
        pages,
        json,
        force,
    })
}

fn parse_background(tokens: &[OsString]) -> Result<BackgroundArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut colour: Option<Rgb> = None;
    let mut image: Option<PathBuf> = None;
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--colour") => {
                let text = utf8_after(&mut scanner, "--colour")?;
                colour = Some(Rgb::parse_hex(&text).ok_or_else(|| {
                    Failure::usage(format!(
                        "`{text}` is not a colour. Give six hex digits, such as FFF8E1."
                    ))
                })?);
            }
            Token::Flag("--image") => {
                image = Some(PathBuf::from(scanner.value_after("--image")?));
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("background", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "background reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("background needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("background needs -o <out>.")),
    };
    match (&colour, &image) {
        (Some(_), Some(_)) => {
            return Err(Failure::usage(
                "background takes either --colour or --image, not both.",
            ))
        }
        (None, None) => {
            return Err(Failure::usage(
                "background needs --colour RRGGBB or --image <file.jpg>.",
            ))
        }
        _ => {}
    }

    Ok(BackgroundArgs {
        input,
        output,
        colour,
        image,
        pages,
        json,
        force,
    })
}

fn rect_after(scanner: &mut Scanner<'_>, flag: &str) -> Result<[f64; 4], Failure> {
    let text = utf8_after(scanner, flag)?;
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(Failure::usage(format!(
            "`{text}` is not a rectangle. Give four numbers: llx,lly,urx,ury."
        )));
    }
    let mut values = [0.0; 4];
    for (slot, part) in values.iter_mut().zip(parts) {
        let value = part.parse::<f64>().map_err(|_| {
            Failure::usage(format!(
                "`{text}` is not a rectangle: `{part}` is not a number."
            ))
        })?;
        if !value.is_finite() {
            return Err(Failure::usage(format!(
                "`{text}` is not a rectangle: `{part}` is not finite."
            )));
        }
        *slot = value;
    }
    Ok(values)
}

fn parse_inspect(tokens: &[OsString]) -> Result<InspectArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut media = false;
    let mut images = false;
    let mut fields = false;
    let mut outline = false;
    let mut attachments = false;
    let mut content = false;
    let mut input: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--media") => media = true,
            Token::Flag("--images") => images = true,
            Token::Flag("--fields") => fields = true,
            Token::Flag("--outline") => outline = true,
            Token::Flag("--attachments") => attachments = true,
            Token::Flag("--content") => content = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("inspect", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "inspect reads one file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("inspect needs a file to read.")),
    };
    let modes = u8::from(media)
        + u8::from(images)
        + u8::from(fields)
        + u8::from(outline)
        + u8::from(attachments)
        + u8::from(content);
    if modes > 1 {
        return Err(Failure::usage(
            "inspect takes one of --media, --images, --fields, --outline, --attachments or --content.",
        ));
    }
    Ok(InspectArgs {
        input,
        json,
        media,
        images,
        fields,
        outline,
        attachments,
        content,
    })
}

/// Accumulates the flags a watermark job shares, so `watermark` and `batch
/// --job watermark` read the same names, defaults and ranges in one place.
#[derive(Debug, Default)]
struct WatermarkDraft {
    text: Option<String>,
    stamp: Option<String>,
    image: Option<PathBuf>,
    width: Option<f64>,
    height: Option<f64>,
    header: [Option<String>; 3],
    footer: [Option<String>; 3],
    margin_mm: Option<f64>,
    bates: Option<String>,
    bates_suffix: Option<String>,
    start: Option<u32>,
    anchor: Option<String>,
    opacity: Option<f64>,
    font_size: Option<f64>,
    pages: Option<String>,
    date: Option<String>,
}

impl WatermarkDraft {
    /// Consumes `flag` if it belongs to a watermark job. `Ok(false)` means the
    /// caller's own parser should handle it.
    fn take_flag(&mut self, flag: &str, scanner: &mut Scanner<'_>) -> Result<bool, Failure> {
        match flag {
            "--text" => self.text = Some(utf8_after(scanner, "--text")?),
            "--stamp" => self.stamp = Some(utf8_after(scanner, "--stamp")?),
            "--image" => self.image = Some(PathBuf::from(scanner.value_after("--image")?)),
            "--width" => {
                self.width = Some(number_after(scanner, "--width", 0.0, 100000.0, "units")?)
            }
            "--height" => {
                self.height = Some(number_after(scanner, "--height", 0.0, 100000.0, "units")?)
            }
            "--header-left" => self.header[0] = Some(utf8_after(scanner, "--header-left")?),
            "--header-centre" => self.header[1] = Some(utf8_after(scanner, "--header-centre")?),
            "--header-right" => self.header[2] = Some(utf8_after(scanner, "--header-right")?),
            "--footer-left" => self.footer[0] = Some(utf8_after(scanner, "--footer-left")?),
            "--footer-centre" => self.footer[1] = Some(utf8_after(scanner, "--footer-centre")?),
            "--footer-right" => self.footer[2] = Some(utf8_after(scanner, "--footer-right")?),
            "--margin" => {
                self.margin_mm = Some(number_after(scanner, "--margin", 0.0, 200.0, "millimetres")?)
            }
            "--bates" => self.bates = Some(utf8_after(scanner, "--bates")?),
            "--bates-suffix" => self.bates_suffix = Some(utf8_after(scanner, "--bates-suffix")?),
            "--start" => self.start = Some(u32_after(scanner, "--start", 1)?),
            "--anchor" => {
                let value = utf8_after(scanner, "--anchor")?;
                if parse_anchor(&value).is_none() {
                    return Err(Failure::usage(format!(
                        "`{value}` is not an anchor. Use top-left, top-centre, top-right, middle-left, centre, middle-right, bottom-left, bottom-centre or bottom-right."
                    )));
                }
                self.anchor = Some(value.to_ascii_lowercase());
            }
            "--opacity" => {
                self.opacity = Some(number_after(scanner, "--opacity", 0.0, 100.0, "percent")?)
            }
            "--font-size" => {
                self.font_size =
                    Some(number_after(scanner, "--font-size", 6.0, 96.0, "points")?)
            }
            "-p" | "--pages" => self.pages = Some(utf8_after(scanner, "-p/--pages")?),
            "--date" => self.date = Some(utf8_after(scanner, "--date")?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The flags this draft actually saw, for a job that does not accept them.
    fn used(&self) -> Vec<(&'static str, bool)> {
        vec![
            ("--text", self.text.is_some()),
            ("--stamp", self.stamp.is_some()),
            ("--image", self.image.is_some()),
            ("--width", self.width.is_some()),
            ("--height", self.height.is_some()),
            (
                "--header-left",
                self.header.iter().chain(self.footer.iter()).any(|slot| slot.is_some()),
            ),
            ("--margin", self.margin_mm.is_some()),
            ("--bates", self.bates.is_some()),
            ("--bates-suffix", self.bates_suffix.is_some()),
            ("--start", self.start.is_some()),
            ("--anchor", self.anchor.is_some()),
            ("--opacity", self.opacity.is_some()),
            ("--font-size", self.font_size.is_some()),
            ("--pages", self.pages.is_some()),
            ("--date", self.date.is_some()),
        ]
    }

    /// Refuses any watermark flag when the job is not `watermark`.
    fn reject(&self, job: &str) -> Result<(), Failure> {
        reject_batch_flags(job, &self.used())
    }

    /// Builds a validated job spec, refusing a missing or conflicting content.
    fn build(self) -> Result<WatermarkJobSpec, Failure> {
        let has_header_footer = self
            .header
            .iter()
            .chain(self.footer.iter())
            .any(|slot| slot.is_some());

        // Each content kind keeps the default its core type declares: a big
        // 24 pt watermark text is right for a stamp, but a 24 pt header or
        // Bates label is not what HeaderFooterSpec or BatesSpec mean by default.
        let default_font_size = if has_header_footer {
            libellus_core::overlay::header_footer::DEFAULT_FONT_SIZE
        } else if self.bates.is_some() {
            libellus_core::overlay::bates::DEFAULT_FONT_SIZE
        } else {
            DEFAULT_WATERMARK_FONT_SIZE
        };

        let mut modes: Vec<&str> = Vec::new();
        if self.text.is_some() || self.stamp.is_some() {
            modes.push("--text/--stamp");
        }
        if self.image.is_some() {
            modes.push("--image");
        }
        if has_header_footer {
            modes.push("--header/--footer");
        }
        if self.bates.is_some() {
            modes.push("--bates");
        }
        if modes.len() > 1 {
            return Err(Failure::usage(format!(
                "watermark takes one content kind, and {} were given. Use one of --text, --stamp, --image, --header-…/--footer-… or --bates.",
                modes.join(" and ")
            )));
        }

        let content = if self.stamp.is_some() || self.text.is_some() {
            if self.width.is_some()
                || self.height.is_some()
                || self.margin_mm.is_some()
                || self.start.is_some()
                || self.bates_suffix.is_some()
            {
                return Err(Failure::usage(
                    "--width, --height, --margin, --start and --bates-suffix do not apply to a text or stamp watermark.",
                ));
            }
            if let Some(kind) = self.stamp {
                WatermarkContent::Stamp {
                    kind: kind.to_ascii_lowercase(),
                    text: self.text,
                }
            } else {
                WatermarkContent::Text(self.text.unwrap_or_default())
            }
        } else if let Some(file) = self.image {
            if self.start.is_some() || self.bates_suffix.is_some() || self.margin_mm.is_some() {
                return Err(Failure::usage(
                    "--margin, --start and --bates-suffix do not apply to --image.",
                ));
            }
            WatermarkContent::Image {
                file,
                width_mm: self.width,
                height_mm: self.height,
            }
        } else if has_header_footer {
            if self.width.is_some()
                || self.height.is_some()
                || self.start.is_some()
                || self.bates_suffix.is_some()
            {
                return Err(Failure::usage(
                    "--width, --height, --start and --bates-suffix do not apply to a header or footer block.",
                ));
            }
            WatermarkContent::HeaderFooter {
                header: self.header,
                footer: self.footer,
                margin_mm: self.margin_mm.unwrap_or(12.0),
            }
        } else if let Some(prefix) = self.bates {
            if self.height.is_some() {
                return Err(Failure::usage("--height does not apply to --bates."));
            }
            if self.margin_mm.is_some() {
                return Err(Failure::usage("--margin does not apply to --bates."));
            }
            let width = match self.width {
                Some(value)
                    if value.is_finite()
                        && value.fract() == 0.0
                        && (0.0..=255.0).contains(&value) =>
                {
                    value as u8
                }
                Some(value) => {
                    return Err(Failure::usage(format!(
                        "`--width` for --bates is a digit count, and `{value}` is not a whole number."
                    )))
                }
                None => 6,
            };
            WatermarkContent::Bates {
                prefix,
                suffix: self.bates_suffix.unwrap_or_default(),
                width,
                start_at: self.start.unwrap_or(1),
            }
        } else {
            return Err(Failure::usage(
                "watermark needs --text \"the stamp\", --stamp approved|draft|custom, --image <file>, --header-…/--footer-… or --bates \"PREFIX\".",
            ));
        };

        let spec = WatermarkJobSpec {
            content,
            anchor: self.anchor.unwrap_or_else(|| DEFAULT_WATERMARK_ANCHOR.to_string()),
            opacity: self.opacity.unwrap_or(DEFAULT_WATERMARK_OPACITY),
            font_size: self.font_size.unwrap_or(default_font_size),
            pages: self.pages,
            date: self.date,
        };
        spec.validate().map_err(|reason| Failure::usage(reason))?;
        Ok(spec)
    }
}

fn parse_watermark(tokens: &[OsString]) -> Result<WatermarkArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut draft = WatermarkDraft::default();

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag(flag) => {
                if !draft.take_flag(flag, &mut scanner)? {
                    return Err(unknown_option("watermark", flag));
                }
            }
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "watermark reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("watermark needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("watermark needs -o <out>.")),
    };
    let spec = draft.build()?;

    Ok(WatermarkArgs {
        input,
        output,
        content: spec.content,
        anchor: spec.anchor,
        opacity: spec.opacity,
        font_size: spec.font_size,
        pages: spec.pages,
        date: spec.date,
        json,
        force,
    })
}

fn utf8_after(scanner: &mut Scanner<'_>, flag: &str) -> Result<String, Failure> {
    let value = scanner.value_after(flag)?;
    value.into_string().map_err(|_| {
        Failure::usage(format!(
            "`{flag}` needs UTF-8 text, and the value given is not valid UTF-8."
        ))
    })
}

fn number_after(
    scanner: &mut Scanner<'_>,
    flag: &str,
    minimum: f64,
    maximum: f64,
    unit: &str,
) -> Result<f64, Failure> {
    let value = utf8_after(scanner, flag)?;
    let number = value.parse::<f64>().map_err(|_| {
        Failure::usage(format!("`{flag}` needs a number, and `{value}` is not one."))
    })?;
    if !number.is_finite() || !(minimum..=maximum).contains(&number) {
        return Err(Failure::usage(format!(
            "`{flag}` must be between {minimum} and {maximum} {unit}, and `{value}` is not."
        )));
    }
    Ok(number)
}

fn parse_pagenum(tokens: &[OsString]) -> Result<PagenumArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut skip_first = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut format = DEFAULT_PAGE_NUMBER_FORMAT.to_string();
    let mut prefix = String::new();
    let mut suffix = String::new();
    let mut anchor = DEFAULT_PAGE_NUMBER_ANCHOR.to_string();
    let mut opacity = DEFAULT_PAGE_NUMBER_OPACITY;
    let mut font_size = DEFAULT_PAGE_NUMBER_FONT_SIZE;
    let mut start_at = 1u32;
    let mut pages: Option<String> = None;
    let mut date: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("--skip-first") => skip_first = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--format") => format = utf8_after(&mut scanner, "--format")?,
            Token::Flag("--prefix") => prefix = utf8_after(&mut scanner, "--prefix")?,
            Token::Flag("--suffix") => suffix = utf8_after(&mut scanner, "--suffix")?,
            Token::Flag("--date") => date = Some(utf8_after(&mut scanner, "--date")?),
            Token::Flag("--start-at") => start_at = u32_after(&mut scanner, "--start-at", 1)?,
            Token::Flag("--anchor") => {
                let value = utf8_after(&mut scanner, "--anchor")?;
                if parse_anchor(&value).is_none() {
                    return Err(Failure::usage(format!(
                        "`{value}` is not an anchor. Run `libellus-cli --help` for the nine names."
                    )));
                }
                anchor = value.to_ascii_lowercase();
            }
            Token::Flag("--opacity") => {
                opacity = number_after(&mut scanner, "--opacity", 0.0, 100.0, "percent")?;
            }
            Token::Flag("--font-size") => {
                font_size = number_after(&mut scanner, "--font-size", 6.0, 96.0, "points")?;
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("pagenum", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "pagenum reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("pagenum needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("pagenum needs -o <out>.")),
    };
    if format.contains("{date}") && date.is_none() {
        return Err(Failure::usage(
            "The format uses {date}, so --date \"…\" is required. No clock is read by this command.",
        ));
    }

    Ok(PagenumArgs {
        input,
        output,
        format,
        prefix,
        suffix,
        start_at,
        skip_first,
        anchor,
        opacity,
        font_size,
        pages,
        date,
        json,
        force,
    })
}

fn u32_after(scanner: &mut Scanner<'_>, flag: &str, minimum: u32) -> Result<u32, Failure> {
    let value = utf8_after(scanner, flag)?;
    let number = value.parse::<u32>().map_err(|_| {
        Failure::usage(format!("`{flag}` needs a whole number, and `{value}` is not one."))
    })?;
    if number < minimum {
        return Err(Failure::usage(format!(
            "`{flag}` must be at least {minimum}, and `{value}` is not."
        )));
    }
    Ok(number)
}

fn parse_annot_delete(tokens: &[OsString]) -> Result<AnnotDeleteArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut nm: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--nm") => nm = Some(utf8_after(&mut scanner, "--nm")?),
            Token::Flag(flag) => return Err(unknown_option("annot delete", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "annot delete reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("annot delete needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("annot delete needs -o <out>.")),
    };
    let nm = match nm {
        Some(nm) => nm,
        None => return Err(Failure::usage("annot delete needs --nm \"libellus:3\".")),
    };
    let serial = parse_nm(&nm).ok_or_else(|| {
        Failure::usage(format!(
            "`{nm}` is not a Libellus annotation name. Use the `nm` value from `annotations --json`."
        ))
    })?;

    Ok(AnnotDeleteArgs {
        input,
        output,
        nm,
        serial,
        json,
        force,
    })
}

fn parse_annot_read(tokens: &[OsString]) -> Result<AnnotReadArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut list = false;
    let mut summary = false;
    let mut page: Option<u32> = None;
    let mut filter_author: Option<String> = None;
    let mut sort_text: Option<String> = None;
    let mut resolved = false;
    let mut unresolved = false;
    let mut input: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--list") => list = true,
            Token::Flag("--summary") => summary = true,
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--filter-author") => {
                filter_author = Some(utf8_after(&mut scanner, "--filter-author")?)
            }
            Token::Flag("--sort") => sort_text = Some(utf8_after(&mut scanner, "--sort")?),
            Token::Flag("--resolved") => resolved = true,
            Token::Flag("--unresolved") => unresolved = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("annot", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "annot reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("annot needs an input file.")),
    };
    if list == summary {
        return Err(Failure::usage(
            "annot takes one of --list or --summary; to add a mark give a kind: note, highlight, strikeout, underline or freetext.",
        ));
    }
    if resolved && unresolved {
        return Err(Failure::usage(
            "annot --summary takes --resolved or --unresolved, not both.",
        ));
    }

    let mode = if list {
        if filter_author.is_some() || sort_text.is_some() || resolved || unresolved {
            return Err(Failure::usage(
                "--filter-author, --sort, --resolved and --unresolved belong to annot --summary.",
            ));
        }
        AnnotReadMode::List { page }
    } else {
        if page.is_some() {
            return Err(Failure::usage(
                "--page belongs to annot --list; --summary reads every page.",
            ));
        }
        let sort = match sort_text {
            Some(text) => SortKey::parse(&text).ok_or_else(|| {
                Failure::usage(format!(
                    "`{text}` is not a comment order. Use page, author or date."
                ))
            })?,
            None => SortKey::Page,
        };
        let resolved = match (resolved, unresolved) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        };
        AnnotReadMode::Summary {
            filter_author,
            sort,
            resolved,
        }
    };

    Ok(AnnotReadArgs { input, mode, json })
}

fn parse_annot(tokens: &[OsString]) -> Result<AnnotArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let kind = match scanner.next_token() {
        Some(Token::Value(value)) => {
            let text = value.to_str().ok_or_else(|| {
                Failure::usage("The annotation kind must be UTF-8: note, highlight, strikeout, underline or freetext.")
            })?;
            parse_annot_kind(text).ok_or_else(|| {
                Failure::usage(format!(
                    "`{text}` is not an annotation kind. Use note, highlight, strikeout, underline or freetext."
                ))
            })?
        }
        Some(Token::Flag(flag)) => {
            return Err(Failure::usage(format!(
                "`{flag}` is not an annotation kind. The kind comes first: annot note <file> …"
            )))
        }
        None => {
            return Err(Failure::usage(
                "annot needs a kind: note, highlight, strikeout, underline or freetext.",
            ))
        }
    };

    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut rect: Option<[f64; 4]> = None;
    let mut contents: Option<String> = None;
    let mut author = String::new();
    let mut font_size: Option<f64> = None;
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--rect") => rect = Some(rect_after(&mut scanner, "--rect")?),
            Token::Flag("--contents") => contents = Some(utf8_after(&mut scanner, "--contents")?),
            Token::Flag("--author") => author = utf8_after(&mut scanner, "--author")?,
            Token::Flag("--font-size") => {
                font_size = Some(number_after(&mut scanner, "--font-size", 4.0, 72.0, "points")?);
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("annot", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "annot reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("annot needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("annot needs -o <out>.")),
    };
    let rect = match rect {
        Some(rect) => rect,
        None => return Err(Failure::usage("annot needs --rect \"llx,lly,urx,ury\".")),
    };
    if font_size.is_some() && kind != AnnotKindArg::FreeText {
        return Err(Failure::usage(
            "--font-size applies to freetext only; the other marks use no font size of their own.",
        ));
    }
    let needs_contents = matches!(kind, AnnotKindArg::Note | AnnotKindArg::FreeText);
    if needs_contents && contents.as_deref().unwrap_or("").is_empty() {
        return Err(Failure::usage(format!(
            "{} needs --contents; a note or a text box with no body is not useful.",
            kind.as_str()
        )));
    }

    Ok(AnnotArgs {
        kind,
        input,
        output,
        rect,
        contents: contents.unwrap_or_default(),
        author,
        font_size,
        pages,
        json,
        force,
    })
}

fn parse_annotations(tokens: &[OsString]) -> Result<AnnotationsArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut input: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("annotations", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "annotations reads one file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("annotations needs a file to read.")),
    };
    Ok(AnnotationsArgs { input, json })
}

/// `--text` is required, not defaulted to an empty string: a spell run with
/// nothing to check would report zero misspellings, which reads as a pass.
fn parse_layers(tokens: &[OsString]) -> Result<LayersArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut list = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut hide: Option<String> = None;
    let mut show: Option<String> = None;
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("--list") => list = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--hide") => hide = Some(utf8_after(&mut scanner, "--hide")?),
            Token::Flag("--show") => show = Some(utf8_after(&mut scanner, "--show")?),
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("layers", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "layers reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("layers needs an input file.")),
    };
    let action = match (list, hide, show) {
        (true, None, None) => LayersAction::List,
        (false, Some(name), None) => LayersAction::Hide(name),
        (false, None, Some(name)) => LayersAction::Show(name),
        _ => {
            return Err(Failure::usage(
                "layers takes exactly one of --list, --hide \"Name\" or --show \"Name\".",
            ))
        }
    };
    if action != LayersAction::List && output.is_none() {
        return Err(Failure::usage("layers needs -o <out> when changing a layer."));
    }

    Ok(LayersArgs {
        input,
        action,
        output,
        pages,
        json,
        force,
    })
}

fn parse_print(tokens: &[OsString]) -> Result<PrintArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut booklet = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut sheet_text = DEFAULT_PRINT_SHEET.to_string();
    let mut nup_text = DEFAULT_PRINT_NUP.to_string();
    let mut orientation_text = DEFAULT_PRINT_ORIENTATION.to_string();
    let mut marks_text = DEFAULT_PRINT_MARKS.to_string();
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("--booklet") => booklet = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--sheet") => sheet_text = utf8_after(&mut scanner, "--sheet")?,
            Token::Flag("--nup") => nup_text = utf8_after(&mut scanner, "--nup")?,
            Token::Flag("--orientation") => {
                orientation_text = utf8_after(&mut scanner, "--orientation")?
            }
            Token::Flag("--marks") => marks_text = utf8_after(&mut scanner, "--marks")?,
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("print", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "print reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("print needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("print needs -o <out>.")),
    };
    let sheet = SheetSize::parse(&sheet_text).ok_or_else(|| {
        Failure::usage(format!("`{sheet_text}` is not a sheet: a4, letter or a3."))
    })?;
    let nup = NUp::parse(&nup_text).ok_or_else(|| {
        Failure::usage(format!(
            "`{nup_text}` is not an N-up grid. Write columns x rows, for example 2x2."
        ))
    })?;
    let orientation = Orientation::parse(&orientation_text).ok_or_else(|| {
        Failure::usage(format!(
            "`{orientation_text}` is not an orientation: portrait or landscape."
        ))
    })?;
    let marks = Marks::parse(&marks_text).ok_or_else(|| {
        Failure::usage(format!("`{marks_text}` is not a marks mode: crop or none."))
    })?;

    Ok(PrintArgs {
        input,
        output,
        sheet,
        orientation,
        nup,
        booklet,
        marks,
        pages,
        json,
        force,
    })
}

fn parse_sign(tokens: &[OsString]) -> Result<SignArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut quick = false;
    let mut verify = false;
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut image: Option<PathBuf> = None;
    let mut name: Option<String> = None;
    let mut date: Option<String> = None;
    let mut anchor: Option<String> = None;
    let mut width_mm: Option<f64> = None;
    let mut height_mm: Option<f64> = None;
    let mut pages: Option<String> = None;
    let mut cert: Option<PathBuf> = None;
    let mut password: Option<String> = None;
    let mut reason: Option<String> = None;
    let mut location: Option<String> = None;
    let mut page: Option<u32> = None;
    let mut rect: Option<[f64; 4]> = None;
    let mut field_name: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--quick") => quick = true,
            Token::Flag("--verify") => verify = true,
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--image") => {
                image = Some(PathBuf::from(scanner.value_after("--image")?));
            }
            Token::Flag("--cert") => {
                cert = Some(PathBuf::from(scanner.value_after("--cert")?));
            }
            Token::Flag("--password") => password = Some(utf8_after(&mut scanner, "--password")?),
            Token::Flag("--reason") => reason = Some(utf8_after(&mut scanner, "--reason")?),
            Token::Flag("--location") => location = Some(utf8_after(&mut scanner, "--location")?),
            Token::Flag("--field-name") => {
                field_name = Some(utf8_after(&mut scanner, "--field-name")?);
            }
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--rect") => rect = Some(rect_after(&mut scanner, "--rect")?),
            Token::Flag("--name") => name = Some(utf8_after(&mut scanner, "--name")?),
            Token::Flag("--date") => date = Some(utf8_after(&mut scanner, "--date")?),
            Token::Flag("--anchor") => {
                let value = utf8_after(&mut scanner, "--anchor")?;
                if parse_anchor(&value).is_none() {
                    return Err(Failure::usage(format!(
                        "`{value}` is not an anchor. Run `libellus-cli --help` for the nine names."
                    )));
                }
                anchor = Some(value.to_ascii_lowercase());
            }
            Token::Flag("--width") => {
                width_mm = Some(number_after(
                    &mut scanner,
                    "--width",
                    5.0,
                    300.0,
                    "millimetres",
                )?);
            }
            Token::Flag("--height") => {
                height_mm = Some(number_after(
                    &mut scanner,
                    "--height",
                    5.0,
                    300.0,
                    "millimetres",
                )?);
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("sign", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "sign reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let mode = match (quick, cert.is_some(), verify) {
        (true, false, false) => SignMode::Quick,
        (false, true, false) => SignMode::Certificate,
        (false, false, true) => SignMode::Verify,
        (false, false, false) => {
            return Err(Failure::usage(
                "sign takes one mode: --quick, --cert <file.p12> or --verify <file>.",
            ))
        }
        _ => {
            return Err(Failure::usage(
                "sign takes one mode, not several: --quick, --cert <file.p12> or --verify <file>.",
            ))
        }
    };

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("sign needs an input file.")),
    };

    if mode == SignMode::Quick {
        if password.is_some()
            || reason.is_some()
            || location.is_some()
            || page.is_some()
            || rect.is_some()
            || field_name.is_some()
        {
            return Err(Failure::usage(
                "--password, --reason, --location, --page, --rect and --field-name belong to sign --cert.",
            ));
        }
        let output = match output {
            Some(output) => output,
            None => return Err(Failure::usage("sign needs -o <out>.")),
        };
        let image = match image {
            Some(image) => image,
            None => return Err(Failure::usage("sign needs --image <file.png or file.jpg>.")),
        };
        let name = match name {
            Some(name) if !name.trim().is_empty() => name,
            _ => return Err(Failure::usage("sign needs a non-empty --name for the caption.")),
        };
        let date = match date {
            Some(date) if !date.trim().is_empty() => date,
            _ => {
                return Err(Failure::usage(
                    "sign needs --date \"…\". This command reads no clock.",
                ))
            }
        };
        return Ok(SignArgs {
            mode,
            input,
            output,
            image,
            name,
            date,
            anchor: anchor.unwrap_or_else(|| DEFAULT_SIGN_ANCHOR.to_string()),
            width_mm: width_mm.unwrap_or(DEFAULT_SIGN_WIDTH_MM),
            height_mm: height_mm.unwrap_or(DEFAULT_SIGN_HEIGHT_MM),
            pages,
            cert: None,
            password: String::new(),
            reason: None,
            location: None,
            page: DEFAULT_SIGN_FIELD_PAGE,
            rect: DEFAULT_SIGN_FIELD_RECT,
            field_name: DEFAULT_SIGN_FIELD_NAME.to_string(),
            json,
            force,
        });
    }

    if mode == SignMode::Certificate {
        if image.is_some()
            || anchor.is_some()
            || width_mm.is_some()
            || height_mm.is_some()
            || pages.is_some()
        {
            return Err(Failure::usage(
                "--image, --anchor, --width, --height and --pages belong to sign --quick.",
            ));
        }
        let output = match output {
            Some(output) => output,
            None => return Err(Failure::usage("sign --cert needs -o <out>.")),
        };
        let cert = match cert {
            Some(cert) => cert,
            None => return Err(Failure::usage("sign --cert needs --cert <file.p12>.")),
        };
        let field_name = match field_name {
            Some(name) if !name.trim().is_empty() => name,
            Some(_) => return Err(Failure::usage("--field-name needs a non-empty name.")),
            None => DEFAULT_SIGN_FIELD_NAME.to_string(),
        };
        return Ok(SignArgs {
            mode,
            input,
            output,
            image: PathBuf::new(),
            name: name.unwrap_or_default(),
            date: date.unwrap_or_default(),
            anchor: DEFAULT_SIGN_ANCHOR.to_string(),
            width_mm: DEFAULT_SIGN_WIDTH_MM,
            height_mm: DEFAULT_SIGN_HEIGHT_MM,
            pages: None,
            cert: Some(cert),
            password: password.unwrap_or_default(),
            reason,
            location,
            page: page.unwrap_or(DEFAULT_SIGN_FIELD_PAGE),
            rect: rect.unwrap_or(DEFAULT_SIGN_FIELD_RECT),
            field_name,
            json,
            force,
        });
    }

    // Verify reads a file and writes nothing, so every flag that names an
    // output or a mark is refused rather than silently ignored.
    if output.is_some() || force {
        return Err(Failure::usage(
            "sign --verify reads a file and writes nothing, so it takes no -o or --force.",
        ));
    }
    if image.is_some()
        || name.is_some()
        || date.is_some()
        || anchor.is_some()
        || width_mm.is_some()
        || height_mm.is_some()
        || pages.is_some()
        || password.is_some()
        || reason.is_some()
        || location.is_some()
        || page.is_some()
        || rect.is_some()
        || field_name.is_some()
    {
        return Err(Failure::usage(
            "sign --verify takes only an input file and --json; the other flags belong to --quick or --cert.",
        ));
    }
    Ok(SignArgs {
        mode,
        input,
        output: PathBuf::new(),
        image: PathBuf::new(),
        name: String::new(),
        date: String::new(),
        anchor: DEFAULT_SIGN_ANCHOR.to_string(),
        width_mm: DEFAULT_SIGN_WIDTH_MM,
        height_mm: DEFAULT_SIGN_HEIGHT_MM,
        pages: None,
        cert: None,
        password: String::new(),
        reason: None,
        location: None,
        page: DEFAULT_SIGN_FIELD_PAGE,
        rect: DEFAULT_SIGN_FIELD_RECT,
        field_name: DEFAULT_SIGN_FIELD_NAME.to_string(),
        json,
        force: false,
    })
}

fn parse_spell(tokens: &[OsString]) -> Result<SpellArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut suggest = false;
    let mut pack: Option<PathBuf> = None;
    let mut text: Option<String> = None;
    let mut file: Option<PathBuf> = None;
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--suggest") => suggest = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("--pack") => {
                pack = Some(PathBuf::from(scanner.value_after("--pack")?));
            }
            Token::Flag("--text") => {
                let value = scanner.value_after("--text")?;
                match value.into_string() {
                    Ok(value) => text = Some(value),
                    Err(_) => {
                        return Err(Failure::usage(
                            "--text takes UTF-8 text, and the value given is not valid UTF-8.",
                        ))
                    }
                }
            }
            Token::Flag("--file") => {
                file = Some(PathBuf::from(scanner.value_after("--file")?));
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("spell", flag)),
            Token::Value(value) => {
                return Err(Failure::usage(format!(
                    "spell takes no bare arguments, and {} was given. The pack is named with --pack and the text with --text.",
                    value.to_string_lossy()
                )))
            }
        }
    }

    let pack = match pack {
        Some(pack) => pack,
        None => {
            return Err(Failure::usage(
                "spell needs a pack: --pack <dir> or --pack <file.aff>.",
            ))
        }
    };
    if text.is_none() && file.is_none() {
        return Err(Failure::usage(
            "spell needs something to check: --text \"the sentence\" or --file <pdf>.",
        ));
    }
    if pages.is_some() && file.is_none() {
        return Err(Failure::usage(
            "--pages selects pages in a PDF, so it needs --file <pdf> as well.",
        ));
    }

    Ok(SpellArgs {
        pack,
        text: text.unwrap_or_default(),
        file,
        pages,
        json,
        suggest,
    })
}

fn parse_convert(tokens: &[OsString]) -> Result<ConvertArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut image: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut format = DEFAULT_CONVERT_FORMAT.as_str().to_string();
    let mut format_given = false;
    let mut dpi = DEFAULT_CONVERT_DPI;
    let mut dpi_given = false;
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--image") => {
                image = Some(PathBuf::from(scanner.value_after("--image")?));
            }
            Token::Flag("--format") => {
                format_given = true;
                format = utf8_after(&mut scanner, "--format")?;
            }
            Token::Flag("--dpi") => {
                dpi_given = true;
                let text = utf8_after(&mut scanner, "--dpi")?;
                dpi = text.parse::<u16>().map_err(|_| {
                    Failure::usage(format!(
                        "`--dpi` needs a whole number, and `{text}` is not one."
                    ))
                })?;
                if !(libellus_core::limits::EXPORT_DPI_MIN..=libellus_core::limits::EXPORT_DPI_MAX)
                    .contains(&dpi)
                {
                    return Err(Failure::usage(format!(
                        "`--dpi` must be between {} and {}, and `{text}` is not.",
                        libellus_core::limits::EXPORT_DPI_MIN,
                        libellus_core::limits::EXPORT_DPI_MAX
                    )));
                }
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("convert", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "convert reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    if let Some(image) = image {
        if input.is_some() {
            return Err(Failure::usage(
                "convert takes either an input PDF or --image <file.png>, not both.",
            ));
        }
        if format_given {
            return Err(Failure::usage(
                "convert --image writes a PDF, so it does not take --format.",
            ));
        }
        if pages.is_some() {
            return Err(Failure::usage(
                "convert --image turns one image into one page, so it does not take --pages.",
            ));
        }
        let output = match output {
            Some(output) => output,
            None => return Err(Failure::usage("convert --image needs -o <out.pdf>.")),
        };
        return Ok(ConvertArgs {
            input: PathBuf::new(),
            image: Some(image),
            output,
            format: String::new(),
            dpi,
            pages: None,
            json,
            force,
        });
    }

    let input = match input {
        Some(input) => input,
        None => {
            return Err(Failure::usage(
                "convert needs an input file or --image <file.png>.",
            ))
        }
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("convert needs -o <out.pptx>.")),
    };
    let format = format.to_ascii_lowercase();
    let parsed = libellus_core::ExportFormat::parse(&format)
        .filter(|candidate| CONVERT_FORMATS.contains(candidate))
        .ok_or_else(|| {
            let supported = CONVERT_FORMATS
                .iter()
                .map(|candidate| candidate.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Failure::usage(format!(
                "`{format}` is not an export format. Supported: {supported}."
            ))
        })?;
    if !parsed.needs_raster() && dpi_given {
        return Err(Failure::usage(format!(
            "convert --format {format} does not export pixels, so it does not take --dpi."
        )));
    }

    Ok(ConvertArgs {
        input,
        image: None,
        output,
        format,
        dpi,
        pages,
        json,
        force,
    })
}

fn parse_layout(tokens: &[OsString]) -> Result<LayoutArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut input: Option<PathBuf> = None;
    let mut page: Option<u32> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("layout", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "layout reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("layout needs an input file.")),
    };
    let page = match page {
        Some(page) => page,
        None => return Err(Failure::usage("layout needs --page <number>.")),
    };

    Ok(LayoutArgs { input, page, json })
}

fn parse_edit(tokens: &[OsString]) -> Result<EditArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut page: Option<u32> = None;
    let mut block: Option<u32> = None;
    let mut text: Option<String> = None;
    let mut font_file: Option<PathBuf> = None;
    let mut font: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--block") => block = Some(u32_after(&mut scanner, "--block", 1)?),
            Token::Flag("--text") => {
                let value = scanner.value_after("--text")?;
                let value = value.into_string().map_err(|_| {
                    Failure::usage("--text takes UTF-8 text, and the value given is not valid UTF-8.")
                })?;
                if value.is_empty() {
                    return Err(Failure::usage("--text cannot be empty."));
                }
                text = Some(value);
            }
            Token::Flag("--font-file") => {
                font_file = Some(PathBuf::from(scanner.value_after("--font-file")?));
            }
            Token::Flag("--font") => {
                let value = scanner.value_after("--font")?;
                let value = value.into_string().map_err(|_| {
                    Failure::usage("--font takes a UTF-8 face name.")
                })?;
                font = Some(value);
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("edit", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "edit reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("edit needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("edit needs -o <out>.")),
    };
    let page = match page {
        Some(page) => page,
        None => return Err(Failure::usage("edit needs --page <number>.")),
    };
    let block = match block {
        Some(block) => block,
        None => return Err(Failure::usage("edit needs --block <number>.")),
    };
    let text = match text {
        Some(text) => text,
        None => return Err(Failure::usage("edit needs --text \"the replacement\".")),
    };
    match (font_file.as_ref(), font.as_ref()) {
        (Some(_), Some(name)) if name.trim().is_empty() => {
            return Err(Failure::usage("--font needs a non-empty face name."))
        }
        (Some(_), None) => {
            return Err(Failure::usage("--font-file embeds a face only with --font <name>."))
        }
        (None, Some(_)) => {
            return Err(Failure::usage("--font names a face only with --font-file <path>."))
        }
        _ => {}
    }

    Ok(EditArgs {
        input,
        output,
        page,
        block,
        text,
        font_file,
        font,
        json,
        force,
    })
}

fn parse_redact(tokens: &[OsString]) -> Result<RedactArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut apply = false;
    let mut verify = false;
    let mut image_pixels = false;
    let mut dry_run = false;
    let mut find: Option<Vec<CandidateKind>> = None;
    let mut confirm: Option<Vec<u32>> = None;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut page: Option<u32> = None;
    let mut rect: Option<[f64; 4]> = None;
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("--apply") => apply = true,
            Token::Flag("--verify") => verify = true,
            Token::Flag("--image-pixels") => image_pixels = true,
            Token::Flag("--dry-run") => dry_run = true,
            Token::Flag("--find") => find = Some(candidate_kinds_after(&mut scanner, "--find")?),
            Token::Flag("--confirm") => confirm = Some(id_list_after(&mut scanner, "--confirm")?),
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--rect") => rect = Some(rect_after(&mut scanner, "--rect")?),
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?)
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("redact", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "redact reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("redact needs an input file.")),
    };

    if find.is_some() {
        if page.is_some()
            || rect.is_some()
            || apply
            || verify
            || image_pixels
        {
            return Err(Failure::usage(
                "--find cannot be combined with --page, --rect, --apply, --verify or --image-pixels.",
            ));
        }
        match (dry_run, &confirm) {
            (true, None) => {
                if output.is_some() {
                    return Err(Failure::usage(
                        "redact --find --dry-run writes nothing, so it takes no -o.",
                    ));
                }
                if force {
                    return Err(Failure::usage(
                        "--force only applies to a write, so redact --dry-run does not take it.",
                    ));
                }
            }
            (false, Some(_)) if output.is_none() => {
                return Err(Failure::usage(
                    "redact --find --confirm needs -o <out>; a redaction never overwrites its input.",
                ))
            }
            (true, Some(_)) => {
                return Err(Failure::usage(
                    "redact --find takes either --dry-run or --confirm, not both.",
                ))
            }
            (false, None) => {
                return Err(Failure::usage(
                    "redact --find needs --dry-run to report candidates or --confirm <ids> to redact them.",
                ))
            }
            _ => {}
        }
        return Ok(RedactArgs {
            input,
            output,
            page,
            rect,
            apply,
            verify,
            image_pixels,
            find,
            dry_run,
            confirm,
            pages,
            json,
            force,
        });
    }

    if dry_run || confirm.is_some() || pages.is_some() {
        return Err(Failure::usage(
            "--dry-run, --confirm and --pages belong to redact --find.",
        ));
    }
    let page = match page {
        Some(page) => page,
        None => return Err(Failure::usage("redact needs --page <number>.")),
    };
    let rect = match rect {
        Some(rect) => rect,
        None => return Err(Failure::usage("redact needs --rect \"llx,lly,urx,ury\".")),
    };
    match (apply, verify) {
        (true, false) if output.is_none() => {
            return Err(Failure::usage("redact --apply needs -o <out>."))
        }
        (false, true) if output.is_some() => {
            return Err(Failure::usage(
                "redact --verify reads a file and writes nothing, so it takes no -o.",
            ))
        }
        (false, true) if force => {
            return Err(Failure::usage(
                "--force only applies to a write, so redact --verify does not take it.",
            ))
        }
        (true, true) => {
            return Err(Failure::usage(
                "redact takes either --apply or --verify, not both.",
            ))
        }
        (false, false) => {
            return Err(Failure::usage(
                "redact needs --apply to write a redacted copy or --verify to check one.",
            ))
        }
        _ => {}
    }
    if image_pixels && !(apply && !verify) {
        return Err(Failure::usage(
            "--image-pixels changes image samples, so it needs --apply and cannot be combined with --verify.",
        ));
    }

    Ok(RedactArgs {
        input,
        output,
        page: Some(page),
        rect: Some(rect),
        apply,
        verify,
        image_pixels,
        find,
        dry_run,
        confirm,
        pages,
        json,
        force,
    })
}

fn parse_image(tokens: &[OsString]) -> Result<ImageArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut page: Option<u32> = None;
    let mut name: Option<String> = None;
    let mut object: Option<u32> = None;
    let mut replace: Option<PathBuf> = None;
    let mut crop: Option<[f64; 4]> = None;
    let mut rotate: Option<i32> = None;
    let mut resize: Option<[f64; 2]> = None;
    let mut opacity: Option<f64> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--name") => {
                let value = utf8_after(&mut scanner, "--name")?;
                let trimmed = value.trim().trim_start_matches('/');
                if trimmed.is_empty() {
                    return Err(Failure::usage(
                        "--name needs the image's resource name, such as Im1.",
                    ));
                }
                name = Some(trimmed.to_string());
            }
            Token::Flag("--object") => object = Some(u32_after(&mut scanner, "--object", 1)?),
            Token::Flag("--replace") => {
                replace = Some(PathBuf::from(scanner.value_after("--replace")?));
            }
            Token::Flag("--crop") => crop = Some(crop_after(&mut scanner, "--crop")?),
            Token::Flag("--rotate") => rotate = Some(i32_after(&mut scanner, "--rotate")?),
            Token::Flag("--resize") => resize = Some(size_after(&mut scanner, "--resize")?),
            Token::Flag("--opacity") => {
                opacity = Some(number_after(&mut scanner, "--opacity", 0.0, 100.0, "percent")?);
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("image", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "image reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("image needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("image needs -o <out>.")),
    };
    let page = match page {
        Some(page) => page,
        None => return Err(Failure::usage("image needs --page <number>.")),
    };
    match (&name, object) {
        (Some(_), Some(_)) => {
            return Err(Failure::usage(
                "image takes either --name or --object, not both.",
            ))
        }
        (None, None) => {
            return Err(Failure::usage(
                "image needs --name <resource> or --object <number> to say which image.",
            ))
        }
        _ => {}
    }
    if replace.is_none()
        && crop.is_none()
        && rotate.is_none()
        && resize.is_none()
        && opacity.is_none()
    {
        return Err(Failure::usage(
            "image needs at least one of --replace, --crop, --rotate, --resize or --opacity.",
        ));
    }

    Ok(ImageArgs {
        input,
        output,
        page,
        name,
        object,
        replace,
        crop,
        rotate,
        resize,
        opacity,
        json,
        force,
    })
}

fn parse_handoff(tokens: &[OsString]) -> Result<HandoffArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut page: Option<u32> = None;
    let mut rect: Option<[f64; 4]> = None;
    let mut dpi: Option<u16> = None;
    let mut place: Option<PathBuf> = None;
    let mut file: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--rect") => rect = Some(rect_after(&mut scanner, "--rect")?),
            Token::Flag("--dpi") => {
                let value = u32_after(&mut scanner, "--dpi", 1)?;
                if !(72..=600).contains(&value) {
                    return Err(Failure::usage(format!(
                        "--dpi must be between 72 and 600, and {value} is not."
                    )));
                }
                dpi = Some(value as u16);
            }
            Token::Flag("--place") => {
                place = Some(PathBuf::from(scanner.value_after("--place")?));
            }
            Token::Flag("--file") => {
                file = Some(PathBuf::from(scanner.value_after("--file")?));
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("handoff", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "handoff reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("handoff needs an input PDF file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("handoff needs -o <out>.")),
    };

    let mode = match place {
        Some(sidecar) => {
            if page.is_some() || rect.is_some() || dpi.is_some() {
                return Err(Failure::usage(
                    "handoff --place reads the page, rect and DPI from the sidecar, so it takes no --page, --rect or --dpi.",
                ));
            }
            let file = match file {
                Some(file) => file,
                None => {
                    return Err(Failure::usage(
                        "handoff --place needs --file <edited.png>.",
                    ))
                }
            };
            HandoffMode::Place { sidecar, file }
        }
        None => {
            if file.is_some() {
                return Err(Failure::usage(
                    "--file belongs to handoff --place; export takes --page and --rect.",
                ));
            }
            let page = match page {
                Some(page) => page,
                None => return Err(Failure::usage("handoff needs --page <number>.")),
            };
            let rect = match rect {
                Some(rect) => rect,
                None => {
                    return Err(Failure::usage(
                        "handoff needs --rect \"llx,lly,urx,ury\".",
                    ))
                }
            };
            HandoffMode::Export {
                page,
                rect,
                dpi: dpi.unwrap_or(DEFAULT_HANDOFF_DPI),
            }
        }
    };

    Ok(HandoffArgs {
        input,
        output,
        mode,
        json,
        force,
    })
}

fn parse_form(tokens: &[OsString]) -> Result<FormArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut add_kind: Option<FieldKind> = None;
    let mut add_page: Option<u32> = None;
    let mut add_rect: Option<[f64; 4]> = None;
    let mut add_name: Option<String> = None;
    let mut add_value: Option<String> = None;
    let mut add_options: Vec<String> = Vec::new();
    let mut add_url: Option<String> = None;
    let mut font_size: Option<f64> = None;
    let mut fills: Vec<(String, String)> = Vec::new();
    let mut calcs: Vec<String> = Vec::new();
    let mut detect = false;
    let mut pages: Option<String> = None;
    let mut select: Option<Vec<u32>> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("--detect") => detect = true,
            Token::Flag("--add") => {
                let value = utf8_after(&mut scanner, "--add")?;
                let kind = FieldKind::parse(&value).ok_or_else(|| {
                    Failure::usage(format!(
                        "`{value}` is not a field type. Give text, checkbox, dropdown, radio or pushbutton."
                    ))
                })?;
                add_kind = Some(kind);
            }
            Token::Flag("--page") => add_page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--rect") => add_rect = Some(rect_after(&mut scanner, "--rect")?),
            Token::Flag("--name") => add_name = Some(utf8_after(&mut scanner, "--name")?),
            Token::Flag("--value") => add_value = Some(utf8_after(&mut scanner, "--value")?),
            Token::Flag("--option") => add_options.push(utf8_after(&mut scanner, "--option")?),
            Token::Flag("--url") | Token::Flag("--submit-url") => {
                add_url = Some(utf8_after(&mut scanner, "--url")?)
            }
            Token::Flag("--font-size") => {
                font_size = Some(number_after(&mut scanner, "--font-size", 4.0, 72.0, "points")?);
            }
            Token::Flag("--fill") => fills.push(pair_after(&mut scanner, "--fill")?),
            Token::Flag("--calc") => calcs.push(utf8_after(&mut scanner, "--calc")?),
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?)
            }
            Token::Flag("--select") => select = Some(id_list_after(&mut scanner, "--select")?),
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("form", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "form reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("form needs an input file.")),
    };

    if detect {
        if add_kind.is_some()
            || add_page.is_some()
            || add_rect.is_some()
            || add_name.is_some()
            || add_value.is_some()
            || !add_options.is_empty()
            || add_url.is_some()
            || font_size.is_some()
            || !fills.is_empty()
            || !calcs.is_empty()
        {
            return Err(Failure::usage(
                "form --detect cannot be combined with --add, --fill or --calc.",
            ));
        }
        match (&select, &output) {
            (None, Some(_)) => {
                return Err(Failure::usage(
                    "form --detect without --select writes nothing, so it takes no -o.",
                ))
            }
            (None, _) if force => {
                return Err(Failure::usage(
                    "--force only applies to a write, so form --detect does not take it.",
                ))
            }
            (Some(_), None) => {
                return Err(Failure::usage(
                    "form --detect --select needs -o <out>; it never overwrites its input.",
                ))
            }
            _ => {}
        }
        return Ok(FormArgs {
            input,
            output,
            add: None,
            fills: Vec::new(),
            calcs: Vec::new(),
            detect: true,
            pages,
            select,
            json,
            force,
        });
    }

    if pages.is_some() || select.is_some() {
        return Err(Failure::usage(
            "--pages and --select belong to form --detect.",
        ));
    }
    if add_kind.is_none() && fills.is_empty() && calcs.is_empty() {
        return Err(Failure::usage(
            "form needs --add, --fill, --calc or --detect.",
        ));
    }
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("form needs -o <out>.")),
    };
    let add = match add_kind {
        Some(kind) => {
            let page = match add_page {
                Some(page) => page,
                None => return Err(Failure::usage("form --add needs --page <number>.")),
            };
            let rect = match add_rect {
                Some(rect) => rect,
                None => {
                    return Err(Failure::usage(
                        "form --add needs --rect \"llx,lly,urx,ury\".",
                    ))
                }
            };
            let name = match add_name {
                Some(name) => name,
                None => {
                    return Err(Failure::usage(
                        "form --add needs --name <field name>.",
                    ))
                }
            };
            Some(FormAddArgs {
                kind,
                page,
                rect,
                name,
                value: add_value,
                options: add_options,
                font_size: font_size.unwrap_or(DEFAULT_FORM_FONT_SIZE),
                submit_url: add_url,
            })
        }
        None => {
            if add_page.is_some()
                || add_rect.is_some()
                || add_name.is_some()
                || add_value.is_some()
                || !add_options.is_empty()
                || add_url.is_some()
                || font_size.is_some()
            {
                return Err(Failure::usage(
                    "--page, --rect, --name, --value, --option, --url and --font-size belong to form --add.",
                ));
            }
            None
        }
    };

    Ok(FormArgs {
        input,
        output: Some(output),
        add,
        fills,
        calcs,
        detect: false,
        pages: None,
        select: None,
        json,
        force,
    })
}

fn pair_after(scanner: &mut Scanner<'_>, flag: &str) -> Result<(String, String), Failure> {
    let text = utf8_after(scanner, flag)?;
    let Some((name, value)) = text.split_once('=') else {
        return Err(Failure::usage(format!(
            "`{flag}` takes name=value, and `{text}` has no `=`."
        )));
    };
    let name = name.trim();
    if name.is_empty() {
        return Err(Failure::usage(format!(
            "`{flag}` has an empty field name before the `=`."
        )));
    }
    Ok((name.to_string(), value.to_string()))
}

fn parse_preflight(tokens: &[OsString]) -> Result<PreflightArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut profile = DEFAULT_PREFLIGHT_PROFILE.to_string();
    let mut min_dpi: Option<u32> = None;
    let mut input: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--profile") => profile = utf8_after(&mut scanner, "--profile")?,
            Token::Flag("--min-dpi") => {
                let value = utf8_after(&mut scanner, "--min-dpi")?;
                let parsed = value.parse::<u32>().ok().filter(|dpi| (36..=2400).contains(dpi));
                match parsed {
                    Some(dpi) => min_dpi = Some(dpi),
                    None => {
                        return Err(Failure::usage(format!(
                            "`{value}` is not an image resolution threshold. Use a whole number of DPI from 36 to 2400."
                        )))
                    }
                }
            }
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("preflight", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "preflight reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("preflight needs an input file.")),
    };
    Ok(PreflightArgs {
        input,
        profile,
        min_dpi,
        json,
    })
}

fn parse_import(tokens: &[OsString]) -> Result<ImportArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut from: Option<String> = None;
    let mut converter: Option<PathBuf> = None;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("--from") => from = Some(utf8_after(&mut scanner, "--from")?),
            Token::Flag("--converter") => {
                converter = Some(PathBuf::from(scanner.value_after("--converter")?));
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag(flag) => return Err(unknown_option("import", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "import reads one Office file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("import needs the Office file to read.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("import needs -o <out.pdf>.")),
    };
    let format = match from {
        Some(text) => OfficeFormat::parse(&text).ok_or_else(|| {
            Failure::usage(format!(
                "`{text}` is not an Office format import accepts. Use docx, xlsx or pptx."
            ))
        })?,
        None => input
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(OfficeFormat::parse)
            .ok_or_else(|| {
                Failure::usage(format!(
                    "import cannot tell the format of {} from its name. Add --from docx, --from xlsx or --from pptx.",
                    input.display()
                ))
            })?,
    };

    Ok(ImportArgs {
        input,
        output,
        format,
        converter,
        json,
        force,
    })
}

fn parse_scan(tokens: &[OsString]) -> Result<ScanArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut list = false;
    let mut json = false;
    let mut force = false;
    let mut device: Option<String> = None;
    let mut dpi: Option<u16> = None;
    let mut output: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("--device") => list = true,
            Token::Flag("--scanner") => device = Some(utf8_after(&mut scanner, "--scanner")?),
            Token::Flag("--dpi") => {
                let value = u32_after(&mut scanner, "--dpi", 1)?;
                if !(72..=600).contains(&value) {
                    return Err(Failure::usage(format!(
                        "--dpi must be between 72 and 600, and {value} is not."
                    )));
                }
                dpi = Some(value as u16);
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("scan", flag)),
            Token::Value(value) => {
                return Err(Failure::usage(format!(
                    "scan takes no bare arguments, and {} was given. Use --device to list scanners, or --scanner <id> -o <out.pdf> to scan one page.",
                    value.to_string_lossy()
                )))
            }
        }
    }

    if list {
        if device.is_some() {
            return Err(Failure::usage(
                "--device lists scanners and takes no value. To scan from one, use --scanner <id> with -o <out.pdf>.",
            ));
        }
        if output.is_some() || force || dpi.is_some() {
            return Err(Failure::usage(
                "scan --device only lists scanners: it takes no -o, --dpi or --force.",
            ));
        }
        return Ok(ScanArgs {
            list: true,
            scanner: None,
            dpi: DEFAULT_SCAN_DPI,
            output: None,
            json,
            force: false,
        });
    }

    let scanner = match device {
        Some(device) => device,
        None => {
            return Err(Failure::usage(
                "scan needs --device to list scanners, or --scanner <id> -o <out.pdf> to scan one page.",
            ))
        }
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("scan --scanner needs -o <out.pdf>.")),
    };
    Ok(ScanArgs {
        list: false,
        scanner: Some(scanner),
        dpi: dpi.unwrap_or(DEFAULT_SCAN_DPI),
        output: Some(output),
        json,
        force,
    })
}

fn parse_ocr(tokens: &[OsString]) -> Result<OcrArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut detect = false;
    let mut rebuild_font = false;
    let mut recognize = false;
    let mut show_layer = false;
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut page: Option<u32> = None;
    let mut output: Option<PathBuf> = None;
    let mut font_file: Option<PathBuf> = None;
    let mut font: Option<String> = None;
    let mut language: Option<String> = None;
    let mut dpi: Option<u16> = None;
    let mut pack: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--detect") => detect = true,
            Token::Flag("--rebuild-font") => rebuild_font = true,
            Token::Flag("--recognize") => recognize = true,
            Token::Flag("--show-layer") => show_layer = true,
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--lang") => language = Some(utf8_after(&mut scanner, "--lang")?),
            Token::Flag("--dpi") => {
                let text = utf8_after(&mut scanner, "--dpi")?;
                let value = text.parse::<u16>().map_err(|_| {
                    Failure::usage(format!(
                        "`--dpi` needs a whole number, and `{text}` is not one."
                    ))
                })?;
                if !(libellus_core::limits::OCR_DPI_MIN..=libellus_core::limits::OCR_DPI_MAX)
                    .contains(&value)
                {
                    return Err(Failure::usage(format!(
                        "`--dpi` must be between {} and {}, and `{text}` is not.",
                        libellus_core::limits::OCR_DPI_MIN,
                        libellus_core::limits::OCR_DPI_MAX
                    )));
                }
                dpi = Some(value);
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--font-file") => {
                font_file = Some(PathBuf::from(scanner.value_after("--font-file")?));
            }
            Token::Flag("--font") => font = Some(utf8_after(&mut scanner, "--font")?),
            Token::Flag("--pack") => {
                pack = Some(PathBuf::from(scanner.value_after("--pack")?));
            }
            Token::Flag(flag) => return Err(unknown_option("ocr", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "ocr reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let mode = match (detect, rebuild_font, recognize) {
        (true, false, false) => OcrMode::Detect,
        (false, true, false) => OcrMode::RebuildFont,
        (false, false, true) => OcrMode::Recognize,
        (false, false, false) => {
            return Err(Failure::usage(
                "ocr takes one mode: --detect, --rebuild-font or --recognize.",
            ))
        }
        _ => {
            return Err(Failure::usage(
                "ocr takes one mode, not several: --detect, --rebuild-font or --recognize.",
            ))
        }
    };

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("ocr needs an input file.")),
    };
    let page = match page {
        Some(page) => page,
        None => {
            return Err(Failure::usage(
                "ocr needs --page <n>: one page per run, 1-based.",
            ))
        }
    };

    if mode == OcrMode::Detect {
        if output.is_some()
            || force
            || font_file.is_some()
            || font.is_some()
            || language.is_some()
            || dpi.is_some()
            || show_layer
        {
            return Err(Failure::usage(
                "ocr --detect reads the page and writes nothing, so it takes no -o, --force, --font-file, --font, --lang, --dpi or --show-layer.",
            ));
        }
        return Ok(OcrArgs {
            mode,
            input,
            page,
            output: None,
            font_file: None,
            font: None,
            language: None,
            dpi: DEFAULT_OCR_DPI,
            show_layer: false,
            pack,
            json,
            force: false,
        });
    }

    if mode == OcrMode::RebuildFont
        && (language.is_some() || dpi.is_some() || pack.is_some())
    {
        return Err(Failure::usage(
            "--lang, --dpi and --pack belong to ocr --recognize or --detect. --rebuild-font takes --font-file and --font for the substitute face.",
        ));
    }

    let language = if mode == OcrMode::Recognize {
        match language {
            Some(text) if !text.trim().is_empty() => Some(text.trim().to_ascii_lowercase()),
            Some(_) => {
                return Err(Failure::usage(
                    "--lang needs a non-empty language code, such as en or id.",
                ))
            }
            None => {
                return Err(Failure::usage(
                    "ocr --recognize needs --lang <code> to choose a local pack.",
                ))
            }
        }
    } else {
        None
    };
    let dpi = if mode == OcrMode::Recognize {
        dpi.unwrap_or(DEFAULT_OCR_DPI)
    } else {
        DEFAULT_OCR_DPI
    };
    let action = if mode == OcrMode::Recognize {
        "ocr --recognize"
    } else {
        "ocr --rebuild-font"
    };
    let output = match output {
        Some(output) => output,
        None => {
            return Err(Failure::usage(format!("{action} needs -o <out>.")))
        }
    };
    let font_file = match font_file {
        Some(font_file) => font_file,
        None => {
            return Err(Failure::usage(format!(
                "{action} needs --font-file <face.ttf> for the substitute face."
            )))
        }
    };
    if mode == OcrMode::Recognize && font.is_none() {
        return Err(Failure::usage(format!(
            "{action} needs --font <name> for the substitute face."
        )));
    }
    let font = match font {
        Some(font) if !font.trim().is_empty() => font,
        Some(_) => {
            return Err(Failure::usage(
                "--font needs a non-empty substitute face name.",
            ))
        }
        None => {
            return Err(Failure::usage(
                "ocr --rebuild-font needs --font \"<name>\" for the substitute face.",
            ))
        }
    };
    Ok(OcrArgs {
        mode,
        input,
        page,
        output: Some(output),
        font_file: Some(font_file),
        font: Some(font),
        language,
        dpi,
        show_layer,
        pack: if mode == OcrMode::Recognize {
            pack
        } else {
            None
        },
        json,
        force,
    })
}

fn parse_ai(tokens: &[OsString]) -> Result<AiArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut pack: Option<PathBuf> = None;
    let mut pages: Option<String> = None;
    let mut question: Option<String> = None;
    let mut to: Option<String> = None;
    let mut max_sentences = libellus_core::ai::summarize::DEFAULT_MAX_SENTENCES;
    let mut max_sentences_given = false;
    let mut positionals: Vec<OsString> = Vec::new();

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("--pack") => {
                pack = Some(PathBuf::from(scanner.value_after("--pack")?));
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "--pages")?);
            }
            Token::Flag("--question") => question = Some(utf8_after(&mut scanner, "--question")?),
            Token::Flag("--to") => to = Some(utf8_after(&mut scanner, "--to")?),
            Token::Flag("--max-sentences") => {
                max_sentences = u32_after(&mut scanner, "--max-sentences", 1)? as usize;
                max_sentences_given = true;
            }
            Token::Flag(flag) => return Err(unknown_option("ai", flag)),
            Token::Value(value) => positionals.push(value.to_os_string()),
        }
    }

    let mut positionals = positionals.into_iter();
    let mode_word = match positionals.next() {
        Some(word) => word,
        None => {
            return Err(Failure::usage(
                "ai needs a mode: summarize, ask or translate.",
            ))
        }
    };
    let mode_text = mode_word.to_string_lossy().to_string();
    let mode = match mode_text.as_str() {
        "summarize" => AiMode::Summarize,
        "ask" => AiMode::Ask,
        "translate" => AiMode::Translate,
        other => {
            return Err(Failure::usage(format!(
                "`{other}` is not an ai mode. Write summarize, ask or translate."
            )))
        }
    };
    let input = match positionals.next() {
        Some(input) => PathBuf::from(input),
        None => {
            return Err(Failure::usage(format!(
                "ai {mode_text} needs an input file."
            )))
        }
    };
    if let Some(extra) = positionals.next() {
        return Err(Failure::usage(format!(
            "ai {mode_text} reads one input file, and a second one ({}) was given.",
            extra.to_string_lossy()
        )));
    }

    match mode {
        AiMode::Summarize => {
            if question.is_some() || to.is_some() {
                return Err(Failure::usage(
                    "ai summarize takes --max-sentences, not --question or --to.",
                ));
            }
        }
        AiMode::Ask => {
            if to.is_some() || max_sentences_given {
                return Err(Failure::usage(
                    "ai ask takes --question, not --to or --max-sentences.",
                ));
            }
            if question.is_none() {
                return Err(Failure::usage(
                    "ai ask needs --question \"<text>\".",
                ));
            }
        }
        AiMode::Translate => {
            if question.is_some() || max_sentences_given {
                return Err(Failure::usage(
                    "ai translate takes --to <lang>, not --question or --max-sentences.",
                ));
            }
            if to.is_none() {
                return Err(Failure::usage(
                    "ai translate needs --to <lang>: a target the imported pack names.",
                ));
            }
        }
    }

    Ok(AiArgs {
        mode,
        input,
        pack,
        pages,
        question,
        to,
        max_sentences,
        json,
    })
}

/// Four numbers naming an image-pixel crop: `left,top,right,bottom`.
fn crop_after(scanner: &mut Scanner<'_>, flag: &str) -> Result<[f64; 4], Failure> {    let text = utf8_after(scanner, flag)?;
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(Failure::usage(format!(
            "`{text}` is not a crop. Give four image-pixel numbers: left,top,right,bottom."
        )));
    }
    let mut values = [0.0; 4];
    for (slot, part) in values.iter_mut().zip(parts) {
        let value = part.parse::<f64>().map_err(|_| {
            Failure::usage(format!(
                "`{text}` is not a crop: `{part}` is not a number."
            ))
        })?;
        if !value.is_finite() {
            return Err(Failure::usage(format!(
                "`{text}` is not a crop: `{part}` is not finite."
            )));
        }
        *slot = value;
    }
    Ok(values)
}

/// Two positive numbers: `width,height` in points.
fn size_after(scanner: &mut Scanner<'_>, flag: &str) -> Result<[f64; 2], Failure> {
    let text = utf8_after(scanner, flag)?;
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 2 {
        return Err(Failure::usage(format!(
            "`{text}` is not a size. Give two point numbers: width,height."
        )));
    }
    let mut values = [0.0; 2];
    for (slot, part) in values.iter_mut().zip(parts) {
        let value = part.parse::<f64>().map_err(|_| {
            Failure::usage(format!(
                "`{text}` is not a size: `{part}` is not a number."
            ))
        })?;
        if !value.is_finite() || value <= 0.0 {
            return Err(Failure::usage(format!(
                "`{text}` is not a size: `{part}` must be a positive finite number."
            )));
        }
        *slot = value;
    }
    Ok(values)
}

fn i32_after(scanner: &mut Scanner<'_>, flag: &str) -> Result<i32, Failure> {
    let value = utf8_after(scanner, flag)?;
    value.parse::<i32>().map_err(|_| {
        Failure::usage(format!(
            "`{flag}` needs a whole number of degrees, and `{value}` is not one."
        ))
    })
}

fn candidate_kinds_after(scanner: &mut Scanner<'_>, flag: &str) -> Result<Vec<CandidateKind>, Failure> {
    let text = utf8_after(scanner, flag)?;
    CandidateKind::parse_list(&text).map_err(|error| Failure::usage(error.user_message()))
}

fn id_list_after(scanner: &mut Scanner<'_>, flag: &str) -> Result<Vec<u32>, Failure> {
    let text = utf8_after(scanner, flag)?;
    let mut ids = Vec::new();
    for part in text.split(',') {
        let value = part.trim();
        if value.is_empty() {
            return Err(Failure::usage(format!(
                "`{flag}` contains an empty id. Give ids such as 1,3,7."
            )));
        }
        let id = value.parse::<u32>().map_err(|_| {
            Failure::usage(format!(
                "`{flag}` needs candidate ids, and `{value}` is not one."
            ))
        })?;
        if id == 0 {
            return Err(Failure::usage(format!(
                "`{flag}` uses candidate id 0. Candidate ids start at 1."
            )));
        }
        ids.push(id);
    }
    Ok(ids)
}

fn parse_sanitise(tokens: &[OsString]) -> Result<SanitiseArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag(flag) => return Err(unknown_option("sanitise", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "sanitise reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("sanitise needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("sanitise needs -o <out>.")),
    };
    Ok(SanitiseArgs {
        input,
        output,
        json,
        force,
    })
}

fn parse_bookmarks(tokens: &[OsString]) -> Result<BookmarksArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut add: Option<String> = None;
    let mut remove: Option<String> = None;
    let mut page: Option<u32> = None;
    let mut under: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--add") => add = Some(utf8_after(&mut scanner, "--add")?),
            Token::Flag("--remove") => remove = Some(utf8_after(&mut scanner, "--remove")?),
            Token::Flag("--under") => under = Some(utf8_after(&mut scanner, "--under")?),
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag(flag) => return Err(unknown_option("bookmarks", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "bookmarks reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("bookmarks needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("bookmarks needs -o <out>.")),
    };
    match (&add, &remove) {
        (Some(title), None) => {
            if title.trim().is_empty() {
                return Err(Failure::usage("bookmarks --add needs a non-empty title."));
            }
            if page.is_none() {
                return Err(Failure::usage("bookmarks --add needs --page <n>."));
            }
        }
        (None, Some(title)) => {
            if title.trim().is_empty() {
                return Err(Failure::usage("bookmarks --remove needs a non-empty title."));
            }
            if page.is_some() || under.is_some() {
                return Err(Failure::usage(
                    "bookmarks --remove takes no --page or --under; those belong to --add.",
                ));
            }
        }
        _ => {
            return Err(Failure::usage(
                "bookmarks takes exactly one of --add \"Title\" --page <n> or --remove \"Title\".",
            ))
        }
    }
    Ok(BookmarksArgs {
        input,
        output,
        add,
        remove,
        page,
        under,
        json,
        force,
    })
}

fn parse_links(tokens: &[OsString]) -> Result<LinksArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut add = false;
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut page: Option<u32> = None;
    let mut rect: Option<[f64; 4]> = None;
    let mut target_page: Option<u32> = None;
    let mut uri: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--add") => add = true,
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--target-page") => {
                target_page = Some(u32_after(&mut scanner, "--target-page", 1)?);
            }
            Token::Flag("--rect") => rect = Some(rect_after(&mut scanner, "--rect")?),
            Token::Flag("--uri") => uri = Some(utf8_after(&mut scanner, "--uri")?),
            Token::Flag(flag) => return Err(unknown_option("links", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "links reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("links needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("links needs -o <out>.")),
    };
    if !add {
        return Err(Failure::usage(
            "links currently supports --add only: give --add with --page, --rect and a target.",
        ));
    }
    let page = match page {
        Some(page) => page,
        None => return Err(Failure::usage("links --add needs --page <n>.")),
    };
    let rect = match rect {
        Some(rect) => rect,
        None => {
            return Err(Failure::usage(
                "links --add needs --rect \"llx,lly,urx,ury\".",
            ))
        }
    };
    match (&target_page, &uri) {
        (Some(_), None) => {}
        (None, Some(address)) => {
            if address.trim().is_empty() {
                return Err(Failure::usage("links --uri needs a non-empty address."));
            }
        }
        _ => {
            return Err(Failure::usage(
                "links --add needs exactly one of --target-page <n> or --uri <address>.",
            ))
        }
    }
    Ok(LinksArgs {
        input,
        output,
        page,
        rect,
        target_page,
        uri,
        json,
        force,
    })
}

fn parse_text(tokens: &[OsString]) -> Result<TextArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut format: Option<String> = None;
    let mut pages: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--format") => {
                let value = utf8_after(&mut scanner, "--format")?;
                match libellus_core::export::text::TextFormat::parse(&value) {
                    Some(parsed) => format = Some(parsed.as_str().to_string()),
                    None => {
                        return Err(Failure::usage(format!(
                            "`{value}` is not a text export format. Use txt, md, rtf or html."
                        )))
                    }
                }
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                pages = Some(utf8_after(&mut scanner, "-p/--pages")?);
            }
            Token::Flag(flag) => return Err(unknown_option("text", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "text reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("text needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("text needs -o <out>.")),
    };
    let format = match format {
        Some(format) => format,
        None => return Err(Failure::usage("text needs --format txt, md, rtf or html.")),
    };
    Ok(TextArgs {
        input,
        output,
        format,
        pages,
        json,
        force,
    })
}

fn parse_new(tokens: &[OsString]) -> Result<NewArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut output: Option<PathBuf> = None;
    let mut pages: Option<u32> = None;
    let mut size = "a4".to_string();

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--pages") => pages = Some(u32_after(&mut scanner, "--pages", 1)?),
            Token::Flag("--size") => {
                let value = utf8_after(&mut scanner, "--size")?;
                match libellus_core::import::PageSize::parse(&value) {
                    Some(parsed) => size = parsed.name.to_string(),
                    None => {
                        return Err(Failure::usage(format!(
                            "`{value}` is not a standard page size. Use a4, a3, letter or legal."
                        )))
                    }
                }
            }
            Token::Flag(flag) => return Err(unknown_option("new", flag)),
            Token::Value(value) => {
                return Err(Failure::usage(format!(
                    "new takes no bare arguments, and {} was given.",
                    value.to_string_lossy()
                )))
            }
        }
    }

    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("new needs -o <out>.")),
    };
    let pages = match pages {
        Some(pages) => pages,
        None => return Err(Failure::usage("new needs --pages <n>.")),
    };
    Ok(NewArgs {
        pages,
        size,
        output,
        json,
        force,
    })
}

fn parse_attach(tokens: &[OsString]) -> Result<AttachArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mode = match scanner.next_token() {
        Some(Token::Value(value)) => match value.to_str() {
            Some("add") => AttachMode::Add,
            Some("extract") => AttachMode::Extract,
            Some("list") => AttachMode::List,
            _ => {
                return Err(Failure::usage(
                    "attach needs a mode first: add, extract or list.",
                ))
            }
        },
        _ => return Err(Failure::usage("attach needs a mode first: add, extract or list.")),
    };

    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut file: Option<PathBuf> = None;
    let mut name: Option<String> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--file") => {
                file = Some(PathBuf::from(scanner.value_after("--file")?));
            }
            Token::Flag("--name") => name = Some(utf8_after(&mut scanner, "--name")?),
            Token::Flag(flag) => return Err(unknown_option("attach", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "attach reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("attach needs a PDF file.")),
    };

    match mode {
        AttachMode::Add => {
            if file.is_none() {
                return Err(Failure::usage("attach add needs --file <path>."));
            }
            if output.is_none() {
                return Err(Failure::usage("attach add needs -o <out>."));
            }
            if name.is_some() {
                return Err(Failure::usage("attach add takes no --name; the file name is the attachment name."));
            }
        }
        AttachMode::Extract => {
            if name.as_deref().map(str::trim).unwrap_or("").is_empty() {
                return Err(Failure::usage("attach extract needs --name <name>."));
            }
            if output.is_none() {
                return Err(Failure::usage("attach extract needs -o <out>."));
            }
            if file.is_some() {
                return Err(Failure::usage("attach extract takes no --file."));
            }
        }
        AttachMode::List => {
            if output.is_some() || force || file.is_some() || name.is_some() {
                return Err(Failure::usage(
                    "attach list only reads: it takes no -o, --force, --file or --name.",
                ));
            }
        }
    }

    Ok(AttachArgs {
        mode,
        input,
        file,
        name,
        output,
        json,
        force,
    })
}

fn parse_compress(tokens: &[OsString]) -> Result<CompressArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut preset: Option<String> = None;
    let mut image_quality: Option<u8> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--preset") => {
                let value = utf8_after(&mut scanner, "--preset")?;
                match libellus_core::compress::CompressPreset::parse(&value) {
                    Some(parsed) => preset = Some(parsed.as_str().to_string()),
                    None => {
                        return Err(Failure::usage(format!(
                            "`{value}` is not a compression preset. Use web, print or archive."
                        )))
                    }
                }
            }
            Token::Flag("--image-quality") => {
                let value = utf8_after(&mut scanner, "--image-quality")?;
                let parsed = value.parse::<u8>().ok().filter(|q| (1..=100).contains(q));
                match parsed {
                    Some(q) => image_quality = Some(q),
                    None => {
                        return Err(Failure::usage(format!(
                            "`{value}` is not an image quality. Use a whole number from 1 to 100."
                        )))
                    }
                }
            }
            Token::Flag(flag) => return Err(unknown_option("compress", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "compress reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("compress needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("compress needs -o <out>.")),
    };
    let preset = match preset {
        Some(preset) => preset,
        None => {
            return Err(Failure::usage(
                "compress needs --preset web, print or archive.",
            ))
        }
    };
    Ok(CompressArgs {
        input,
        output,
        preset,
        image_quality,
        json,
        force,
    })
}

fn parse_encrypt(tokens: &[OsString]) -> Result<EncryptArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut aes256 = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut user_password: Option<String> = None;
    let mut owner_password: Option<String> = None;
    let mut no_print = false;
    let mut no_copy = false;
    let mut no_edit = false;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("--aes256") => aes256 = true,
            Token::Flag("--no-print") => no_print = true,
            Token::Flag("--no-copy") => no_copy = true,
            Token::Flag("--no-edit") => no_edit = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag("--user-password") => {
                user_password = Some(utf8_after(&mut scanner, "--user-password")?);
            }
            Token::Flag("--owner-password") => {
                owner_password = Some(utf8_after(&mut scanner, "--owner-password")?);
            }
            Token::Flag(flag) => return Err(unknown_option("encrypt", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "encrypt reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("encrypt needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("encrypt needs -o <out>.")),
    };
    if !aes256 {
        return Err(Failure::usage(
            "encrypt needs --aes256. AES-256 is the only handler this build writes.",
        ));
    }
    let user_password = match user_password {
        Some(password) => password,
        None => {
            return Err(Failure::usage(
                "encrypt needs --user-password <pw>. Write --user-password \"\" to leave the file openable and set permissions only.",
            ))
        }
    };
    Ok(EncryptArgs {
        input,
        output,
        user_password,
        owner_password,
        no_print,
        no_copy,
        no_edit,
        json,
        force,
    })
}

fn parse_repair(tokens: &[OsString]) -> Result<RepairArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("-o") | Token::Flag("--output") => {
                output = Some(PathBuf::from(scanner.value_after("-o/--output")?));
            }
            Token::Flag(flag) => return Err(unknown_option("repair", flag)),
            Token::Value(value) => {
                if input.is_some() {
                    return Err(Failure::usage(format!(
                        "repair reads one input file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                input = Some(PathBuf::from(value));
            }
        }
    }

    let input = match input {
        Some(input) => input,
        None => return Err(Failure::usage("repair needs an input file.")),
    };
    let output = match output {
        Some(output) => output,
        None => return Err(Failure::usage("repair needs -o <out>.")),
    };
    Ok(RepairArgs {
        input,
        output,
        json,
        force,
    })
}

fn parse_compare(tokens: &[OsString]) -> Result<CompareArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut inputs: Vec<PathBuf> = Vec::new();

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag(flag) => return Err(unknown_option("compare", flag)),
            Token::Value(value) => inputs.push(PathBuf::from(value)),
        }
    }

    if inputs.len() != 2 {
        return Err(Failure::usage(
            "compare reads exactly two files: compare <a.pdf> <b.pdf>.",
        ));
    }
    let second = inputs.pop().expect("two inputs");
    let first = inputs.pop().expect("two inputs");
    Ok(CompareArgs {
        first,
        second,
        json,
    })
}

fn parse_batch(tokens: &[OsString]) -> Result<BatchArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut job_name: Option<String> = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut preset: Option<String> = None;
    let mut image_quality: Option<u8> = None;
    let mut format: Option<String> = None;
    let mut dpi: Option<u16> = None;
    let mut page: Option<u32> = None;
    let mut font_file: Option<PathBuf> = None;
    let mut font: Option<String> = None;
    let mut show_layer = false;
    let mut draft = WatermarkDraft::default();

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("--job") => job_name = Some(utf8_after(&mut scanner, "--job")?),
            Token::Flag("--files") => {
                for value in scanner.values_after("--files")? {
                    files.push(PathBuf::from(value));
                }
            }
            Token::Flag("--out") | Token::Flag("-o") => {
                out = Some(PathBuf::from(scanner.value_after("--out")?));
            }
            Token::Flag("--preset") => preset = Some(utf8_after(&mut scanner, "--preset")?),
            Token::Flag("--image-quality") => {
                image_quality = Some(image_quality_after(&mut scanner)?);
            }
            Token::Flag("--format") => format = Some(utf8_after(&mut scanner, "--format")?),
            Token::Flag("--dpi") => dpi = Some(dpi_after(&mut scanner)?),
            Token::Flag("--page") => page = Some(u32_after(&mut scanner, "--page", 1)?),
            Token::Flag("--font-file") => {
                font_file = Some(PathBuf::from(scanner.value_after("--font-file")?));
            }
            Token::Flag("--font") => font = Some(utf8_after(&mut scanner, "--font")?),
            Token::Flag("--show-layer") => show_layer = true,
            Token::Flag(flag) => {
                if !draft.take_flag(flag, &mut scanner)? {
                    return Err(unknown_option("batch", flag));
                }
            }
            Token::Value(value) => {
                return Err(Failure::usage(format!(
                    "batch takes its inputs after --files, not as a bare argument ({}).",
                    value.to_string_lossy()
                )))
            }
        }
    }

    let job_name = match job_name {
        Some(job) => job.to_ascii_lowercase(),
        None => {
            return Err(Failure::usage(
                "batch needs --job convert, compress, watermark or ocr.",
            ))
        }
    };
    if files.is_empty() {
        return Err(Failure::usage(
            "batch needs --files with at least one input file.",
        ));
    }
    let out = match out {
        Some(out) => out,
        None => return Err(Failure::usage("batch needs --out <dir/>.")),
    };

    let job = match job_name.as_str() {
        "convert" => {
            draft.reject(&job_name)?;
            reject_batch_flags(
                &job_name,
                &[
                    ("--preset", preset.is_some()),
                    ("--image-quality", image_quality.is_some()),
                    ("--page", page.is_some()),
                    ("--font-file", font_file.is_some()),
                    ("--font", font.is_some()),
                    ("--show-layer", show_layer),
                ],
            )?;
            let format = format.unwrap_or_else(|| DEFAULT_CONVERT_FORMAT.as_str().to_string());
            let dpi = dpi.unwrap_or(DEFAULT_CONVERT_DPI);
            BatchJob::convert(&format, dpi).map_err(|reason| Failure::usage(reason))?
        }
        "compress" => {
            draft.reject(&job_name)?;
            reject_batch_flags(
                &job_name,
                &[
                    ("--format", format.is_some()),
                    ("--dpi", dpi.is_some()),
                    ("--page", page.is_some()),
                    ("--font-file", font_file.is_some()),
                    ("--font", font.is_some()),
                    ("--show-layer", show_layer),
                ],
            )?;
            let preset = preset.ok_or_else(|| {
                Failure::usage("batch --job compress needs --preset web, print or archive.")
            })?;
            BatchJob::compress(&preset, image_quality).map_err(|reason| Failure::usage(reason))?
        }
        "watermark" => {
            reject_batch_flags(
                &job_name,
                &[
                    ("--preset", preset.is_some()),
                    ("--image-quality", image_quality.is_some()),
                    ("--format", format.is_some()),
                    ("--dpi", dpi.is_some()),
                    ("--page", page.is_some()),
                    ("--font-file", font_file.is_some()),
                    ("--font", font.is_some()),
                    ("--show-layer", show_layer),
                ],
            )?;
            let spec = draft.build()?;
            BatchJob::watermark(spec).map_err(|reason| Failure::usage(reason))?
        }
        "ocr" => {
            draft.reject(&job_name)?;
            reject_batch_flags(
                &job_name,
                &[
                    ("--preset", preset.is_some()),
                    ("--image-quality", image_quality.is_some()),
                    ("--format", format.is_some()),
                    ("--dpi", dpi.is_some()),
                ],
            )?;
            let page = page
                .ok_or_else(|| Failure::usage("batch --job ocr needs --page <n>."))?;
            let font_file = font_file.ok_or_else(|| {
                Failure::usage("batch --job ocr needs --font-file <face.ttf>.")
            })?;
            let font = font.ok_or_else(|| {
                Failure::usage("batch --job ocr needs --font \"<name>\".")
            })?;
            BatchJob::ocr(page, font_file, &font, show_layer).map_err(|reason| Failure::usage(reason))?
        }
        other => {
            return Err(Failure::usage(format!(
                "`{other}` is not a batch job. Use convert, compress, watermark or ocr."
            )))
        }
    };

    Ok(BatchArgs {
        job,
        files,
        out,
        json,
        force,
    })
}

fn parse_action(tokens: &[OsString]) -> Result<Command, Failure> {
    let first = match tokens.first() {
        Some(first) => first,
        None => {
            return Err(Failure::usage(
                "action needs run or record: action run plan.json --files a.pdf b.pdf, or action record plan.json --step …",
            ))
        }
    };
    let name = match first.to_str() {
        Some(name) => name,
        None => return Err(Failure::usage("action needs run or record.")),
    };
    let rest = &tokens[1..];
    match name {
        "-h" | "--help" => Err(Failure::help(USAGE.to_string())),
        "run" => parse_action_run(rest).map(Command::ActionRun),
        "record" => parse_action_record(rest).map(Command::ActionRecord),
        other => Err(Failure::usage(format!(
            "`{other}` is not an action subcommand. Use run or record."
        ))),
    }
}

fn parse_action_run(tokens: &[OsString]) -> Result<ActionRunArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut plan: Option<PathBuf> = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut out: Option<PathBuf> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("--files") => {
                for value in scanner.values_after("--files")? {
                    files.push(PathBuf::from(value));
                }
            }
            Token::Flag("--out") | Token::Flag("-o") => {
                out = Some(PathBuf::from(scanner.value_after("--out")?));
            }
            Token::Flag(flag) => return Err(unknown_option("action run", flag)),
            Token::Value(value) => {
                if plan.is_some() {
                    return Err(Failure::usage(format!(
                        "action run reads one plan file, and a second one ({}) was given. The documents to replay it on go after --files.",
                        value.to_string_lossy()
                    )));
                }
                plan = Some(PathBuf::from(value));
            }
        }
    }

    let plan = match plan {
        Some(plan) => plan,
        None => {
            return Err(Failure::usage(
                "action run needs a plan file: action run plan.json --files a.pdf b.pdf",
            ))
        }
    };
    if files.is_empty() {
        return Err(Failure::usage(
            "action run needs --files with at least one input file.",
        ));
    }
    Ok(ActionRunArgs {
        plan,
        files,
        out,
        json,
        force,
    })
}

fn parse_action_record(tokens: &[OsString]) -> Result<ActionRecordArgs, Failure> {
    let mut scanner = Scanner::new(tokens);
    let mut json = false;
    let mut force = false;
    let mut plan: Option<PathBuf> = None;
    let mut operations: Vec<ActionOperation> = Vec::new();
    let mut current: Option<StepBuilder> = None;

    while let Some(token) = scanner.next_token() {
        match token {
            Token::Flag("--json") => json = true,
            Token::Flag("--force") | Token::Flag("-f") => force = true,
            Token::Flag("-h") | Token::Flag("--help") => {
                return Err(Failure::help(USAGE.to_string()))
            }
            Token::Flag("--step") => {
                let kind = utf8_after(&mut scanner, "--step")?.to_ascii_lowercase();
                if !matches!(kind.as_str(), "watermark" | "compress" | "convert" | "ocr") {
                    return Err(Failure::usage(format!(
                        "`{kind}` is not an action step. Use watermark, compress, convert or ocr."
                    )));
                }
                if let Some(previous) = current.take() {
                    operations.push(previous.finish()?);
                }
                current = Some(StepBuilder::new(kind));
            }
            Token::Flag("--text") => {
                let value = utf8_after(&mut scanner, "--text")?;
                step_mut(&mut current, "--text")?.text = Some(value);
            }
            Token::Flag("--anchor") => {
                let value = utf8_after(&mut scanner, "--anchor")?;
                step_mut(&mut current, "--anchor")?.anchor = Some(value);
            }
            Token::Flag("--opacity") => {
                let value = number_after(&mut scanner, "--opacity", 0.0, 100.0, "percent")?;
                step_mut(&mut current, "--opacity")?.opacity = Some(value);
            }
            Token::Flag("--font-size") => {
                let value = number_after(&mut scanner, "--font-size", 6.0, 96.0, "points")?;
                step_mut(&mut current, "--font-size")?.font_size = Some(value);
            }
            Token::Flag("-p") | Token::Flag("--pages") => {
                let value = utf8_after(&mut scanner, "-p/--pages")?;
                step_mut(&mut current, "--pages")?.pages = Some(value);
            }
            Token::Flag("--preset") => {
                let value = utf8_after(&mut scanner, "--preset")?;
                step_mut(&mut current, "--preset")?.preset = Some(value);
            }
            Token::Flag("--image-quality") => {
                let value = image_quality_after(&mut scanner)?;
                step_mut(&mut current, "--image-quality")?.image_quality = Some(value);
            }
            Token::Flag("--format") => {
                let value = utf8_after(&mut scanner, "--format")?;
                step_mut(&mut current, "--format")?.format = Some(value);
            }
            Token::Flag("--dpi") => {
                let value = dpi_after(&mut scanner)?;
                step_mut(&mut current, "--dpi")?.dpi = Some(value);
            }
            Token::Flag("--page") => {
                let value = u32_after(&mut scanner, "--page", 1)?;
                step_mut(&mut current, "--page")?.page = Some(value);
            }
            Token::Flag("--font-file") => {
                let value = utf8_after(&mut scanner, "--font-file")?;
                step_mut(&mut current, "--font-file")?.font_file = Some(value);
            }
            Token::Flag("--font") => {
                let value = utf8_after(&mut scanner, "--font")?;
                step_mut(&mut current, "--font")?.font = Some(value);
            }
            Token::Flag("--show-layer") => {
                step_mut(&mut current, "--show-layer")?.show_layer = true;
            }
            Token::Flag(flag) => return Err(unknown_option("action record", flag)),
            Token::Value(value) => {
                if plan.is_some() {
                    return Err(Failure::usage(format!(
                        "action record writes one plan file, and a second one ({}) was given.",
                        value.to_string_lossy()
                    )));
                }
                plan = Some(PathBuf::from(value));
            }
        }
    }

    if let Some(last) = current.take() {
        operations.push(last.finish()?);
    }
    let plan = match plan {
        Some(plan) => plan,
        None => {
            return Err(Failure::usage(
                "action record needs a plan file: action record plan.json --step …",
            ))
        }
    };
    if operations.is_empty() {
        return Err(Failure::usage(
            "action record needs at least one --step watermark, compress, convert or ocr.",
        ));
    }
    Ok(ActionRecordArgs {
        plan,
        operations,
        json,
        force,
    })
}

/// One `--step` of an `action record` as it is being parsed. It becomes an
/// [`ActionOperation`] only in [`StepBuilder::finish`], after every flag of the
/// step has been read and the same job constructor `batch` uses has accepted it.
struct StepBuilder {
    kind: String,
    text: Option<String>,
    anchor: Option<String>,
    opacity: Option<f64>,
    font_size: Option<f64>,
    pages: Option<String>,
    preset: Option<String>,
    image_quality: Option<u8>,
    format: Option<String>,
    dpi: Option<u16>,
    page: Option<u32>,
    font_file: Option<String>,
    font: Option<String>,
    show_layer: bool,
}

impl StepBuilder {
    fn new(kind: String) -> Self {
        Self {
            kind,
            text: None,
            anchor: None,
            opacity: None,
            font_size: None,
            pages: None,
            preset: None,
            image_quality: None,
            format: None,
            dpi: None,
            page: None,
            font_file: None,
            font: None,
            show_layer: false,
        }
    }

    fn finish(self) -> Result<ActionOperation, Failure> {
        match self.kind.as_str() {
            "watermark" => {
                reject_batch_flags(
                    "watermark",
                    &[
                        ("--preset", self.preset.is_some()),
                        ("--image-quality", self.image_quality.is_some()),
                        ("--format", self.format.is_some()),
                        ("--dpi", self.dpi.is_some()),
                        ("--page", self.page.is_some()),
                        ("--font-file", self.font_file.is_some()),
                        ("--font", self.font.is_some()),
                        ("--show-layer", self.show_layer),
                    ],
                )?;
                let text = self.text.ok_or_else(|| {
                    Failure::usage("action record --step watermark needs --text \"the stamp\".")
                })?;
                let anchor = self
                    .anchor
                    .unwrap_or_else(|| DEFAULT_WATERMARK_ANCHOR.to_string());
                let opacity = self.opacity.unwrap_or(DEFAULT_WATERMARK_OPACITY);
                let font_size = self.font_size.unwrap_or(DEFAULT_WATERMARK_FONT_SIZE);
                let spec = WatermarkJobSpec {
                    content: WatermarkContent::Text(text.clone()),
                    anchor: anchor.clone(),
                    opacity,
                    font_size,
                    pages: self.pages.clone(),
                    date: None,
                };
                BatchJob::watermark(spec).map_err(|reason| Failure::usage(reason))?;
                Ok(ActionOperation::Watermark {
                    text,
                    anchor: anchor.to_ascii_lowercase(),
                    opacity,
                    font_size,
                    pages: self.pages,
                })
            }
            "compress" => {
                reject_batch_flags(
                    "compress",
                    &[
                        ("--text", self.text.is_some()),
                        ("--anchor", self.anchor.is_some()),
                        ("--opacity", self.opacity.is_some()),
                        ("--font-size", self.font_size.is_some()),
                        ("--pages", self.pages.is_some()),
                        ("--format", self.format.is_some()),
                        ("--dpi", self.dpi.is_some()),
                        ("--page", self.page.is_some()),
                        ("--font-file", self.font_file.is_some()),
                        ("--font", self.font.is_some()),
                        ("--show-layer", self.show_layer),
                    ],
                )?;
                let preset = self.preset.ok_or_else(|| {
                    Failure::usage(
                        "action record --step compress needs --preset web, print or archive.",
                    )
                })?;
                BatchJob::compress(&preset, self.image_quality).map_err(|reason| Failure::usage(reason))?;
                Ok(ActionOperation::Compress {
                    preset: preset.to_ascii_lowercase(),
                    image_quality: self.image_quality,
                })
            }
            "convert" => {
                reject_batch_flags(
                    "convert",
                    &[
                        ("--text", self.text.is_some()),
                        ("--anchor", self.anchor.is_some()),
                        ("--opacity", self.opacity.is_some()),
                        ("--font-size", self.font_size.is_some()),
                        ("--pages", self.pages.is_some()),
                        ("--preset", self.preset.is_some()),
                        ("--image-quality", self.image_quality.is_some()),
                        ("--page", self.page.is_some()),
                        ("--font-file", self.font_file.is_some()),
                        ("--font", self.font.is_some()),
                        ("--show-layer", self.show_layer),
                    ],
                )?;
                let format = self
                    .format
                    .unwrap_or_else(|| DEFAULT_CONVERT_FORMAT.to_string());
                let dpi = self.dpi.unwrap_or(DEFAULT_CONVERT_DPI);
                BatchJob::convert(&format, dpi).map_err(|reason| Failure::usage(reason))?;
                Ok(ActionOperation::Convert {
                    format: format.to_ascii_lowercase(),
                    dpi,
                })
            }
            _ => {
                reject_batch_flags(
                    "ocr",
                    &[
                        ("--text", self.text.is_some()),
                        ("--anchor", self.anchor.is_some()),
                        ("--opacity", self.opacity.is_some()),
                        ("--font-size", self.font_size.is_some()),
                        ("--pages", self.pages.is_some()),
                        ("--preset", self.preset.is_some()),
                        ("--image-quality", self.image_quality.is_some()),
                        ("--format", self.format.is_some()),
                        ("--dpi", self.dpi.is_some()),
                    ],
                )?;
                let page = self
                    .page
                    .ok_or_else(|| Failure::usage("action record --step ocr needs --page <n>."))?;
                let font_file = self.font_file.ok_or_else(|| {
                    Failure::usage("action record --step ocr needs --font-file <face.ttf>.")
                })?;
                let font = self.font.ok_or_else(|| {
                    Failure::usage("action record --step ocr needs --font \"<name>\".")
                })?;
                if ActionOperation::names_absolute_path(&font_file) {
                    return Err(Failure::usage(format!(
                        "`{font_file}` is an absolute path, and a recorded action names parameters only. Give a relative path; the plan records no path from this machine."
                    )));
                }
                BatchJob::ocr(page, PathBuf::from(&font_file), &font, self.show_layer)
                    .map_err(|reason| Failure::usage(reason))?;
                Ok(ActionOperation::Ocr {
                    page,
                    font_file,
                    font,
                    show_layer: self.show_layer,
                })
            }
        }
    }
}

fn step_mut<'a>(
    current: &'a mut Option<StepBuilder>,
    flag: &str,
) -> Result<&'a mut StepBuilder, Failure> {
    current.as_mut().ok_or_else(|| {
        Failure::usage(format!(
            "`{flag}` belongs to an action step. Put it after `--step watermark|compress|convert|ocr`."
        ))
    })
}

fn reject_batch_flags(job: &str, flags: &[(&str, bool)]) -> Result<(), Failure> {
    for (flag, given) in flags {
        if *given {
            return Err(Failure::usage(format!(
                "`{flag}` is not an option {job} understands."
            )));
        }
    }
    Ok(())
}

fn image_quality_after(scanner: &mut Scanner<'_>) -> Result<u8, Failure> {
    let value = utf8_after(scanner, "--image-quality")?;
    match value.parse::<u8>().ok().filter(|q| (1..=100).contains(q)) {
        Some(q) => Ok(q),
        None => Err(Failure::usage(format!(
            "`{value}` is not an image quality. Use a whole number from 1 to 100."
        ))),
    }
}

fn dpi_after(scanner: &mut Scanner<'_>) -> Result<u16, Failure> {
    let value = utf8_after(scanner, "--dpi")?;
    let parsed = value.parse::<u16>().map_err(|_| {
        Failure::usage(format!(
            "`--dpi` needs a whole number, and `{value}` is not one."
        ))
    })?;
    if !(libellus_core::limits::EXPORT_DPI_MIN..=libellus_core::limits::EXPORT_DPI_MAX)
        .contains(&parsed)
    {
        return Err(Failure::usage(format!(
            "`--dpi` must be between {} and {}, and `{value}` is not.",
            libellus_core::limits::EXPORT_DPI_MIN,
            libellus_core::limits::EXPORT_DPI_MAX
        )));
    }
    Ok(parsed)
}

fn unknown_option(subcommand: &str, flag: &str) -> Failure {
    Failure::usage(format!(
        "`{flag}` is not an option {subcommand} understands.\n\n{USAGE}"
    ))
}

// ---------------------------------------------------------------------------
// Scanning
// ---------------------------------------------------------------------------

/// One token of a subcommand's argument list.
#[derive(Debug, Clone, Copy)]
enum Token<'a> {
    /// Something that began with a dash and is valid UTF-8.
    Flag(&'a str),
    /// A file name, a number, a range — anything else, including a path that is
    /// not valid UTF-8.
    Value(&'a OsStr),
}

/// A position in an argument list that knows about `--`.
struct Scanner<'a> {
    tokens: &'a [OsString],
    index: usize,
    literal_only: bool,
}

impl<'a> Scanner<'a> {
    fn new(tokens: &'a [OsString]) -> Self {
        Self {
            tokens,
            index: 0,
            literal_only: false,
        }
    }

    /// The next token, or `None` at the end.
    ///
    /// `--` is consumed and switches the scanner into literal mode, so it is
    /// never itself returned: every caller would otherwise need a match arm that
    /// does nothing, six times over.
    fn next_token(&mut self) -> Option<Token<'a>> {
        let tokens = self.tokens;
        loop {
            let token = match tokens.get(self.index) {
                Some(token) => token,
                None => return None,
            };
            self.index += 1;

            if self.literal_only {
                return Some(Token::Value(token.as_os_str()));
            }

            if let Some(text) = token.to_str() {
                if text == "--" {
                    self.literal_only = true;
                    continue;
                }
                // A lone `-` is a value: it is the conventional spelling of
                // "stdin" and is not an option.
                if text.len() > 1 && text.starts_with('-') {
                    return Some(Token::Flag(text));
                }
            }

            return Some(Token::Value(token.as_os_str()));
        }
    }

    /// The value that follows an option, or a usage failure naming the option.
    ///
    /// Deliberately accepts a value that itself looks like a flag: `-o -out.pdf`
    /// is a file called `-out.pdf`, and a parser that guesses otherwise loses a
    /// file the user can see.
    fn value_after(&mut self, flag: &str) -> Result<OsString, Failure> {
        match self.tokens.get(self.index) {
            Some(value) => {
                self.index += 1;
                Ok(value.clone())
            }
            None => Err(Failure::usage(format!(
                "`{flag}` needs a value after it."
            ))),
        }
    }

    /// Every value that follows an option up to the next flag, or a usage
    /// failure when there is none.
    ///
    /// This is what `--files a.pdf b.pdf --out dir/` needs: the list ends at
    /// the next option rather than at the next bare word. `--` still switches
    /// to literal mode, so a file whose name starts with a dash is reachable.
    fn values_after(&mut self, flag: &str) -> Result<Vec<OsString>, Failure> {
        let mut values: Vec<OsString> = Vec::new();
        while let Some(token) = self.tokens.get(self.index) {
            if !self.literal_only {
                if let Some(text) = token.to_str() {
                    if text == "--" {
                        self.index += 1;
                        self.literal_only = true;
                        continue;
                    }
                    if text.len() > 1 && text.starts_with('-') {
                        break;
                    }
                }
            }
            self.index += 1;
            values.push(token.clone());
        }
        if values.is_empty() {
            return Err(Failure::usage(format!(
                "`{flag}` needs at least one value after it."
            )));
        }
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::EXIT_USAGE;

    fn argv(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn no_subcommand_is_a_usage_failure() {
        assert_eq!(
            parse(Vec::new()).err().map(|failure| failure.exit_code()),
            Some(EXIT_USAGE)
        );
    }

    #[test]
    fn layout_takes_one_file_and_one_page() {
        let parsed = parse(argv(&["layout", "in.pdf", "--page", "3", "--json"]))
            .expect("parse");
        match parsed {
            Parsed::Run(Command::Layout(args)) => {
                assert_eq!(args.input, PathBuf::from("in.pdf"));
                assert_eq!(args.page, 3);
                assert!(args.json);
            }
            other => panic!("expected layout, got {other:?}"),
        }

        let failure = parse(argv(&["layout", "in.pdf"])).err();
        assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn edit_takes_the_page_block_text_and_output() {
        let parsed = parse(argv(&[
            "edit",
            "in.pdf",
            "--page",
            "3",
            "--block",
            "2",
            "--text",
            "new words",
            "-o",
            "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Edit(args)) => {
                assert_eq!(args.input, PathBuf::from("in.pdf"));
                assert_eq!(args.output, PathBuf::from("out.pdf"));
                assert_eq!(args.page, 3);
                assert_eq!(args.block, 2);
                assert_eq!(args.text, "new words");
            }
            other => panic!("expected edit, got {other:?}"),
        }

        let failure = parse(argv(&["edit", "in.pdf", "--page", "3"])).err();
        assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn edit_font_file_and_font_are_one_decision() {
        let base = [
            "edit", "in.pdf", "--page", "3", "--block", "2", "--text", "word", "-o", "out.pdf",
        ];
        let mut both = argv(&base);
        both.push("--font-file".into());
        both.push("face.ttf".into());
        both.push("--font".into());
        both.push("Source Sans 3".into());
        match parse(both).expect("parse") {
            Parsed::Run(Command::Edit(args)) => {
                assert_eq!(args.font_file, Some(PathBuf::from("face.ttf")));
                assert_eq!(args.font.as_deref(), Some("Source Sans 3"));
            }
            other => panic!("expected edit, got {other:?}"),
        }

        let mut only_file = argv(&base);
        only_file.extend(["--font-file".into(), "face.ttf".into()]);
        assert_eq!(
            parse(only_file).err().map(|failure| failure.exit_code()),
            Some(EXIT_USAGE)
        );
    }

    #[test]
    fn redact_requires_exactly_one_mode() {
        let apply = parse(argv(&[
            "redact",
            "in.pdf",
            "--page",
            "4",
            "--rect",
            "1,2,3,4",
            "--apply",
            "-o",
            "out.pdf",
        ]))
        .expect("parse");
        match apply {
            Parsed::Run(Command::Redact(args)) => {
                assert!(args.apply);
                assert!(!args.verify);
                assert_eq!(args.rect, Some([1.0, 2.0, 3.0, 4.0]));
            }
            other => panic!("expected redact, got {other:?}"),
        }

        let verify = parse(argv(&[
            "redact",
            "in.pdf",
            "--page",
            "4",
            "--rect",
            "1,2,3,4",
            "--verify",
        ]))
        .expect("parse");
        match verify {
            Parsed::Run(Command::Redact(args)) => {
                assert!(args.verify);
                assert!(args.output.is_none());
            }
            other => panic!("expected redact, got {other:?}"),
        }

        for bad in [
            vec!["redact", "in.pdf", "--page", "4", "--rect", "1,2,3,4"],
            vec![
                "redact", "in.pdf", "--page", "4", "--rect", "1,2,3,4",
                "--apply", "--verify", "-o", "out.pdf",
            ],
            vec![
                "redact", "in.pdf", "--page", "4", "--rect", "1,2,3,4",
                "--verify", "-o", "out.pdf",
            ],
        ] {
            let failure = parse(argv(&bad)).err();
            assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
        }
    }

    #[test]
    fn image_pixels_needs_apply_and_inspect_modes_are_exclusive() {
        let parsed = parse(argv(&[
            "redact", "in.pdf", "--page", "4", "--rect", "1,2,3,4",
            "--image-pixels", "--apply", "-o", "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Redact(args)) => {
                assert!(args.image_pixels);
                assert!(args.apply);
                assert!(!args.verify);
            }
            other => panic!("expected redact, got {other:?}"),
        }

        for bad in [
            vec!["redact", "in.pdf", "--page", "4", "--rect", "1,2,3,4", "--image-pixels", "--verify"],
            vec!["redact", "in.pdf", "--page", "4", "--rect", "1,2,3,4", "--image-pixels"],
            vec!["inspect", "in.pdf", "--media", "--images"],
        ] {
            assert_eq!(
                parse(argv(&bad)).err().map(|failure| failure.exit_code()),
                Some(EXIT_USAGE)
            );
        }

        let images = parse(argv(&["inspect", "in.pdf", "--images"])).expect("parse");
        match images {
            Parsed::Run(Command::Inspect(args)) => assert!(args.images),
            other => panic!("expected inspect, got {other:?}"),
        }
    }

    #[test]
    fn find_dry_run_parses_kinds_and_needs_no_rectangle() {
        let parsed = parse(argv(&[
            "redact", "in.pdf", "--find", "nik,email,card", "--dry-run",
            "--pages", "1-3", "--json",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Redact(args)) => {
                assert_eq!(
                    args.find,
                    Some(vec![
                        CandidateKind::Nik,
                        CandidateKind::Email,
                        CandidateKind::Card
                    ])
                );
                assert!(args.dry_run);
                assert_eq!(args.pages.as_deref(), Some("1-3"));
                assert!(args.page.is_none());
                assert!(args.rect.is_none());
                assert!(args.output.is_none());
            }
            other => panic!("expected redact, got {other:?}"),
        }
    }

    #[test]
    fn find_requires_a_report_or_a_confirmation_and_refuses_hand_drawn_flags() {
        let no_action = parse(argv(&["redact", "in.pdf", "--find", "nik"]));
        assert_eq!(no_action.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let both = parse(argv(&[
            "redact", "in.pdf", "--find", "nik", "--dry-run",
            "--confirm", "1", "-o", "out.pdf",
        ]));
        assert_eq!(both.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let mixed = parse(argv(&[
            "redact", "in.pdf", "--find", "email", "--dry-run",
            "--page", "1", "--rect", "1,2,3,4",
        ]));
        assert_eq!(mixed.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let confirmed = parse(argv(&[
            "redact", "in.pdf", "--find", "nik", "--confirm", "1,3", "-o", "out.pdf",
        ]))
        .expect("parse");
        match confirmed {
            Parsed::Run(Command::Redact(args)) => {
                assert_eq!(args.confirm, Some(vec![1, 3]));
                assert!(!args.dry_run);
            }
            other => panic!("expected redact, got {other:?}"),
        }
    }

    #[test]
    fn annotations_takes_one_file_and_json_is_optional() {
        let plain = parse(argv(&["annotations", "a.pdf"])).expect("parse");
        match plain {
            Parsed::Run(Command::Annotations(args)) => {
                assert_eq!(args.input, PathBuf::from("a.pdf"));
                assert!(!args.json);
            }
            other => panic!("expected annotations, got {other:?}"),
        }

        let json = parse(argv(&["annotations", "--json", "a.pdf"])).expect("parse");
        match json {
            Parsed::Run(Command::Annotations(args)) => assert!(args.json),
            other => panic!("expected annotations, got {other:?}"),
        }
    }

    #[test]
    fn watermark_defaults_keep_the_common_case_short() {
        let parsed = parse(argv(&[
            "watermark",
            "in.pdf",
            "--text",
            "DRAFT",
            "-o",
            "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Watermark(args)) => {
                assert_eq!(args.content, WatermarkContent::Text("DRAFT".to_string()));
                assert_eq!(args.anchor, DEFAULT_WATERMARK_ANCHOR);
                assert_eq!(args.opacity, DEFAULT_WATERMARK_OPACITY);
                assert_eq!(args.font_size, DEFAULT_WATERMARK_FONT_SIZE);
                assert!(args.pages.is_none());
                assert!(!args.force);
            }
            other => panic!("expected watermark, got {other:?}"),
        }
    }

    #[test]
    fn watermark_uses_the_shared_anchor_names() {
        let parsed = parse(argv(&[
            "watermark",
            "in.pdf",
            "--text",
            "DRAFT",
            "-o",
            "out.pdf",
            "--anchor",
            "bottom-centre",
            "--opacity",
            "35",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Watermark(args)) => {
                assert_eq!(args.anchor, "bottom-centre");
                assert_eq!(args.opacity, 35.0);
            }
            other => panic!("expected watermark, got {other:?}"),
        }
    }

    #[test]
    fn watermark_refuses_an_anchor_it_cannot_name() {
        let failure = parse(argv(&[
            "watermark",
            "in.pdf",
            "--text",
            "DRAFT",
            "-o",
            "out.pdf",
            "--anchor",
            "lower-left",
        ]))
        .err();
        assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn watermark_refuses_an_opacity_outside_the_range() {
        let failure = parse(argv(&[
            "watermark",
            "in.pdf",
            "--text",
            "DRAFT",
            "-o",
            "out.pdf",
            "--opacity",
            "101",
        ]))
        .err();
        assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn watermark_stamp_takes_a_kind_and_custom_text_only_for_custom() {
        let named = parse(argv(&[
            "watermark", "in.pdf", "--stamp", "approved", "-o", "out.pdf",
        ]))
        .expect("parse");
        match named {
            Parsed::Run(Command::Watermark(args)) => assert_eq!(
                args.content,
                WatermarkContent::Stamp {
                    kind: "approved".to_string(),
                    text: None,
                }
            ),
            other => panic!("expected watermark, got {other:?}"),
        }

        let custom = parse(argv(&[
            "watermark", "in.pdf", "--stamp", "custom", "--text", "Reviewed", "-o", "out.pdf",
        ]))
        .expect("parse");
        match custom {
            Parsed::Run(Command::Watermark(args)) => assert_eq!(
                args.content,
                WatermarkContent::Stamp {
                    kind: "custom".to_string(),
                    text: Some("Reviewed".to_string()),
                }
            ),
            other => panic!("expected watermark, got {other:?}"),
        }

        for bad in [
            vec!["watermark", "in.pdf", "--stamp", "approved", "--text", "APPROVED", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--stamp", "custom", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--stamp", "final", "-o", "out.pdf"],
        ] {
            let failure = parse(argv(&bad)).err();
            assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
        }
    }

    #[test]
    fn watermark_image_stamp_takes_a_file_and_millimetre_size() {
        let parsed = parse(argv(&[
            "watermark", "in.pdf", "--image", "stamp.png", "--width", "40",
            "--height", "20", "--opacity", "50", "-o", "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Watermark(args)) => {
                assert_eq!(
                    args.content,
                    WatermarkContent::Image {
                        file: PathBuf::from("stamp.png"),
                        width_mm: Some(40.0),
                        height_mm: Some(20.0),
                    }
                );
                assert_eq!(args.opacity, 50.0);
            }
            other => panic!("expected watermark, got {other:?}"),
        }

        let bad = parse(argv(&[
            "watermark", "in.pdf", "--image", "stamp.png", "--width", "0", "-o", "out.pdf",
        ]))
        .err();
        assert_eq!(bad.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn watermark_header_footer_takes_six_slots_and_a_margin() {
        let parsed = parse(argv(&[
            "watermark", "in.pdf",
            "--header-left", "Acme",
            "--header-right", "{date}",
            "--footer-centre", "Page {page} of {total}",
            "--margin", "15",
            "-o", "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Watermark(args)) => {
                assert_eq!(
                    args.content,
                    WatermarkContent::HeaderFooter {
                        header: [
                            Some("Acme".to_string()),
                            None,
                            Some("{date}".to_string()),
                        ],
                        footer: [None, Some("Page {page} of {total}".to_string()), None],
                        margin_mm: 15.0,
                    }
                );
                assert_eq!(args.font_size, 9.0);
            }
            other => panic!("expected watermark, got {other:?}"),
        }

        let sized = parse(argv(&[
            "watermark", "in.pdf", "--header-left", "Acme", "--font-size", "12",
            "-o", "out.pdf",
        ]))
        .expect("parse");
        match sized {
            Parsed::Run(Command::Watermark(args)) => assert_eq!(args.font_size, 12.0),
            other => panic!("expected watermark, got {other:?}"),
        }

        let no_slots = parse(argv(&[
            "watermark", "in.pdf", "--header-left", "   ", "-o", "out.pdf",
        ]))
        .err();
        assert_eq!(no_slots.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn watermark_bates_takes_a_prefix_width_and_start() {
        let parsed = parse(argv(&[
            "watermark", "in.pdf", "--bates", "ACME-", "--width", "6", "--start", "1",
            "-o", "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Watermark(args)) => {
                assert_eq!(
                    args.content,
                    WatermarkContent::Bates {
                        prefix: "ACME-".to_string(),
                        suffix: String::new(),
                        width: 6,
                        start_at: 1,
                    }
                );
                assert_eq!(args.font_size, 10.0);
            }
            other => panic!("expected watermark, got {other:?}"),
        }

        for bad in [
            vec!["watermark", "in.pdf", "--bates", "ACME-", "--width", "13", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--bates", "ACME-", "--width", "0", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--bates", "ACME-", "--width", "2.5", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--bates", "ACME-", "--height", "10", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--bates", "ACME-", "--start", "0", "-o", "out.pdf"],
        ] {
            let failure = parse(argv(&bad)).err();
            assert_eq!(
                failure.map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "`{bad:?}` must be refused"
            );
        }
    }

    #[test]
    fn watermark_takes_one_content_kind_and_refuses_stray_flags() {
        for bad in [
            vec!["watermark", "in.pdf", "--text", "DRAFT", "--image", "stamp.png", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--text", "DRAFT", "--start", "2", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--text", "DRAFT", "--width", "10", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "--header-left", "Acme", "--margin", "10", "--bates", "A-", "-o", "out.pdf"],
            vec!["watermark", "in.pdf", "-o", "out.pdf"],
        ] {
            let failure = parse(argv(&bad)).err();
            assert_eq!(
                failure.map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "`{bad:?}` must be refused"
            );
        }
    }

    #[test]
    fn annot_list_and_summary_parse_their_own_flags() {
        let list = parse(argv(&[
            "annot", "--list", "in.pdf", "--page", "3", "--json",
        ]))
        .expect("parse");
        match list {
            Parsed::Run(Command::AnnotRead(args)) => {
                assert_eq!(args.mode, AnnotReadMode::List { page: Some(3) });
                assert!(args.json);
            }
            other => panic!("expected annot read, got {other:?}"),
        }

        let summary = parse(argv(&[
            "annot", "--summary", "in.pdf", "--filter-author", "Amir",
            "--sort", "author", "--resolved", "--json",
        ]))
        .expect("parse");
        match summary {
            Parsed::Run(Command::AnnotRead(args)) => assert_eq!(
                args.mode,
                AnnotReadMode::Summary {
                    filter_author: Some("Amir".to_string()),
                    sort: SortKey::Author,
                    resolved: Some(true),
                }
            ),
            other => panic!("expected annot read, got {other:?}"),
        }

        for bad in [
            vec!["annot", "--list", "--summary", "in.pdf"],
            vec!["annot", "--list", "in.pdf", "--filter-author", "Amir"],
            vec!["annot", "--summary", "in.pdf", "--page", "3"],
            vec!["annot", "--summary", "in.pdf", "--sort", "size"],
            vec!["annot", "--summary", "in.pdf", "--resolved", "--unresolved"],
            vec!["annot", "--list", "in.pdf", "--page", "0"],
        ] {
            let failure = parse(argv(&bad)).err();
            assert_eq!(
                failure.map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "`{bad:?}` must be refused"
            );
        }
    }

    #[test]
    fn pagenum_defaults_to_the_bottom_centre_format() {
        let parsed = parse(argv(&["pagenum", "in.pdf", "-o", "out.pdf"])).expect("parse");
        match parsed {
            Parsed::Run(Command::Pagenum(args)) => {
                assert_eq!(args.format, DEFAULT_PAGE_NUMBER_FORMAT);
                assert_eq!(args.anchor, DEFAULT_PAGE_NUMBER_ANCHOR);
                assert_eq!(args.start_at, 1);
                assert!(!args.skip_first);
            }
            other => panic!("expected pagenum, got {other:?}"),
        }
    }

    #[test]
    fn pagenum_requires_a_date_when_the_format_asks_for_one() {
        let failure = parse(argv(&[
            "pagenum",
            "in.pdf",
            "-o",
            "out.pdf",
            "--format",
            "Page {page} — {date}",
        ]))
        .err();
        assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let parsed = parse(argv(&[
            "pagenum",
            "in.pdf",
            "-o",
            "out.pdf",
            "--format",
            "{date} {page}",
            "--date",
            "11 December 2026",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Pagenum(args)) => {
                assert_eq!(args.date.as_deref(), Some("11 December 2026"));
            }
            other => panic!("expected pagenum, got {other:?}"),
        }
    }

    #[test]
    fn pagenum_refuses_a_zero_start_value() {
        let failure = parse(argv(&[
            "pagenum",
            "in.pdf",
            "-o",
            "out.pdf",
            "--start-at",
            "0",
        ]))
        .err();
        assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn annot_delete_parses_a_libellus_name_or_refuses_it() {
        let parsed = parse(argv(&[
            "annot", "delete", "in.pdf", "--nm", "libellus:9", "-o", "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::AnnotDelete(args)) => {
                assert_eq!(args.nm, "libellus:9");
                assert_eq!(args.serial, 9);
            }
            other => panic!("expected annot delete, got {other:?}"),
        }

        let foreign = parse(argv(&[
            "annot", "delete", "in.pdf", "--nm", "Acrobat-9", "-o", "out.pdf",
        ]))
        .err();
        assert_eq!(foreign.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn annot_reads_its_kind_before_the_file_and_requires_a_rectangle() {
        let parsed = parse(argv(&[
            "annot",
            "note",
            "in.pdf",
            "--rect",
            "10,10,30,30",
            "--contents",
            "check this",
            "-o",
            "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Annot(args)) => {
                assert_eq!(args.kind, AnnotKindArg::Note);
                assert_eq!(args.rect, [10.0, 10.0, 30.0, 30.0]);
                assert_eq!(args.contents, "check this");
                assert!(args.author.is_empty());
            }
            other => panic!("expected annot, got {other:?}"),
        }

        let no_rect = parse(argv(&["annot", "highlight", "in.pdf", "-o", "out.pdf"])).err();
        assert_eq!(no_rect.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn annot_demands_contents_for_a_note_and_a_font_size_only_for_freetext() {
        let empty_note = parse(argv(&[
            "annot", "note", "in.pdf", "--rect", "10,10,30,30", "-o", "out.pdf",
        ]))
        .err();
        assert_eq!(empty_note.map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let wrong_size = parse(argv(&[
            "annot", "highlight", "in.pdf", "--rect", "10,10,30,30", "--font-size", "12", "-o", "out.pdf",
        ]))
        .err();
        assert_eq!(wrong_size.map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        assert!(parse(argv(&[
            "annot", "freetext", "in.pdf", "--rect", "10,10,30,30",
            "--contents", "call", "--font-size", "12", "-o", "out.pdf",
        ]))
        .is_ok());
    }

    #[test]
    fn crop_takes_a_rectangle_and_rejects_a_reset_in_the_same_command() {
        let parsed = parse(argv(&[
            "crop",
            "in.pdf",
            "--rect",
            "20,30,400,600",
            "-o",
            "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Crop(args)) => {
                assert_eq!(args.rect, Some([20.0, 30.0, 400.0, 600.0]));
                assert!(!args.reset);
            }
            other => panic!("expected crop, got {other:?}"),
        }

        let both = parse(argv(&[
            "crop",
            "in.pdf",
            "--rect",
            "20,30,400,600",
            "--reset",
            "-o",
            "out.pdf",
        ]))
        .err();
        assert_eq!(both.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn crop_refuses_a_rectangle_that_is_not_four_finite_numbers() {
        for rect in ["20,30,400", "20,30,400,abc", "20,30,NaN,600"] {
            let failure = parse(argv(&[
                "crop", "in.pdf", "--rect", rect, "-o", "out.pdf",
            ]))
            .err();
            assert_eq!(
                failure.map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "`{rect}` must be refused"
            );
        }
    }

    #[test]
    fn annotations_refuses_an_unknown_option() {
        let failure = parse(argv(&["annotations", "--pack", "x"])).err();
        assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn help_and_version_do_not_run_a_command() {
        assert!(matches!(parse(argv(&["--help"])), Ok(Parsed::Help(_))));
        assert!(matches!(parse(argv(&["-V"])), Ok(Parsed::Version(_))));
    }

    #[test]
    fn probe_takes_one_file_and_a_json_flag_in_either_order() {
        let first = parse(argv(&["probe", "a.pdf", "--json"]));
        let second = parse(argv(&["probe", "--json", "a.pdf"]));
        match (first, second) {
            (Ok(Parsed::Run(Command::Probe(a))), Ok(Parsed::Run(Command::Probe(b)))) => {
                assert_eq!(a.input, PathBuf::from("a.pdf"));
                assert!(a.json);
                assert_eq!(b.input, PathBuf::from("a.pdf"));
                assert!(b.json);
            }
            _ => panic!("both spellings must parse"),
        }
    }

    #[test]
    fn a_second_positional_for_probe_is_refused() {
        assert!(parse(argv(&["probe", "a.pdf", "b.pdf"])).is_err());
    }

    #[test]
    fn plain_probe_does_not_ask_for_a_renderer() {
        match parse(argv(&["probe", "a.pdf"])) {
            Ok(Parsed::Run(Command::Probe(args))) => {
                assert!(!args.render, "the harness must stay usable without pdfium");
                assert!(!args.json);
            }
            _ => panic!("a plain probe must parse"),
        }
    }

    #[test]
    fn probe_accepts_the_opt_in_render_flag_with_json() {
        let first = parse(argv(&["probe", "a.pdf", "--render"]));
        let second = parse(argv(&["probe", "--render", "--json", "a.pdf"]));
        match (first, second) {
            (Ok(Parsed::Run(Command::Probe(a))), Ok(Parsed::Run(Command::Probe(b)))) => {
                assert!(a.render);
                assert!(!a.json);
                assert!(b.render);
                assert!(b.json);
            }
            _ => panic!("--render must parse in either position"),
        }
    }

    #[test]
    fn merge_requires_an_output_and_two_inputs() {
        assert!(parse(argv(&["merge", "a.pdf", "b.pdf"])).is_err());
        assert!(parse(argv(&["merge", "a.pdf", "-o", "out.pdf"])).is_err());
        assert!(parse(argv(&["merge", "a.pdf", "b.pdf", "-o", "out.pdf"])).is_ok());
    }

    #[test]
    fn rotate_refuses_an_angle_that_is_not_a_quarter_turn() {
        let bad = parse(argv(&[
            "rotate", "a.pdf", "--pages", "3", "--by", "45", "-o", "out.pdf",
        ]));
        assert!(bad.is_err());
        let good = parse(argv(&[
            "rotate", "a.pdf", "--pages", "3", "--by", "270", "-o", "out.pdf",
        ]));
        assert!(good.is_ok());
    }

    #[test]
    fn a_double_dash_makes_a_dashed_file_name_a_value() {
        match parse(argv(&["inspect", "--", "-notes.pdf"])) {
            Ok(Parsed::Run(Command::Inspect(args))) => {
                assert_eq!(args.input, PathBuf::from("-notes.pdf"));
            }
            _ => panic!("a dashed file name after -- must be a value"),
        }
    }

    #[test]
    fn an_unknown_option_names_itself() {
        let failure = parse(argv(&["inspect", "a.pdf", "--colour"])).err();
        let text = match failure {
            Some(Failure::Usage(text)) => text,
            _ => panic!("an unknown option is a usage failure"),
        };
        assert!(text.contains("--colour"));
    }

    #[test]
    fn spell_needs_a_pack_and_text() {
        assert!(parse(argv(&["spell", "--pack", "dict"])).is_err());
        assert!(parse(argv(&["spell", "--text", "teh cat"])).is_err());
        assert!(parse(argv(&["spell", "--pack", "dict", "--text", "teh cat"])).is_ok());
    }

    #[test]
    fn spell_accepts_a_pdf_without_a_text_argument() {
        match parse(argv(&["spell", "--pack", "dict", "--file", "in.pdf"])) {
            Ok(Parsed::Run(Command::Spell(args))) => {
                assert_eq!(args.file, Some(PathBuf::from("in.pdf")));
                assert!(args.text.is_empty());
                assert_eq!(args.pages, None);
            }
            other => panic!("spell --file must parse, got {other:?}"),
        }
    }

    #[test]
    fn spell_pages_requires_a_pdf() {
        let failure = parse(argv(&["spell", "--pack", "dict", "--pages", "1-3"])).err();
        assert_eq!(failure.map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn spell_keeps_the_text_verbatim_and_defaults_to_no_suggestions() {
        match parse(argv(&["spell", "--pack", "dict", "--text", "teh cat"])) {
            Ok(Parsed::Run(Command::Spell(args))) => {
                assert_eq!(args.text, "teh cat");
                assert!(!args.suggest);
                assert!(!args.json);
            }
            _ => panic!("spell must parse"),
        }
        match parse(argv(&["spell", "--pack", "dict", "--text", "x", "--suggest"])) {
            Ok(Parsed::Run(Command::Spell(args))) => assert!(args.suggest),
            _ => panic!("--suggest must parse"),
        }
    }

    #[test]
    fn spell_refuses_a_bare_argument_because_the_pack_has_its_own_flag() {
        assert!(parse(argv(&["spell", "dict", "--text", "x"])).is_err());
    }

    #[test]
    fn background_parses_a_colour_and_a_page_range() {
        match parse(argv(&[
            "background", "in.pdf", "--colour", "FFF8E1", "-o", "out.pdf", "--pages", "1-3",
        ])) {
            Ok(Parsed::Run(Command::Background(args))) => {
                assert_eq!(args.colour, Some(Rgb::new(0xFF, 0xF8, 0xE1)));
                assert_eq!(args.pages.as_deref(), Some("1-3"));
                assert!(args.image.is_none());
            }
            other => panic!("expected background, got {other:?}"),
        }
    }

    #[test]
    fn print_parses_a_sheet_a_grid_and_marks() {
        match parse(argv(&["print", "in.pdf", "--nup", "2x2", "--sheet", "a4", "--marks", "crop", "-o", "job.pdf"])) {
            Ok(Parsed::Run(Command::Print(args))) => {
                assert_eq!(args.sheet, SheetSize::A4);
                assert_eq!(args.nup, NUp { columns: 2, rows: 2 });
                assert_eq!(args.marks, Marks::Crop);
                assert!(!args.booklet);
            }
            other => panic!("expected print, got {other:?}"),
        }
    }

    #[test]
    fn print_refuses_an_unknown_grid_or_sheet() {
        let bad_grid = parse(argv(&["print", "in.pdf", "--nup", "2-2", "-o", "job.pdf"]));
        assert_eq!(bad_grid.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
        let bad_sheet = parse(argv(&["print", "in.pdf", "--sheet", "a5", "-o", "job.pdf"]));
        assert_eq!(bad_sheet.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn sign_keeps_the_caption_fields_and_the_default_anchor() {
        match parse(argv(&[
            "sign", "--quick", "in.pdf", "--image", "sig.png", "--name", "A. Rahman",
            "--date", "14 December 2026", "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Sign(args))) => {
                assert_eq!(args.name, "A. Rahman");
                assert_eq!(args.date, "14 December 2026");
                assert_eq!(args.anchor, DEFAULT_SIGN_ANCHOR);
                assert_eq!(args.width_mm, DEFAULT_SIGN_WIDTH_MM);
            }
            other => panic!("expected sign, got {other:?}"),
        }
    }

    #[test]
    fn sign_refuses_a_missing_mode_or_a_missing_clock_value() {
        let no_mode = parse(argv(&[
            "sign", "in.pdf", "--image", "sig.png", "--name", "A", "--date", "today", "-o", "out.pdf",
        ]));
        assert_eq!(no_mode.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let no_date = parse(argv(&[
            "sign", "--quick", "in.pdf", "--image", "sig.png", "--name", "A", "-o", "out.pdf",
        ]));
        assert_eq!(no_date.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn sign_cert_takes_a_pkcs12_and_defaults_the_field() {
        match parse(argv(&[
            "sign", "in.pdf", "--cert", "signer.p12", "--reason", "Approved", "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Sign(args))) => {
                assert_eq!(args.mode, SignMode::Certificate);
                assert_eq!(args.cert, Some(PathBuf::from("signer.p12")));
                assert_eq!(args.reason.as_deref(), Some("Approved"));
                assert_eq!(args.password, "");
                assert_eq!(args.page, DEFAULT_SIGN_FIELD_PAGE);
                assert_eq!(args.rect, DEFAULT_SIGN_FIELD_RECT);
                assert_eq!(args.field_name, DEFAULT_SIGN_FIELD_NAME);
            }
            other => panic!("expected sign --cert, got {other:?}"),
        }
    }

    #[test]
    fn sign_cert_refuses_quick_only_flags_an_empty_field_name_and_no_output() {
        let image = parse(argv(&[
            "sign", "in.pdf", "--cert", "signer.p12", "--image", "sig.png", "-o", "out.pdf",
        ]));
        assert_eq!(image.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let empty = parse(argv(&[
            "sign", "in.pdf", "--cert", "signer.p12", "--field-name", "", "-o", "out.pdf",
        ]));
        assert_eq!(empty.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let no_output = parse(argv(&["sign", "in.pdf", "--cert", "signer.p12"]));
        assert_eq!(no_output.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn sign_verify_takes_one_file_and_no_output() {
        match parse(argv(&["sign", "--verify", "signed.pdf", "--json"])) {
            Ok(Parsed::Run(Command::Sign(args))) => {
                assert_eq!(args.mode, SignMode::Verify);
                assert!(args.json);
            }
            other => panic!("expected sign --verify, got {other:?}"),
        }

        let with_output = parse(argv(&["sign", "--verify", "signed.pdf", "-o", "out.pdf"]));
        assert_eq!(with_output.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let two_modes = parse(argv(&[
            "sign", "--quick", "--cert", "signer.p12", "in.pdf", "-o", "out.pdf",
        ]));
        assert_eq!(two_modes.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn background_refuses_a_bad_colour_or_two_fills() {
        let bad = parse(argv(&[
            "background", "in.pdf", "--colour", "FFF", "-o", "out.pdf",
        ]));
        assert_eq!(bad.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let both = parse(argv(&[
            "background", "in.pdf", "--colour", "FFFFFF", "--image", "bg.jpg", "-o", "out.pdf",
        ]));
        assert_eq!(both.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn convert_defaults_to_pptx_at_one_hundred_and_fifty_dpi() {
        match parse(argv(&["convert", "in.pdf", "-o", "out.pptx"])) {
            Ok(Parsed::Run(Command::Convert(args))) => {
                assert_eq!(args.format, DEFAULT_CONVERT_FORMAT.as_str());
                assert_eq!(args.dpi, DEFAULT_CONVERT_DPI);
                assert!(args.pages.is_none());
            }
            other => panic!("expected convert, got {other:?}"),
        }
    }

    #[test]
    fn convert_accepts_a_dpi_and_a_page_selection() {
        match parse(argv(&[
            "convert", "in.pdf", "--dpi", "200", "--pages", "1-3", "-o", "out.pptx",
        ])) {
            Ok(Parsed::Run(Command::Convert(args))) => {
                assert_eq!(args.dpi, 200);
                assert_eq!(args.pages.as_deref(), Some("1-3"));
            }
            other => panic!("expected convert, got {other:?}"),
        }
    }

    #[test]
    fn convert_formats_come_from_the_one_core_selector() {
        for candidate in CONVERT_FORMATS {
            assert!(libellus_core::ExportFormat::ALL.contains(&candidate));
            assert_eq!(
                libellus_core::ExportFormat::parse(candidate.as_str()),
                Some(candidate),
                "a core variant must parse back to itself"
            );
        }
        assert_eq!(DEFAULT_CONVERT_FORMAT.as_str(), "pptx");
    }

    #[test]
    fn convert_accepts_docx_and_refuses_an_unknown_format() {
        match parse(argv(&[
            "convert", "in.pdf", "--format", "DOCX", "-o", "out.docx",
        ])) {
            Ok(Parsed::Run(Command::Convert(args))) => assert_eq!(args.format, "docx"),
            other => panic!("expected convert, got {other:?}"),
        }

        match parse(argv(&[
            "convert", "in.pdf", "--format", "xlsx", "-o", "out.xlsx",
        ])) {
            Ok(Parsed::Run(Command::Convert(args))) => assert_eq!(args.format, "xlsx"),
            other => panic!("expected convert, got {other:?}"),
        }

        let format = parse(argv(&[
            "convert", "in.pdf", "--format", "rtf", "-o", "out.rtf",
        ]));
        assert_eq!(format.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn convert_refuses_dpi_for_office_exports_and_an_out_of_range_dpi_for_pptx() {
        let docx_dpi = parse(argv(&[
            "convert", "in.pdf", "--format", "docx", "--dpi", "150", "-o", "out.docx",
        ]));
        assert_eq!(
            docx_dpi.err().map(|failure| failure.exit_code()),
            Some(EXIT_USAGE)
        );

        let xlsx_dpi = parse(argv(&[
            "convert", "in.pdf", "--format", "xlsx", "--dpi", "150", "-o", "out.xlsx",
        ]));
        assert_eq!(
            xlsx_dpi.err().map(|failure| failure.exit_code()),
            Some(EXIT_USAGE)
        );

        let dpi = parse(argv(&[
            "convert", "in.pdf", "--dpi", "1200", "-o", "out.pptx",
        ]));
        assert_eq!(dpi.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn convert_tiff_is_an_export_format_and_takes_a_dpi() {
        assert!(CONVERT_FORMATS.contains(&libellus_core::ExportFormat::Tiff));
        match parse(argv(&[
            "convert", "in.pdf", "--format", "tiff", "--dpi", "150", "-o", "out.tiff",
        ])) {
            Ok(Parsed::Run(Command::Convert(args))) => {
                assert_eq!(args.format, "tiff");
                assert_eq!(args.dpi, 150);
                assert!(args.image.is_none());
            }
            other => panic!("expected convert --format tiff, got {other:?}"),
        }
    }

    #[test]
    fn convert_image_takes_a_png_and_refuses_pdf_only_flags() {
        match parse(argv(&[
            "convert", "--image", "scan.png", "--dpi", "200", "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Convert(args))) => {
                assert_eq!(args.image, Some(PathBuf::from("scan.png")));
                assert!(args.input.as_os_str().is_empty());
                assert_eq!(args.dpi, 200);
                assert_eq!(args.output, PathBuf::from("out.pdf"));
            }
            other => panic!("expected convert --image, got {other:?}"),
        }

        for bad in [
            vec!["convert", "in.pdf", "--image", "scan.png", "-o", "out.pdf"],
            vec!["convert", "--image", "scan.png", "--format", "pptx", "-o", "out.pdf"],
            vec!["convert", "--image", "scan.png", "--pages", "1", "-o", "out.pdf"],
            vec!["convert", "--image", "scan.png"],
            vec!["convert", "--image", "scan.png", "--dpi", "1200", "-o", "out.pdf"],
        ] {
            let failure = parse(argv(&bad)).err();
            assert_eq!(
                failure.map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "`{bad:?}` must be refused"
            );
        }
    }

    #[test]
    fn image_takes_page_name_and_at_least_one_operation() {
        match parse(argv(&[
            "image",
            "in.pdf",
            "--page",
            "2",
            "--name",
            "/Im1",
            "--crop",
            "10,20,300,200",
            "--rotate",
            "90",
            "--resize",
            "120,80",
            "--opacity",
            "50",
            "--replace",
            "new.png",
            "-o",
            "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Image(args))) => {
                assert_eq!(args.input, PathBuf::from("in.pdf"));
                assert_eq!(args.output, PathBuf::from("out.pdf"));
                assert_eq!(args.page, 2);
                assert_eq!(args.name.as_deref(), Some("Im1"));
                assert_eq!(args.object, None);
                assert_eq!(args.crop, Some([10.0, 20.0, 300.0, 200.0]));
                assert_eq!(args.rotate, Some(90));
                assert_eq!(args.resize, Some([120.0, 80.0]));
                assert_eq!(args.opacity, Some(50.0));
                assert_eq!(args.replace, Some(PathBuf::from("new.png")));
            }
            other => panic!("expected image, got {other:?}"),
        }

        let none = parse(argv(&[
            "image", "in.pdf", "--page", "2", "--name", "Im1", "-o", "out.pdf",
        ]));
        assert_eq!(none.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let name = parse(argv(&[
            "image", "in.pdf", "--page", "2", "--name", "/", "--rotate", "90", "-o", "out.pdf",
        ]));
        assert_eq!(name.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let size = parse(argv(&[
            "image", "in.pdf", "--page", "2", "--name", "Im1", "--resize", "0,80", "-o", "out.pdf",
        ]));
        assert_eq!(size.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        match parse(argv(&[
            "image", "in.pdf", "--page", "2", "--object", "7", "--rotate", "90", "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Image(args))) => {
                assert_eq!(args.name, None);
                assert_eq!(args.object, Some(7));
            }
            other => panic!("expected image, got {other:?}"),
        }

        let both = parse(argv(&[
            "image", "in.pdf", "--page", "2", "--name", "Im1", "--object", "7",
            "--rotate", "90", "-o", "out.pdf",
        ]));
        assert_eq!(both.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn handoff_exports_a_region_and_places_a_file_back() {
        match parse(argv(&[
            "handoff", "in.pdf", "--page", "2", "--rect", "10,20,60,70", "-o", "region.png",
        ])) {
            Ok(Parsed::Run(Command::Handoff(args))) => {
                assert_eq!(args.input, PathBuf::from("in.pdf"));
                assert_eq!(args.output, PathBuf::from("region.png"));
                assert_eq!(
                    args.mode,
                    HandoffMode::Export {
                        page: 2,
                        rect: [10.0, 20.0, 60.0, 70.0],
                        dpi: DEFAULT_HANDOFF_DPI,
                    }
                );
            }
            other => panic!("expected handoff, got {other:?}"),
        }

        match parse(argv(&[
            "handoff", "in.pdf", "--place", "region.json", "--file", "edited.png",
            "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Handoff(args))) => {
                assert_eq!(
                    args.mode,
                    HandoffMode::Place {
                        sidecar: PathBuf::from("region.json"),
                        file: PathBuf::from("edited.png"),
                    }
                );
            }
            other => panic!("expected handoff --place, got {other:?}"),
        }

        let mixed = parse(argv(&[
            "handoff", "in.pdf", "--place", "region.json", "--file", "edited.png",
            "--page", "2", "-o", "out.pdf",
        ]));
        assert_eq!(mixed.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let no_file = parse(argv(&[
            "handoff", "in.pdf", "--place", "region.json", "-o", "out.pdf",
        ]));
        assert_eq!(no_file.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let dpi = parse(argv(&[
            "handoff", "in.pdf", "--page", "2", "--rect", "10,20,60,70", "--dpi", "1200",
            "-o", "region.png",
        ]));
        assert_eq!(dpi.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn form_parses_add_fill_calc_and_detect() {
        match parse(argv(&[
            "form", "in.pdf", "--add", "dropdown", "--page", "2", "--rect", "10,20,80,40",
            "--name", "currency", "--option", "IDR", "--option", "USD", "--value", "IDR",
            "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Form(args))) => {
                let add = args.add.expect("an add");
                assert_eq!(add.kind, FieldKind::Dropdown);
                assert_eq!(add.page, 2);
                assert_eq!(add.options, vec!["IDR".to_string(), "USD".to_string()]);
                assert_eq!(add.value.as_deref(), Some("IDR"));
                assert_eq!(args.output, Some(PathBuf::from("out.pdf")));
            }
            other => panic!("expected form, got {other:?}"),
        }

        match parse(argv(&[
            "form", "in.pdf", "--fill", "total=1200", "--calc", "total=A+B", "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Form(args))) => {
                assert_eq!(args.fills, vec![("total".to_string(), "1200".to_string())]);
                assert_eq!(args.calcs, vec!["total=A+B".to_string()]);
            }
            other => panic!("expected form, got {other:?}"),
        }

        match parse(argv(&["form", "in.pdf", "--detect", "--json"])) {
            Ok(Parsed::Run(Command::Form(args))) => {
                assert!(args.detect);
                assert!(args.output.is_none());
            }
            other => panic!("expected form --detect, got {other:?}"),
        }

        let detect_out = parse(argv(&[
            "form", "in.pdf", "--detect", "-o", "out.pdf",
        ]));
        assert_eq!(detect_out.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let detect_select = parse(argv(&[
            "form", "in.pdf", "--detect", "--select", "1,3",
        ]));
        assert_eq!(detect_select.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let mixed = parse(argv(&[
            "form", "in.pdf", "--detect", "--fill", "a=1", "-o", "out.pdf",
        ]));
        assert_eq!(mixed.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let bad_fill = parse(argv(&[
            "form", "in.pdf", "--fill", "total", "-o", "out.pdf",
        ]));
        assert_eq!(bad_fill.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        let no_action = parse(argv(&["form", "in.pdf", "-o", "out.pdf"]));
        assert_eq!(no_action.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn form_parses_a_radio_button_and_a_push_button_with_its_url() {
        match parse(argv(&[
            "form", "in.pdf", "--add", "radio", "--page", "1", "--rect", "10,20,24,34",
            "--name", "plan", "--value", "Monthly", "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Form(args))) => {
                let add = args.add.expect("an add");
                assert_eq!(add.kind, FieldKind::Radio);
                assert_eq!(add.name, "plan");
                assert_eq!(add.value.as_deref(), Some("Monthly"));
                assert_eq!(add.submit_url, None);
            }
            other => panic!("expected form, got {other:?}"),
        }

        match parse(argv(&[
            "form", "in.pdf", "--add", "pushbutton", "--page", "1", "--rect", "10,20,90,40",
            "--name", "send", "--value", "Send", "--url", "https://example.test/submit",
            "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Form(args))) => {
                let add = args.add.expect("an add");
                assert_eq!(add.kind, FieldKind::PushButton);
                assert_eq!(add.value.as_deref(), Some("Send"));
                assert_eq!(add.submit_url.as_deref(), Some("https://example.test/submit"));
            }
            other => panic!("expected form, got {other:?}"),
        }

        let bad_kind = parse(argv(&[
            "form", "in.pdf", "--add", "signature", "--page", "1", "--rect", "10,20,90,40",
            "--name", "x", "-o", "out.pdf",
        ]));
        assert_eq!(bad_kind.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn preflight_takes_one_file_and_an_optional_profile() {
        match parse(argv(&["preflight", "in.pdf", "--profile", "offset", "--json"])) {
            Ok(Parsed::Run(Command::Preflight(args))) => {
                assert_eq!(args.input, PathBuf::from("in.pdf"));
                assert_eq!(args.profile, "offset");
                assert!(args.json);
            }
            other => panic!("expected preflight, got {other:?}"),
        }

        match parse(argv(&["preflight", "in.pdf"])) {
            Ok(Parsed::Run(Command::Preflight(args))) => {
                assert_eq!(args.profile, DEFAULT_PREFLIGHT_PROFILE);
            }
            other => panic!("expected preflight, got {other:?}"),
        }

        let no_input = parse(argv(&["preflight", "--json"]));
        assert_eq!(no_input.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));

        match parse(argv(&["preflight", "in.pdf", "--min-dpi", "150"])) {
            Ok(Parsed::Run(Command::Preflight(args))) => assert_eq!(args.min_dpi, Some(150)),
            other => panic!("expected preflight with --min-dpi, got {other:?}"),
        }
        assert!(parse(argv(&["preflight", "in.pdf", "--min-dpi", "0"])).is_err());
        assert!(parse(argv(&["preflight", "in.pdf", "--min-dpi", "abc"])).is_err());
    }

    #[test]
    fn import_takes_a_format_a_converter_and_an_output() {
        match parse(argv(&[
            "import",
            "--from",
            "docx",
            "report.docx",
            "--converter",
            "/opt/office/convert",
            "-o",
            "out.pdf",
            "--json",
        ])) {
            Ok(Parsed::Run(Command::Import(args))) => {
                assert_eq!(args.input, PathBuf::from("report.docx"));
                assert_eq!(args.output, PathBuf::from("out.pdf"));
                assert_eq!(args.format, OfficeFormat::Docx);
                assert_eq!(args.converter, Some(PathBuf::from("/opt/office/convert")));
                assert!(args.json);
            }
            other => panic!("expected import, got {other:?}"),
        }

        match parse(argv(&["import", "deck.pptx", "-o", "out.pdf"])) {
            Ok(Parsed::Run(Command::Import(args))) => {
                assert_eq!(args.format, OfficeFormat::Pptx);
                assert_eq!(args.converter, None);
            }
            other => panic!("expected import, got {other:?}"),
        }
    }

    #[test]
    fn import_refuses_an_unknown_format_a_guessed_name_and_no_output() {
        let unknown = parse(argv(&["import", "--from", "odt", "a.odt", "-o", "out.pdf"]));
        assert_eq!(unknown.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
        let no_extension = parse(argv(&["import", "report", "-o", "out.pdf"]));
        assert_eq!(no_extension.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
        let no_output = parse(argv(&["import", "report.docx"]));
        assert_eq!(no_output.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn scan_lists_devices_or_scans_one_page_from_a_named_scanner() {
        match parse(argv(&["scan", "--device", "--json"])) {
            Ok(Parsed::Run(Command::Scan(args))) => {
                assert!(args.list);
                assert_eq!(args.scanner, None);
                assert_eq!(args.output, None);
                assert!(args.json);
            }
            other => panic!("expected scan --device, got {other:?}"),
        }

        match parse(argv(&["scan", "--scanner", "epson-1", "--dpi", "200", "-o", "out.pdf"])) {
            Ok(Parsed::Run(Command::Scan(args))) => {
                assert!(!args.list);
                assert_eq!(args.scanner.as_deref(), Some("epson-1"));
                assert_eq!(args.dpi, 200);
                assert_eq!(args.output, Some(PathBuf::from("out.pdf")));
            }
            other => panic!("expected scan, got {other:?}"),
        }

        match parse(argv(&["scan", "--scanner", "epson-1", "-o", "out.pdf"])) {
            Ok(Parsed::Run(Command::Scan(args))) => assert_eq!(args.dpi, DEFAULT_SCAN_DPI),
            other => panic!("expected scan, got {other:?}"),
        }
    }

    #[test]
    fn scan_refuses_a_device_with_a_value_and_a_scan_without_an_output() {
        let with_value = parse(argv(&["scan", "--device", "epson-1"]));
        assert_eq!(with_value.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
        let list_with_output = parse(argv(&["scan", "--device", "-o", "out.pdf"]));
        assert_eq!(list_with_output.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
        let no_output = parse(argv(&["scan", "--scanner", "epson-1"]));
        assert_eq!(no_output.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
        let no_mode = parse(argv(&["scan", "--json"]));
        assert_eq!(no_mode.err().map(|failure| failure.exit_code()), Some(EXIT_USAGE));
    }

    #[test]
    fn ocr_detect_reads_one_page_and_names_an_optional_pack_root() {
        match parse(argv(&["ocr", "--detect", "scan.pdf", "--page", "3", "--pack", "packs", "--json"]))
        {
            Ok(Parsed::Run(Command::Ocr(args))) => {
                assert_eq!(args.mode, OcrMode::Detect);
                assert_eq!(args.input, PathBuf::from("scan.pdf"));
                assert_eq!(args.page, 3);
                assert_eq!(args.pack, Some(PathBuf::from("packs")));
                assert!(args.json);
                assert!(args.output.is_none());
            }
            other => panic!("expected ocr --detect, got {other:?}"),
        }
    }

    #[test]
    fn ocr_rebuild_font_takes_a_substitute_face_and_an_output() {
        let parsed = parse(argv(&[
            "ocr",
            "--rebuild-font",
            "scan.pdf",
            "--page",
            "3",
            "--font-file",
            "face.ttf",
            "--font",
            "Noto Sans",
            "--show-layer",
            "-o",
            "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Ocr(args)) => {
                assert_eq!(args.mode, OcrMode::RebuildFont);
                assert_eq!(args.page, 3);
                assert_eq!(args.font_file, Some(PathBuf::from("face.ttf")));
                assert_eq!(args.font.as_deref(), Some("Noto Sans"));
                assert!(args.show_layer);
                assert_eq!(args.output, Some(PathBuf::from("out.pdf")));
            }
            other => panic!("expected ocr --rebuild-font, got {other:?}"),
        }
    }

    #[test]
    fn ocr_refuses_a_missing_or_doubled_mode_and_flags_from_the_other_mode() {
        for bad in [
            vec!["ocr", "scan.pdf", "--page", "3"],
            vec!["ocr", "--detect", "--rebuild-font", "scan.pdf", "--page", "3"],
            vec!["ocr", "--detect", "scan.pdf"],
            vec!["ocr", "--detect", "scan.pdf", "--page", "3", "-o", "out.pdf"],
            vec!["ocr", "--detect", "scan.pdf", "--page", "3", "--show-layer"],
            vec!["ocr", "--rebuild-font", "scan.pdf", "--page", "3", "-o", "out.pdf"],
            vec![
                "ocr", "--rebuild-font", "scan.pdf", "--page", "3", "--font-file", "face.ttf",
                "-o", "out.pdf",
            ],
            vec![
                "ocr", "--rebuild-font", "scan.pdf", "--page", "3", "--font-file", "face.ttf",
                "--font", "Noto Sans",
            ],
            vec![
                "ocr", "--rebuild-font", "scan.pdf", "--page", "3", "--font-file", "face.ttf",
                "--font", "Noto Sans", "--pack", "packs", "-o", "out.pdf",
            ],
        ] {
            assert_eq!(
                parse(argv(&bad)).err().map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "expected a usage failure for {bad:?}"
            );
        }
    }

    #[test]
    fn ocr_recognize_takes_a_language_a_pack_root_and_a_substitute_face() {
        let parsed = parse(argv(&[
            "ocr",
            "--recognize",
            "scan.pdf",
            "--page",
            "3",
            "--lang",
            "EN",
            "--pack",
            "packs",
            "--dpi",
            "300",
            "--font-file",
            "face.ttf",
            "--font",
            "Noto Sans",
            "-o",
            "out.pdf",
        ]))
        .expect("parse");
        match parsed {
            Parsed::Run(Command::Ocr(args)) => {
                assert_eq!(args.mode, OcrMode::Recognize);
                assert_eq!(args.input, PathBuf::from("scan.pdf"));
                assert_eq!(args.page, 3);
                assert_eq!(args.language.as_deref(), Some("en"));
                assert_eq!(args.pack, Some(PathBuf::from("packs")));
                assert_eq!(args.dpi, libellus_core::limits::DEFAULT_OCR_DPI);
                assert_eq!(args.font_file, Some(PathBuf::from("face.ttf")));
                assert_eq!(args.font.as_deref(), Some("Noto Sans"));
                assert_eq!(args.output, Some(PathBuf::from("out.pdf")));
            }
            other => panic!("expected ocr --recognize, got {other:?}"),
        }
    }

    #[test]
    fn ocr_recognize_refuses_a_missing_language_and_a_foreign_detect_flag() {
        let no_language = parse(argv(&[
            "ocr", "--recognize", "scan.pdf", "--page", "3",
            "--font-file", "face.ttf", "--font", "Noto Sans", "-o", "out.pdf",
        ]));
        assert_eq!(
            no_language.err().map(|failure| failure.exit_code()),
            Some(EXIT_USAGE)
        );

        let bad_dpi = parse(argv(&[
            "ocr", "--recognize", "scan.pdf", "--page", "3", "--lang", "en",
            "--dpi", "61", "--font-file", "face.ttf", "--font", "Noto Sans",
            "-o", "out.pdf",
        ]));
        assert_eq!(
            bad_dpi.err().map(|failure| failure.exit_code()),
            Some(EXIT_USAGE)
        );

        let two_modes = parse(argv(&[
            "ocr", "--detect", "--recognize", "scan.pdf", "--page", "3",
            "--lang", "en", "--font-file", "face.ttf", "--font", "Noto Sans",
            "-o", "out.pdf",
        ]));
        assert_eq!(
            two_modes.err().map(|failure| failure.exit_code()),
            Some(EXIT_USAGE)
        );
    }

    #[test]
    fn ai_summarize_takes_pages_and_a_sentence_limit() {
        match parse(argv(&[
            "ai",
            "summarize",
            "report.pdf",
            "--pages",
            "1-3",
            "--max-sentences",
            "7",
            "--pack",
            "packs",
            "--json",
        ])) {
            Ok(Parsed::Run(Command::Ai(args))) => {
                assert_eq!(args.mode, AiMode::Summarize);
                assert_eq!(args.input, PathBuf::from("report.pdf"));
                assert_eq!(args.pages.as_deref(), Some("1-3"));
                assert_eq!(args.max_sentences, 7);
                assert_eq!(args.pack, Some(PathBuf::from("packs")));
                assert!(args.json);
                assert!(args.question.is_none());
                assert!(args.to.is_none());
            }
            other => panic!("expected ai summarize, got {other:?}"),
        }
    }

    #[test]
    fn ai_ask_needs_a_question_and_ai_translate_needs_a_target() {
        match parse(argv(&["ai", "ask", "report.pdf", "--question", "Who signs?"])) {
            Ok(Parsed::Run(Command::Ai(args))) => {
                assert_eq!(args.mode, AiMode::Ask);
                assert_eq!(args.question.as_deref(), Some("Who signs?"));
                assert_eq!(args.max_sentences, libellus_core::ai::summarize::DEFAULT_MAX_SENTENCES);
            }
            other => panic!("expected ai ask, got {other:?}"),
        }
        match parse(argv(&["ai", "translate", "report.pdf", "--to", "id"])) {
            Ok(Parsed::Run(Command::Ai(args))) => {
                assert_eq!(args.mode, AiMode::Translate);
                assert_eq!(args.to.as_deref(), Some("id"));
            }
            other => panic!("expected ai translate, got {other:?}"),
        }
    }

    #[test]
    fn ai_refuses_a_missing_or_unknown_mode_and_flags_from_another_mode() {
        for bad in [
            vec!["ai"],
            vec!["ai", "summarise", "report.pdf"],
            vec!["ai", "summarize"],
            vec!["ai", "summarize", "report.pdf", "extra.pdf"],
            vec!["ai", "summarize", "report.pdf", "--question", "why?"],
            vec!["ai", "summarize", "report.pdf", "--to", "id"],
            vec!["ai", "ask", "report.pdf"],
            vec!["ai", "ask", "report.pdf", "--question", "why?", "--to", "id"],
            vec!["ai", "ask", "report.pdf", "--question", "why?", "--max-sentences", "3"],
            vec!["ai", "translate", "report.pdf"],
            vec!["ai", "translate", "report.pdf", "--to", "id", "--question", "why?"],
            vec!["ai", "translate", "report.pdf", "--to", "id", "--max-sentences", "3"],
            vec!["ai", "summarize", "report.pdf", "--max-sentences", "0"],
        ] {
            assert_eq!(
                parse(argv(&bad)).err().map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "expected a usage failure for {bad:?}"
            );
        }
    }

    #[test]
    fn sanitise_takes_an_input_and_an_output() {
        match parse(argv(&["sanitise", "in.pdf", "-o", "out.pdf", "--force"])) {
            Ok(Parsed::Run(Command::Sanitise(args))) => {
                assert_eq!(args.input, PathBuf::from("in.pdf"));
                assert_eq!(args.output, PathBuf::from("out.pdf"));
                assert!(args.force);
                assert!(!args.json);
            }
            other => panic!("expected sanitise, got {other:?}"),
        }
        assert!(parse(argv(&["sanitise", "in.pdf"])).is_err());
    }

    #[test]
    fn bookmarks_add_needs_a_page_and_remove_takes_neither_page_nor_parent() {
        match parse(argv(&[
            "bookmarks", "in.pdf", "--add", "Ch 1", "--page", "3", "--under", "Part 1", "-o",
            "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Bookmarks(args))) => {
                assert_eq!(args.add.as_deref(), Some("Ch 1"));
                assert_eq!(args.page, Some(3));
                assert_eq!(args.under.as_deref(), Some("Part 1"));
            }
            other => panic!("expected bookmarks --add, got {other:?}"),
        }
        match parse(argv(&["bookmarks", "in.pdf", "--remove", "Ch 1", "-o", "out.pdf"])) {
            Ok(Parsed::Run(Command::Bookmarks(args))) => {
                assert_eq!(args.remove.as_deref(), Some("Ch 1"));
                assert!(args.page.is_none());
            }
            other => panic!("expected bookmarks --remove, got {other:?}"),
        }
        for bad in [
            vec!["bookmarks", "in.pdf", "--add", "Ch 1", "-o", "out.pdf"],
            vec!["bookmarks", "in.pdf", "--add", "Ch 1", "--page", "3"],
            vec![
                "bookmarks", "in.pdf", "--add", "Ch 1", "--page", "3", "--remove", "Ch 2", "-o",
                "out.pdf",
            ],
            vec![
                "bookmarks", "in.pdf", "--remove", "Ch 1", "--page", "2", "-o", "out.pdf",
            ],
        ] {
            assert_eq!(
                parse(argv(&bad)).err().map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "expected a usage failure for {bad:?}"
            );
        }
    }

    #[test]
    fn links_need_a_target_page_or_a_uri() {
        match parse(argv(&[
            "links", "in.pdf", "--add", "--page", "1", "--rect", "20,30,400,50",
            "--target-page", "5", "-o", "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Links(args))) => {
                assert_eq!(args.page, 1);
                assert_eq!(args.rect, [20.0, 30.0, 400.0, 50.0]);
                assert_eq!(args.target_page, Some(5));
                assert!(args.uri.is_none());
            }
            other => panic!("expected links, got {other:?}"),
        }
        for bad in [
            vec!["links", "in.pdf", "--page", "1", "--rect", "20,30,400,50", "--target-page", "5", "-o", "out.pdf"],
            vec!["links", "in.pdf", "--add", "--page", "1", "--rect", "20,30,400,50", "-o", "out.pdf"],
            vec![
                "links", "in.pdf", "--add", "--page", "1", "--rect", "20,30,400,50",
                "--target-page", "5", "--uri", "https://example.org/", "-o", "out.pdf",
            ],
        ] {
            assert_eq!(
                parse(argv(&bad)).err().map(|failure| failure.exit_code()),
                Some(EXIT_USAGE),
                "expected a usage failure for {bad:?}"
            );
        }
    }

    #[test]
    fn text_needs_a_known_format_and_canonicalises_it() {
        match parse(argv(&["text", "in.pdf", "--format", "rtf", "-o", "out.rtf"])) {
            Ok(Parsed::Run(Command::Text(args))) => {
                assert_eq!(args.format, "rtf");
                assert_eq!(args.output, PathBuf::from("out.rtf"));
            }
            other => panic!("expected text, got {other:?}"),
        }
        assert!(parse(argv(&["text", "in.pdf", "--format", "pdf", "-o", "out.pdf"])).is_err());
        assert!(parse(argv(&["text", "in.pdf", "-o", "out.txt"])).is_err());
    }

    #[test]
    fn inspect_accepts_one_detail_mode_including_outline() {
        match parse(argv(&["inspect", "in.pdf", "--outline", "--json"])) {
            Ok(Parsed::Run(Command::Inspect(args))) => {
                assert!(args.outline);
                assert!(args.json);
                assert!(!args.media && !args.images && !args.fields);
            }
            other => panic!("expected inspect --outline, got {other:?}"),
        }
        assert!(parse(argv(&["inspect", "in.pdf", "--outline", "--media"])).is_err());
    }

    #[test]
    fn inspect_accepts_attachments_and_refuses_it_with_outline() {
        match parse(argv(&["inspect", "in.pdf", "--attachments", "--json"])) {
            Ok(Parsed::Run(Command::Inspect(args))) => {
                assert!(args.attachments);
                assert!(!args.outline && !args.media && !args.images && !args.fields);
            }
            other => panic!("expected inspect --attachments, got {other:?}"),
        }
        assert!(parse(argv(&["inspect", "in.pdf", "--attachments", "--outline"])).is_err());
    }

    #[test]
    fn new_needs_pages_an_output_and_a_standard_size() {
        match parse(argv(&["new", "--pages", "3", "--size", "letter", "-o", "blank.pdf"])) {
            Ok(Parsed::Run(Command::New(args))) => {
                assert_eq!(args.pages, 3);
                assert_eq!(args.size, "letter");
                assert_eq!(args.output, PathBuf::from("blank.pdf"));
            }
            other => panic!("expected new, got {other:?}"),
        }
        assert!(parse(argv(&["new", "-o", "blank.pdf"])).is_err());
        assert!(parse(argv(&["new", "--pages", "0", "-o", "blank.pdf"])).is_err());
        assert!(parse(argv(&["new", "--pages", "3", "--size", "tabloid", "-o", "blank.pdf"])).is_err());
    }

    #[test]
    fn attach_modes_take_the_options_they_need() {
        match parse(argv(&["attach", "add", "in.pdf", "--file", "a.txt", "-o", "out.pdf"])) {
            Ok(Parsed::Run(Command::Attach(args))) => {
                assert_eq!(args.mode, AttachMode::Add);
                assert_eq!(args.file, Some(PathBuf::from("a.txt")));
                assert_eq!(args.output, Some(PathBuf::from("out.pdf")));
            }
            other => panic!("expected attach add, got {other:?}"),
        }
        match parse(argv(&["attach", "extract", "in.pdf", "--name", "a.txt", "-o", "a.txt"])) {
            Ok(Parsed::Run(Command::Attach(args))) => {
                assert_eq!(args.mode, AttachMode::Extract);
                assert_eq!(args.name.as_deref(), Some("a.txt"));
            }
            other => panic!("expected attach extract, got {other:?}"),
        }
        match parse(argv(&["attach", "list", "in.pdf", "--json"])) {
            Ok(Parsed::Run(Command::Attach(args))) => {
                assert_eq!(args.mode, AttachMode::List);
                assert!(args.json);
            }
            other => panic!("expected attach list, got {other:?}"),
        }
        assert!(parse(argv(&["attach", "add", "in.pdf", "-o", "out.pdf"])).is_err());
        assert!(parse(argv(&["attach", "add", "in.pdf", "--file", "a.txt", "--name", "b.txt", "-o", "out.pdf"])).is_err());
        assert!(parse(argv(&["attach", "extract", "in.pdf", "-o", "a.txt"])).is_err());
        assert!(parse(argv(&["attach", "list", "in.pdf", "-o", "out.txt"])).is_err());
        assert!(parse(argv(&["attach", "in.pdf"])).is_err());
    }

    #[test]
    fn split_takes_one_boundary_mode() {
        match parse(argv(&["split", "in.pdf", "--by-size", "5M", "-d", "out"])) {
            Ok(Parsed::Run(Command::Split(args))) => match args.mode {
                SplitMode::BySize(bytes) => assert_eq!(bytes, 5 * 1024 * 1024),
                other => panic!("expected by-size, got {other:?}"),
            },
            other => panic!("expected split --by-size, got {other:?}"),
        }
        match parse(argv(&["split", "in.pdf", "--by-bookmark", "--level", "2", "-d", "out"])) {
            Ok(Parsed::Run(Command::Split(args))) => match args.mode {
                SplitMode::ByBookmark(level) => assert_eq!(level, 2),
                other => panic!("expected by-bookmark, got {other:?}"),
            },
            other => panic!("expected split --by-bookmark, got {other:?}"),
        }
        assert!(parse(argv(&["split", "in.pdf", "--by-size", "5M", "--by-bookmark", "-d", "out"])).is_err());
        assert!(parse(argv(&["split", "in.pdf", "--ranges", "1-2", "--level", "2", "-d", "out"])).is_err());
        assert!(parse(argv(&["split", "in.pdf", "--by-size", "5X", "-d", "out"])).is_err());
        assert!(parse(argv(&["split", "in.pdf", "-d", "out"])).is_err());
    }

    #[test]
    fn compress_needs_a_preset_an_output_and_a_quality_in_range() {
        match parse(argv(&[
            "compress",
            "in.pdf",
            "--preset",
            "web",
            "--image-quality",
            "60",
            "-o",
            "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Compress(args))) => {
                assert_eq!(args.preset, "web");
                assert_eq!(args.image_quality, Some(60));
                assert_eq!(args.output, PathBuf::from("out.pdf"));
            }
            other => panic!("expected compress, got {other:?}"),
        }
        assert!(parse(argv(&["compress", "in.pdf", "-o", "out.pdf"])).is_err());
        assert!(parse(argv(&["compress", "in.pdf", "--preset", "zip", "-o", "out.pdf"])).is_err());
        assert!(parse(argv(&[
            "compress", "in.pdf", "--preset", "web", "--image-quality", "101", "-o", "out.pdf"
        ]))
        .is_err());
    }

    #[test]
    fn encrypt_needs_aes256_a_user_password_and_an_output() {
        match parse(argv(&[
            "encrypt",
            "in.pdf",
            "--aes256",
            "--user-password",
            "secret",
            "--owner-password",
            "owner",
            "--no-print",
            "--no-copy",
            "--no-edit",
            "-o",
            "out.pdf",
        ])) {
            Ok(Parsed::Run(Command::Encrypt(args))) => {
                assert_eq!(args.user_password, "secret");
                assert_eq!(args.owner_password.as_deref(), Some("owner"));
                assert!(args.no_print && args.no_copy && args.no_edit);
                assert_eq!(args.output, PathBuf::from("out.pdf"));
            }
            other => panic!("expected encrypt, got {other:?}"),
        }
        // An empty user password is a valid request: the file opens without a
        // password and only the permissions restrict it.
        assert!(parse(argv(&[
            "encrypt",
            "in.pdf",
            "--aes256",
            "--user-password",
            "",
            "-o",
            "out.pdf"
        ]))
        .is_ok());
        assert!(parse(argv(&["encrypt", "in.pdf", "--user-password", "x", "-o", "out.pdf"])).is_err());
        assert!(parse(argv(&["encrypt", "in.pdf", "--aes256", "-o", "out.pdf"])).is_err());
        assert!(parse(argv(&["encrypt", "in.pdf", "--aes256", "--user-password", "x"])).is_err());
    }

    #[test]
    fn probe_accepts_a_password_and_the_permissions_flag() {
        match parse(argv(&[
            "probe",
            "in.pdf",
            "--permissions",
            "--password",
            "secret",
            "--json",
        ])) {
            Ok(Parsed::Run(Command::Probe(args))) => {
                assert!(args.permissions);
                assert_eq!(args.password.as_deref(), Some("secret"));
                assert!(args.json);
            }
            other => panic!("expected probe, got {other:?}"),
        }
        assert!(parse(argv(&["probe", "in.pdf", "--password"])).is_err());
    }

    #[test]
    fn repair_needs_an_input_and_an_output() {
        match parse(argv(&["repair", "in.pdf", "-o", "out.pdf", "--force", "--json"])) {
            Ok(Parsed::Run(Command::Repair(args))) => {
                assert_eq!(args.input, PathBuf::from("in.pdf"));
                assert_eq!(args.output, PathBuf::from("out.pdf"));
                assert!(args.force);
                assert!(args.json);
            }
            other => panic!("expected repair, got {other:?}"),
        }
        assert!(parse(argv(&["repair", "in.pdf"])).is_err());
        assert!(parse(argv(&["repair", "-o", "out.pdf"])).is_err());
    }

    #[test]
    fn compare_needs_exactly_two_files() {
        match parse(argv(&["compare", "a.pdf", "b.pdf", "--json"])) {
            Ok(Parsed::Run(Command::Compare(args))) => {
                assert_eq!(args.first, PathBuf::from("a.pdf"));
                assert_eq!(args.second, PathBuf::from("b.pdf"));
                assert!(args.json);
            }
            other => panic!("expected compare, got {other:?}"),
        }
        assert!(parse(argv(&["compare", "a.pdf"])).is_err());
        assert!(parse(argv(&["compare", "a.pdf", "b.pdf", "c.pdf"])).is_err());
    }

    #[test]
    fn batch_parses_the_prd_example_and_each_job() {
        match parse(argv(&[
            "batch", "--job", "convert", "--files", "a.pdf", "b.pdf", "--out", "dir/", "--json",
        ])) {
            Ok(Parsed::Run(Command::Batch(args))) => {
                assert_eq!(args.job.name(), "convert");
                assert_eq!(args.job.extension(), "pptx");
                assert_eq!(
                    args.files,
                    vec![PathBuf::from("a.pdf"), PathBuf::from("b.pdf")]
                );
                assert_eq!(args.out, PathBuf::from("dir/"));
                assert!(args.json);
            }
            other => panic!("expected batch, got {other:?}"),
        }

        match parse(argv(&[
            "batch", "--job", "compress", "--files", "a.pdf", "--out", "out/",
            "--preset", "web", "--image-quality", "60",
        ])) {
            Ok(Parsed::Run(Command::Batch(args))) => {
                assert_eq!(args.job.name(), "compress");
                assert_eq!(args.job.extension(), "pdf");
            }
            other => panic!("expected compress batch, got {other:?}"),
        }

        match parse(argv(&[
            "batch", "--job", "watermark", "--files", "a.pdf", "b.pdf", "--out", "out/",
            "--text", "DRAFT",
        ])) {
            Ok(Parsed::Run(Command::Batch(args))) => assert_eq!(args.job.name(), "watermark"),
            other => panic!("expected watermark batch, got {other:?}"),
        }

        match parse(argv(&[
            "batch", "--job", "ocr", "--files", "a.pdf", "--out", "out/",
            "--page", "1", "--font-file", "face.ttf", "--font", "Face",
        ])) {
            Ok(Parsed::Run(Command::Batch(args))) => assert_eq!(args.job.name(), "ocr"),
            other => panic!("expected ocr batch, got {other:?}"),
        }
    }

    #[test]
    fn batch_refuses_a_missing_job_requirement_or_a_foreign_flag() {
        assert!(parse(argv(&["batch", "--files", "a.pdf", "--out", "out/"])).is_err());
        assert!(parse(argv(&["batch", "--job", "convert", "--out", "out/"])).is_err());
        assert!(parse(argv(&["batch", "--job", "convert", "--files", "a.pdf"])).is_err());
        assert!(parse(argv(&[
            "batch", "--job", "compress", "--files", "a.pdf", "--out", "out/"
        ]))
        .is_err());
        assert!(parse(argv(&[
            "batch", "--job", "watermark", "--files", "a.pdf", "--out", "out/"
        ]))
        .is_err());
        assert!(parse(argv(&[
            "batch", "--job", "ocr", "--files", "a.pdf", "--out", "out/", "--page", "1"
        ]))
        .is_err());
        assert!(parse(argv(&[
            "batch", "--job", "convert", "--files", "a.pdf", "--out", "out/", "--preset", "web"
        ]))
        .is_err());
        assert!(parse(argv(&[
            "batch", "--job", "teleport", "--files", "a.pdf", "--out", "out/"
        ]))
        .is_err());
        assert!(parse(argv(&["batch", "a.pdf", "--job", "convert", "--out", "out/"])).is_err());
    }

    #[test]
    fn action_run_takes_a_plan_and_a_file_list() {
        match parse(argv(&[
            "action", "run", "plan.json", "--files", "a.pdf", "b.pdf", "--json",
        ])) {
            Ok(Parsed::Run(Command::ActionRun(args))) => {
                assert_eq!(args.plan, PathBuf::from("plan.json"));
                assert_eq!(
                    args.files,
                    vec![PathBuf::from("a.pdf"), PathBuf::from("b.pdf")]
                );
                assert!(args.out.is_none());
                assert!(args.json);
            }
            other => panic!("expected action run, got {other:?}"),
        }
        assert!(parse(argv(&["action", "run", "--files", "a.pdf"])).is_err());
        assert!(parse(argv(&["action", "run", "plan.json"])).is_err());
    }

    #[test]
    fn action_record_builds_a_sequence_of_steps_in_one_plan() {
        match parse(argv(&[
            "action",
            "record",
            "plan.json",
            "--step",
            "watermark",
            "--text",
            "DRAFT",
            "--opacity",
            "30",
            "--step",
            "compress",
            "--preset",
            "web",
            "--image-quality",
            "60",
            "--step",
            "ocr",
            "--page",
            "1",
            "--font-file",
            "faces/face.ttf",
            "--font",
            "Face",
            "--step",
            "convert",
            "--format",
            "pptx",
            "--dpi",
            "150",
            "--json",
        ])) {
            Ok(Parsed::Run(Command::ActionRecord(args))) => {
                assert_eq!(args.plan, PathBuf::from("plan.json"));
                assert_eq!(args.operations.len(), 4);
                assert_eq!(args.operations[0].name(), "watermark");
                assert_eq!(args.operations[1].name(), "compress");
                assert_eq!(args.operations[2].name(), "ocr");
                assert_eq!(args.operations[3].name(), "convert");
                assert!(args.json);
            }
            other => panic!("expected action record, got {other:?}"),
        }
    }

    #[test]
    fn action_record_refuses_an_absolute_path_and_a_foreign_step_flag() {
        // An absolute font path is the one parameter that could name a file on
        // the recording machine, and a plan must carry none.
        let absolute = if cfg!(windows) {
            "C:\\faces\\face.ttf"
        } else {
            "/faces/face.ttf"
        };
        assert!(parse(argv(&[
            "action",
            "record",
            "plan.json",
            "--step",
            "ocr",
            "--page",
            "1",
            "--font-file",
            absolute,
            "--font",
            "Face",
        ]))
        .is_err());

        assert!(parse(argv(&[
            "action", "record", "plan.json", "--step", "watermark", "--text", "DRAFT", "--preset",
            "web",
        ]))
        .is_err());
        assert!(parse(argv(&["action", "record", "plan.json"])).is_err());
        assert!(parse(argv(&["action", "record", "plan.json", "--text", "DRAFT"])).is_err());
        assert!(parse(argv(&["action", "record", "plan.json", "--step", "rotate"])).is_err());
    }

    #[test]
    fn ocr_recognize_takes_a_language_a_pack_root_and_a_substitute_face() {
        match parse(argv(&[
            "ocr",
            "--recognize",
            "in.pdf",
            "--page",
            "2",
            "--lang",
            "ID",
            "--pack",
            "packs",
            "--dpi",
            "300",
            "--font-file",
            "face.ttf",
            "--font",
            "Face",
            "-o",
            "out.pdf",
            "--show-layer",
            "--json",
        ])) {
            Ok(Parsed::Run(Command::Ocr(args))) => {
                assert_eq!(args.mode, OcrMode::Recognize);
                assert_eq!(args.page, 2);
                assert_eq!(args.language.as_deref(), Some("id"));
                assert_eq!(args.pack, Some(PathBuf::from("packs")));
                assert_eq!(args.dpi, 300);
                assert_eq!(args.output, Some(PathBuf::from("out.pdf")));
                assert!(args.show_layer);
                assert!(args.json);
            }
            other => panic!("expected ocr recognize, got {other:?}"),
        }
    }

    #[test]
    fn ocr_recognize_refuses_a_missing_language_and_a_foreign_detect_flag() {
        assert!(parse(argv(&[
            "ocr",
            "--recognize",
            "in.pdf",
            "--page",
            "1",
            "--font-file",
            "face.ttf",
            "--font",
            "Face",
            "-o",
            "out.pdf",
        ]))
        .is_err());
        assert!(parse(argv(&[
            "ocr", "--recognize", "--detect", "in.pdf", "--page", "1"
        ]))
        .is_err());
        assert!(parse(argv(&[
            "ocr", "--recognize", "in.pdf", "--page", "1", "--lang", "en", "--dpi", "20"
        ]))
        .is_err());
        assert!(parse(argv(&[
            "ocr", "--detect", "in.pdf", "--page", "1", "--lang", "en"
        ]))
        .is_err());
    }
}
