//! The one thread allowed to own pdfium.
//!
//! Nothing here touches egui, and nothing in `app.rs` or `main.rs` constructs a
//! [`Renderer`]. A missing native library therefore arrives as an event instead of
//! a failed launch (`native/docs/ADR.md` ADR-14).
//!
//! The thread also owns the source pin used for opening. That is not a second
//! store: the app creates its own store over the same root when it applies
//! `Event::Opened`, and opening a path twice returns the same key in both. The
//! worker needs bytes for pdfium, so it has to pin here; the app needs the same
//! bytes for a later save, so it pins there.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use super::EventSink;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use libellus_core::annot;
use libellus_core::error::{io_error, CoreError};
use libellus_core::message::{Command, DocInfo, Event, RenderUnavailableReason};
use libellus_core::pdf::PdfCtx;
use libellus_core::search::{self as matcher, Query};
use libellus_core::plan::identity;
use libellus_core::source::SourceRef;
use libellus_core::traits::{PageBox, PageRasterizer, TextProvider};
use libellus_core::SourceStore;
use libellus_render::{Renderer, RenderUnavailableReason as RenderReason};

use crate::format;

/// Starts the worker. The caller keeps only the app-side channel ends.
pub fn spawn(commands: Receiver<Command>, events: EventSink) -> JoinHandle<()> {
    let commands = Arc::new(Mutex::new(commands));
    let fallback_commands = Arc::clone(&commands);
    let fallback_events = events.clone();
    std::thread::Builder::new()
        .name("libellus-render".to_string())
        .spawn(move || {
            let commands = commands
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            run(&commands, events)
        })
        // A thread that cannot be named is still a thread; the name is for
        // debugging a hung document, not a precondition for the viewer.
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
    let mut renderer: Option<Renderer> = None;
    let mut cancellations: HashMap<libellus_core::JobId, libellus_core::CancelToken> =
        HashMap::new();

    while let Ok(command) = commands.recv() {
        match command {
            Command::Shutdown => break,
            Command::Run { .. } => {
                // The app routes write jobs to the job worker, so one arriving
                // here means the routing regressed. Say so instead of dropping
                // a write request silently.
                let _ = events.send(Event::Info(
                    "A job reached the render worker and was ignored.".to_string(),
                ));
            }
            Command::Cancel { job } => {
                // Cancel reaches both workers: an export reads on this thread,
                // then writes on the job thread. A cancel for a save has no
                // entry here and is left to the job worker.
                if let Some(token) = cancellations.get(&job) {
                    token.cancel();
                }
            }
            command => {
                if renderer.is_none() {
                    match Renderer::new() {
                        Ok(bound) => renderer = Some(bound),
                        Err(reason) => {
                            let _ = events.send(Event::RenderUnavailable {
                                reason: map_unavailable(reason),
                            });
                            // A second bind attempt on the same machine will fail
                            // the same way. The startup panel is now the only
                            // reachable screen, so no command can reach here.
                            break;
                        }
                    }
                }
                let bound = renderer.as_ref().expect("bound just above");
                handle(bound, &events, &mut cancellations, command);
            }
        }
    }
}

