//! FR-107: suggest a language from the characters already recognised on a page.
//!
//! The detector is deterministic and evidence-first. It counts letters per
//! script, then scores the languages known for the dominant script on two
//! kinds of evidence: characters distinctive to a language, and common words.
//! The evidence is returned with the suggestion so a caller can print why.
//!
//! **Ambiguous is an answer.** When two scripts both carry a substantial share
//! of the page, when no language-specific evidence matches, or when the top
//! two languages tie, the result says `ambiguous` and names no language. A
//! guess here would be indistinguishable from a detection and would pick a
//! pack the page does not support.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What detection does not claim.
pub const DETECT_LIMITATION: &str = "Detection is a suggestion from the characters already recognised on the page: script counts, distinctive characters and common words only. An ambiguous page is reported ambiguous rather than guessed, and the pack actually used is reported separately.";

/// A share of the page below this fraction of the dominant script is treated
/// as noise rather than as a second language.
const MIXED_SCRIPT_FLOOR: u32 = 5;

/// One script a letter can belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Script {
    Latin,
    Cyrillic,
    Greek,
    Arabic,
    Hebrew,
    Han,
    Hiragana,
    Katakana,
    Hangul,
    Devanagari,
    Thai,
    Other,
}

impl Script {
    pub fn as_str(self) -> &'static str {
        match self {
            Script::Latin => "latin",
            Script::Cyrillic => "cyrillic",
            Script::Greek => "greek",
            Script::Arabic => "arabic",
            Script::Hebrew => "hebrew",
            Script::Han => "han",
            Script::Hiragana => "hiragana",
            Script::Katakana => "katakana",
            Script::Hangul => "hangul",
            Script::Devanagari => "devanagari",
            Script::Thai => "thai",
            Script::Other => "other",
        }
    }

    /// The script of `ch`, or `None` for a digit, punctuation, a space or a
    /// symbol. Only letters vote.
    pub fn of(ch: char) -> Option<Script> {
        if !ch.is_alphabetic() {
            return None;
        }
        let code = ch as u32;
        let script = match code {
            0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x024F | 0x1E00..=0x1EFF => Script::Latin,
            0x0400..=0x052F => Script::Cyrillic,
            0x0370..=0x03FF | 0x1F00..=0x1FFF => Script::Greek,
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF => Script::Arabic,
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => Script::Hebrew,
            0x3040..=0x309F => Script::Hiragana,
            0x30A0..=0x30FF | 0x31F0..=0x31FF => Script::Katakana,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF => Script::Han,
            0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F => Script::Hangul,
            0x0900..=0x097F => Script::Devanagari,
            0x0E00..=0x0E7F => Script::Thai,
            _ => Script::Other,
        };
        Some(script)
    }
}

/// How many letters of one script the page carried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCount {
    pub script: String,
    pub characters: u32,
}

/// One language the detector considered, with the evidence behind its score.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageScore {
    pub language: String,
    pub name: String,
    pub score: u32,
    pub evidence: Vec<String>,
}

/// The detector's answer for one page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageSuggestion {
    /// `None` when ambiguous or when the page has no recognised letters.
    pub language: Option<String>,
    pub language_name: Option<String>,
    pub script: Option<String>,
    /// True when the evidence points more than one way.
    pub ambiguous: bool,
    pub characters: u32,
    pub scripts: Vec<ScriptCount>,
    pub candidates: Vec<LanguageScore>,
    /// Why this answer, in sentences a report can print.
    pub evidence: Vec<String>,
}

struct Profile {
    code: &'static str,
    name: &'static str,
    script: Script,
    distinctive: &'static [char],
    common: &'static [&'static str],
}

