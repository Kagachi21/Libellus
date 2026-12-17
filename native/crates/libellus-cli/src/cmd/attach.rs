//! `attach add <file> --file <path> -o <out>`,
//! `attach extract <file> --name <name> -o <out>`,
//! `attach list <file>` — portfolio attachments (FR-63).
//!
//! `add` goes through the single write path; `extract` writes the decoded bytes
//! through the shared atomic byte writer with the usual collision policy; `list`
//! reads only and writes nothing. Extraction is byte-identical or refused: a
//! stream whose filter this build cannot reverse is an error, not a truncated
//! file.

use std::path::Path;

use libellus_core::error::ErrorCode;
use libellus_core::import::{extract_attachment, list_attachments, Attachment};
use libellus_core::pdf::atomic::{write as write_bytes, CollisionPolicy};
use libellus_core::pdf::save::Materialisation;
use libellus_core::{identity, PORTFOLIO_LIMITATION};

use crate::args::{AttachArgs, AttachMode};
use crate::cmd::{parse, read_bytes, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, AttachRunReport, AttachmentItemReport, AttachmentsReport, Failure,
    REPORT_SCHEMA_VERSION,
};
use crate::{CommandResult, EngineError};

pub fn run(args: &AttachArgs) -> CommandResult {
    match args.mode {
        AttachMode::Add => add(args),
        AttachMode::Extract => extract(args),
        AttachMode::List => list(args),
    }
}

fn add(args: &AttachArgs) -> CommandResult {
    let path = match &args.file {
        Some(path) => path,
        None => return Err(Failure::usage("attach add needs --file <path>.")),
    };
    let output_path = match &args.output {
        Some(path) => path,
        None => return Err(Failure::usage("attach add needs -o <out>.")),
    };
    let name = match path.file_name().and_then(|name| name.to_str()) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => {
            return Err(Failure::usage(format!(
                "{} has no file name to use as the attachment name.",
                path.display()
            )))
        }
    };
    let bytes = read_bytes(path)?;

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);

    let materialisation = Materialisation {
        attachments: vec![Attachment {
            name: name.clone(),
            bytes: bytes.clone(),
        }],
        ..Materialisation::default()
    };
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

    // Read the attachment list back from the written file so the report
    // describes what is in the output, not what was asked for.
    let attachments = match read_bytes(Path::new(&output)) {
        Ok(bytes) => match parse(&bytes) {
            Ok(context) => list_attachments(&context.doc)
                .iter()
                .map(AttachmentItemReport::of)
                .collect(),
            Err(_) => Vec::new(),
        },
        Err(_) => Vec::new(),
    };

    let report = AttachRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        action: "add".to_string(),
        input: args.input.to_string_lossy().to_string(),
        output,
        name,
        bytes: bytes.len() as u64,
        written: written.is_some(),
        attachments,
        limitation: PORTFOLIO_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn extract(args: &AttachArgs) -> CommandResult {
    let name = match &args.name {
        Some(name) => name.clone(),
        None => return Err(Failure::usage("attach extract needs --name <name>.")),
    };
    let output_path = match &args.output {
        Some(path) => path,
        None => return Err(Failure::usage("attach extract needs -o <out>.")),
    };

    let bytes = read_bytes(&args.input)?;
    let context = parse(&bytes)?;
    let extracted = extract_attachment(&context.doc, &name)?;

    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let written = write_bytes(output_path, &extracted, policy)?.ok_or_else(|| {
        Failure::engine(
            EngineError::new(ErrorCode::Internal)
                .with_message("No output path was resolved for the extracted attachment."),
        )
    })?;

    let report = AttachRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        action: "extract".to_string(),
        input: args.input.to_string_lossy().to_string(),
        output: written.path.to_string_lossy().to_string(),
        name,
        bytes: extracted.len() as u64,
        written: true,
        attachments: Vec::new(),
        limitation: PORTFOLIO_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn list(args: &AttachArgs) -> CommandResult {
    let bytes = read_bytes(&args.input)?;
    let context = parse(&bytes)?;
    let items = list_attachments(&context.doc)
        .iter()
        .map(AttachmentItemReport::of)
        .collect();
    let report = AttachmentsReport {
        schema_version: REPORT_SCHEMA_VERSION,
        path: args.input.to_string_lossy().to_string(),
        items,
        limitation: PORTFOLIO_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
