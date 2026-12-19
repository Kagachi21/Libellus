//! `ocr --recognize`, `--detect` and `--rebuild-font` — FR-15…FR-19, FR-107
//! and FR-108.
//!
//! `--recognize` rasterises one page through the renderer's `PageRasterizer`
//! seam, loads a local glyph pack through core's template recogniser and hands
//! the word boxes to the same text layer writer `--rebuild-font` uses. Nothing
//! is downloaded: a pack is a directory the user imported, and a missing or
//! corrupt pack is reported with the paths searched before any pixel is read.
//! `--detect` and `--rebuild-font` read characters and boxes already in the
//! page through `TextProvider`: the first suggests a language and prints its
//! evidence, the second fits a substitute face and writes the `Tr 3` layer.
//! Both reports come from the write path rather than being assembled here.

use libellus_core::font_subset::FontFace;
use libellus_core::job::{CancelToken, JobId};
use libellus_core::ocr::engine::load_for_language as load_ocr_engine;
use libellus_core::ocr::{self, OcrLayerSpec};
use libellus_core::pdf::save::Materialisation;
use libellus_core::plan::identity;
use libellus_core::source::SourceKey;
use libellus_core::{PageRasterizer, TextProvider};
use libellus_render::Renderer;

use crate::args::{OcrArgs, OcrMode};
use crate::cmd::{at_page, parse, parse_page_spec, read_bytes, render_unavailable_error, write_model};
use crate::context::Context;
use crate::output::{
    emit_json, emit_text, Failure, OcrDetectReport, OcrFontFitReport, OcrLanguageCandidateReport,
    OcrRecognizeReport, REPORT_SCHEMA_VERSION,
};
use crate::CommandResult;

pub fn run(args: &OcrArgs) -> CommandResult {
    match args.mode {
        OcrMode::Detect => detect_run(args),
        OcrMode::RebuildFont => rebuild_run(args),
        OcrMode::Recognize => recognize_run(args),
    }
}

/// Recognises one rasterised page and writes its word boxes through the single
/// write path.
///
/// A pack is resolved before any pixels are read, so a missing local pack is
/// reported with every path searched. The engine is the one honest about
/// whether this build can recognise pixels; this function only moves the words
/// it was given into `Materialisation.ocr_layers`.
fn recognize_run(args: &OcrArgs) -> CommandResult {
    let output = args
        .output
        .as_ref()
        .ok_or_else(|| Failure::usage("ocr --recognize needs -o <out>."))?;
    let font_file = args
        .font_file
        .as_ref()
        .ok_or_else(|| Failure::usage("ocr --recognize needs --font-file <face.ttf>."))?;
    let font = args
        .font
        .as_deref()
        .ok_or_else(|| Failure::usage("ocr --recognize needs --font \"<name>\"."))?;
    let language = args
        .language
        .as_deref()
        .ok_or_else(|| Failure::usage("ocr --recognize needs --lang <code>."))?;

    let emit = |report: OcrRecognizeReport| -> CommandResult {
        if args.json {
            emit_json(&report)
        } else {
            emit_text(&report.human())
        }
    };

    let roots = match &args.pack {
        Some(root) => vec![root.clone()],
        None => ocr::pack::default_roots(),
    };
    let engine = load_ocr_engine(&roots, language)?;
    let pack = engine.pack.path.to_string_lossy().into_owned();

    let (bytes, index, key) = page_context(args)?;
    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    renderer.open_source(key.clone(), &bytes, None)?;

    let indices = [index];
    let pages = ocr::text_layer::recognise_pages(
        JobId::next(),
        &engine,
        &renderer,
        &key,
        &indices,
        args.dpi,
        &CancelToken::new(),
        &mut |_| {},
    )?;

    let mut specs = Vec::new();
    for (slot, words) in pages.into_iter().enumerate() {
        if words.is_empty() {
            continue;
        }
        specs.push(OcrLayerSpec {
            page: indices[slot] + 1,
            words,
            face: FontFace {
                name: font.to_string(),
                path: font_file.clone(),
            },
            show_layer: args.show_layer,
        });
    }

    if specs.is_empty() {
        return emit(OcrRecognizeReport {
            schema_version: REPORT_SCHEMA_VERSION,
            input: args.input.to_string_lossy().into_owned(),
            output: output.to_string_lossy().into_owned(),
            page: args.page,
            language: language.to_string(),
            pack,
            dpi: args.dpi,
            words: 0,
            render_mode: 0,
            written: false,
            note: "The engine returned no word boxes, so no text layer was written.".to_string(),
            limitation: ocr::WORD_BOX_LIMITATION.to_string(),
        });
    }

    let materialisation = Materialisation {
        ocr_layers: specs,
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
    let applied = materialisation
        .ocr_layer_reports
        .borrow()
        .first()
        .cloned()
        .ok_or_else(|| {
            Failure::usage("The OCR layer was not applied, so there is nothing to report.")
        })?;
    let actual = match &written {
        Some(written) => written.path.to_string_lossy().into_owned(),
        None => output.to_string_lossy().into_owned(),
    };

    emit(OcrRecognizeReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().into_owned(),
        output: actual,
        page: applied.page,
        language: language.to_string(),
        pack,
        dpi: args.dpi,
        words: applied.words,
        render_mode: applied.render_mode,
        written: written.is_some(),
        note: applied.note,
        limitation: ocr::WORD_BOX_LIMITATION.to_string(),
    })
}

