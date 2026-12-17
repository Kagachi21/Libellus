//! `watermark <in> (--text | --stamp | --image | --header-… | --bates) -o <out>` — bake a mark into a copy.
//!
//! The watermark is not an annotation. It is a page-content overlay, so a reader
//! cannot toggle it off and a save cannot drop it by ignoring `/Annots`. That is
//! the behaviour PRD v1.1 §3.2 chose, and it is why this command goes through
//! the same write path as `merge` and `rotate` rather than appending a stream of
//! its own.
//!
//! Every content kind ends at the same overlay engine: a text stamp, a dynamic
//! stamp, an image stamp, a header/footer block and a Bates label are all an
//! [`overlay::OverlaySpec`] with a placement, an opacity and a page selection.
//! [`resolve`] is the one function that turns a job spec into that overlay, and
//! `batch --job watermark` calls it too, so a batch stamp and a single-file
//! stamp cannot place differently.
//!
//! **The clock is the CLI's.** A dynamic stamp with no `--date` and a header
//! slot asking for `{date}` get the CLI's `clock::today_iso()`; the report says
//! the date came from the clock. Core never reads a clock.

use std::collections::BTreeSet;

use libellus_core::overlay::{
    self, BatesCounter, HeaderFooterSpec, ImageStamp, StampKind,
};
use libellus_core::pdf::save::Materialisation;
use libellus_core::pdf::xobject::InputImage;
use libellus_core::plan::identity;
use libellus_core::Rgb;

use crate::args::{WatermarkArgs, WatermarkContent, WatermarkJobSpec};
use crate::clock;
use crate::cmd::{parse_page_spec, read_bytes, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, BatesReport, Failure, HeaderFooterReport, WatermarkReport,
    REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, CommandResult};

/// One job resolved against a document: the overlay to write, the pages it
/// lands on and the facts the report needs.
pub(crate) struct ResolvedWatermark {
    pub overlays: Vec<overlay::OverlaySpec>,
    pub date: String,
    pub date_from_clock: bool,
    pub text: String,
    pub image_size_pt: Option<(f64, f64)>,
    /// 1-based pages, ascending.
    pub pages: Vec<u32>,
    /// The 1-based highest page selected, for a Bates counter to advance past.
    pub highest_page: Option<u32>,
}

/// Turns a validated job spec into an overlay for `page_count` pages.
///
/// `bates` is the shared counter a batch owns; `None` builds the spec from its
/// own start value, which is what a single-file `watermark --bates` wants.
pub(crate) fn resolve(
    job: &WatermarkJobSpec,
    page_count: u32,
    bates: Option<&BatesCounter>,
) -> Result<ResolvedWatermark, Failure> {
    let anchor = overlay::parse_anchor(&job.anchor).ok_or_else(|| {
        Failure::usage(format!(
            "`{}` is not an anchor name. Run `libellus-cli --help` for the nine names.",
            job.anchor
        ))
    })?;

    let selected: Vec<u32> = match &job.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };
    let selection: BTreeSet<u32> = selected.iter().copied().collect();

    let needs_date = match &job.content {
        WatermarkContent::Stamp { .. } => true,
        WatermarkContent::HeaderFooter { header, footer, .. } => header
            .iter()
            .chain(footer.iter())
            .any(|slot| slot.as_deref().map(|text| text.contains("{date}")).unwrap_or(false)),
        _ => false,
    };
    let (date, date_from_clock) = match &job.date {
        Some(value) => (value.clone(), false),
        None if needs_date => (clock::today_iso(), true),
        None => (String::new(), false),
    };

    let mut text = String::new();
    let mut image_size_pt = None;
    let mut highest_page = None;

    let overlay_spec = match &job.content {
        WatermarkContent::Text(value) => {
            text = value.clone();
            let mut stamp = overlay::TextStamp::new(value.clone());
            stamp.font_size = job.font_size;
            stamp.colour = Rgb::grey(128);
            let mut spec = overlay::OverlaySpec::text(
                stamp,
                overlay::Placement::new(anchor),
                job.opacity / 100.0,
            );
            spec.pages = overlay::PageSelection::Indices(selection);
            spec
        }
        WatermarkContent::Stamp { kind, text: custom } => {
            let parsed = StampKind::parse(kind).ok_or_else(|| {
                Failure::usage(format!(
                    "`{kind}` is not a stamp. Use approved, draft or custom."
                ))
            })?;
            text = overlay::stamp::format_stamp(parsed, custom.as_deref(), &date)?;
            let mut stamp = overlay::TextStamp::new(text.clone());
            stamp.font_size = job.font_size;
            stamp.colour = Rgb::grey(128);
            let mut spec = overlay::OverlaySpec::text(
                stamp,
                overlay::Placement::new(anchor),
                job.opacity / 100.0,
            );
            spec.pages = overlay::PageSelection::Indices(selection);
            spec
        }
        WatermarkContent::Image {
            file,
            width_mm,
            height_mm,
        } => {
            let bytes = read_bytes(file)?;
            let image = InputImage::from_bytes(bytes)?;
            let (w_px, h_px) = (f64::from(image.width()), f64::from(image.height()));
            if w_px <= 0.0 || h_px <= 0.0 {
                return Err(Failure::engine(
                    libellus_core::error::CoreError::new(libellus_core::error::ErrorCode::Unsupported)
                        .with_message("The image stamp has no usable pixels, so it was not written."),
                ));
            }
            let (width_pt, height_pt) = match (width_mm, height_mm) {
                (Some(w), Some(h)) => (overlay::mm_to_pt(*w), overlay::mm_to_pt(*h)),
                (Some(w), None) => {
                    let width_pt = overlay::mm_to_pt(*w);
                    (width_pt, width_pt * h_px / w_px)
                }
                (None, Some(h)) => {
                    let height_pt = overlay::mm_to_pt(*h);
                    (height_pt * w_px / h_px, height_pt)
                }
                (None, None) => (w_px, h_px),
            };
            image_size_pt = Some((width_pt, height_pt));
            text = file.to_string_lossy().into_owned();
            let mut spec = overlay::OverlaySpec::image(
                ImageStamp::with_image(width_pt, height_pt, image),
                overlay::Placement::new(anchor),
                job.opacity / 100.0,
            );
            spec.pages = overlay::PageSelection::Indices(selection);
            spec
        }
        WatermarkContent::HeaderFooter {
            header,
            footer,
            margin_mm,
        } => {
            let mut block = HeaderFooterSpec::new();
            block.header = header.clone();
            block.footer = footer.clone();
            block.font_size = job.font_size;
            block.colour = Rgb::grey(60);
            block.margin_mm = *margin_mm;
            let mut spec = overlay::OverlaySpec::header_footer(block, job.opacity / 100.0);
            spec.pages = overlay::PageSelection::Indices(selection);
            spec
        }
        WatermarkContent::Bates {
            prefix,
            suffix,
            width,
            start_at,
        } => {
            let mut bates_spec =
                overlay::BatesSpec::new(prefix.clone(), *width, *start_at)
                    .map_err(|reason| Failure::usage(reason))?;
            bates_spec.suffix = suffix.clone();
            bates_spec.font_size = job.font_size;
            let number = match bates {
                Some(counter) => counter.number_spec(&bates_spec),
                None => bates_spec.number_spec(),
            };
            text = bates_spec.format(number.start_at);
            highest_page = selected.iter().copied().max();
            let mut spec = overlay::OverlaySpec::number(
                number,
                overlay::Placement::new(anchor),
                job.opacity / 100.0,
            );
            spec.pages = overlay::PageSelection::Indices(selection);
            spec
        }
    };

    Ok(ResolvedWatermark {
        overlays: vec![overlay_spec],
        date,
        date_from_clock,
        text,
        image_size_pt,
        pages: selected
            .iter()
            .map(|index| one_based(*index as usize))
            .collect(),
        highest_page,
    })
}