fn handle(
    renderer: &Renderer,
    events: &EventSink,
    cancellations: &mut HashMap<libellus_core::JobId, libellus_core::CancelToken>,
    command: Command,
) {
    match command {
        Command::Open { path, password } => {
            match open(renderer, &path, password.as_deref()) {
                Ok((key, info)) => {
                    let _ = events.send(Event::Opened { key, path, info });
                }
                Err(error) => {
                    let _ = events.send(Event::OpenFailed {
                        code: error.code,
                        message: error.user_message(),
                        detail: error.detail,
                    });
                }
            }
        }
        Command::CloseSource { key } => renderer.close_source(&key),
        Command::RenderPage {
            uid,
            key,
            index,
            rotation,
            dpi_bucket,
            generation,
        } => match renderer.rasterize(&key, index, dpi_bucket, rotation) {
            Ok(image) => {
                let pixels = std::sync::Arc::from(image.pixels.into_boxed_slice());
                let _ = events.send(Event::PageRendered {
                    uid,
                    generation,
                    dpi_bucket,
                    width: image.width,
                    height: image.height,
                    pixels,
                });
            }
            Err(error) => {
                let _ = events.send(Event::PageRenderFailed {
                    uid,
                    generation,
                    code: error.code,
                    message: error.user_message(),
                });
            }
        },
        Command::ExtractText {
            key,
            index,
            generation,
        } => match renderer.extract(&key, index) {
            Ok(lines) => {
                let _ = events.send(Event::TextExtracted {
                    key,
                    index,
                    generation,
                    lines,
                });
            }
            Err(error) => {
                let _ = events.send(Event::Info(error.user_message()));
            }
        },
        Command::Search {
            key,
            pages,
            query,
            case_sensitive,
            generation,
            cancel,
        } => search(renderer, events, key, pages, &query, case_sensitive, generation, &cancel),
        Command::Compare {
            id,
            first,
            second,
            cancel,
        } => {
            cancellations.insert(id, cancel.clone());
            compare_documents(renderer, events, id, &first, &second, &cancel);
            cancellations.remove(&id);
        }
        Command::Export { id, spec, cancel } => {
            cancellations.insert(id, cancel.clone());
            export(renderer, events, id, &spec, &cancel);
            cancellations.remove(&id);
        }
        Command::BatchConvert {
            id,
            index,
            input,
            format,
            dpi,
            out_dir,
            cancel,
        } => {
            cancellations.insert(id, cancel.clone());
            batch_convert(
                renderer, events, id, index, &input, format, dpi, &out_dir, &cancel,
            );
            cancellations.remove(&id);
        }
        Command::OcrPrepare {
            id,
            pages,
            only_without_text,
            dpi,
            languages,
            pack_root,
            face,
            show_layer,
            cancel,
        } => {
            cancellations.insert(id, cancel.clone());
            ocr_prepare(
                renderer,
                events,
                id,
                &pages,
                only_without_text,
                dpi,
                &languages,
                pack_root.as_deref(),
                &face,
                show_layer,
                &cancel,
            );
            cancellations.remove(&id);
        }
        Command::Shutdown | Command::Run { .. } | Command::Cancel { .. } => {}
    }
}

fn compare_documents(
    renderer: &Renderer,
    events: &EventSink,
    id: libellus_core::JobId,
    first: &std::path::Path,
    second: &std::path::Path,
    cancel: &libellus_core::CancelToken,
) {
    if cancel.is_cancelled() {
        let _ = events.send(Event::JobDone {
            job: id,
            ok: false,
            code: None,
            message: Some("Comparison was cancelled.".to_string()),
            payload: None,
        });
        return;
    }

    let outcome = (|| -> Result<libellus_core::CompareReport, CoreError> {
        let first_bytes = std::fs::read(first).map_err(|error| libellus_core::error::io_error(error, first))?;
        let second_bytes = std::fs::read(second).map_err(|error| libellus_core::error::io_error(error, second))?;
        let first_count = u32::try_from(PdfCtx::from_bytes(&first_bytes, None)?.page_count())
            .unwrap_or(u32::MAX);
        let second_count = u32::try_from(PdfCtx::from_bytes(&second_bytes, None)?.page_count())
            .unwrap_or(u32::MAX);
        let first_key = libellus_core::SourceKey::of_path(first);
        let second_key = libellus_core::SourceKey::of_path(second);
        renderer.open_source(first_key.clone(), &first_bytes, None)?;
        renderer.open_source(second_key.clone(), &second_bytes, None)?;
        libellus_core::compare_documents(
            renderer as &dyn TextProvider,
            renderer as &dyn PageRasterizer,
            &first_key,
            &second_key,
            first_count,
            second_count,
        )
    })();

    match outcome {
        Ok(report) => {
            let _ = events.send(Event::ComparePrepared {
                job: id,
                report: std::sync::Arc::new(report),
            });
            let _ = events.send(Event::JobDone {
                job: id,
                ok: true,
                code: None,
                message: Some("Comparison finished.".to_string()),
                payload: None,
            });
        }
        Err(error) => {
            let _ = events.send(Event::JobDone {
                job: id,
                ok: false,
                code: Some(error.code),
                message: Some(error.user_message()),
                payload: None,
            });
        }
    }
}

