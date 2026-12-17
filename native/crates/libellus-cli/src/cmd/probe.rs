//! `probe <file> [--json] [--render]` — what a file says about itself, without
//! changing it.
//!
//! The invariant this module protects: **the header is reported even when the body
//! is not readable.** A PDF whose body will not parse is exactly the file a user
//! wants diagnosed, so the header version comes from `pdf::load::sniff`, which
//! only reads the first kilobyte, and the body parse is a separate step whose
//! failure is reported as `readable: false` rather than as a command failure.
//!
//! `--render` is the one opt-in that touches the native library. Without it this
//! command never constructs a renderer, which is what keeps the headless harness
//! usable where pdfium is absent; with it, a missing library is exit 78 with the
//! searched paths, not a silently smaller report.
//!
//! Two consequences worth stating:
//!
//! - **`/Rotate` is reported raw and normalised, side by side.** `inherit::resolve`
//!   deliberately does not normalise (`DEVIATIONS.md`, `pdf::mod`), because folding
//!   a rotation in two places is the whole double-rotation class of bugs. A probe
//!   is a report, not a writer, so it shows the raw value *and* the normalised one
//!   and says which pages declare neither.
//! - **An absent `/CropBox` is reported as absent, not as the media box.** The
//!   specification says an absent crop box means the media box, and that
//!   resolution belongs to whoever builds a page box. Reporting `cropBox: [0 0
//!   ...]` for a page that declares none would erase the difference the crop tool
//!   depends on.
//!
//! Nothing is pinned: `probe` never writes, so paying for a copy of a 300 MB file
//! to print its page count would be the wrong trade.

use libellus_core::error::ErrorCode;
use libellus_core::geom::Rotation;
use libellus_core::pdf::encrypt::{inspect, SecurityInfo};
use libellus_core::pdf::PdfCtx;
use libellus_render::Renderer;

use crate::args::ProbeArgs;
use crate::cmd::{at_page, read_bytes, render_unavailable_error, sniff};
use crate::output::{
    emit_json, emit_text, Failure, InfoReport, ProbePage, ProbeReport, RectReport,
    REPORT_SCHEMA_VERSION,
};
use crate::{one_based, CommandResult, EngineError};

pub fn run(args: &ProbeArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let version = sniff(&bytes)?;

    if args.render {
        // The renderer is constructed only when the flag asks for it: plain
        // `probe` is the headless harness and must run where pdfium is absent.
        // A bound library is dropped at once; this flag is a precondition check,
        // not a second report, so the JSON and text shapes below are untouched.
        if let Err(reason) = Renderer::new() {
            return Err(Failure::engine(render_unavailable_error(reason)));
        }
    }

    // The security handler is read before the body: an encrypted file that
    // cannot be opened still reports its handler, its key length and whether a
    // password is needed, which is exactly what FR-64 and FR-65 ask a probe to
    // say. A file `inspect` cannot parse falls back to the unencrypted shape and
    // the body parse below reports the damage.
    let security = inspect(&bytes, args.password.as_deref())
        .unwrap_or_else(|_| SecurityInfo::unencrypted());

    let report = match PdfCtx::from_bytes(&bytes, args.password.as_deref()) {
        Ok(context) => readable_report(args, &context, version, &security)?,
        Err(error) => {
            // An encrypted file is a *successful* probe: the answer to "what is
            // this?" is "a version 1.7 file that needs a password", and refusing
            // with exit 76 would hide the one fact the user asked for. Any other
            // failure is a real failure and is reported as one. A wrong password
            // is a real failure: FR-64 names its exit code.
            if error.code == ErrorCode::NeedsPassword {
                unreadable_report(args, version, &security)
            } else {
                return Err(Failure::engine(error));
            }
        }
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn readable_report(
    args: &ProbeArgs,
    context: &PdfCtx,
    version: libellus_core::pdf::PdfVersion,
    security: &SecurityInfo,
) -> Result<ProbeReport, Failure> {
    let info = context.info();
    let info = InfoReport {
        title: info.title,
        author: info.author,
        subject: info.subject,
        keywords: info.keywords,
        creator: info.creator,
        producer: info.producer,
    };

    let mut pages: Vec<ProbePage> = Vec::with_capacity(context.page_count());
    for index in 0..context.page_count() {
        // A page that cannot be described is a damaged input, not a shorter
        // report: silently printing four pages of a five-page file would look
        // exactly like a five-page file whose last page is blank.
        let page = page_report(context, index).map_err(|error| at_page(error, index))?;
        pages.push(page);
    }

    Ok(ProbeReport {
        schema_version: REPORT_SCHEMA_VERSION,
        path: args.input.to_string_lossy().to_string(),
        version: version.to_string(),
        // The body was parsed, so any password that stood in the way was
        // supplied. The handler and permissions still come from the file.
        encrypted: security.encrypted,
        readable: true,
        needs_password: security.needs_password,
        handler: security.handler.clone(),
        key_bits: security.key_bits,
        permissions: if args.permissions {
            security.permissions
        } else {
            None
        },
        page_count: Some(crate::count_as_u32(context.page_count())),
        info,
        pages,
    })
}

fn unreadable_report(
    args: &ProbeArgs,
    version: libellus_core::pdf::PdfVersion,
    security: &SecurityInfo,
) -> ProbeReport {
    ProbeReport {
        schema_version: REPORT_SCHEMA_VERSION,
        path: args.input.to_string_lossy().to_string(),
        version: version.to_string(),
        encrypted: security.encrypted,
        readable: false,
        needs_password: security.needs_password,
        handler: security.handler.clone(),
        key_bits: security.key_bits,
        permissions: if args.permissions {
            security.permissions
        } else {
            None
        },
        page_count: None,
        info: InfoReport::default(),
        pages: Vec::new(),
    }
}

fn page_report(context: &PdfCtx, index: usize) -> Result<ProbePage, EngineError> {
    let inherited = match context.inherited(index) {
        Some(inherited) => inherited,
        None => {
            return Err(EngineError::new(ErrorCode::Damaged).with_message(format!(
                "Page {} is not in the file's page tree.",
                one_based(index)
            )))
        }
    };

    Ok(ProbePage {
        index: one_based(index),
        rotate: inherited.rotate,
        rotate_normalised: Rotation::from_degrees(inherited.rotate).degrees(),
        rotate_declared: inherited.rotate_found,
        media_box: inherited.media_box.map(RectReport::of),
        crop_box: inherited.crop_box.map(RectReport::of),
        user_unit: inherited.user_unit,
    })
}

