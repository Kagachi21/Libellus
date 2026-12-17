//! `image <file> --page 2 --name Im1 … -o <out>` — FR-97.
//!
//! No renderer is bound: the image is found through the page's `/Resources`
//! and its placement through the draw operators, both in core. The command
//! reads the replacement file, turns the percentage opacity into the fraction
//! core expects, and sends one `ImageEditSpec` through the single write path.
//! Refusals from core keep their own code in the detail line.

use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::{ErrorCode, ImageEditSpec, IMAGE_EDIT_LIMITATION};

use crate::args::ImageArgs;
use crate::cmd::{parse, read_bytes, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, Failure, ImageRunReport, REPORT_SCHEMA_VERSION,
};
use crate::{CommandResult, EngineError};

pub fn run(args: &ImageArgs) -> CommandResult {
    let name = match (&args.name, args.object) {
        (Some(name), None) => name.clone(),
        (None, Some(object)) => resolve_object(args, object)?,
        _ => {
            return Err(Failure::usage(
                "image takes either --name or --object, not one each.",
            ))
        }
    };
    let replace = match &args.replace {
        Some(path) => Some(read_bytes(path)?),
        None => None,
    };
    let spec = ImageEditSpec {
        page: args.page,
        name,
        replace,
        crop: args.crop,
        rotate: args.rotate,
        resize: args.resize,
        opacity: args.opacity.map(|percent| percent / 100.0),
    };
    let materialisation = Materialisation {
        image_edits: vec![spec],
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
    let report = materialisation
        .image_edit_reports
        .borrow()
        .first()
        .cloned()
        .ok_or_else(|| {
            Failure::engine(
                EngineError::new(ErrorCode::Internal)
                    .with_message("The write did not report the applied image edit."),
            )
        })?;
    let output = written
        .as_ref()
        .map(|written| written.path.clone())
        .unwrap_or_else(|| args.output.to_string_lossy().into_owned());

    let report = ImageRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output,
        page: report.page,
        name: report.name,
        object: report.object,
        placements: report.placements,
        replaced: report.replaced,
        width_before: report.width_before,
        height_before: report.height_before,
        width_after: report.width_after,
        height_after: report.height_after,
        rotate_degrees: report.rotate_degrees,
        resized_to: report.resized_to,
        cropped_to: report.cropped_to,
        opacity: report.opacity,
        ext_gstate: report.ext_gstate,
        placement_matrix_unchanged: report.placement_matrix_unchanged,
        stream_rewritten: report.stream_rewritten,
        written: written.is_some(),
        limitation: IMAGE_EDIT_LIMITATION.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

/// Turns an object number into the page's resource name through the same
/// inventory `inspect --images` prints. The name is the handle core edits by;
/// resolving it here keeps the object-number spelling from reaching the writer
/// as a second identifier.
fn resolve_object(args: &ImageArgs, object: u32) -> Result<String, Failure> {
    let bytes = read_bytes(&args.input)?;
    let context = parse(&bytes)?;
    let items = libellus_core::image_inventory(&context.doc, &context.pages);
    items
        .into_iter()
        .find(|item| item.page == args.page && item.object == object)
        .map(|item| item.name)
        .ok_or_else(|| {
            Failure::engine(
                EngineError::new(ErrorCode::Unsupported)
                    .with_message(format!(
                        "No image XObject with object number {object} is on page {}.",
                        args.page
                    ))
                    .with_detail("image_not_found"),
            )
        })
}