fn export(
    renderer: &Renderer,
    events: &EventSink,
    id: libellus_core::JobId,
    spec: &libellus_core::export::job::ExportSpec,
    cancel: &libellus_core::CancelToken,
) {
    let mut progress = |progress: libellus_core::Progress| {
        let _ = events.send(Event::Progress {
            progress: libellus_core::Progress {
                job: id,
                ..progress
            },
        });
    };
    let prepared = libellus_core::export::job::prepare(
        renderer as &dyn TextProvider,
        renderer as &dyn PageRasterizer,
        spec,
        id,
        cancel,
        &mut progress,
    );
    match prepared {
        Ok(prepared) => {
            let _ = events.send(Event::ExportPrepared {
                job: id,
                files: std::sync::Arc::new(prepared.files),
                pages: prepared.pages,
                note: prepared.note,
            });
        }
        Err(error) => {
            let _ = events.send(Event::JobDone {
                job: id,
                ok: false,
                code: Some(error.code),
                message: Some(error.user_message()),
                payload: None,
            });
        }
    }
}

/// FR-70: prepare one file of a batch convert.
///
/// The input is read and opened here because pdfium owns the document; the
/// bytes are encoded through the same `export::job::prepare` a single export
/// uses, so a batch conversion cannot drift from the dialog's writer. The
/// worker writes nothing: the encoded file goes to the job thread as a
/// `WriteExport`, and a failure is reported for this row alone. The source is
/// left in the renderer's bounded document cache, where opening the same key
/// again is a no-op, so a batch that includes an open document does not
/// disturb the tab that is showing it.
#[allow(clippy::too_many_arguments)]
fn batch_convert(
    renderer: &Renderer,
    events: &EventSink,
    id: libellus_core::JobId,
    index: u32,
    input: &std::path::Path,
    format: libellus_core::export::job::ExportFormat,
    dpi: u16,
    out_dir: &std::path::Path,
    cancel: &libellus_core::CancelToken,
) {
    let outcome = (|| -> Result<libellus_core::export::job::PreparedExport, CoreError> {
        if cancel.should_stop() {
            return Err(
                CoreError::new(libellus_core::ErrorCode::Cancelled)
                    .with_message("The batch was cancelled before this file started."),
            );
        }
        let bytes = std::fs::read(input).map_err(|error| io_error(error, input))?;
        let parsed = PdfCtx::from_bytes(&bytes, None)?;
        let page_count = u32::try_from(parsed.page_count()).unwrap_or(u32::MAX);
        if page_count == 0 {
            return Err(CoreError::new(libellus_core::ErrorCode::EmptyPlan)
                .with_message("The document has no pages, so there is nothing to export."));
        }
        let key = libellus_core::SourceKey::of_path(input);
        renderer.open_source(key.clone(), &bytes, None)?;
        let pages = (0..page_count)
            .map(|page| {
                libellus_core::export::job::ExportPage::new(
                    key.clone(),
                    page,
                    libellus_core::geom::Rotation::R0,
                )
            })
            .collect();
        let stem = input
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|stem| !stem.is_empty())
            .unwrap_or_else(|| "output".to_string());
        let destination = out_dir.join(libellus_core::batch::output_name(
            input,
            format.extension(),
        ));
        let spec = libellus_core::export::job::ExportSpec {
            format,
            destination,
            stem,
            pages,
            dpi,
            jpeg_quality: 85,
            policy: libellus_core::pdf::atomic::CollisionPolicy::KeepBoth,
        };
        let mut progress = |progress: libellus_core::Progress| {
            let _ = events.send(Event::Progress {
                progress: libellus_core::Progress { job: id, ..progress },
            });
        };
        libellus_core::export::job::prepare(
            renderer as &dyn TextProvider,
            renderer as &dyn PageRasterizer,
            &spec,
            id,
            cancel,
            &mut progress,
        )
    })();
    match outcome {
        Ok(prepared) => {
            let _ = events.send(Event::BatchPrepared {
                job: id,
                index,
                files: std::sync::Arc::new(prepared.files),
                note: prepared.note,
            });
        }
        Err(error) => {
            let _ = events.send(Event::BatchFailed {
                job: id,
                index,
                message: error.user_message(),
            });
        }
    }
}

