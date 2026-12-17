//! `crop <in> --rect "…" -o <out> …` — change what a reader sees, in a copy.
//!
//! This command never truncates a page's content. It sends a crop *request* to
//! the single write path, which resolves it against the page that will actually
//! be written and sets `/CropBox` there. `/MediaBox` and the content streams are
//! untouched, so a reset restores the page and cropped-away text is still in the
//! file: crop is not redaction (`PRD-v1.1-native.md` §3.4).
//!
//! A request, rather than a validated `CropSpec`, crosses this boundary on
//! purpose. The CLI has parsed four numbers, but only the writer owns the page
//! box they must be checked against, so geometry is validated once, there.

use std::collections::BTreeMap;

use libellus_core::crop::CropRequest;
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::PdfRect;

use crate::args::CropArgs;
use crate::cmd::{parse_page_spec, write_model};
use crate::context::Context;
use crate::output::{emit_json, emit_text, CropReport, RectReport, REPORT_SCHEMA_VERSION};
use crate::{count_as_u32, one_based, CommandResult};

pub fn run(args: &CropArgs) -> CommandResult {
    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());

    let selected: Vec<u32> = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };

    let (request, rect) = match args.rect {
        Some([llx, lly, urx, ury]) => {
            let rect = PdfRect::new(llx, lly, urx, ury);
            (CropRequest::Rect(rect), Some(RectReport::of(rect)))
        }
        None => (CropRequest::WholePage, None),
    };
    let crops: BTreeMap<u32, CropRequest> = selected.iter().copied().map(|index| (index, request)).collect();

    let materialisation = Materialisation {
        crops,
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

    let report = CropReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        mode: if args.reset { "reset" } else { "rect" }.to_string(),
        rect,
        pages,
        written: written.is_some(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
