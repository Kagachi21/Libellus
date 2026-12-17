//! Batch and optimisation tools: compress and split.
//!
//! Invariant this module protects: **a cancelled or failed batch leaves nothing
//! behind.** Every output is written through `atomic`, partial outputs are deleted
//! when a batch is cancelled, and per-file failures are returned as *values* so a
//! 20-file split that fails on one file still reports the other nineteen (PRD E-3).
//!
//! Compression additionally guarantees it never writes to a file it read: a
//! destination equal to any source path is refused before any work is done.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::commands::plan::same_path;
use crate::commands::run_blocking;
use crate::error::{AppError, ErrorCode};
use crate::jobs::{self, Progress};
use crate::pdf::plan::{Collision, PlanDoc, Segment};
use crate::pdf::{atomic, compress, graft, meta};
use crate::state::AppState;

/// The result of a compression attempt. Mirrors `CompressOutcome` in types.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressOutcome {
    pub path: String,
    pub before_bytes: u64,
    pub after_bytes: u64,
    /// False when nothing was written because the result was not smaller.
    pub written: bool,
}

/// The result of one output file. Mirrors `FileResult` in types.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileResult {
    pub path: String,
    pub filename: String,
    pub ok: bool,
    pub code: Option<String>,
    pub message: Option<String>,
    pub bytes_written: u64,
}

/// The result of a split. Mirrors `SplitOutcome` in types.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitOutcome {
    pub dest_dir: String,
    pub results: Vec<FileResult>,
    pub cancelled: bool,
}

/// Recompresses the document's streams and writes the result if it is smaller.
///
/// An identity plan is optimised in place; any other plan is grafted first and
/// then optimised. Both paths share the same no-op guard and the same atomic
/// write, which is what stops "compress" from ever producing a larger file.
#[tauri::command(rename_all = "camelCase")]
pub async fn compress_pdf(
    app: AppHandle,
    plan: PlanDoc,
    dest_path: String,
    on_collision: Collision,
) -> Result<CompressOutcome, AppError> {
    run_blocking(move || compress_plan(&app, &plan, &dest_path, on_collision)).await
}

fn compress_plan(
    app: &AppHandle,
    plan: &PlanDoc,
    dest_path: &str,
    on_collision: Collision,
) -> Result<CompressOutcome, AppError> {
    plan.validate()?;

    let destination = PathBuf::from(dest_path);
    for source in &plan.sources {
        if same_path(&destination, Path::new(&source.path)) {
            return Err(AppError::invalid_plan(
                "Compress never writes to the file it read. Choose another name.",
                Some(String::from(dest_path)),
            ));
        }
    }

    let state = app.state::<AppState>();
    let job_id = jobs::new_job_id();
    let cancel_flag = jobs::register(state.job_table(), &job_id);
    let mut progress = Progress::new(app.clone(), &job_id, 1);

    let result = (|| -> Result<CompressOutcome, AppError> {
        let identity = compress::is_identity(plan);

        let (documents, before_bytes) = {
            let store = state.sources()?;
            let documents = graft::load_sources(plan, &store)?;
            let before = if identity {
                store.size_of(&plan.sources[0].key).unwrap_or(0)
            } else {
                0
            };
            (documents, before)
        };

        progress.report("optimising", 0);

        let (after, before_bytes) = if identity {
            let mut document = documents.into_values().next().ok_or_else(|| {
                AppError::internal("The source document could not be loaded.", None)
            })?;
            let producer = meta::producer_of(&document);
            meta::apply_draft(&mut document, &plan.metadata, producer.as_deref());
            let produced = compress::compress_document(&mut document)?;
            (produced, before_bytes)
        } else {
            let mut document = graft::graft_plan(
                plan,
                &documents,
                &|| cancel_flag.load(Ordering::SeqCst),
                |_, _| {},
            )?;
            // The baseline for a rebuilt document is its own uncompressed
            // serialisation, because there is no single input file whose size it
            // could be compared against.
            let baseline = compress::serialise(&mut document)?;
            let baseline_bytes = baseline.len() as u64;
            let produced = compress::compress_document(&mut document)?;
            (produced, baseline_bytes)
        };

        if cancel_flag.load(Ordering::SeqCst) {
            return Err(AppError::cancelled());
        }

        let after_bytes = after.len() as u64;
        if after_bytes >= before_bytes {
            return Err(AppError::no_reduction(
                "No reduction possible. Nothing was changed.",
                Some(crate::pdf::describe_bytes(before_bytes)),
            ));
        }

        let target = atomic::resolve(&destination, on_collision);
        if target.is_skip() {
            return Ok(CompressOutcome {
                path: target.path().display().to_string(),
                before_bytes,
                after_bytes,
                written: false,
            });
        }

        progress.report("writing", 1);
        let written = atomic::write_bytes_atomic(target.path(), &after)?;

        Ok(CompressOutcome {
            path: target.path().display().to_string(),
            before_bytes,
            after_bytes: written,
            written: true,
        })
    })();

    progress.finish(&result);
    jobs::retire(state.job_table(), &job_id);

    result
}

