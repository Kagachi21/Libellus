//! The one thread that writes files.
//!
//! A save holds a `&mut SourceStore` for the whole write, so it cannot run on
//! the UI thread without freezing the window. This worker owns no persistent
//! state: each `Command::Run` carries its model, store clone and cancel token,
//! and each run ends with `Event::JobDone`. A job slot with no terminal event is
//! a spinner that never stops, so the terminal event is sent on every path,
//! including cancellation and failure.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use super::EventSink;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use libellus_core::message::{Command, Event, JobPayload};
use libellus_core::pdf::atomic::{CollisionPolicy, Written};
use libellus_core::pdf::save::{write_document, Materialisation};
use libellus_core::pdf::xobject::InputImage;
use libellus_core::{
    ops, CancelToken, CoreError, ErrorCode, JobId, JobKind, Phase, Progress, SourceStore,
};

/// Starts the worker. It owns its own command receiver; `app.rs` routes
/// `Run` and `Cancel` here and sends raster commands to the render worker.
pub fn spawn(commands: Receiver<Command>, events: EventSink) -> JoinHandle<()> {
    let commands = Arc::new(Mutex::new(commands));
    let fallback_commands = Arc::clone(&commands);
    let fallback_events = events.clone();
    std::thread::Builder::new()
        .name("libellus-jobs".to_string())
        .spawn(move || {
            let commands = commands
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            run(&commands, events)
        })
        .unwrap_or_else(|_| {
            std::thread::spawn(move || {
                let commands = fallback_commands
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                run(&commands, fallback_events)
            })
        })
}

fn run(commands: &Receiver<Command>, events: EventSink) {
    let mut cancellations: HashMap<JobId, CancelToken> = HashMap::new();

    while let Ok(command) = commands.recv() {
        match command {
            Command::Shutdown => break,
            Command::Cancel { job } => {
                if let Some(token) = cancellations.get(&job) {
                    token.cancel();
                }
            }
            Command::Run { id, job, cancel } => {
                cancellations.insert(id, cancel.clone());
                events.send(Event::Progress {
                    progress: Progress::new(id, job.initial_phase(), 0, job.total_units()),
                });

                let outcome = execute(id, &job, &cancel, &events);
                cancellations.remove(&id);
                let _ = events.send(outcome);
            }
            // Raster commands belong to the other worker. The app never sends
            // one here; the arm exists so a misrouted command is a visible
            // failure rather than a silently dropped write.
            _ => {
                let _ = events.send(Event::Info(
                    "A page command reached the job worker and was ignored.".to_string(),
                ));
            }
        }
    }
}

fn execute(
    job_id: JobId,
    job: &JobKind,
    cancel: &CancelToken,
    events: &EventSink,
) -> Event {
    match job {
        JobKind::Save { dest, mode, model } => write(
            job_id,
            dest,
            CollisionPolicy::Replace,
            *mode,
            model,
            None,
            Materialisation::default(),
            cancel,
            events,
        ),
        JobKind::SaveWith {
            dest,
            policy,
            mode,
            model,
            store,
            materialisation,
        } => write(
            job_id,
            dest,
            *policy,
            *mode,
            model,
            Some(store.clone()),
            (**materialisation).clone(),
            cancel,
            events,
        ),
        JobKind::SplitToDir {
            dir,
            segments,
            model,
        } => split_to_dir(job_id, dir, segments, model, cancel, events),
        JobKind::ImagesToPdf {
            input,
            output,
            dpi,
            policy,
            cache_root,
            cleanup,
        } => images_to_pdf_job(
            job_id,
            input,
            output,
            *dpi,
            *policy,
            cache_root,
            cleanup,
            cancel,
            events,
        ),
        JobKind::WriteExport { files, note } => {
            write_export(job_id, files, note.as_deref(), cancel, events)
        }
        JobKind::OfficeToPdf {
            input,
            format,
            converter,
            output,
            policy,
            work_root,
        } => office_to_pdf_job(
            job_id, input, *format, converter, output, *policy, work_root, cancel, events,
        ),
        JobKind::BatchCompress { input, dest, spec } => {
            batch_compress(job_id, input, dest, *spec, cancel, events)
        }
        // The other job kinds have no surface that constructs them. `SaveWith`
        // carries compression and sanitising, so they do not need their own
        // write path here.
        JobKind::Compress { .. } | JobKind::Open { .. } => Event::JobDone {
            job: job_id,
            ok: false,
            code: Some(libellus_core::ErrorCode::Unsupported),
            message: Some("That job has no worker surface in this build.".to_string()),
            payload: None,
        },
    }
}

