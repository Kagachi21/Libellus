//! FR-114: translation through an imported pack.
//!
//! The target languages offered are the pack's own list. A target the pack
//! does not name is refused with the pairs it does offer, listed — never with
//! a count, because a count is a claim about a pack the repository does not
//! carry. The report names the pack and the language pair, and every output
//! segment carries the page number it came from.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::pack::{LanguagePair, ModelPack};
use super::{non_empty_pages, AiRefusal, PageText, AI_LIMITATION};

/// What translates one page's text for one language pair.
pub trait TranslationBackend {
    fn translate(&self, pair: &LanguagePair, text: &str) -> Result<String, AiRefusal>;
}

/// Translation by the pack's own lexicon: a word found in the lexicon is
/// replaced by its entry, and a word not found is kept as written. Lines are
/// preserved.
#[derive(Debug, Clone)]
pub struct LexiconBackend {
    entries: BTreeMap<String, String>,
}

impl LexiconBackend {
    /// Builds the backend from a pack's lexicon file. A pack without one is
    /// refused by name: this build links no inference backend.
    pub fn from_pack(pack: &ModelPack) -> Result<Self, AiRefusal> {
        match pack.lexicon()? {
            Some(entries) => Ok(Self { entries }),
            None => Err(AiRefusal::BackendNotLinked {
                pack: pack.display_name(),
            }),
        }
    }

    pub fn entries(&self) -> usize {
        self.entries.len()
    }
}

impl TranslationBackend for LexiconBackend {
    fn translate(&self, _pair: &LanguagePair, text: &str) -> Result<String, AiRefusal> {
        let mut lines = Vec::new();
        for line in text.lines() {
            let words: Vec<String> = line
                .split_whitespace()
                .map(|word| {
                    let core = word.trim_end_matches(|ch: char| !ch.is_alphanumeric());
                    let trailing = &word[core.len()..];
                    let lower = core.to_lowercase();
                    match self.entries.get(core).or_else(|| self.entries.get(&lower)) {
                        Some(found) => format!("{found}{trailing}"),
                        None => word.to_string(),
                    }
                })
                .collect();
            lines.push(words.join(" "));
        }
        Ok(lines.join("\n"))
    }
}

/// One translated page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslatedPage {
    pub page: u32,
    pub text: String,
}

/// What one translation run did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslateReport {
    /// The pack's name and directory.
    pub pack: String,
    pub source_language: String,
    pub target_language: String,
    /// `source→target`, the pair the report names.
    pub pair: String,
    pub pages: Vec<TranslatedPage>,
    /// Every page cited in `pages`, in order.
    pub citations: Vec<u32>,
    pub limitation: String,
}

impl TranslateReport {
    /// The translated text with a `[page N]` marker before each page.
    pub fn cited_text(&self) -> String {
        let mut out = String::new();
        for page in &self.pages {
            out.push_str(&format!("[page {}]\n{}\n", page.page, page.text));
        }
        out
    }
}

/// Translates the non-empty pages into `target`, a language the pack names.
pub fn translate(
    pack: &ModelPack,
    target: &str,
    pages: &[PageText],
    backend: &dyn TranslationBackend,
) -> Result<TranslateReport, AiRefusal> {
    let wanted = target.trim();
    let pair = pack
        .languages()
        .iter()
        .find(|pair| pair.target.eq_ignore_ascii_case(wanted))
        .ok_or_else(|| AiRefusal::TargetUnsupported {
            target: wanted.to_string(),
            offered: pack.languages().iter().map(LanguagePair::label).collect(),
        })?;

    let present = non_empty_pages(pages);
    if present.is_empty() {
        return Err(AiRefusal::NoText);
    }

    let mut translated = Vec::with_capacity(present.len());
    for page in present {
        let text = backend.translate(pair, &page.text)?;
        translated.push(TranslatedPage {
            page: page.page,
            text,
        });
    }
    let citations = translated.iter().map(|page| page.page).collect();

    Ok(TranslateReport {
        pack: pack.display_name(),
        source_language: pair.source.clone(),
        target_language: pair.target.clone(),
        pair: pair.label(),
        pages: translated,
        citations,
        limitation: AI_LIMITATION.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::pack::PackManifest;
    use std::path::PathBuf;

    fn pack(languages: Vec<LanguagePair>) -> ModelPack {
        ModelPack {
            root: PathBuf::from("demo-pack"),
            manifest: PackManifest {
                name: "Demo".to_string(),
                languages,
                model: None,
                lexicon: None,
            },
        }
    }

    fn en_id() -> LanguagePair {
        LanguagePair {
            source: "en".to_string(),
            target: "id".to_string(),
        }
    }

    fn backend() -> LexiconBackend {
        LexiconBackend {
            entries: BTreeMap::from([
                ("the".to_string(), "itu".to_string()),
                ("report".to_string(), "laporan".to_string()),
            ]),
        }
    }

    #[test]
    fn a_pack_target_translates_pages_and_cites_each_page() {
        let pack = pack(vec![en_id()]);
        let pages = vec![
            PageText {
                page: 2,
                text: "the report.".to_string(),
            },
            PageText {
                page: 4,
                text: String::new(),
            },
        ];
        let report = translate(&pack, "id", &pages, &backend()).expect("translated");
        assert_eq!(report.pack, "Demo (demo-pack)");
        assert_eq!(report.pair, "en→id");
        assert_eq!(report.pages.len(), 1);
        assert_eq!(report.pages[0].page, 2);
        assert_eq!(report.pages[0].text, "itu laporan.");
        assert_eq!(report.citations, vec![2]);
        assert!(report.cited_text().contains("[page 2]"));
    }

    #[test]
    fn an_unoffered_target_is_refused_with_the_packs_own_pairs() {
        let pack = pack(vec![en_id()]);
        let refusal = translate(
            &pack,
            "fr",
            &[PageText {
                page: 1,
                text: "text".to_string(),
            }],
            &backend(),
        )
        .expect_err("refused");
        assert_eq!(refusal.code(), "ai_target_unsupported");
        let message = refusal.message();
        assert!(message.contains("en→id"), "{message}");
        assert!(!message.contains("language(s)"), "{message}");
    }

    #[test]
    fn a_pack_without_a_lexicon_reports_that_no_backend_is_linked() {
        let refusal = LexiconBackend::from_pack(&pack(vec![en_id()])).expect_err("refused");
        assert_eq!(refusal.code(), "ai_backend_not_linked");
    }

    #[test]
    fn no_text_is_refused_rather_than_translated_to_nothing() {
        let pack = pack(vec![en_id()]);
        let refusal = translate(&pack, "id", &[PageText { page: 1, text: "   ".to_string() }], &backend())
            .expect_err("refused");
        assert_eq!(refusal.code(), "ai_no_text");
    }
}