/// Writes one file per segment into `destDir`.
///
/// Sources are parsed once and every subset is grafted from that in-memory parse,
/// which is what keeps 20 outputs inside the M8 budget. Cancellation deletes the
/// outputs already written and reports them as removed rather than as successes.
#[tauri::command(rename_all = "camelCase")]
pub async fn split_plan_to_dir(
    app: AppHandle,
    plan: PlanDoc,
    dest_dir: String,
    segments: Vec<Segment>,
    on_collision: Collision,
) -> Result<SplitOutcome, AppError> {
    run_blocking(move || {
        split_plan(&app, &plan, &dest_dir, &segments, on_collision)
    })
    .await
}

fn split_plan(
    app: &AppHandle,
    plan: &PlanDoc,
    dest_dir: &str,
    segments: &[Segment],
    on_collision: Collision,
) -> Result<SplitOutcome, AppError> {
    plan.validate()?;
    plan.validate_segments(segments)?;

    let directory = PathBuf::from(dest_dir);
    if !directory.is_dir() {
        return Err(AppError::io(
            "The destination folder does not exist.",
            Some(String::from(dest_dir)),
        ));
    }

    let state = app.state::<AppState>();
    let job_id = jobs::new_job_id();
    let cancel_flag = jobs::register(state.job_table(), &job_id);
    let mut progress = Progress::new(app.clone(), &job_id, segments.len() as u32);

    let result = (|| -> Result<SplitOutcome, AppError> {
        let documents = {
            let store = state.sources()?;
            graft::load_sources(plan, &store)?
        };

        let mut results: Vec<FileResult> = Vec::with_capacity(segments.len());
        let mut written_paths: Vec<PathBuf> = Vec::new();
        let mut cancelled = false;

        for (index, segment) in segments.iter().enumerate() {
            if cancel_flag.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }

            let filename = with_pdf_extension(&segment.filename);
            let destination = directory.join(&filename);

            let outcome = write_segment(
                plan,
                &documents,
                segment,
                &destination,
                &filename,
                on_collision,
                &cancel_flag,
            );

            match outcome {
                Ok((file_result, created_path)) => {
                    if let Some(path) = created_path {
                        written_paths.push(path);
                    }
                    results.push(file_result);
                }
                Err(error) => {
                    if error.is_cancelled() {
                        cancelled = true;
                        break;
                    }
                    results.push(FileResult {
                        path: destination.display().to_string(),
                        filename,
                        ok: false,
                        code: Some(String::from(error.code.as_str())),
                        message: Some(error.message),
                        bytes_written: 0,
                    });
                }
            }

            progress.report("writing", index as u32 + 1);
        }

        if cancelled {
            for path in &written_paths {
                let _ = std::fs::remove_file(path);
            }
            for file_result in &mut results {
                if file_result.ok && file_result.bytes_written > 0 {
                    file_result.ok = false;
                    file_result.code = Some(String::from(ErrorCode::Cancelled.as_str()));
                    file_result.message = Some(String::from(
                        "Removed because the batch was cancelled.",
                    ));
                    file_result.bytes_written = 0;
                }
            }
        }

        Ok(SplitOutcome {
            dest_dir: String::from(dest_dir),
            results,
            cancelled,
        })
    })();

    let terminal = match &result {
        Ok(outcome) if outcome.cancelled => Err(AppError::cancelled()),
        Ok(_) => Ok(()),
        Err(error) => Err(error.clone()),
    };
    progress.finish(&terminal);
    jobs::retire(state.job_table(), &job_id);

    result
}

