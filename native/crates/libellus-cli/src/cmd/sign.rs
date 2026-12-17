//! `sign` — three modes, one command.
//!
//! - `--quick`: a visual signature. The command reads the image, resolves the
//!   1-based page range, and hands one `QuickSign` to the single write path.
//! - `--cert`: a certificate signature (FR-105). The command opens the PKCS#12
//!   signer, builds a `SignatureLayout`, and hands one `SignatureSpec` to the
//!   single write path, which reserves the `/Sig` field, serialises until
//!   `/ByteRange` settles, signs the two ranges and fills the `/Contents` hole
//!   before `atomic::write`.
//! - `--verify`: reads a saved file and reports whether the signature's digest
//!   matches the signed bytes and which certificate signed it. It never says
//!   "valid": trust needs a trust anchor, and none is bundled.
//!
//! No clock is read here: `--quick` requires the caption date, and `--cert`
//! writes `/M` only when `--date` was given, so the same command writes the
//! same bytes twice. The quick report carries the FR-14 permanence sentence
//! from the core constant; the certificate reports carry the FR-105
//! limitation sentence from its core constant.

use std::collections::BTreeSet;
use std::path::Path;

use libellus_core::geom::PdfRect;
use libellus_core::overlay::{parse_anchor, PageSelection, Placement, STAMP_PERMANENCE};
use libellus_core::pdf::save::Materialisation;
use libellus_core::pdf::sign::{SignatureLayout, SignatureSpec, SIGNATURE_LIMITATION};
use libellus_core::plan::identity;
use libellus_core::sign::{QuickSign, SignatureImage};
use libellus_core::ErrorCode;
use libellus_sign::Signer;

use crate::args::{SignArgs, SignMode};
use crate::cmd::{parse_page_spec, read_bytes, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, CertificateSignReport, Failure, SignReport, SignatureVerifyReport,
    REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, CommandResult, EngineError};

pub fn run(args: &SignArgs) -> CommandResult {
    match args.mode {
        SignMode::Quick => quick_run(args),
        SignMode::Certificate => certificate_run(args),
        SignMode::Verify => verify_run(args),
    }
}

fn quick_run(args: &SignArgs) -> CommandResult {
    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());

    let selected: Vec<u32> = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };
    let selection: BTreeSet<u32> = selected.iter().copied().collect();

    let bytes = read_bytes(&args.image)?;
    let image = SignatureImage::from_bytes(bytes).map_err(|error| image_failure(&args.image, error))?;
    let anchor = parse_anchor(&args.anchor).ok_or_else(|| {
        Failure::usage(format!(
            "`{}` is not an anchor. Run `libellus-cli --help` for the nine names.",
            args.anchor
        ))
    })?;
    let width_pt = libellus_core::overlay::mm_to_pt(args.width_mm);
    let height_pt = libellus_core::overlay::mm_to_pt(args.height_mm);

    let mut sign = QuickSign::new(
        args.name.clone(),
        args.date.clone(),
        image.clone(),
        Placement::new(anchor),
        width_pt,
        height_pt,
    );
    sign.pages = PageSelection::Indices(selection);

    let materialisation = Materialisation {
        signatures: vec![sign],
        ..Materialisation::default()
    };
    let written = write_model(
        &model,
        context.store_mut(),
        &args.output,
        args.force,
        &materialisation,
    )?;

    let output = match &written {
        Some(written) => written.path.to_string_lossy().to_string(),
        None => args.output.to_string_lossy().to_string(),
    };
    let mut pages: Vec<u32> = selected.iter().map(|index| one_based(*index as usize)).collect();
    pages.sort_unstable();

    let report = SignReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        image: args.image.to_string_lossy().to_string(),
        image_format: image.format().to_string(),
        image_width: image.width(),
        image_height: image.height(),
        name: args.name.clone(),
        date: args.date.clone(),
        anchor: args.anchor.clone(),
        width_mm: args.width_mm,
        height_mm: args.height_mm,
        pages,
        written: written.is_some(),
        permanence: STAMP_PERMANENCE.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn certificate_run(args: &SignArgs) -> CommandResult {
    let cert_path = args
        .cert
        .as_ref()
        .ok_or_else(|| Failure::usage("sign --cert needs --cert <file.p12>."))?;
    let bytes = read_bytes(cert_path)?;
    let signer = Signer::from_pkcs12(&bytes, &args.password).map_err(|error| {
        Failure::engine(
            EngineError::new(ErrorCode::Unsupported)
                .with_message(format!("{}: {}", cert_path.display(), error.message))
                .with_detail(error.code.to_string()),
        )
    })?;

    // An empty --name means the certificate's subject, which is the only name
    // the signer has actually proven; a given --name overrides /Name only.
    let name = if args.name.trim().is_empty() {
        signer.subject().to_string()
    } else {
        args.name.clone()
    };
    let layout = SignatureLayout {
        page: args.page,
        rect: PdfRect::new(args.rect[0], args.rect[1], args.rect[2], args.rect[3]),
        field_name: args.field_name.clone(),
        reason: args.reason.clone(),
        location: args.location.clone(),
        date: args.date.clone(),
        name,
    };
    let materialisation = Materialisation {
        certificate_signatures: vec![SignatureSpec { layout, signer }],
        ..Materialisation::default()
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let written = write_model(
        &model,
        context.store_mut(),
        &args.output,
        args.force,
        &materialisation,
    )?;

    let applied = materialisation
        .certificate_signature_reports
        .borrow()
        .first()
        .cloned()
        .ok_or_else(|| {
            Failure::usage(
                "The signature was not applied, so there is nothing to report.",
            )
        })?;

    let output = match &written {
        Some(written) => written.path.to_string_lossy().to_string(),
        None => args.output.to_string_lossy().to_string(),
    };
    let report = CertificateSignReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        certificate: cert_path.to_string_lossy().to_string(),
        field: applied.field,
        page: applied.page,
        byte_range: applied.byte_range,
        contents_bytes: applied.contents_bytes,
        cms_bytes: applied.cms_bytes,
        digest_algorithm: applied.digest_algorithm,
        subject: applied.subject,
        serial_hex: applied.serial_hex,
        signing_time: applied.signing_time,
        subfilter: applied.subfilter,
        written: written.is_some(),
        limitation: SIGNATURE_LIMITATION.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn verify_run(args: &SignArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let verification = libellus_core::pdf::sign::verify(&bytes)?;
    let report = SignatureVerifyReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        matches: verification.matches,
        subject: verification.subject,
        serial_hex: verification.serial_hex,
        signing_time: verification.signing_time,
        digest_algorithm: verification.digest_algorithm,
        byte_range: verification.byte_range,
        has_signed_attributes: verification.has_signed_attributes,
        subfilter: verification.subfilter,
        reason: verification.reason,
        limitation: SIGNATURE_LIMITATION.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn image_failure(path: &Path, error: EngineError) -> Failure {
    let detail = error.detail;
    let mut wrapped = EngineError::new(error.code)
        .with_message(format!("{}: {}", path.display(), error.message));
    if let Some(detail) = detail {
        wrapped = wrapped.with_detail(detail);
    }
    Failure::engine(wrapped)
}
