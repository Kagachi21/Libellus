//! `compress <file> --preset web|print|archive [--image-quality 60] -o <out>`
//! — FR-44 and FR-45.
//!
//! The compression pass runs inside the single write path, after sanitising
//! and before the certificate signature and serialisation. The report is read
//! back from the write path's own `CompressReport`, so the counts describe the
//! bytes that were actually written rather than what was asked for.

use libellus_core::compress::{CompressPreset, CompressReport, CompressSpec};
use libellus_core::pdf::save::Materialisation;
use libellus_core::{identity, COMPRESS_LIMITATION};

use crate::args::CompressArgs;
use crate::cmd::write_model;
use crate::context::Context;
use crate::output::{emit_json, emit_text, CompressRunReport, Failure, REPORT_SCHEMA_VERSION};
use crate::CommandResult;

pub fn run(args: &CompressArgs) -> CommandResult {
    let preset = match CompressPreset::parse(&args.preset) {
        Some(preset) => preset,
        None => {
            return Err(Failure::usage(format!(
                "`{}` is not a compression preset. Use web, print or archive.",
                args.preset
            )))
        }
    };
    let spec = CompressSpec {
        preset,
        image_quality: args.image_quality,
    };
    spec.validate()?;

    let input_bytes = std::fs::metadata(&args.input).map(|m| m.len()).unwrap_or(0);
    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);

    let materialisation = Materialisation {
        compress: Some(spec),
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
    let output_bytes = std::fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
    let applied = materialisation
        .compress_reports
        .borrow()
        .first()
        .cloned()
        .unwrap_or_else(|| CompressReport {
            preset: preset.as_str().to_string(),
            quality: spec.quality(),
            dpi_cap: preset.dpi_cap(),
            ..CompressReport::default()
        });

    let report = CompressRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        preset: preset.as_str().to_string(),
        policy: preset.policy().to_string(),
        quality: applied.quality,
        dpi_cap: applied.dpi_cap,
        images_seen: applied.images_seen,
        images_reencoded: applied.images_reencoded,
        images_downsampled: applied.images_downsampled,
        images_skipped: applied.images_skipped,
        streams_recompressed: applied.streams_recompressed,
        input_bytes,
        output_bytes,
        bytes_saved: input_bytes.saturating_sub(output_bytes),
        written: written.is_some(),
        limitation: COMPRESS_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
