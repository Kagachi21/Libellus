//! FR-79: question and answer over the open document, with page citations.
//!
//! The prompt is assembled from extracted text only — no HTTP client and no
//! download call exist anywhere in this module. The answer is extractive: the
//! sentences that share the most words with the question, each tagged with
//! its page. Every answer carries at least one page reference, including the
//! fallback when nothing matches.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::pack::ModelPack;
use super::{non_empty_pages, AiRefusal, PageText, AI_LIMITATION};

/// What one question produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskReport {
    pub pack: String,
    pub question: String,
    pub answer: String,
    /// Pages the answer cites. Never empty.
    pub citations: Vec<u32>,
    pub pages_searched: Vec<u32>,
    pub limitation: String,
}

/// Answers `question` from the extracted `pages`.
pub fn ask(pack: &ModelPack, pages: &[PageText], question: &str) -> Result<AskReport, AiRefusal> {
    let question = question.trim();
    if question.is_empty() {
        return Err(AiRefusal::EmptyQuestion);
    }
    let present = non_empty_pages(pages);
    if present.is_empty() {
        return Err(AiRefusal::NoText);
    }

    let terms = terms(question);
    // (score, page, document order, sentence)
    let mut scored: Vec<(usize, u32, usize, String)> = Vec::new();
    let mut order = 0usize;
    let mut pages_searched = Vec::with_capacity(present.len());
    for page in &present {
        pages_searched.push(page.page);
        for sentence in sentences(&page.text) {
            let lower = sentence.to_lowercase();
            let score = terms
                .iter()
                .filter(|term| lower.contains(term.as_str()))
                .count();
            scored.push((score, page.page, order, sentence));
            order += 1;
        }
    }
    if scored.is_empty() {
        return Err(AiRefusal::NoText);
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)));

    let best: Vec<&(usize, u32, usize, String)> =
        scored.iter().filter(|item| item.0 > 0).take(2).collect();

    let (answer, citations) = if best.is_empty() {
        let first = &scored[0];
        let page = first.1;
        (
            format!(
                "No sentence matches the question; the document's text begins on page {page} [page {page}]: {}",
                first.3
            ),
            vec![page],
        )
    } else {
        let mut answer = String::new();
        let mut citations: Vec<u32> = Vec::new();
        for (index, item) in best.iter().enumerate() {
            if index > 0 {
                answer.push(' ');
            }
            answer.push_str(&format!("[page {}] {}", item.1, item.3));
            if !citations.contains(&item.1) {
                citations.push(item.1);
            }
        }
        (answer, citations)
    };

    Ok(AskReport {
        pack: pack.display_name(),
        question: question.to_string(),
        answer,
        citations,
        pages_searched,
        limitation: AI_LIMITATION.to_string(),
    })
}

fn terms(question: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for word in question.split(|ch: char| !ch.is_alphanumeric()) {
        let lower = word.to_lowercase();
        if lower.chars().count() >= 3 && seen.insert(lower.clone()) {
            out.push(lower);
        }
    }
    out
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

    fn pages() -> Vec<PageText> {
        vec![
            PageText {
                page: 1,
                text: "This agreement starts on the first day.".to_string(),
            },
            PageText {
                page: 3,
                text: "The withdrawal period is fourteen days. Withdrawal must be written.".to_string(),
            },
        ]
    }

    #[test]
    fn an_answer_cites_the_page_it_came_from() {
        let report = ask(&pack(), &pages(), "How long is the withdrawal period?").expect("answer");
        assert!(report.answer.contains("[page 3]"), "{}", report.answer);
        assert!(report.citations.contains(&3));
        assert_eq!(report.pages_searched, vec![1, 3]);
        assert_eq!(report.pack, "Demo (demo-pack)");
    }

    #[test]
    fn an_unmatched_question_still_carries_a_page_reference() {
        let report = ask(&pack(), &pages(), "zzz qqq").expect("answer");
        assert!(report.answer.contains("[page 1]"), "{}", report.answer);
        assert_eq!(report.citations, vec![1]);
    }

    #[test]
    fn an_empty_question_is_refused() {
        let refusal = ask(&pack(), &pages(), "   ").expect_err("refused");
        assert_eq!(refusal.code(), "ai_empty_question");
    }

    #[test]
    fn a_document_with_no_text_is_refused() {
        let refusal = ask(
            &pack(),
            &[PageText { page: 1, text: String::new() }],
            "anything",
        )
        .expect_err("refused");
        assert_eq!(refusal.code(), "ai_no_text");
    }
}