pub fn run(args: &WatermarkArgs) -> CommandResult {
    let job = args.job();

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());
    let resolved = resolve(&job, page_count, None)?;

    let materialisation = Materialisation {
        overlays: resolved.overlays.clone(),
        date: resolved.date.clone(),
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

    let mode = match &job.content {
        WatermarkContent::Text(_) => "text",
        WatermarkContent::Stamp { .. } => "stamp",
        WatermarkContent::Image { .. } => "image",
        WatermarkContent::HeaderFooter { .. } => "header-footer",
        WatermarkContent::Bates { .. } => "bates",
    };
    let stamp = match &job.content {
        WatermarkContent::Stamp { kind, .. } => Some(kind.clone()),
        _ => None,
    };
    let image = match &job.content {
        WatermarkContent::Image { file, .. } => Some(file.to_string_lossy().into_owned()),
        _ => None,
    };
    let bates = match &job.content {
        WatermarkContent::Bates {
            prefix,
            suffix,
            width,
            start_at,
        } => Some(BatesReport {
            prefix: prefix.clone(),
            suffix: suffix.clone(),
            width: *width,
            start_at: *start_at,
        }),
        _ => None,
    };
    let header_footer = match &job.content {
        WatermarkContent::HeaderFooter {
            header,
            footer,
            margin_mm,
        } => Some(HeaderFooterReport {
            header_left: header[0].clone(),
            header_centre: header[1].clone(),
            header_right: header[2].clone(),
            footer_left: footer[0].clone(),
            footer_centre: footer[1].clone(),
            footer_right: footer[2].clone(),
            margin_mm: *margin_mm,
        }),
        _ => None,
    };

    let report = WatermarkReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        mode: mode.to_string(),
        text: resolved.text.clone(),
        anchor: job.anchor.clone(),
        opacity_percent: job.opacity,
        font_size: job.font_size,
        pages: resolved.pages.clone(),
        stamp,
        image,
        image_width_pt: resolved.image_size_pt.map(|(width, _)| width),
        image_height_pt: resolved.image_size_pt.map(|(_, height)| height),
        bates,
        header_footer,
        date: if resolved.date.is_empty() {
            None
        } else {
            Some(resolved.date.clone())
        },
        date_from_clock: resolved.date_from_clock,
        written: written.is_some(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