const PROFILES: &[Profile] = &[
    Profile {
        code: "en",
        name: "English",
        script: Script::Latin,
        distinctive: &[],
        common: &[
            "the", "and", "of", "to", "in", "is", "that", "for", "with", "on", "as", "by", "this",
            "be", "are", "it", "from",
        ],
    },
    Profile {
        code: "id",
        name: "Indonesian",
        script: Script::Latin,
        distinctive: &[],
        common: &[
            "dan", "yang", "di", "ini", "itu", "dengan", "untuk", "dari", "tidak", "pada",
            "adalah", "ke", "dalam", "akan", "sebagai", "atau", "juga",
        ],
    },
    Profile {
        code: "fr",
        name: "French",
        script: Script::Latin,
        distinctive: &['é', 'è', 'ê', 'ë', 'à', 'â', 'ç', 'î', 'ï', 'ô', 'ù', 'û', 'œ', 'æ'],
        common: &["le", "la", "les", "et", "des", "de", "du", "un", "une", "est", "dans", "pour", "que", "qui", "pas"],
    },
    Profile {
        code: "de",
        name: "German",
        script: Script::Latin,
        distinctive: &['ä', 'ö', 'ü', 'ß'],
        common: &["der", "die", "das", "und", "ist", "nicht", "mit", "von", "zu", "den", "dem", "ein", "eine", "auf", "für"],
    },
    Profile {
        code: "es",
        name: "Spanish",
        script: Script::Latin,
        distinctive: &['ñ', '¿', '¡', 'á', 'í', 'ó', 'ú'],
        common: &["el", "la", "los", "las", "y", "de", "que", "en", "un", "una", "por", "con", "para", "no", "es"],
    },
    Profile {
        code: "pt",
        name: "Portuguese",
        script: Script::Latin,
        distinctive: &['ã', 'õ', 'ç', 'á', 'é', 'í', 'ó', 'ú', 'â', 'ê', 'ô', 'à'],
        common: &["o", "a", "os", "as", "e", "de", "que", "em", "um", "uma", "para", "com", "não", "do", "da"],
    },
    Profile {
        code: "it",
        name: "Italian",
        script: Script::Latin,
        distinctive: &['ì', 'ò', 'ù'],
        common: &["il", "lo", "la", "gli", "le", "e", "di", "che", "in", "un", "una", "per", "con", "non", "del"],
    },
    Profile {
        code: "nl",
        name: "Dutch",
        script: Script::Latin,
        distinctive: &[],
        common: &["de", "het", "een", "en", "van", "in", "is", "dat", "op", "te", "voor", "met", "niet", "zijn"],
    },
    Profile {
        code: "tr",
        name: "Turkish",
        script: Script::Latin,
        distinctive: &['ğ', 'ı', 'ş', 'ç', 'ö', 'ü'],
        common: &["ve", "bir", "bu", "için", "ile", "da", "de", "çok", "var", "olan", "gibi"],
    },
    Profile {
        code: "pl",
        name: "Polish",
        script: Script::Latin,
        distinctive: &['ą', 'ć', 'ę', 'ł', 'ń', 'ó', 'ś', 'ź', 'ż'],
        common: &["i", "w", "nie", "na", "do", "z", "że", "się", "jest", "to", "dla", "jak"],
    },
    Profile {
        code: "vi",
        name: "Vietnamese",
        script: Script::Latin,
        distinctive: &[
            'ă', 'â', 'đ', 'ê', 'ô', 'ơ', 'ư', 'ạ', 'ả', 'ấ', 'ầ', 'ẩ', 'ẫ', 'ậ', 'ắ', 'ằ', 'ẳ',
            'ẵ', 'ặ', 'ẹ', 'ẻ', 'ẽ', 'ế', 'ề', 'ể', 'ễ', 'ệ', 'ỉ', 'ị', 'ọ', 'ỏ', 'ố', 'ồ', 'ổ',
            'ỗ', 'ộ', 'ớ', 'ờ', 'ở', 'ỡ', 'ợ', 'ụ', 'ủ', 'ứ', 'ừ', 'ử', 'ữ', 'ự', 'ỳ', 'ỵ', 'ỷ',
            'ỹ',
        ],
        common: &["và", "của", "là", "có", "không", "được", "trong", "một", "những", "cho", "người", "các"],
    },
    Profile {
        code: "ru",
        name: "Russian",
        script: Script::Cyrillic,
        distinctive: &['ё', 'ы', 'э', 'ъ'],
        common: &["и", "в", "не", "на", "что", "с", "по", "это", "как", "для", "из", "к", "он", "она"],
    },
    Profile {
        code: "ar",
        name: "Arabic",
        script: Script::Arabic,
        distinctive: &[],
        common: &["في", "من", "على", "إلى", "أن", "التي", "الذي", "هذا", "هذه", "مع", "عن", "كان", "لا"],
    },
    Profile {
        code: "fa",
        name: "Persian",
        script: Script::Arabic,
        distinctive: &['پ', 'چ', 'ژ', 'گ'],
        common: &["و", "در", "به", "از", "که", "این", "را", "است", "برای"],
    },
    Profile {
        code: "he",
        name: "Hebrew",
        script: Script::Hebrew,
        distinctive: &[],
        common: &["של", "את", "על", "לא", "זה", "היא", "הוא", "עם", "כי", "גם", "או", "אם"],
    },
    Profile {
        code: "el",
        name: "Greek",
        script: Script::Greek,
        distinctive: &[],
        common: &["και", "το", "τη", "των", "είναι", "για", "με", "από", "που", "να", "δεν"],
    },
    Profile {
        code: "th",
        name: "Thai",
        script: Script::Thai,
        distinctive: &[],
        common: &["และ", "ของ", "ใน", "ที่", "เป็น", "ได้", "ไม่", "ให้", "กับ", "การ"],
    },
    Profile {
        code: "hi",
        name: "Hindi",
        script: Script::Devanagari,
        distinctive: &[],
        common: &["और", "का", "की", "के", "में", "है", "से", "को", "पर", "यह", "वह"],
    },
];

