//! `action run plan.json --files a.pdf b.pdf` and `action record plan.json
//! --step …` — FR-71.
//!
//! A recorded action is an [`ActionPlan`]: an ordered list of operations and
//! their parameters, and nothing else. `action record` serialises that type and
//! `action run` deserialises the same type, so the two shapes cannot disagree —
//! there is one struct and one field list. The plan carries no file names (the
//! files are given to `run --files`) and no secret (none of the four operations
//! takes a password), and a parameter that names a file must not be an absolute
//! path, so a plan recorded on one machine cannot point at that machine.
//!
//! Replay uses the batch executor in `cmd::batch`, one operation after another
//! per file, with the intermediate PDFs in a scratch directory. Only the last
//! operation writes into the output directory, and every step still goes
//! through the single write path.

use std::path::{Path, PathBuf};

use libellus_core::error::ErrorCode;
use libellus_core::pdf::atomic::{write as write_bytes, CollisionPolicy};

use crate::args::{ActionRecordArgs, ActionRunArgs, WatermarkContent, WatermarkJobSpec};
use crate::cmd::batch::{apply, output_name, BatchJob, BatchState};
use crate::cmd::read_bytes;
use crate::context::Scratch;
use crate::output::{
    emit_json, emit_text, ActionOperation, ActionPlan, ActionRecordReport, ActionReport,
    BatchFileReport, Failure, ACTION_LIMITATION, REPORT_SCHEMA_VERSION,
};
use crate::{count_as_u32, CommandResult, EngineError};

