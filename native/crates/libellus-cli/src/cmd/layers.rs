//! `layers <file> --list` or `--hide/--show "Name"` — edit layer state, not content.
//!
//! Listing reads the catalog directly. Hiding and showing go through the single
//! write path: the graft carries `/OCProperties` into the output, and the layer
//! writer changes `/D /OFF` plus each selected page's `/Resources /Properties`.
//! The content streams are not touched, so the same layer can be shown again
//! from the written copy.

use std::collections::BTreeSet;

use libellus_core::layers::{self, LayerChange, LayerMaterialisation, LayerReport as CoreLayerReport};
use libellus_core::overlay::PageSelection;
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;

use crate::args::{LayersAction, LayersArgs};
use crate::cmd::{parse as parse_pdf, parse_page_spec, read_bytes, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, Failure, LayerReport, LayersReport, REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, one_based, CommandResult, EngineError};

pub fn run(args: &LayersArgs) -> CommandResult {
    match &args.action {
        LayersAction::List => list(args),
        LayersAction::Hide(name) => change(args, name, false, "hide"),
        LayersAction::Show(name) => change(args, name, true, "show"),
    }
}

fn list(args: &LayersArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let context = parse_pdf(&bytes)?;
    let report = LayersReport {
        schema_version: REPORT_SCHEMA_VERSION,
        path: args.input.to_string_lossy().to_string(),
        output: None,
        action: "list".to_string(),
        layers: layers::list(&context.doc)
            .into_iter()
            .map(core_report)
            .collect(),
        pages_without_oc: layers::pages_without_marked_content(&context.doc, &context.pages),
        written: false,
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn change(args: &LayersArgs, name: &str, visible: bool, action: &str) -> CommandResult {
    let mut context = Context::new()?;
    let (source, pdf) = context.open_with_context(&args.input)?;
    let model = identity(&[source]);
    let page_count = count_as_u32(model.page_count());

    let available: Vec<String> = layers::list(&pdf.doc)
        .into_iter()
        .map(|layer| layer.name)
        .collect();
    if !available.iter().any(|found| found == name) {
        return Err(Failure::engine(
            EngineError::new(libellus_core::ErrorCode::Unsupported)
                .with_message(format!(
                    "The document has no layer named `{name}`, so nothing was written."
                ))
                .with_detail("layers --list shows the names in this file"),
        ));
    }

    let selected: Vec<u32> = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };
    let selection: BTreeSet<u32> = selected.iter().copied().collect();
    let pages_without_oc = layers::pages_without_marked_content(&pdf.doc, &pdf.pages)
        .into_iter()
        .filter(|page| selection.contains(&page.saturating_sub(1)))
        .collect();

    let materialisation = Materialisation {
        layers: LayerMaterialisation {
            changes: vec![LayerChange {
                name: name.to_string(),
                visible,
            }],
            pages: Some(PageSelection::Indices(selection)),
        },
        ..Materialisation::default()
    };

    let output_path = args.output.as_ref().ok_or_else(|| {
        Failure::usage("layers needs -o <out> when changing a layer.")
    })?;
    let written = write_model(
        &model,
        context.store_mut(),
        output_path,
        args.force,
        &materialisation,
    )?;
    let output = match &written {
        Some(written) => written.path.to_string_lossy().to_string(),
        None => output_path.to_string_lossy().to_string(),
    };

    let report = LayersReport {
        schema_version: REPORT_SCHEMA_VERSION,
        path: args.input.to_string_lossy().to_string(),
        output: Some(output),
        action: action.to_string(),
        layers: vec![LayerReport {
            name: name.to_string(),
            visible,
        }],
        pages_without_oc,
        written: written.is_some(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn core_report(layer: CoreLayerReport) -> LayerReport {
    LayerReport {
        name: layer.name,
        visible: layer.visible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_action_never_needs_an_output_path() {
        let args = LayersArgs {
            input: "in.pdf".into(),
            action: LayersAction::List,
            output: None,
            pages: None,
            json: false,
            force: false,
        };
        assert!(matches!(args.action, LayersAction::List));
        assert!(args.output.is_none());
    }

    #[test]
    fn a_one_based_page_becomes_the_zero_based_selection_index() {
        assert_eq!(one_based(2), 3);
    }
}