/// Suggests a language for `text`.
pub fn detect(text: &str) -> LanguageSuggestion {
    let mut counts: BTreeMap<Script, u32> = BTreeMap::new();
    let mut letters: u32 = 0;
    for ch in text.chars() {
        if let Some(script) = Script::of(ch) {
            *counts.entry(script).or_insert(0) += 1;
            letters = letters.saturating_add(1);
        }
    }

    let mut ranked: Vec<(Script, u32)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let scripts: Vec<ScriptCount> = ranked
        .iter()
        .map(|(script, count)| ScriptCount {
            script: script.as_str().to_string(),
            characters: *count,
        })
        .collect();

    if letters == 0 {
        return LanguageSuggestion {
            language: None,
            language_name: None,
            script: None,
            ambiguous: false,
            characters: 0,
            scripts,
            candidates: Vec::new(),
            evidence: vec![
                "no recognised characters on this page, so no language can be suggested".to_string(),
            ],
        };
    }

    let count_of = |script: Script| -> u32 {
        ranked
            .iter()
            .find(|(candidate, _)| *candidate == script)
            .map(|(_, count)| *count)
            .unwrap_or(0)
    };
    let kana = count_of(Script::Hiragana).saturating_add(count_of(Script::Katakana));
    let hangul = count_of(Script::Hangul);
    let han = count_of(Script::Han);

    let family = |script: Script| -> &'static str {
        if kana > 0 && matches!(script, Script::Han | Script::Hiragana | Script::Katakana) {
            "japanese"
        } else if hangul > 0 && matches!(script, Script::Han | Script::Hangul) {
            "korean"
        } else {
            script.as_str()
        }
    };

    let (dominant_script, dominant_count) = ranked[0];
    let dominant_family = family(dominant_script);

    let mut evidence: Vec<String> = ranked
        .iter()
        .map(|(script, count)| {
            format!(
                "script {}: {} of {} letters",
                script.as_str(),
                count,
                letters
            )
        })
        .collect();

    let foreign: Vec<(Script, u32)> = ranked
        .iter()
        .copied()
        .filter(|(script, count)| family(*script) != dominant_family && *count > 0)
        .filter(|(_, count)| count.saturating_mul(MIXED_SCRIPT_FLOOR) >= dominant_count)
        .collect();
    if !foreign.is_empty() {
        let named: Vec<String> = foreign
            .iter()
            .map(|(script, count)| format!("{}={}", script.as_str(), count))
            .collect();
        evidence.push(format!(
            "more than one script carries a substantial share of the page: {} alongside {}={}",
            named.join(", "),
            dominant_script.as_str(),
            dominant_count
        ));
        return LanguageSuggestion {
            language: None,
            language_name: None,
            script: Some(dominant_script.as_str().to_string()),
            ambiguous: true,
            characters: letters,
            scripts,
            candidates: Vec::new(),
            evidence,
        };
    }

    // Scripts that identify a language on their own: kana is Japanese, hangul
    // is Korean, and Han without kana or hangul is Chinese.
    let script_language: Option<(&'static str, &'static str)> = match dominant_family {
        "japanese" => Some(("ja", "Japanese")),
        "korean" => Some(("ko", "Korean")),
        _ if dominant_script == Script::Han && han > 0 => Some(("zh", "Chinese")),
        _ => None,
    };
    if let Some((code, name)) = script_language {
        evidence.push(format!(
            "script {} identifies {}",
            dominant_script.as_str(),
            name
        ));
        let candidate = LanguageScore {
            language: code.to_string(),
            name: name.to_string(),
            score: dominant_count,
            evidence: evidence.clone(),
        };
        return LanguageSuggestion {
            language: Some(code.to_string()),
            language_name: Some(name.to_string()),
            script: Some(dominant_script.as_str().to_string()),
            ambiguous: false,
            characters: letters,
            scripts,
            candidates: vec![candidate],
            evidence,
        };
    }

    let profiles: Vec<&Profile> = PROFILES
        .iter()
        .filter(|profile| profile.script == dominant_script)
        .collect();
    if profiles.is_empty() {
        evidence.push(format!(
            "no language profile is known for script {}, so no language is suggested",
            dominant_script.as_str()
        ));
        return LanguageSuggestion {
            language: None,
            language_name: None,
            script: Some(dominant_script.as_str().to_string()),
            ambiguous: true,
            characters: letters,
            scripts,
            candidates: Vec::new(),
            evidence,
        };
    }

    let lowered = text.to_lowercase();
    let words: Vec<&str> = lowered
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();

    let mut candidates: Vec<LanguageScore> = profiles
        .iter()
        .map(|profile| score_profile(profile, &lowered, &words))
        .collect();
    candidates.sort_by(|a, b| b.score.cmp(&a.score).then(a.language.cmp(&b.language)));

    let top = &candidates[0];
    if top.score == 0 {
        evidence.push(
            "no distinctive character or common word matched a known language, so no language is suggested"
                .to_string(),
        );
        return LanguageSuggestion {
            language: None,
            language_name: None,
            script: Some(dominant_script.as_str().to_string()),
            ambiguous: true,
            characters: letters,
            scripts,
            candidates,
            evidence,
        };
    }

    if candidates.len() > 1 && candidates[1].score == top.score {
        evidence.push(format!(
            "tie between {} and {} at score {}, so no language is suggested",
            top.language, candidates[1].language, top.score
        ));
        return LanguageSuggestion {
            language: None,
            language_name: None,
            script: Some(dominant_script.as_str().to_string()),
            ambiguous: true,
            characters: letters,
            scripts,
            candidates,
            evidence,
        };
    }

    let language = top.language.clone();
    let language_name = top.name.clone();
    evidence.extend(top.evidence.iter().cloned());
    LanguageSuggestion {
        language: Some(language),
        language_name: Some(language_name),
        script: Some(dominant_script.as_str().to_string()),
        ambiguous: false,
        characters: letters,
        scripts,
        candidates,
        evidence,
    }
}