fn write_segment(
    plan: &PlanDoc,
    documents: &std::collections::HashMap<String, lopdf::Document>,
    segment: &Segment,
    destination: &Path,
    filename: &str,
    on_collision: Collision,
    cancel_flag: &AtomicBool,
) -> Result<(FileResult, Option<PathBuf>), AppError> {
    let target = atomic::resolve(destination, on_collision);
    if target.is_skip() {
        return Ok((
            FileResult {
                path: target.path().display().to_string(),
                filename: String::from(filename),
                ok: true,
                code: None,
                message: Some(String::from("An existing file was kept.")),
                bytes_written: 0,
            },
            None,
        ));
    }

    // Only a file this batch created may be removed on cancellation. A `replace`
    // overwrote something that belonged to the user, and `keepBoth` resolved to a
    // new name precisely because the requested name was already taken.
    let existed_before = target.path().exists();

    let subset = plan.subset(segment.start, segment.end)?;
    let mut document = graft::graft_plan(
        &subset,
        documents,
        &|| cancel_flag.load(Ordering::SeqCst),
        |_, _| {},
    )?;

    let bytes_written = atomic::write_with_temp(target.path(), |file| {
        document.save_to(&mut *file).map_err(|error| {
            AppError::internal("The document could not be written.", Some(error.to_string()))
        })
    })?;

    let created = if existed_before {
        None
    } else {
        Some(target.path().to_path_buf())
    };

    Ok((
        FileResult {
            path: target.path().display().to_string(),
            filename: String::from(filename),
            ok: true,
            code: None,
            message: None,
            bytes_written,
        },
        created,
    ))
}

/// Guarantees the output name ends in `.pdf`, whatever the UI suggested.
fn with_pdf_extension(filename: &str) -> String {
    if filename.to_ascii_lowercase().ends_with(".pdf") {
        String::from(filename)
    } else {
        format!("{filename}.pdf")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::plan::{MetadataDraft, PageEntry, SourceRef};
    use lopdf::{Dictionary, Document, Object};
    use std::collections::HashMap;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_missing_extension_is_added() {
        assert_eq!(with_pdf_extension("packet_1-10"), "packet_1-10.pdf");
        assert_eq!(with_pdf_extension("packet_1-10.pdf"), "packet_1-10.pdf");
        assert_eq!(with_pdf_extension("packet_1-10.PDF"), "packet_1-10.PDF");
    }

    /// The QA-03 regression: `keepBoth` writes to `packet_2.pdf` when
    /// `packet.pdf` already belongs to the user. Cancellation must remove only
    /// the file this batch created, never the pre-existing one.
    #[test]
    fn cancelling_keep_both_never_deletes_a_preexisting_file() {
        let directory = std::env::temp_dir().join("libellus-split-cancel-test");
        let _ = std::fs::create_dir_all(&directory);
        let user_file = directory.join("packet.pdf");
        std::fs::write(&user_file, b"original").expect("write fixture");

        // Build a two-page source in memory; no binary fixture is needed.
        let mut source = Document::with_version("1.7");
        let pages_id = source.add_object(Object::Dictionary(Dictionary::new()));
        let mut page_ids = Vec::new();
        for _ in 0..2 {
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set(
                "MediaBox",
                Object::Array(vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(595),
                    Object::Integer(842),
                ]),
            );
            page_ids.push(source.add_object(Object::Dictionary(page)));
        }
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(page_ids.into_iter().map(Object::Reference).collect()));
        pages.set("Count", Object::Integer(2));
        if let Ok(slot) = source.get_object_mut(pages_id) {
            *slot = Object::Dictionary(pages);
        }
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = source.add_object(Object::Dictionary(catalog));
        source.trailer.set("Root", Object::Reference(catalog_id));

        let mut documents = HashMap::new();
        documents.insert(String::from("k1"), source);

        let plan = PlanDoc {
            sources: vec![SourceRef {
                key: String::from("k1"),
                path: user_file.display().to_string(),
                page_count: 2,
                encrypted: false,
                editable: true,
                stability: String::from("linked"),
            }],
            pages: vec![0u32, 1]
                .into_iter()
                .enumerate()
                .map(|(index, source_index)| PageEntry {
                    uid: format!("u{index}"),
                    source_key: String::from("k1"),
                    source_index,
                    rotation: 0,
                })
                .collect(),
            metadata: MetadataDraft::default(),
        };

        let segment = Segment {
            start: 0,
            end: 0,
            filename: String::from("packet.pdf"),
        };
        let flag = AtomicBool::new(false);

        let (file_result, created) = write_segment(
            &plan,
            &documents,
            &segment,
            &user_file,
            "packet.pdf",
            Collision::KeepBoth,
            &flag,
        )
        .expect("write segment");

        assert!(file_result.ok);
        let created_path = created.expect("keepBoth must create a new file");
        assert_eq!(
            created_path
                .file_name()
                .map(|name| name.to_string_lossy().to_string()),
            Some(String::from("packet_2.pdf"))
        );
        assert!(created_path.exists());

        // The cancellation cleanup deletes only paths returned as created.
        let _ = std::fs::remove_file(&created_path);
        assert!(user_file.exists(), "the user's file must survive cancellation");
        assert_eq!(
            std::fs::read(&user_file).expect("read").as_slice(),
            b"original".as_slice()
        );
        assert!(!created_path.exists(), "the partial output must be gone");

        let _ = std::fs::remove_dir_all(&directory);
    }
}