fn pin_sources(model: &libellus_core::DocumentModel) -> Result<SourceStore, CoreError> {
    let mut store = SourceStore::new(crate::format::source_cache_dir());
    for source in &model.sources {
        store.open(&source.path)?;
    }
    Ok(store)
}

fn split_to_dir(
    job_id: JobId,
    dir: &std::path::Path,
    segments: &[libellus_core::Segment],
    model: &libellus_core::DocumentModel,
    cancel: &CancelToken,
    events: &EventSink,
) -> Event {
    if segments.is_empty() {
        return failed(
            job_id,
            &CoreError::new(ErrorCode::InvalidPlan)
                .with_message("The split has no page ranges, so there is nothing to write."),
        );
    }
    for segment in segments {
        let name = segment.filename.as_str();
        let unsafe_name = name.is_empty()
            || name == "."
            || name == ".."
            || name.chars().any(|character| matches!(character, '/' | '\\' | ':'));
        if unsafe_name {
            return failed(
                job_id,
                &CoreError::new(ErrorCode::InvalidPlan).with_message(format!(
                    "The split file name `{name}` is not a plain file name."
                )),
            );
        }
    }

    let documents = match ops::split_segments(model, segments) {
        Ok(documents) => documents,
        Err(error) => return failed(job_id, &error),
    };
    if let Err(error) = std::fs::create_dir_all(dir) {
        return failed(
            job_id,
            &CoreError::new(ErrorCode::Io)
                .with_message(format!(
                    "The split folder {} could not be created: {error}",
                    dir.display()
                ))
                .with_detail(format!("dir={}", dir.display())),
        );
    }

    let mut store = match pin_sources(model) {
        Ok(store) => store,
        Err(error) => return failed(job_id, &error),
    };
    let mut written = 0u32;
    for (index, (segment, document)) in segments.iter().zip(documents.iter()).enumerate() {
        if cancel.should_stop() {
            return Event::JobDone {
                job: job_id,
                ok: false,
                code: Some(ErrorCode::Cancelled),
                message: Some(
                    "The split was cancelled. Files already written were left in place."
                        .to_string(),
                ),
                payload: None,
            };
        }
        let destination = dir.join(&segment.filename);
        let mut progress = |progress: Progress| {
            let _ = events.send(Event::Progress {
                progress: Progress {
                    job: job_id,
                    ..progress
                },
            });
        };
        let _ = events.send(Event::Progress {
            progress: Progress::new(
                job_id,
                Phase::Writing,
                index as u32 + 1,
                segments.len() as u32,
            ),
        });
        match write_document(
            document,
            &mut store,
            &destination,
            CollisionPolicy::KeepBoth,
            cancel,
            &mut progress,
            &Materialisation::default(),
        ) {
            Ok(Some(_)) => written = written.saturating_add(1),
            Ok(None) => {}
            Err(error) => {
                let message = format!(
                    "{}\nSome split files were written before this one failed.",
                    error.user_message()
                );
                let error = error.with_message(message);
                return failed(job_id, &error);
            }
        }
    }

    Event::JobDone {
        job: job_id,
        ok: true,
        code: None,
        message: Some(format!(
            "Wrote {written} split file(s) to {}.",
            dir.display()
        )),
        payload: Some(JobPayload {
            path: Some(dir.to_path_buf()),
            bytes: None,
            pages: Some(written),
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn images_to_pdf_job(
    job_id: JobId,
    input: &std::path::Path,
    output: &std::path::Path,
    dpi: u16,
    policy: CollisionPolicy,
    cache_root: &std::path::Path,
    cleanup: &libellus_core::ScanCleanup,
    cancel: &CancelToken,
    events: &EventSink,
) -> Event {
    if cancel.should_stop() {
        return cancelled(job_id, "The image import was cancelled before it started.");
    }
    let bytes = match std::fs::read(input) {
        Ok(bytes) => bytes,
        Err(error) => {
            return failed(
                job_id,
                &CoreError::new(ErrorCode::Io).with_message(format!(
                    "The image {} could not be read: {error}",
                    input.display()
                )),
            )
        }
    };
    let image = match InputImage::from_bytes(bytes) {
        Ok(image) => image,
        Err(error) => return failed(job_id, &error),
    };
    let mut raster = match image.to_raster() {
        Ok(raster) => raster,
        Err(error) => return failed(job_id, &error),
    };
    let mut progress = |progress: Progress| {
        let _ = events.send(Event::Progress {
            progress: Progress {
                job: job_id,
                ..progress
            },
        });
    };
    progress(Progress::new(job_id, Phase::Writing, 0, 1));
    let mut note: Option<String> = None;
    if !cleanup.is_empty() {
        match libellus_core::clean_scan(&raster, cleanup) {
            Ok((cleaned, report)) => {
                raster = cleaned;
                note = Some(report.note());
            }
            Err(error) => return failed(job_id, &error),
        }
    }
    let result = libellus_core::images_to_pdf(&[raster], dpi, output, policy, cache_root);
    progress(Progress::new(job_id, Phase::Writing, 1, 1));
    finish_with_note(job_id, result, 1, note.as_deref())
}

/// FR-109: run the user's converter binary on one Office file.
///
/// The core owns every rule here: the converter path is validated before it is
/// spawned, the binary is started with an argument vector and no shell, and
/// the PDF it writes is verified and placed at the destination atomically. The
/// report carries the converter's exit code and stderr into the completion
/// message rather than swallowing them.
#[allow(clippy::too_many_arguments)]
fn office_to_pdf_job(
    job_id: JobId,
    input: &std::path::Path,
    format: libellus_core::OfficeFormat,
    converter: &std::path::Path,
    output: &std::path::Path,
    policy: CollisionPolicy,
    work_root: &std::path::Path,
    cancel: &CancelToken,
    events: &EventSink,
) -> Event {
    if cancel.should_stop() {
        return cancelled(job_id, "The Office import was cancelled before it started.");
    }
    let spec = match libellus_core::ConverterSpec::new(converter) {
        Ok(spec) => spec,
        Err(error) => return failed(job_id, &error),
    };
    let _ = events.send(Event::Progress {
        progress: Progress::new(job_id, Phase::Reading, 0, 1),
    });
    let outcome = match libellus_core::convert_office(input, format, &spec, output, policy, work_root)
    {
        Ok(outcome) => outcome,
        Err(error) => return failed(job_id, &error),
    };
    let _ = events.send(Event::Progress {
        progress: Progress::new(job_id, Phase::Writing, 1, 1),
    });
    let report = &outcome.report;
    let mut message = format!(
        "Converted {} with {}: {} page{}, {} bytes written to {}.",
        input.display(),
        report.converter,
        report.pages,
        if report.pages == 1 { "" } else { "s" },
        report.bytes,
        outcome.written.path.display()
    );
    if !report.stderr.is_empty() {
        message.push_str(&format!(" Converter stderr: {}", report.stderr));
    }
    Event::JobDone {
        job: job_id,
        ok: true,
        code: None,
        message: Some(message),
        payload: Some(payload(&outcome.written, report.pages)),
    }
}

/// FR-70: compress one file of a batch.
///
/// The source is pinned and parsed here rather than on the UI thread, so a large
/// input never blocks a frame. The write goes through `write_document` with the
/// same `CompressSpec` the Tools dialog uses, and `KeepBoth` leaves an existing
/// destination under a new name.
fn batch_compress(
    job_id: JobId,
    input: &std::path::Path,
    dest: &std::path::Path,
    spec: libellus_core::compress::CompressSpec,
    cancel: &CancelToken,
    events: &EventSink,
) -> Event {
    if cancel.should_stop() {
        return cancelled(job_id, "The batch was cancelled before this file started.");
    }
    let outcome = (|| -> Result<(std::path::PathBuf, Option<u64>, u32, String), CoreError> {
        let mut store = SourceStore::new(crate::format::source_cache_dir());
        let opened = store.open(input)?;
        let bytes = store.read_bytes(&opened.key)?;
        let parsed = libellus_core::pdf::PdfCtx::from_bytes(&bytes, None)?;
        let page_count = u32::try_from(parsed.page_count()).unwrap_or(u32::MAX);
        let source = libellus_core::source::SourceRef::new(
            opened.key.clone(),
            input.to_path_buf(),
            page_count,
        );
        let model = libellus_core::plan::identity(&[source]);
        let materialisation = Materialisation {
            compress: Some(spec),
            ..Materialisation::default()
        };
        let mut progress = |progress: Progress| {
            let _ = events.send(Event::Progress {
                progress: Progress {
                    job: job_id,
                    ..progress
                },
            });
        };
        progress(Progress::new(job_id, Phase::Writing, 0, page_count.max(1)));
        let written = write_document(
            &model,
            &mut store,
            dest,
            CollisionPolicy::KeepBoth,
            cancel,
            &mut progress,
            &materialisation,
        )?;
        let note = match materialisation.compress_reports.borrow().first() {
            Some(report) => format!(
                "{} preset, quality {}, {} image(s) re-encoded, {} downsampled",
                report.preset,
                report.quality,
                report.images_reencoded,
                report.images_downsampled
            ),
            None => format!("{} preset", spec.preset.as_str()),
        };
        let (path, size) = match written {
            Some(written) => {
                let size = std::fs::metadata(&written.path).map(|meta| meta.len()).ok();
                (written.path, size)
            }
            None => (dest.to_path_buf(), None),
        };
        progress(Progress::new(job_id, Phase::Writing, page_count, page_count.max(1)));
        Ok((path, size, page_count, note))
    })();
    match outcome {
        Ok((path, bytes, pages, note)) => Event::JobDone {
            job: job_id,
            ok: true,
            code: None,
            message: Some(format!("Compressed to {} ({note}).", path.display())),
            payload: Some(JobPayload {
                path: Some(path),
                bytes,
                pages: Some(pages),
            }),
        },
        Err(error) => failed(job_id, &error),
    }
}

fn write_export(
    job_id: JobId,
    files: &std::sync::Arc<Vec<libellus_core::export::job::ExportFile>>,
    note: Option<&str>,
    cancel: &CancelToken,
    events: &EventSink,
) -> Event {
    let total = files.len() as u32;
    let mut written = Vec::new();
    for (index, file) in files.iter().enumerate() {
        if cancel.should_stop() {
            return cancelled(
                job_id,
                "The export was cancelled. Files already written were left in place.",
            );
        }
        let _ = events.send(Event::Progress {
            progress: Progress::new(job_id, Phase::Writing, index as u32 + 1, total),
        });
        // Per-page exports name a folder the user may not have created yet.
        // Only the directory is created here; the file still goes through the
        // one atomic byte writer.
        if let Some(parent) = file.path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            if let Err(error) = std::fs::create_dir_all(parent) {
                return failed(
                    job_id,
                    &CoreError::new(ErrorCode::Io)
                        .with_message(format!(
                            "The export folder {} could not be created: {error}",
                            parent.display()
                        ))
                        .with_detail(format!("dir={}", parent.display())),
                );
            }
        }
        let result = libellus_core::pdf::atomic::write(&file.path, &file.bytes, file.policy);
        let written_file = match result {
            Ok(Some(written)) => written,
            Ok(None) => continue,
            Err(error) => return failed(job_id, &error),
        };
        written.push(written_file.path);
    }

    let message = if written.is_empty() {
        "Every destination already existed; nothing was written.".to_string()
    } else {
        let suffix = if written.len() == 1 {
            written.first().map(|path| path.display().to_string()).unwrap_or_default()
        } else {
            format!("{} export files", written.len())
        };
        match note {
            Some(note) => format!("Exported {suffix}. {note}"),
            None => format!("Exported {suffix}."),
        }
    };
    Event::JobDone {
        job: job_id,
        ok: true,
        code: None,
        message: Some(message),
        payload: Some(JobPayload {
            path: written.first().cloned(),
            bytes: None,
            pages: Some(total),
        }),
    }
}

fn cancelled(job_id: JobId, message: &str) -> Event {
    Event::JobDone {
        job: job_id,
        ok: false,
        code: Some(ErrorCode::Cancelled),
        message: Some(message.to_string()),
        payload: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn write(
    job_id: JobId,
    dest: &std::path::Path,
    policy: CollisionPolicy,
    _mode: libellus_core::SaveMode,
    model: &libellus_core::DocumentModel,
    store: Option<libellus_core::SourceStore>,
    materialisation: Materialisation,
    cancel: &CancelToken,
    events: &EventSink,
) -> Event {
    let page_count = model.page_count() as u32;
    if let Some(store) = store {
        let mut store = store;
        let mut progress = |progress: Progress| {
            let _ = events.send(Event::Progress {
                progress: Progress {
                    job: job_id,
                    ..progress
                },
            });
        };
        return finish(
            job_id,
            write_document(
                model,
                &mut store,
                dest,
                policy,
                cancel,
                &mut progress,
                &materialisation,
            ),
            page_count,
        );
    }

    // A bare `JobKind::Save` has no store; pin each source path the model names.
    // This route exists for callers outside the UI, where no store was carried
    // in the command.
    let mut store = match pin_sources(model) {
        Ok(store) => store,
        Err(error) => return failed(job_id, &error),
    };
    let mut progress = |progress: Progress| {
        let _ = events.send(Event::Progress {
            progress: Progress {
                job: job_id,
                ..progress
            },
        });
    };
    finish(
        job_id,
        write_document(
            model,
            &mut store,
            dest,
            policy,
            cancel,
            &mut progress,
            &materialisation,
        ),
        page_count,
    )
}

fn finish(
    job_id: JobId,
    result: Result<Option<Written>, CoreError>,
    page_count: u32,
) -> Event {
    finish_with_note(job_id, result, page_count, None)
}

/// [`finish`], with an optional parenthetical appended to the saved message —
/// the scan cleanup note is the one caller that uses it.
fn finish_with_note(
    job_id: JobId,
    result: Result<Option<Written>, CoreError>,
    page_count: u32,
    note: Option<&str>,
) -> Event {
    match result {
        Ok(Some(written)) => Event::JobDone {
            job: job_id,
            ok: true,
            code: None,
            message: Some(match note {
                Some(note) => format!("Saved {} ({note}).", written.path.display()),
                None => format!("Saved {}.", written.path.display()),
            }),
            payload: Some(payload(&written, page_count)),
        },
        Ok(None) => Event::JobDone {
            job: job_id,
            ok: true,
            code: None,
            message: Some("The file already existed; nothing was written.".to_string()),
            payload: None,
        },
        Err(error) => failed(job_id, &error),
    }
}

fn failed(job_id: JobId, error: &CoreError) -> Event {
    Event::JobDone {
        job: job_id,
        ok: false,
        code: Some(error.code),
        message: Some(error.user_message()),
        payload: None,
    }
}

fn payload(written: &Written, page_count: u32) -> JobPayload {
    let bytes = std::fs::metadata(&written.path).map(|meta| meta.len()).ok();
    JobPayload {
        path: Some(written.path.clone()),
        bytes,
        pages: Some(page_count),
    }
}
