//! FR-78, FR-79 and FR-114: document assistant through an imported pack.
//!
//! Nothing here opens a socket and nothing downloads a model. A pack is a
//! local directory with a `pack.json` manifest naming the pack, its language
//! pairs, and optionally a lexicon or model file. When no pack is found the
//! refusal is [`crate::ErrorCode::AiModelMissing`] naming every searched path.
//!
//! The language list offered is the pack's own list. No string in this module
//! states a language count: a count is a claim about a pack, and the pack is
//! not in this repository.
//!
//! Translation runs through a [`translate::TranslationBackend`]. The backend
//! linked here is [`translate::LexiconBackend`], which looks words up in the
//! pack's own lexicon; a pack without a lexicon reports that no inference
//! backend is linked rather than pretending to translate. Summaries and
//! answers are extractive — sentences selected from the document and cited by
//! page — and say so in their report.

pub mod ask;
pub mod pack;
pub mod summarize;
pub mod translate;

pub use ask::{ask, AskReport};
pub use pack::{default_roots, discover, load, LanguagePair, ModelPack, PackManifest};
pub use summarize::{summarize, SummaryReport, SummarySentence};
pub use translate::{
    translate, LexiconBackend, TranslateReport, TranslatedPage, TranslationBackend,
};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult, ErrorCode};

/// What the assistant does not claim.
pub const AI_LIMITATION: &str = "The assistant works only from text extracted from the document and from a pack imported from a local directory; nothing is downloaded and no socket is opened. Summaries and answers are extractive sentences cited by page, and translation uses the pack's own lexicon unless a backend is linked.";

/// One page's extracted text, as the assistant sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageText {
    /// 1-based page number.
    pub page: u32,
    pub text: String,
}

/// A condition that stops an assistant request, with a stable code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiRefusal {
    /// No pack was found in any searched root.
    ModelMissing { searched: Vec<std::path::PathBuf> },
    /// A pack directory has no `pack.json`.
    ManifestMissing { dir: std::path::PathBuf },
    /// The manifest could not be read or names no languages.
    ManifestInvalid {
        path: std::path::PathBuf,
        detail: String,
    },
    /// The requested target is not one of the pack's language pairs.
    TargetUnsupported {
        target: String,
        offered: Vec<String>,
    },
    /// No page carried any text to work from.
    NoText,
    /// The question was empty.
    EmptyQuestion,
    /// The pack carries no lexicon and no inference backend is linked.
    BackendNotLinked { pack: String },
    /// A backend returned an error.
    BackendFailed { detail: String },
}

impl AiRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::ModelMissing { .. } => "ai_model_missing",
            Self::ManifestMissing { .. } => "ai_manifest_missing",
            Self::ManifestInvalid { .. } => "ai_manifest_invalid",
            Self::TargetUnsupported { .. } => "ai_target_unsupported",
            Self::NoText => "ai_no_text",
            Self::EmptyQuestion => "ai_empty_question",
            Self::BackendNotLinked { .. } => "ai_backend_not_linked",
            Self::BackendFailed { .. } => "ai_backend_failed",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::ModelMissing { searched } => {
                let mut list = String::new();
                for path in searched {
                    list.push_str(&format!("\n  {}", path.display()));
                }
                format!("No model pack was found in the searched paths:{list}")
            }
            Self::ManifestMissing { dir } => format!(
                "{} holds no pack.json, so it is not a model pack.",
                dir.display()
            ),
            Self::ManifestInvalid { path, detail } => {
                format!("{} could not be read as a pack manifest: {detail}", path.display())
            }
            Self::TargetUnsupported { target, offered } => format!(
                "This pack does not offer `{target}` as a target language. The pack offers these pairs: {}.",
                offered.join(", ")
            ),
            Self::NoText => {
                "No text was extracted from the selected pages, so there is nothing to work from."
                    .to_string()
            }
            Self::EmptyQuestion => "A question is required.".to_string(),
            Self::BackendNotLinked { pack } => format!(
                "The pack {pack} carries no lexicon, and no inference backend is linked in this build."
            ),
            Self::BackendFailed { detail } => format!("The translation backend failed: {detail}"),
        }
    }

    pub fn error(&self) -> CoreError {
        let code = match self {
            Self::ModelMissing { .. } => ErrorCode::AiModelMissing,
            _ => ErrorCode::Unsupported,
        };
        CoreError::new(code)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

impl From<AiRefusal> for CoreError {
    fn from(refusal: AiRefusal) -> Self {
        refusal.error()
    }
}

/// Joins the non-empty pages' text for a request that works per page.
pub(crate) fn non_empty_pages(pages: &[PageText]) -> Vec<&PageText> {
    pages
        .iter()
        .filter(|page| !page.text.trim().is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_model_is_the_ai_model_missing_code_naming_searched_paths() {
        let refusal = AiRefusal::ModelMissing {
            searched: vec![
                std::path::PathBuf::from("first"),
                std::path::PathBuf::from("second"),
            ],
        };
        let error = refusal.error();
        assert_eq!(error.code, ErrorCode::AiModelMissing);
        let message = refusal.message();
        let first = message.find("first").expect("first path");
        let second = message.find("second").expect("second path");
        assert!(first < second, "search order preserved: {message}");
    }

    #[test]
    fn an_unsupported_target_lists_the_pack_pairs_and_no_count() {
        let refusal = AiRefusal::TargetUnsupported {
            target: "fr".to_string(),
            offered: vec!["en→id".to_string(), "en→jv".to_string()],
        };
        let message = refusal.message();
        assert!(message.contains("en→id"));
        assert!(message.contains("en→jv"));
        assert!(!message.contains(" 2 "), "no language count in a displayed string: {message}");
    }
}
