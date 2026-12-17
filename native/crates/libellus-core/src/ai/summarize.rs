//! FR-78: summarise the open document, citing page numbers.
//!
//! The summary is extractive: sentences chosen from the extracted text and
//! tagged with the page they came from, round-robin across pages so a long
//! document is represented by more than its first page. The report says so in
//! `method`, and every summary sentence carries its page.

use serde::{Deserialize, Serialize};

use super::pack::ModelPack;
use super::{non_empty_pages, AiRefusal, PageText, AI_LIMITATION};

/// How many sentences a summary holds when the caller names no limit.
pub const DEFAULT_MAX_SENTENCES: usize = 5;

/// One summary sentence and the page it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummarySentence {
    pub page: u32,
    pub text: String,
}

/// What one summarise run produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryReport {
    pub pack: String,
    /// `extractive`: no generative model is linked in this build.
    pub method: String,
    pub summary: Vec<SummarySentence>,
    pub citations: Vec<u32>,
    pub limitation: String,
}

impl SummaryReport {
    /// The summary with `[page N]` before each sentence.
    pub fn cited_text(&self) -> String {
        let mut out = String::new();
        for sentence in &self.summary {
            out.push_str(&format!("[page {}] {}\n", sentence.page, sentence.text));
        }
        out
    }
}

/// Summarises `pages` in at most `max_sentences` cited sentences.
pub fn summarize(
    pack: &ModelPack,
    pages: &[PageText],
    max_sentences: usize,
) -> Result<SummaryReport, AiRefusal> {
    let present = non_empty_pages(pages);
    if present.is_empty() {
        return Err(AiRefusal::NoText);
    }
    let limit = max_sentences.max(1);
    let mut per_page: Vec<(u32, Vec<String>)> = present
        .iter()
        .map(|page| (page.page, sentences(&page.text)))
        .collect();

    let mut summary: Vec<SummarySentence> = Vec::new();
    let mut index = 0usize;
    loop {
        let mut added = false;
        for (page, list) in per_page.iter_mut() {
            if summary.len() >= limit {
                break;
            }
            if let Some(sentence) = list.get(index) {
                summary.push(SummarySentence {
                    page: *page,
                    text: sentence.clone(),
                });
                added = true;
            }
        }
        if !added || summary.len() >= limit {
            break;
        }
        index += 1;
    }

    if summary.is_empty() {
        let page = present[0];
        let first = page
            .text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("")
            .to_string();
        summary.push(SummarySentence {
            page: page.page,
            text: first,
        });
    }

    let citations = summary.iter().map(|sentence| sentence.page).collect();
    Ok(SummaryReport {
        pack: pack.display_name(),
        method: "extractive".to_string(),
        summary,
        citations,
        limitation: AI_LIMITATION.to_string(),
    })
}

fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        current.push(ch);
        if matches!(ch, '.' | '!' | '?' | '\n') {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            current.clear();
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::pack::{LanguagePair, PackManifest};
    use std::path::PathBuf;

    fn pack() -> ModelPack {
        ModelPack {
            root: PathBuf::from("demo-pack"),
            manifest: PackManifest {
                name: "Demo".to_string(),
                languages: vec![LanguagePair {
                    source: "en".to_string(),
                    target: "id".to_string(),
                }],
                model: None,
                lexicon: None,
            },
        }
    }

    #[test]
    fn every_summary_sentence_carries_its_page_and_the_report_cites_pages() {
        let pages = vec![
            PageText {
                page: 1,
                text: "First sentence here. Second sentence here.".to_string(),
            },
            PageText {
                page: 3,
                text: "Third page opens with this.".to_string(),
            },
        ];
        let report = summarize(&pack(), &pages, 3).expect("summary");
        assert_eq!(report.method, "extractive");
        assert_eq!(report.summary.len(), 3);
        assert!(report.summary.iter().all(|sentence| sentence.text.len() > 0));
        assert!(report.citations.contains(&1));
        assert!(report.citations.contains(&3));
        assert!(report.cited_text().contains("[page 1]"));
        assert!(report.cited_text().contains("[page 3]"));
    }

    #[test]
    fn a_page_with_no_sentence_terminator_still_produces_a_cited_line() {
        let pages = vec![PageText {
            page: 7,
            text: "bare line".to_string(),
        }];
        let report = summarize(&pack(), &pages, 5).expect("summary");
        assert_eq!(report.summary.len(), 1);
        assert_eq!(report.summary[0].page, 7);
        assert_eq!(report.citations, vec![7]);
    }

    #[test]
    fn no_text_is_refused() {
        let refusal = summarize(&pack(), &[PageText { page: 1, text: " ".to_string() }], 3)
            .expect_err("refused");
        assert_eq!(refusal.code(), "ai_no_text");
    }
}