/// Recognises the requested plan pages on the render thread (FR-15…FR-19).
///
/// The worker loads the local language packs before any pixel is read, skips
/// pages that already carry text when `only_without_text` is set, then asks
/// pdfium for each remaining page's raster and runs the recogniser. It writes
/// nothing: `Event::OcrPrepared` hands the fitted layer specs to the app, which
/// forwards them to the job thread as a `SaveWith` copy through the single
/// write path. Cancel is checked at every page boundary, so the pages finished
/// before it are still returned and kept searchable.
#[allow(clippy::too_many_arguments)]
fn ocr_prepare(
    renderer: &Renderer,
    events: &EventSink,
    id: libellus_core::JobId,
    pages: &[libellus_core::message::OcrPageRequest],
    only_without_text: bool,
    dpi: u16,
    languages: &[String],
    pack_root: Option<&std::path::Path>,
    face: &libellus_core::font_subset::FontFace,
    show_layer: bool,
    cancel: &libellus_core::CancelToken,
) {
    let fail = |error: CoreError| {
        let _ = events.send(Event::JobDone {
            job: id,
            ok: false,
            code: Some(error.code),
            message: Some(error.user_message()),
            payload: None,
        });
    };
    let fail_message = |message: String| {
        let _ = events.send(Event::JobDone {
            job: id,
            ok: false,
            code: None,
            message: Some(message),
            payload: None,
        });
    };
    if cancel.should_stop() {
        fail_message("Recognition was cancelled before any page was read.".to_string());
        return;
    }
    let roots = match pack_root {
        Some(root) => vec![root.to_path_buf()],
        None => libellus_core::ocr::pack::default_roots(),
    };
    let engine = match libellus_core::ocr::load_for_languages(&roots, languages) {
        Ok(engine) => engine,
        Err(error) => {
            fail(error);
            return;
        }
    };
    let mut targets: Vec<&libellus_core::message::OcrPageRequest> = Vec::new();
    for page in pages {
        if only_without_text {
            match renderer.extract(&page.key, page.index) {
                Ok(lines) => {
                    if lines.iter().any(|line| !line.is_empty()) {
                        continue;
                    }
                }
                Err(error) => {
                    fail(error);
                    return;
                }
            }
        }
        targets.push(page);
    }
    if targets.is_empty() {
        fail_message(
            "Every page already has a text layer, so there is nothing to recognise.".to_string(),
        );
        return;
    }
    let total = targets.len() as u32;
    let mut progress = |progress: libellus_core::Progress| {
        let _ = events.send(Event::Progress {
            progress: libellus_core::Progress { job: id, ..progress },
        });
    };
    progress(libellus_core::Progress::new(
        id,
        libellus_core::Phase::Recognising,
        0,
        total,
    ));
    let mut specs = Vec::new();
    let mut done = 0u32;
    let mut cancelled = false;
    for (position, page) in targets.iter().enumerate() {
        if cancel.should_stop() {
            cancelled = true;
            break;
        }
        let words = match libellus_core::ocr::text_layer::recognise_page(
            &engine,
            renderer as &dyn PageRasterizer,
            &page.key,
            page.index,
            dpi,
            page.rotation,
        ) {
            Ok(words) => words,
            Err(error) => {
                fail(error);
                return;
            }
        };
        done = position as u32 + 1;
        progress(libellus_core::Progress::new(
            id,
            libellus_core::Phase::Recognising,
            done,
            total,
        ));
        if words.is_empty() {
            continue;
        }
        specs.push(libellus_core::ocr::OcrLayerSpec {
            page: page.page,
            words,
            face: face.clone(),
            show_layer,
        });
    }
    if specs.is_empty() {
        fail_message(if cancelled {
            "Recognition was cancelled before any page produced words; no text layer was written."
                .to_string()
        } else {
            "The engine returned no word boxes, so no text layer was written.".to_string()
        });
        return;
    }
    let recognised = specs.len() as u32;
    let note = if cancelled {
        format!(
            "Recognition was cancelled after {done} of {total} page(s); the {recognised} page(s) finished so far were kept."
        )
    } else {
        format!("{recognised} of {total} page(s) recognised; the text layer is written to the copy.")
    };
    let _ = events.send(Event::OcrPrepared {
        job: id,
        specs,
        pages: recognised,
        cancelled,
        note: Some(note),
    });
}