/// Reads the bytes once and resolves the single 1-based page the CLI asks for.
///
/// Both `--detect`/`--rebuild-font` and `--recognize` need this, and the
/// 1-based-to-0-based conversion belongs to the CLI boundary only.
fn page_context(args: &OcrArgs) -> Result<(Vec<u8>, u32, SourceKey), Failure> {
    let bytes = read_bytes(&args.input)?;
    let page_count = crate::count_as_u32(parse(&bytes)?.page_count());
    let index = parse_page_spec(&args.page.to_string(), page_count)?
        .first()
        .copied()
        .ok_or_else(|| Failure::usage("ocr needs exactly one page."))?;
    Ok((bytes, index, SourceKey::of_path(&args.input)))
}

/// Reads the bytes once, checks the page against the document, and extracts
/// the page's recognised lines through the renderer.
fn recognised_lines(args: &OcrArgs) -> Result<Vec<libellus_core::TextLine>, Failure> {
    let (bytes, index, key) = page_context(args)?;
    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    renderer.open_source(key.clone(), &bytes, None)?;
    let lines = renderer
        .extract(&key, index)
        .map_err(|error| Failure::engine(at_page(error, index as usize)))?;
    Ok(lines)
}

fn detect_run(args: &OcrArgs) -> CommandResult {
    let lines = recognised_lines(args)?;
    let text: String = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let suggestion = ocr::detect(&text);

    let roots = match &args.pack {
        Some(root) => vec![root.clone()],
        None => ocr::pack::default_roots(),
    };
    let pack_searched: Vec<String> = match suggestion.language.as_deref() {
        Some(language) => roots
            .iter()
            .map(|root| root.join(language).display().to_string())
            .collect(),
        None => roots.iter().map(|root| root.display().to_string()).collect(),
    };
    let pack = suggestion
        .language
        .as_deref()
        .and_then(|language| ocr::pack::find_pack(&roots, language))
        .map(|pack| pack.path.display().to_string());

    let report = OcrDetectReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: args.input.to_string_lossy().to_string(),
        page: args.page,
        characters: suggestion.characters,
        script: suggestion.script,
        language: suggestion.language,
        language_name: suggestion.language_name,
        ambiguous: suggestion.ambiguous,
        evidence: suggestion.evidence,
        candidates: suggestion
            .candidates
            .iter()
            .map(OcrLanguageCandidateReport::of)
            .collect(),
        pack,
        pack_searched,
        limitation: ocr::DETECT_LIMITATION.to_string(),
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

fn rebuild_run(args: &OcrArgs) -> CommandResult {
    let output = args
        .output
        .as_ref()
        .ok_or_else(|| Failure::usage("ocr --rebuild-font needs -o <out>."))?;
    let font_file = args
        .font_file
        .as_ref()
        .ok_or_else(|| Failure::usage("ocr --rebuild-font needs --font-file <face.ttf>."))?;
    let font = args
        .font
        .as_deref()
        .ok_or_else(|| Failure::usage("ocr --rebuild-font needs --font \"<name>\"."))?;

    let lines = recognised_lines(args)?;
    let words = ocr::words_from_lines(&lines);
    let spec = OcrLayerSpec {
        page: args.page,
        words,
        face: FontFace {
            name: font.to_string(),
            path: font_file.clone(),
        },
        show_layer: args.show_layer,
    };
    let materialisation = Materialisation {
        ocr_layers: vec![spec],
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

    let applied = materialisation
        .ocr_layer_reports
        .borrow()
        .first()
        .cloned()
        .ok_or_else(|| {
            Failure::usage("The OCR layer was not applied, so there is nothing to report.")
        })?;
    let actual = match &written {
        Some(written) => written.path.to_string_lossy().to_string(),
        None => output.to_string_lossy().to_string(),
    };

    let report = OcrFontFitReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output: actual,
        page: applied.page,
        words: applied.words,
        substitute_face: applied.substitute_face,
        base_font: applied.base_font,
        substitute: applied.substitute,
        render_mode: applied.render_mode,
        resource: applied.resource,
        glyphs_embedded: applied.glyphs_embedded,
        max_deviation_pt: applied.max_deviation_pt,
        within_tolerance: applied.within_tolerance,
        written: written.is_some(),
        note: applied.note,
    };

    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}