pub fn run(args: &ActionRunArgs) -> CommandResult {
    let plan_bytes = read_bytes(&args.plan)?;
    let plan: ActionPlan = serde_json::from_slice(&plan_bytes).map_err(|error| {
        Failure::engine(
            EngineError::new(ErrorCode::InvalidPlan)
                .with_message("The action plan could not be read as JSON.")
                .with_detail(error.to_string()),
        )
    })?;
    let jobs = validated_jobs(&plan)?;

    let out_dir = args.out.clone().unwrap_or_else(|| PathBuf::from("."));
    if let Err(error) = std::fs::create_dir_all(&out_dir) {
        return Err(Failure::from(error));
    }
    let scratch = Scratch::create()?;

    let mut results: Vec<BatchFileReport> = Vec::new();
    for input in &args.files {
        match run_sequence(&jobs, input, &out_dir, &scratch, args.force) {
            Ok((output, note)) => results.push(BatchFileReport::ok(input, output, note)),
            Err(failure) => results.push(BatchFileReport::failed(input, &failure)),
        }
    }

    let succeeded = results.iter().filter(|result| result.is_ok()).count();
    let failed = results.len().saturating_sub(succeeded);
    let report = ActionReport {
        schema_version: REPORT_SCHEMA_VERSION,
        plan: args.plan.to_string_lossy().into_owned(),
        operations: jobs.iter().map(|job| job.name().to_string()).collect(),
        out_dir: out_dir.to_string_lossy().into_owned(),
        total: count_as_u32(args.files.len()),
        succeeded: count_as_u32(succeeded),
        failed: count_as_u32(failed),
        results,
        limitation: ACTION_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

pub fn record(args: &ActionRecordArgs) -> CommandResult {
    let plan = ActionPlan {
        schema_version: REPORT_SCHEMA_VERSION,
        operations: args.operations.clone(),
    };
    // The same rules `action run` applies, so a plan this command writes is a
    // plan `run` accepts.
    let _jobs = validated_jobs(&plan)?;

    let bytes = match serde_json::to_vec_pretty(&plan) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Err(Failure::engine(
                EngineError::new(ErrorCode::Internal)
                    .with_message("The action plan could not be written as JSON.")
                    .with_detail(error.to_string()),
            ))
        }
    };
    let policy = if args.force {
        CollisionPolicy::Replace
    } else {
        CollisionPolicy::KeepBoth
    };
    let written = write_bytes(&args.plan, &bytes, policy)?.ok_or_else(|| {
        Failure::engine(
            EngineError::new(ErrorCode::Internal)
                .with_message("No output path was resolved for the action plan."),
        )
    })?;

    let report = ActionRecordReport {
        schema_version: REPORT_SCHEMA_VERSION,
        plan: written.path.to_string_lossy().into_owned(),
        operations: plan
            .operations
            .iter()
            .map(|operation| operation.name().to_string())
            .collect(),
        written: true,
        limitation: ACTION_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn invalid_plan(message: String) -> Failure {
    Failure::engine(
        EngineError::new(ErrorCode::InvalidPlan)
            .with_message(message)
            .with_detail("action plan rejected"),
    )
}

/// Validates the plan and turns each operation into the executor's own job
/// type, so the validation lives in [`BatchJob`] and nowhere else.
fn validated_jobs(plan: &ActionPlan) -> Result<Vec<BatchJob>, Failure> {
    if plan.schema_version != REPORT_SCHEMA_VERSION {
        return Err(invalid_plan(format!(
            "The action plan declares schemaVersion {}, and this build reads {}.",
            plan.schema_version, REPORT_SCHEMA_VERSION
        )));
    }
    if plan.operations.is_empty() {
        return Err(invalid_plan(
            "The action plan has no operations.".to_string(),
        ));
    }

    let mut jobs = Vec::with_capacity(plan.operations.len());
    for (index, operation) in plan.operations.iter().enumerate() {
        if let Some(parameter) = operation.file_parameter() {
            if ActionOperation::names_absolute_path(parameter) {
                return Err(invalid_plan(format!(
                    "Operation {} ({}) names an absolute path `{parameter}`. An action plan carries parameters only, never a path from the recording machine.",
                    index + 1,
                    operation.name()
                )));
            }
        }
        let job = job_from_operation(operation).map_err(|reason| {
            invalid_plan(format!(
                "Operation {} ({}) is not valid: {reason}",
                index + 1,
                operation.name()
            ))
        })?;
        jobs.push(job);
    }

    // Convert writes a non-PDF package, so a later PDF operation could not read
    // what it produced.
    for (index, job) in jobs.iter().enumerate() {
        if matches!(job, BatchJob::Convert { .. }) && index + 1 != jobs.len() {
            return Err(invalid_plan(format!(
                "Operation {} (convert) produces a non-PDF file, so it must be the last operation.",
                index + 1
            )));
        }
    }

    Ok(jobs)
}

fn job_from_operation(operation: &ActionOperation) -> Result<BatchJob, String> {
    match operation {
        ActionOperation::Watermark {
            text,
            anchor,
            opacity,
            font_size,
            pages,
        } => BatchJob::watermark(WatermarkJobSpec {
            content: WatermarkContent::Text(text.clone()),
            anchor: anchor.clone(),
            opacity: *opacity,
            font_size: *font_size,
            pages: pages.clone(),
            date: None,
        }),
        ActionOperation::Compress {
            preset,
            image_quality,
        } => BatchJob::compress(preset, *image_quality),
        ActionOperation::Convert { format, dpi } => BatchJob::convert(format, *dpi),
        ActionOperation::Ocr {
            page,
            font_file,
            font,
            show_layer,
        } => BatchJob::ocr(*page, PathBuf::from(font_file), font, *show_layer),
    }
}

/// Runs every operation on one input, each step reading the previous step's
/// output. Intermediate files live in the scratch directory; the last step
/// writes into `out_dir`.
fn run_sequence(
    jobs: &[BatchJob],
    input: &Path,
    out_dir: &Path,
    scratch: &Scratch,
    force: bool,
) -> Result<(String, String), Failure> {
    let mut current = input.to_path_buf();
    let mut last_output = String::new();
    let mut notes: Vec<String> = Vec::new();

    for (index, job) in jobs.iter().enumerate() {
        let is_last = index + 1 == jobs.len();
        let dest = if is_last {
            out_dir.join(output_name(input, job.extension()))
        } else {
            let stem = input
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .filter(|stem| !stem.is_empty())
                .unwrap_or_else(|| "output".to_string());
            scratch
                .path()
                .join(format!("{stem}-{index}.{}", job.extension()))
        };
        // An intermediate file is ours and is replaced; the final one obeys
        // the command's collision policy. Each step owns its own state: a
        // recorded watermark is plain text, so nothing carries across steps.
        let mut state = BatchState::for_job(job);
        let outcome = apply(
            job,
            &current,
            &dest,
            if is_last { force } else { true },
            &mut state,
        )
        .map_err(|failure| step_failure(index, job, failure))?;
        notes.push(format!("{}: {}", job.name(), outcome.note));
        last_output = outcome.output;
        current = PathBuf::from(&last_output);
    }

    Ok((last_output, notes.join("; ")))
}

/// Keeps the engine's code and message, and records which step failed.
fn step_failure(index: usize, job: &BatchJob, failure: Failure) -> Failure {
    match failure {
        Failure::Engine(error) => {
            let detail = match &error.detail {
                Some(detail) => format!("step {} ({}) failed; {detail}", index + 1, job.name()),
                None => format!("step {} ({}) failed", index + 1, job.name()),
            };
            Failure::engine(error.with_detail(detail))
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(operations: Vec<ActionOperation>) -> ActionPlan {
        ActionPlan {
            schema_version: REPORT_SCHEMA_VERSION,
            operations,
        }
    }

    #[test]
    fn a_plan_with_no_operations_is_refused() {
        let failure = validated_jobs(&plan(Vec::new())).err();
        match failure {
            Some(Failure::Engine(error)) => assert_eq!(error.code, ErrorCode::InvalidPlan),
            _ => panic!("an empty plan must be refused"),
        }
    }

    #[test]
    fn a_plan_from_another_schema_version_is_refused() {
        let mut p = plan(vec![ActionOperation::Compress {
            preset: "web".to_string(),
            image_quality: None,
        }]);
        p.schema_version = REPORT_SCHEMA_VERSION + 1;
        assert!(validated_jobs(&p).is_err());
    }

    #[test]
    fn a_plan_that_names_an_absolute_path_is_refused() {
        let p = plan(vec![ActionOperation::Ocr {
            page: 1,
            font_file: "/home/ana/face.ttf".to_string(),
            font: "Face".to_string(),
            show_layer: false,
        }]);
        let failure = validated_jobs(&p).err();
        match failure {
            Some(Failure::Engine(error)) => {
                assert_eq!(error.code, ErrorCode::InvalidPlan);
                assert!(error.message.contains("absolute path"));
            }
            _ => panic!("an absolute path must be refused"),
        }
    }

    #[test]
    fn convert_must_be_the_last_operation() {
        let p = plan(vec![
            ActionOperation::Convert {
                format: "pptx".to_string(),
                dpi: 150,
            },
            ActionOperation::Compress {
                preset: "web".to_string(),
                image_quality: None,
            },
        ]);
        assert!(validated_jobs(&p).is_err());

        let ok = plan(vec![
            ActionOperation::Compress {
                preset: "web".to_string(),
                image_quality: None,
            },
            ActionOperation::Convert {
                format: "pptx".to_string(),
                dpi: 150,
            },
        ]);
        let jobs = validated_jobs(&ok).expect("convert last is valid");
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[1].name(), "convert");
    }

    #[test]
    fn a_plan_with_an_invalid_parameter_is_refused_by_the_job_constructors() {
        let p = plan(vec![ActionOperation::Watermark {
            text: "DRAFT".to_string(),
            anchor: "nowhere".to_string(),
            opacity: 20.0,
            font_size: 24.0,
            pages: None,
        }]);
        assert!(validated_jobs(&p).is_err());
    }
}