fn open(
    renderer: &Renderer,
    path: &std::path::Path,
    password: Option<&str>,
) -> Result<(libellus_core::SourceKey, DocInfo), CoreError> {
    let bytes = std::fs::read(path).map_err(|error| io_error(error, path))?;
    let parsed = PdfCtx::from_bytes(&bytes, password)?;
    let page_count = u32::try_from(parsed.page_count()).unwrap_or(u32::MAX);

    let mut store = SourceStore::new(format::source_cache_dir());
    let opened = store.open(path)?;
    renderer.open_source(opened.key.clone(), &bytes, password)?;

    // Geometry is asked of the renderer, not derived from the lopdf page tree:
    // pdfium is the component that decides the crop box a raster is made from.
    // A page whose box cannot be read still opens; it reaches a failure badge
    // when the viewer asks for its pixels.
    let mut boxes: Vec<PageBox> = Vec::with_capacity(parsed.page_count());
    for index in 0..page_count {
        boxes.push(renderer.page_box(&opened.key, index).unwrap_or_default());
    }

    // Libellus marks are adopted here, while the source is already parsed. The
    // temporary model exists only to let `import_source` do its one job; the app
    // rebuilds the real plan and attaches these footprints to its own page uids.
    let source = SourceRef::new(opened.key.clone(), path.to_path_buf(), page_count);
    let mut adopted = identity(&[source]);
    let mut annotations = annot::AnnotationStore::new();
    let report = annot::import_source(&opened.key, &parsed, &mut adopted, &mut annotations)?;
    let mut annotation_footprints = Vec::new();
    for (uid, list) in &adopted.annots {
        let index = adopted
            .pages
            .iter()
            .find(|page| page.uid == *uid)
            .map(|page| page.source_index)
            .unwrap_or(0);
        for footprint in list {
            annotation_footprints.push((index, footprint.clone()));
        }
    }
    let scanned = annot::scan::document(&parsed.doc, &parsed.pages);
    let comments = annot::summary::records(&scanned);

    let meta = parsed.info();
    let info = DocInfo {
        page_count,
        pdf_version: parsed.version.to_string(),
        info: meta.clone(),
        // The security handler is read from the same bytes with the password
        // that opened them, so a permissions-only file reports encrypted too.
        encrypted: libellus_core::pdf::encrypt::inspect(&bytes, password)
            .map(|security| security.encrypted)
            .unwrap_or(false),
        editable: true,
        title: meta.title,
        author: meta.author,
        annotations,
        comments,
        annotation_footprints,
        annotation_floor: report.highest_serial,
        boxes,
    };
    Ok((opened.key, info))
}

fn search(
    renderer: &Renderer,
    events: &EventSink,
    key: libellus_core::SourceKey,
    pages: Vec<u32>,
    query: &str,
    case_sensitive: bool,
    generation: u64,
    cancel: &libellus_core::CancelToken,
) {
    // Matching belongs to core. This worker only asks pdfium for the lines and
    // stays the one owner of the native library (ADR-05).
    let query = Query::new(query.to_string(), case_sensitive);
    let mut scanned = 0u32;

    for index in pages {
        // A newer query cancels this token at the app boundary, so the check is
        // at the page boundary — the last point before another extraction.
        if cancel.is_cancelled() {
            break;
        }
        let lines = match renderer.extract(&key, index) {
            Ok(lines) => lines,
            Err(error) => {
                let _ = events.send(Event::Info(format!(
                    "Page {} could not be searched: {}.",
                    index + 1,
                    error.user_message()
                )));
                continue;
            }
        };
        scanned = scanned.saturating_add(1);

        let hits = matcher::match_lines(&query, &lines);
        if !hits.is_empty() {
            let _ = events.send(Event::SearchHits {
                generation,
                index,
                hits,
            });
        }
    }

    let _ = events.send(Event::SearchDone {
        generation,
        scanned,
        cancelled: cancel.is_cancelled(),
    });
}

fn map_unavailable(reason: RenderReason) -> RenderUnavailableReason {
    match reason {
        RenderReason::LibraryMissing { searched, hint } => {
            RenderUnavailableReason::LibraryMissing { searched, hint }
        }
        RenderReason::Incompatible { expected, loaded } => {
            RenderUnavailableReason::Incompatible { expected, loaded }
        }
        RenderReason::Other(message) => RenderUnavailableReason::Other(message),
    }
}