fn score_profile(profile: &Profile, lowered: &str, words: &[&str]) -> LanguageScore {
    let mut evidence = Vec::new();
    let mut distinctive_hits = 0u32;

    if !profile.distinctive.is_empty() {
        let mut counts: BTreeMap<char, u32> = BTreeMap::new();
        for ch in lowered.chars() {
            if profile.distinctive.contains(&ch) {
                *counts.entry(ch).or_insert(0) += 1;
                distinctive_hits = distinctive_hits.saturating_add(1);
            }
        }
        if distinctive_hits > 0 {
            let listed: Vec<String> = counts
                .iter()
                .map(|(ch, count)| format!("{ch}×{count}"))
                .collect();
            evidence.push(format!(
                "distinctive characters for {}: {}",
                profile.code,
                listed.join(", ")
            ));
        }
    }

    let mut common_hits = 0u32;
    let mut seen: Vec<&'static str> = Vec::new();
    for word in words {
        if let Some(known) = profile.common.iter().copied().find(|entry| entry == word) {
            common_hits = common_hits.saturating_add(1);
            if !seen.contains(&known) {
                seen.push(known);
            }
        }
    }
    if common_hits > 0 {
        let shown: Vec<&str> = seen.iter().copied().take(6).collect();
        evidence.push(format!(
            "common words for {}: {} ({} hit(s))",
            profile.code,
            shown.join(", "),
            common_hits
        ));
    }

    LanguageScore {
        language: profile.code.to_string(),
        name: profile.name.to_string(),
        score: distinctive_hits.saturating_mul(2).saturating_add(common_hits),
        evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_prose_is_suggested_with_its_common_words_as_evidence() {
        let suggestion = detect("The report is on the table and the figures are in the appendix.");
        assert!(!suggestion.ambiguous);
        assert_eq!(suggestion.language.as_deref(), Some("en"));
        assert_eq!(suggestion.script.as_deref(), Some("latin"));
        assert!(suggestion
            .evidence
            .iter()
            .any(|line| line.contains("common words for en")));
        assert!(suggestion
            .evidence
            .iter()
            .any(|line| line.contains("script latin")));
    }

    #[test]
    fn indonesian_prose_is_suggested_over_english() {
        let suggestion = detect("Dokumen ini adalah pernyataan yang benar dan tidak akan diubah.");
        assert_eq!(suggestion.language.as_deref(), Some("id"));
    }

    #[test]
    fn a_letter_with_a_distinctive_character_scores_for_that_language() {
        let suggestion = detect("Straße Größe Übung");
        assert_eq!(suggestion.language.as_deref(), Some("de"));
        assert!(suggestion
            .evidence
            .iter()
            .any(|line| line.contains("distinctive characters for de")));
    }

    #[test]
    fn a_page_with_two_scripts_is_reported_ambiguous() {
        let suggestion = detect("Invoice номер счёта 42 and total сумма");
        assert!(suggestion.ambiguous);
        assert_eq!(suggestion.language, None);
        assert!(suggestion
            .evidence
            .iter()
            .any(|line| line.contains("more than one script")));
    }

    #[test]
    fn a_latin_page_with_no_language_evidence_is_ambiguous_not_guessed() {
        let suggestion = detect("xyz qrs tuv");
        assert!(suggestion.ambiguous);
        assert_eq!(suggestion.language, None);
        assert!(suggestion.language_name.is_none());
    }

    #[test]
    fn a_page_with_no_letters_reports_no_characters_and_is_not_ambiguous() {
        let suggestion = detect("1234 --- 5678");
        assert!(!suggestion.ambiguous);
        assert_eq!(suggestion.language, None);
        assert_eq!(suggestion.characters, 0);
        assert!(suggestion.evidence[0].contains("no recognised characters"));
    }

    #[test]
    fn kana_identifies_japanese_without_a_profile_score() {
        let suggestion = detect("これは日本語の文書です");
        assert_eq!(suggestion.language.as_deref(), Some("ja"));
        assert!(!suggestion.ambiguous);
    }

    #[test]
    fn hangul_identifies_korean() {
        let suggestion = detect("이 문서는 한국어입니다");
        assert_eq!(suggestion.language.as_deref(), Some("ko"));
    }

    #[test]
    fn han_without_kana_identifies_chinese() {
        let suggestion = detect("这是一份中文文件");
        assert_eq!(suggestion.language.as_deref(), Some("zh"));
    }

    #[test]
    fn the_script_table_separates_letters_from_punctuation() {
        assert_eq!(Script::of('A'), Some(Script::Latin));
        assert_eq!(Script::of('م'), Some(Script::Arabic));
        assert_eq!(Script::of('中'), Some(Script::Han));
        assert_eq!(Script::of('5'), None);
        assert_eq!(Script::of(' '), None);
    }
}
