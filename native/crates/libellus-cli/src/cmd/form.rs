//! `form <file> --add … --fill … --calc … -o <out>` and `form --detect` —
//! FR-102, FR-103, FR-104.
//!
//! Creation, filling and calculation all go through the single write path as
//! three lists on `Materialisation`, in that order. Detection binds the
//! renderer only to read the FR-92 paragraph model; it writes nothing until
//! the caller selects candidate ids, and the selected boxes become text fields
//! with names derived from their labels.

use std::collections::BTreeSet;

use libellus_core::layout as model;
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::source::SourceKey;
use libellus_core::traits::PageRasterizer;
use libellus_core::{
    CalcSpec, ErrorCode, FieldCandidate, FieldFill, FieldKind, FieldSpec, PdfRect,
    FIELD_DETECTION_LIMITATION, FORM_LIMITATION,
};
use libellus_render::Renderer;

use crate::args::FormArgs;
use crate::cmd::{
    at_page, parse, parse_page_spec, read_bytes, render_unavailable_error, write_model,
};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, Failure, FieldCandidateReport, FormDetectReport, FormFieldReport,
    FormRunReport, REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, CommandResult, EngineError};

pub fn run(args: &FormArgs) -> CommandResult {
    if args.detect {
        return detect_run(args);
    }
    write_run(args)
}

fn write_run(args: &FormArgs) -> CommandResult {
    let output = args
        .output
        .as_ref()
        .ok_or_else(|| Failure::usage("form needs -o <out>."))?;

    let adds: Vec<FieldSpec> = match &args.add {
        Some(add) => vec![FieldSpec {
            page: add.page,
            name: add.name.clone(),
            kind: add.kind,
            rect: PdfRect::new(add.rect[0], add.rect[1], add.rect[2], add.rect[3]),
            value: add.value.clone(),
            options: add.options.clone(),
            font_size: add.font_size,
            submit_url: add.submit_url.clone(),
        }],
        None => Vec::new(),
    };
    let fills: Vec<FieldFill> = args
        .fills
        .iter()
        .map(|(name, value)| FieldFill {
            name: name.clone(),
            value: value.clone(),
        })
        .collect();
    let calcs: Vec<CalcSpec> = args
        .calcs
        .iter()
        .map(|notation| CalcSpec {
            notation: notation.clone(),
        })
        .collect();
    let materialisation = Materialisation {
        form_adds: adds,
        form_fills: fills,
        form_calcs: calcs,
        ..Materialisation::default()
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let written = write_model(
        &model,
        context.store_mut(),
        output,
        args.force,
        &materialisation,
    )?;
    let fields: Vec<FormFieldReport> = materialisation
        .form_reports
        .borrow()
        .iter()
        .map(FormFieldReport::of)
        .collect();
    let actual = written
        .as_ref()
        .map(|written| written.path.clone())
        .unwrap_or_else(|| output.to_string_lossy().into_owned());

    let report = FormRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: actual,
        fields,
        written: written.is_some(),
        limitation: FORM_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn detect_run(args: &FormArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let page_count = count_as_u32(parse(&bytes)?.page_count());
    let selection: Vec<u32> = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };
    if selection.is_empty() {
        return Err(Failure::engine(
            EngineError::new(ErrorCode::EmptyPlan)
                .with_message("The document has no pages, so there is nothing to detect."),
        ));
    }

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), &bytes, None)?;

    let mut layouts = Vec::with_capacity(selection.len());
    let mut widths = Vec::with_capacity(selection.len());
    let mut pages = Vec::with_capacity(selection.len());
    for index in &selection {
        let layout = model::page(&renderer, &key, *index)
            .map_err(|error| at_page(error, *index as usize))?;
        let info = renderer
            .page_box(&key, *index)
            .map_err(|error| at_page(error, *index as usize))?;
        layouts.push(layout);
        widths.push(info.width_pt);
        pages.push(one_based(*index as usize));
    }
    let candidates = libellus_core::detect_fields(&layouts, &widths);
    let source_path = args.input.to_string_lossy().into_owned();

    let Some(ids) = &args.select else {
        let report = FormDetectReport {
            schema_version: REPORT_SCHEMA_VERSION,
            source: source_path,
            mode: "dry-run".to_string(),
            output: None,
            pages,
            candidates: candidates.iter().map(FieldCandidateReport::of).collect(),
            selected: Vec::new(),
            limitation: FIELD_DETECTION_LIMITATION.to_string(),
        };
        return if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        };
    };

    let mut selected: Vec<FieldCandidate> = Vec::with_capacity(ids.len());
    for id in ids {
        let candidate = candidates
            .iter()
            .find(|candidate| candidate.id == *id)
            .ok_or_else(|| {
                Failure::usage(format!(
                    "form --detect has no candidate id {id}. Run --detect to see the numbers."
                ))
            })?;
        selected.push(candidate.clone());
    }
    let output = args.output.as_ref().ok_or_else(|| {
        Failure::usage("form --detect --select needs -o <out>; it never overwrites its input.")
    })?;

    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut specs = Vec::with_capacity(selected.len());
    for candidate in &selected {
        let base = field_name_from_label(&candidate.label);
        let mut name = base.clone();
        let mut suffix = 2u32;
        while !used.insert(name.clone()) {
            name = format!("{base}_{suffix}");
            suffix = suffix.saturating_add(1);
        }
        specs.push(FieldSpec {
            page: candidate.page,
            name,
            kind: FieldKind::Text,
            rect: candidate.box_,
            value: None,
            options: Vec::new(),
            font_size: 0.0,
            submit_url: None,
        });
    }
    let materialisation = Materialisation {
        form_adds: specs,
        ..Materialisation::default()
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);
    let written = write_model(
        &model,
        context.store_mut(),
        output,
        args.force,
        &materialisation,
    )?;
    let actual = written
        .as_ref()
        .map(|written| written.path.clone())
        .unwrap_or_else(|| output.to_string_lossy().into_owned());

    let report = FormDetectReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: source_path,
        mode: "apply".to_string(),
        output: Some(actual),
        pages,
        candidates: candidates.iter().map(FieldCandidateReport::of).collect(),
        selected: selected.iter().map(FieldCandidateReport::of).collect(),
        limitation: FIELD_DETECTION_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

/// A label becomes a field name: ASCII letters and digits kept, everything
/// else collapsed to `_`, and a name that would be empty becomes `field`.
fn field_name_from_label(label: &str) -> String {
    let mut out = String::new();
    let mut last_underscore = false;
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_underscore = false;
        } else if !last_underscore && !out.is_empty() {
            out.push('_');
            last_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "field".to_string()
    } else {
        out
    }
}
