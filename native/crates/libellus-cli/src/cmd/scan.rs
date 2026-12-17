//! `scan --device` and `scan --scanner <id> -o <out.pdf>` — FR-110.
//!
//! Listing asks the platform backend and reports the API by name. Scanning
//! asks for one page, receives a `RasterImage`, and hands it to
//! `images_to_pdf` — the same entry point screenshots use. On a platform whose
//! API is not wired the core's refusal reaches the caller with the API's name
//! and the statement that no third-party driver is bundled.

use libellus_core::pdf::atomic::CollisionPolicy;
use libellus_core::scan;
use libellus_core::SCAN_LIMITATION;

use crate::args::ScanArgs;
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, Failure, ScanDeviceReport, ScanDevicesReport, ScanRunReport,
    REPORT_SCHEMA_VERSION,
};
use crate::CommandResult;

pub fn run(args: &ScanArgs) -> CommandResult {
    if args.list {
        let devices = scan::list_devices()?;
        let report = ScanDevicesReport {
            schema_version: REPORT_SCHEMA_VERSION,
            platform_api: scan::platform_api().to_string(),
            devices: devices.iter().map(ScanDeviceReport::of).collect(),
            limitation: SCAN_LIMITATION.to_string(),
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    }

    let scanner = args
        .scanner
        .as_deref()
        .ok_or_else(|| Failure::usage("scan needs --device or --scanner <id> -o <out.pdf>."))?;
    let output = args
        .output
        .as_ref()
        .ok_or_else(|| Failure::usage("scan --scanner needs -o <out.pdf>."))?;
    let image = scan::scan_page(scanner, args.dpi)?;
    let pixel_width = image.width;
    let pixel_height = image.height;
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let context = Context::new()?;
    let cache_root = context.scratch().join("scan");
    let written = scan::write_scanned(&[image], args.dpi, output, policy, &cache_root)?;
    let actual = written
        .as_ref()
        .map(|written| written.path.to_string_lossy().into_owned())
        .unwrap_or_else(|| output.to_string_lossy().into_owned());

    let report = ScanRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        scanner: scanner.to_string(),
        platform_api: scan::platform_api().to_string(),
        dpi: args.dpi,
        pixel_width,
        pixel_height,
        output: actual,
        written: written.is_some(),
        limitation: SCAN_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
