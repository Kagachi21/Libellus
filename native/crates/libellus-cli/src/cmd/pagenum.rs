//! `pagenum <in> -o <out> [--format "…"] …` — bake computed numbers into a copy.
//!
//! Page numbers and Bates numbers are one feature here. A Bates stamp is a
//! format string such as `ACME-{page:6}`, not a second writer, so this command
//! builds a [`NumberSpec`] and hands it to the same overlay path as `watermark`.
//! That matters because the placement, rotation and resource names then have one
//! implementation rather than two that agree today and drift tomorrow.
//!
//! `{date}` has no clock behind it. The parser refuses a format that asks for it
//! without `--date`, and the value is passed to `Materialisation::date`; core
//! never reads the system clock. A stamped proof must say what the caller said
//! it said, even when the file is opened years later.

use std::collections::BTreeSet;

use libellus_core::overlay::{self, NumberSpec};
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;

use crate::args::PagenumArgs;
use crate::cmd::{parse_page_spec, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, Failure, PagenumReport, REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, CommandResult};

pub fn run(args: &PagenumArgs) -> CommandResult {
    let anchor = overlay::parse_anchor(&args.anchor).ok_or_else(|| {
        Failure::usage(format!(
            "`{}` is not an anchor name. Run `libellus-cli --help` for the nine names.",
            args.anchor
        ))
    })?;

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());

    let selected: Vec<u32> = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };
    let selection: BTreeSet<u32> = selected.iter().copied().collect();

    let mut number = NumberSpec::new(args.format.clone());
    number.prefix = args.prefix.clone();
    number.suffix = args.suffix.clone();
    number.start_at = args.start_at;
    number.skip_first = args.skip_first;
    number.font_size = args.font_size;

    let mut spec = overlay::OverlaySpec::number(
        number,
        overlay::Placement::new(anchor),
        args.opacity / 100.0,
    );
    spec.pages = overlay::PageSelection::Indices(selection);

    let materialisation = Materialisation {
        overlays: vec![spec],
        date: args.date.clone().unwrap_or_default(),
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

    let report = PagenumReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        format: args.format.clone(),
        prefix: args.prefix.clone(),
        suffix: args.suffix.clone(),
        start_at: args.start_at,
        skip_first: args.skip_first,
        anchor: anchor.as_str().to_string(),
        opacity_percent: args.opacity,
        font_size: args.font_size,
        pages,
        date: args.date.clone(),
        written: written.is_some(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
