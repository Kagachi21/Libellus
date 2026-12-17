//! `ai summarize`, `ai ask` and `ai translate` — FR-78, FR-79 and FR-114.
//!
//! The pack is resolved before the document is opened: a run with no pack
//! must fail naming every searched path whether or not the input exists.
//! Page text comes from the renderer's `TextProvider` seam; nothing here
//! opens a socket and nothing is written.

use libellus_core::ai::{self, AiRefusal, ModelPack, PageText};
use libellus_core::source::SourceKey;
use libellus_core::TextProvider;
use libellus_render::Renderer;

use crate::args::{AiArgs, AiMode};
use crate::cmd::{at_page, parse, parse_page_spec, read_bytes, render_unavailable_error};
use crate::output::{
    emit_json, emit_text, AiAskReport, AiSummaryReport, AiSummarySentenceReport,
    AiTranslatePageReport, AiTranslateReport, Failure, REPORT_SCHEMA_VERSION,
};
use crate::CommandResult;

pub fn run(args: &AiArgs) -> CommandResult {
    let roots = match &args.pack {
        Some(root) => vec![root.clone()],
        None => ai::default_roots(),
    };
    let pack = ai::discover(&roots).map_err(engine)?;
    let pages = extracted_pages(args)?;

    match args.mode {
        AiMode::Summarize => summarize_run(args, &pack, &pages),
        AiMode::Ask => ask_run(args, &pack, &pages),
        AiMode::Translate => translate_run(args, &pack, &pages),
    }
}

fn engine(refusal: AiRefusal) -> Failure {
    Failure::engine(refusal.error())
}

/// Extracts the selected pages' text through the renderer, one entry per page.
fn extracted_pages(args: &AiArgs) -> Result<Vec<PageText>, Failure> {
    let bytes = read_bytes(&args.input)?;
    let context = parse(&bytes)?;
    let page_count = crate::count_as_u32(context.page_count());
    let indices = match &args.pages {
        Some(spec) => parse_page_spec(spec, page_count)?,
        None => (0..page_count).collect(),
    };

    let renderer =
        Renderer::new().map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
    let key = SourceKey::of_path(&args.input);
    renderer.open_source(key.clone(), &bytes, None)?;

    let mut pages = Vec::with_capacity(indices.len());
    for index in indices {
        let lines = renderer
            .extract(&key, index)
            .map_err(|error| Failure::engine(at_page(error, index as usize)))?;
        let text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        pages.push(PageText {
            page: index.saturating_add(1),
            text,
        });
    }
    Ok(pages)
}

fn language_labels(pack: &ModelPack) -> Vec<String> {
    pack.languages().iter().map(ai::LanguagePair::label).collect()
}

fn summarize_run(args: &AiArgs, pack: &ModelPack, pages: &[PageText]) -> CommandResult {
    let report = ai::summarize(pack, pages, args.max_sentences).map_err(engine)?;
    let output = AiSummaryReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: args.input.to_string_lossy().to_string(),
        pack: report.pack,
        languages: language_labels(pack),
        method: report.method,
        summary: report
            .summary
            .into_iter()
            .map(|sentence| AiSummarySentenceReport {
                page: sentence.page,
                text: sentence.text,
            })
            .collect(),
        citations: report.citations,
        limitation: report.limitation,
    };
    if args.json {
        emit_json(&output)
    } else {
        emit_text(&output.human())
    }
}

fn ask_run(args: &AiArgs, pack: &ModelPack, pages: &[PageText]) -> CommandResult {
    let question = args
        .question
        .as_deref()
        .ok_or_else(|| Failure::usage("ai ask needs --question \"<text>\"."))?;
    let report = ai::ask(pack, pages, question).map_err(engine)?;
    let output = AiAskReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: args.input.to_string_lossy().to_string(),
        pack: report.pack,
        question: report.question,
        answer: report.answer,
        citations: report.citations,
        pages_searched: report.pages_searched,
        limitation: report.limitation,
    };
    if args.json {
        emit_json(&output)
    } else {
        emit_text(&output.human())
    }
}

fn translate_run(args: &AiArgs, pack: &ModelPack, pages: &[PageText]) -> CommandResult {
    let target = args
        .to
        .as_deref()
        .ok_or_else(|| Failure::usage("ai translate needs --to <lang>."))?;
    let backend = ai::LexiconBackend::from_pack(pack).map_err(engine)?;
    let report = ai::translate(pack, target, pages, &backend).map_err(engine)?;
    let output = AiTranslateReport {
        schema_version: REPORT_SCHEMA_VERSION,
        source: args.input.to_string_lossy().to_string(),
        pack: report.pack,
        pair: report.pair,
        source_language: report.source_language,
        target_language: report.target_language,
        pages: report
            .pages
            .into_iter()
            .map(|page| AiTranslatePageReport {
                page: page.page,
                text: page.text,
            })
            .collect(),
        citations: report.citations,
        limitation: report.limitation,
    };
    if args.json {
        emit_json(&output)
    } else {
        emit_text(&output.human())
    }
}
