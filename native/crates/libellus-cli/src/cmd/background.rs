//! `background <in> --colour RRGGBB -o <out> …` — paint behind page content.
//!
//! A solid fill and a JPEG both become one `BackgroundSpec`. The writer
//! prepends its stream through the same page-content path that overlays append
//! to, so a sender's content streams keep their object ids and their bytes. The
//! command only parses a page range, reads an image when one was named, and
//! reports what the write path did.

use std::collections::BTreeSet;
use std::path::Path;

use libellus_core::background::{BackgroundFill, BackgroundSpec};
use libellus_core::overlay::PageSelection;
use libellus_core::pdf::save::Materialisation;
use libellus_core::pdf::xobject::JpegImage;
use libellus_core::plan::identity;

use crate::args::BackgroundArgs;
use crate::cmd::{parse_page_spec, read_bytes, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, BackgroundReport, Failure, BACKGROUND_LIMITATION, REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, CommandResult, EngineError};

pub fn run(args: &BackgroundArgs) -> CommandResult {
    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());

    let selected: Vec<u32> = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };
    let selection: BTreeSet<u32> = selected.iter().copied().collect();

    let (mode, colour, image_path, width, height, fill) = match (&args.colour, &args.image) {
        (Some(colour), None) => (
            "colour",
            Some(colour.to_hex()),
            None,
            None,
            None,
            BackgroundFill::Colour(*colour),
        ),
        (None, Some(path)) => {
            let bytes = read_bytes(path)?;
            let image = JpegImage::from_bytes(bytes).map_err(|error| image_failure(path, error))?;
            let width = image.width();
            let height = image.height();
            (
                "jpeg",
                None,
                Some(path.to_string_lossy().to_string()),
                Some(width),
                Some(height),
                BackgroundFill::Jpeg(image),
            )
        }
        _ => return Err(Failure::usage("background needs exactly one fill.")),
    };

    let spec = BackgroundSpec::new(fill, PageSelection::Indices(selection));
    let materialisation = Materialisation {
        backgrounds: vec![spec],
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

    let report = BackgroundReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        mode: mode.to_string(),
        colour,
        image: image_path,
        image_width: width,
        image_height: height,
        pages,
        written: written.is_some(),
        limitation: BACKGROUND_LIMITATION.to_string(),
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
