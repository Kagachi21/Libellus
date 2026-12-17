//! Spell checking against a user-imported Hunspell pack.
//!
//! The pack is two files the user brings: an affix table (`.aff`) and a word
//! list (`.dic`). Nothing here downloads, and there is no default dictionary in
//! the binary: a spell checker that silently has no words is worse than one that
//! says which pack to import, so [`Dictionary::load`] is the only constructor
//! that reads a file and its failure names both paths.
//!
//! **What this module decides, and what it deliberately does not.** It answers
//! "is this string a word the pack knows" and "where in this text is it wrong".
//! It never corrects anything: `check` returns positions, the caller draws
//! squiggles, and a correction happens only when a person picks one of
//! [`Dictionary::suggest`]'s answers. A spell checker that edits text on its own
//! is a document corruption feature wearing a helpful hat.
//!
//! `check` is per-word and cheap; `suggest` is per-word and deliberately not
//! cheap, because it tries edit-distance candidates against the whole affix
//! table. Call it for the word under the cursor, never in a loop over a page.

mod hunspell;
mod suggest;

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::annot::all_contents;
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::limits::{SPELL_PACK_MAX_BYTES, SPELL_PACK_MAX_BYTES_MESSAGE};
use crate::pdf::PdfCtx;
use crate::source::SourceKey;
use crate::traits::TextProvider;

use hunspell::{parse_aff, parse_dic, AffixRule};

/// A word the pack does not know, with the byte range it occupies in the text
/// that was checked.
///
/// Byte offsets rather than character indices, because the caller is a text
/// widget that needs to place a mark in a `&str`, and converting once here would
/// mean the same conversion at every call site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misspelling {
    pub word: String,
    pub start: usize,
    pub end: usize,
}

/// A loaded pack: the word list plus the affix rules that derive from it.
pub struct Dictionary {
    entries: HashMap<String, Vec<String>>,
    prefixes: HashMap<String, Vec<AffixRule>>,
    suffixes: HashMap<String, Vec<AffixRule>>,
    need_affix: Option<String>,
    forbidden: Option<String>,
    only_in_compound: Option<String>,
    no_suggest: Option<String>,
    keep_case: Option<String>,
    try_chars: Vec<char>,
    replacements: Vec<(String, String)>,
    extra_word_chars: Vec<char>,
}

impl Dictionary {
    /// Reads a pack from two paths.
    ///
    /// Both files are size-checked together before either is decoded, so a
    /// wrong path that happens to be a 2 GB file is refused by the ceiling
    /// rather than by the allocator.
    pub fn load(aff_path: &Path, dic_path: &Path) -> Result<Self, CoreError> {
        let total = file_len(aff_path)? + file_len(dic_path)?;
        if total > SPELL_PACK_MAX_BYTES {
            return Err(CoreError::new(ErrorCode::TooLarge)
                .with_message(SPELL_PACK_MAX_BYTES_MESSAGE.to_string())
                .with_detail(format!("{} bytes across two files", total)));
        }
        let aff = read_utf8(aff_path)?;
        let dic = read_utf8(dic_path)?;
        Self::from_parts(&aff, &dic)
    }

    /// Builds a dictionary from file contents already in memory.
    ///
    /// Separate from [`Dictionary::load`] so the parser and the checker are
    /// testable without a filesystem, which is the only way this module is
    /// verified in this workspace.
    pub fn from_parts(aff: &str, dic: &str) -> Result<Self, CoreError> {
        let parsed = parse_aff(aff)?;
        let entries_in = parse_dic(dic, parsed.flag_mode());
        let mut entries: HashMap<String, Vec<String>> = HashMap::with_capacity(entries_in.len());
        for entry in entries_in {
            entries.entry(entry.stem).or_default().extend(entry.flags);
        }
        Ok(Self {
            entries,
            prefixes: parsed.prefixes,
            suffixes: parsed.suffixes,
            need_affix: parsed.need_affix,
            forbidden: parsed.forbidden,
            only_in_compound: parsed.only_in_compound,
            no_suggest: parsed.no_suggest,
            keep_case: parsed.keep_case,
            try_chars: parsed.try_chars,
            replacements: parsed.replacements,
            extra_word_chars: parsed.word_chars,
        })
    }

    pub fn word_count(&self) -> usize {
        self.entries.len()
    }

    /// True when the pack knows `word`, in any case the pack permits.
    ///
    /// Three lookups, in order: the word as written, its lowercased form, and,
    /// for a hyphenated word, each part. The lowercase fallback is what keeps
    /// every sentence-initial capital from being reported as a misspelling; it
    /// is also why a pack entry flagged `KEEPCASE` only matches its own
    /// spelling, since that spelling is the map key and a different casing
    /// simply is not found.
    pub fn contains(&self, word: &str) -> bool {
        if word.is_empty() {
            return true;
        }
        if self.lookup(word) {
            return true;
        }
        let lowered = word.to_lowercase();
        if lowered != word && self.lookup(&lowered) {
            return true;
        }
        if word.contains('-') {
            return word
                .split('-')
                .all(|part| !part.is_empty() && self.contains(part));
        }
        false
    }

    /// Every word in `text` the pack does not know, in the order it appears.
    pub fn check(&self, text: &str) -> Vec<Misspelling> {
        self.words(text)
            .into_iter()
            .filter(|(_, word)| !self.contains(word))
            .map(|(start, word)| Misspelling {
                word: word.to_string(),
                start,
                end: start + word.len(),
            })
            .collect()
    }

    /// The words in `text` as byte ranges, so a caller that wants positions
    /// does not re-derive them from a different tokenisation.
    pub fn words<'a>(&self, text: &'a str) -> Vec<(usize, &'a str)> {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut found = Vec::new();
        let mut index = 0;
        while index < chars.len() {
            let (start, first) = chars[index];
            if !first.is_alphabetic() {
                index += 1;
                continue;
            }
            let mut end = start + first.len_utf8();
            let mut cursor = index + 1;
            while cursor < chars.len() {
                let (offset, ch) = chars[cursor];
                if ch.is_alphabetic() {
                    end = offset + ch.len_utf8();
                    cursor += 1;
                    continue;
                }
                // A joiner only belongs to the word when a letter follows it,
                // so a trailing apostrophe or a dash between spaces is
                // punctuation and the word ends before it.
                let joins = self.is_joiner(ch)
                    && chars
                        .get(cursor + 1)
                        .is_some_and(|(_, next)| next.is_alphabetic());
                if joins {
                    end = offset + ch.len_utf8();
                    cursor += 1;
                    continue;
                }
                break;
            }
            found.push((start, &text[start..end]));
            index = cursor;
        }
        found
    }

    fn is_joiner(&self, ch: char) -> bool {
        ch == '\'' || ch == '\u{2019}' || ch == '-' || self.extra_word_chars.contains(&ch)
    }

    fn lookup(&self, word: &str) -> bool {
        if let Some(flags) = self.entries.get(word) {
            if self.is_standalone(flags) {
                return true;
            }
        }
        self.derived(word)
    }

    /// A dictionary entry may be a word on its own.
    ///
    /// `NEEDAFFIX` is the interesting flag: the stem exists to be a base for
    /// affixes and is not itself a word, so accepting it would let the root of
    /// "happiness" through as a word.
    fn is_standalone(&self, flags: &[String]) -> bool {
        !flag_present(&self.forbidden, flags)
            && !flag_present(&self.only_in_compound, flags)
            && !flag_present(&self.need_affix, flags)
    }

    /// A dictionary entry may carry affixes.
    ///
    /// Deliberately not [`Dictionary::is_standalone`]: a `NEEDAFFIX` stem is
    /// exactly the entry that may be a base and may not stand alone, and
    /// applying the standalone test here would make every such stem
    /// underivable, which is the opposite of what the flag means.
    fn can_be_stem(&self, flags: &[String]) -> bool {
        !flag_present(&self.forbidden, flags) && !flag_present(&self.only_in_compound, flags)
    }

    /// True when `word` is a stem plus one affix, or a stem plus a prefix and a
    /// suffix whose rules are both cross-enabled and both flagged on the stem.
    fn derived(&self, word: &str) -> bool {
        for (flag, rules) in &self.suffixes {
            for rule in rules {
                if rule.add.is_empty() || !word.ends_with(rule.add.as_str()) {
                    continue;
                }
                let core_end = word.len() - rule.add.len();
                if core_end == 0 {
                    continue;
                }
                let stem = format!("{}{}", &word[..core_end], rule.strip);
                if self.stem_accepts(&stem, flag, Some(rule), None) {
                    return true;
                }
                if !rule.cross {
                    continue;
                }
                for (prefix_flag, prefix_rules) in &self.prefixes {
                    for prefix in prefix_rules {
                        if !prefix.cross
                            || prefix.add.is_empty()
                            || !word.starts_with(prefix.add.as_str())
                            || prefix.add.len() > core_end
                        {
                            continue;
                        }
                        let middle = &word[prefix.add.len()..core_end];
                        let crossed =
                            format!("{}{}{}", prefix.strip, middle, rule.strip);
                        if self.stem_accepts(&crossed, flag, Some(rule), Some((prefix_flag, prefix)))
                        {
                            return true;
                        }
                    }
                }
            }
        }
        for (flag, rules) in &self.prefixes {
            for rule in rules {
                if rule.add.is_empty() || !word.starts_with(rule.add.as_str()) {
                    continue;
                }
                let core_start = rule.add.len();
                if core_start >= word.len() {
                    continue;
                }
                let stem = format!("{}{}", rule.strip, &word[core_start..]);
                if self.stem_accepts(&stem, flag, None, Some((flag, rule))) {
                    return true;
                }
            }
        }
        false
    }

    /// The one place that answers "does this stem exist, carry the flags the
    /// rules need, and satisfy their conditions". Both the single-affix and the
    /// crossed path come through here, so the conditions cannot be enforced on
    /// one path and forgotten on the other.
    fn stem_accepts(
        &self,
        stem: &str,
        suffix_flag: &str,
        suffix: Option<&AffixRule>,
        prefix: Option<(&String, &AffixRule)>,
    ) -> bool {
        let Some(flags) = self.entries.get(stem) else {
            return false;
        };
        if !self.can_be_stem(flags) {
            return false;
        }
        if suffix.is_some() && !flags.iter().any(|flag| flag == suffix_flag) {
            return false;
        }
        if let Some((prefix_flag, _)) = prefix {
            if !flags.iter().any(|flag| flag == prefix_flag) {
                return false;
            }
        }
        if let Some(rule) = suffix {
            if !rule.condition.matches_suffix(stem) {
                return false;
            }
        }
        if let Some((_, rule)) = prefix {
            if !rule.condition.matches_prefix(stem) {
                return false;
            }
        }
        true
    }

    fn is_no_suggest(&self, word: &str) -> bool {
        self.entries
            .get(word)
            .is_some_and(|flags| flag_present(&self.no_suggest, flags))
    }

    fn is_keep_case(&self, word: &str) -> bool {
        self.entries
            .get(word)
            .is_some_and(|flags| flag_present(&self.keep_case, flags))
    }
}

/// Where a checked string came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellOrigin {
    /// The string passed directly by the caller.
    Argument,
    /// A line from the extracted text layer.
    PageText { page: u32 },
    /// An annotation's `/Contents`, including foreign comments.
    Annotation {
        page: u32,
        name: String,
        subtype: String,
    },
}

/// One misspelling and the unit it was found in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellFinding {
    pub origin: SpellOrigin,
    pub misspelling: Misspelling,
}

/// What one document check found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DocumentSpellCheck {
    pub findings: Vec<SpellFinding>,
    pub words_checked: usize,
}

/// Checks extracted page text and annotation bodies with `dictionary`.
///
/// `pages` holds 0-based page indices, the same indexing the renderer uses.
/// Text extraction comes from the one [`TextProvider`] seam, so core never
/// names a renderer. Annotation bodies are read from the PDF's own dictionaries,
/// which is the only place a foreign comment's `/Contents` exists.
pub fn check_document(
    dictionary: &Dictionary,
    key: &SourceKey,
    context: &PdfCtx,
    provider: &dyn TextProvider,
    pages: &[u32],
) -> CoreResult<DocumentSpellCheck> {
    let mut result = DocumentSpellCheck::default();

    for index in pages {
        for line in provider.extract(key, *index)? {
            if line.text.is_empty() {
                continue;
            }
            result.words_checked += dictionary.words(&line.text).len();
            for misspelling in dictionary.check(&line.text) {
                result.findings.push(SpellFinding {
                    origin: SpellOrigin::PageText {
                        page: index.saturating_add(1),
                    },
                    misspelling,
                });
            }
        }
    }

    for body in all_contents(&context.doc, &context.pages) {
        let index = body.page.saturating_sub(1);
        if !pages.contains(&index) {
            continue;
        }
        result.words_checked += dictionary.words(&body.text).len();
        for misspelling in dictionary.check(&body.text) {
            result.findings.push(SpellFinding {
                origin: SpellOrigin::Annotation {
                    page: body.page,
                    name: body.name.clone(),
                    subtype: body.subtype.clone(),
                },
                misspelling,
            });
        }
    }

    Ok(result)
}

fn flag_present(configured: &Option<String>, flags: &[String]) -> bool {
    match configured {
        Some(flag) => flags.iter().any(|present| present == flag),
        None => false,
    }
}

fn file_len(path: &Path) -> Result<u64, CoreError> {
    fs::metadata(path)
        .map(|meta| meta.len())
        .map_err(|err| crate::error::io_error(err, path))
}

/// A pack file is read as UTF-8 or not at all. A Windows-1252 dictionary would
/// otherwise decode to mojibake and every accented word in it would be reported
/// as a misspelling, which looks like a broken checker rather than a wrong file.
fn read_utf8(path: &Path) -> Result<String, CoreError> {
    let bytes = fs::read(path).map_err(|err| crate::error::io_error(err, path))?;
    String::from_utf8(bytes).map_err(|err| {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(format!(
                "{} is not UTF-8, so Libellus cannot read it as a spelling pack.",
                path.display()
            ))
            .with_detail(err.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{objects, PdfVersion};
    use crate::traits::TextLine;
    use lopdf::Document;
    use std::path::Path;

    struct Lines(Vec<TextLine>);

    impl TextProvider for Lines {
        fn extract(&self, _key: &SourceKey, _index: u32) -> CoreResult<Vec<TextLine>> {
            Ok(self.0.clone())
        }
    }

    const AFF: &str = "\
SET UTF-8
TRY etaoinshrdlu
SFX S Y 2
SFX S 0 s [^y]
SFX S y ies [^aeiou]y
PFX U Y 1
PFX U 0 un .
";

    const DIC: &str = "\
7
cat
dog/S
try/S
happy
the
happy/U
nasa
";

    fn dictionary() -> Dictionary {
        Dictionary::from_parts(AFF, DIC).expect("a pack")
    }

    #[test]
    fn a_plain_word_is_known() {
        let dictionary = dictionary();
        assert!(dictionary.contains("cat"));
        assert!(!dictionary.contains("teh"));
    }

    #[test]
    fn a_suffix_rule_derives_a_form_and_its_condition_holds() {
        let dictionary = dictionary();
        assert!(dictionary.contains("dogs"));
        assert!(dictionary.contains("tries"));
        assert!(!dictionary.contains("trys"), "the condition rejects a vowel before y");
    }

    #[test]
    fn a_prefix_rule_derives_a_form() {
        let dictionary = dictionary();
        assert!(dictionary.contains("unhappy"));
    }

    #[test]
    fn a_sentence_initial_capital_is_not_a_misspelling() {
        let dictionary = dictionary();
        assert!(dictionary.contains("The"));
        assert!(dictionary.contains("NASA"), "an all-caps form of a known word is accepted");
    }

    #[test]
    fn check_reports_the_byte_range_of_each_unknown_word() {
        let dictionary = dictionary();
        let found = dictionary.check("teh cat");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].word, "teh");
        assert_eq!(found[0].start, 0);
        assert_eq!(found[0].end, 3);
    }

    #[test]
    fn a_word_with_an_inner_apostrophe_is_one_token() {
        let dictionary = Dictionary::from_parts(
            "SET UTF-8\n",
            "2\ndon't\ncat\n",
        )
        .expect("a pack");
        assert!(dictionary.check("don't cat").is_empty());
        assert_eq!(dictionary.words("don't").len(), 1);
    }

    #[test]
    fn a_trailing_apostrophe_ends_the_word() {
        let dictionary = dictionary();
        let found = dictionary.check("cats'");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].word, "cats");
    }

    #[test]
    fn a_hyphenated_word_falls_back_to_its_parts() {
        let dictionary = dictionary();
        assert!(dictionary.contains("cat-dog"));
        assert!(!dictionary.contains("cat-teh"));
    }

    #[test]
    fn digits_and_punctuation_produce_no_words() {
        let dictionary = dictionary();
        assert!(dictionary.words("2024, 12.5 %").is_empty());
    }

    #[test]
    fn a_needaffix_stem_is_not_a_word_on_its_own() {
        let dictionary = Dictionary::from_parts(
            "SET UTF-8\nNEEDAFFIX X\nSFX S Y 1\nSFX S 0 s .\n",
            "1\nroot/SX\n",
        )
        .expect("a pack");
        assert!(!dictionary.contains("root"), "the stem is only a base");
        assert!(dictionary.contains("roots"), "the derived form is a word");
    }

    #[test]
    fn a_forbidden_word_is_rejected_even_though_it_is_listed() {
        let dictionary = Dictionary::from_parts(
            "SET UTF-8\nFORBIDDENWORD Z\n",
            "2\ncat\ncats/Z\n",
        )
        .expect("a pack");
        assert!(dictionary.contains("cat"));
        assert!(!dictionary.contains("cats"));
    }

    #[test]
    fn a_duplicate_stem_keeps_the_flags_of_both_lines() {
        let dictionary = Dictionary::from_parts(AFF, "2\nhappy\nhappy/U\n").expect("a pack");
        assert!(dictionary.contains("unhappy"));
    }

    #[test]
    fn one_check_covers_extracted_text_and_annotation_bodies() {
        let mut doc = Document::with_version("1.7");
        let mut annot = lopdf::Dictionary::new();
        annot.set(b"Subtype".as_slice(), objects::name_object("FreeText"));
        annot.set(
            b"NM".as_slice(),
            objects::string_object(b"libellus:3".to_vec()),
        );
        annot.set(
            b"Contents".as_slice(),
            objects::string_object(b"teh note".to_vec()),
        );
        let annot_id = objects::add_object(&mut doc, objects::dict_object(annot));

        let mut page = lopdf::Dictionary::new();
        page.set(
            b"Annots".as_slice(),
            objects::array_object(vec![objects::ref_of(annot_id)]),
        );
        let page_id = objects::add_object(&mut doc, objects::dict_object(page));
        let context = PdfCtx {
            doc,
            pages: vec![page_id],
            version: PdfVersion::new(1, 7),
        };
        let key = SourceKey::of_path(Path::new("a.pdf"));
        let provider = Lines(vec![TextLine::new("teh cat", Vec::new())]);

        let result = check_document(&dictionary(), &key, &context, &provider, &[0])
            .expect("one check covers both");
        assert_eq!(result.words_checked, 4);
        assert_eq!(result.findings.len(), 2);
        assert_eq!(
            result.findings[0].origin,
            SpellOrigin::PageText { page: 1 }
        );
        assert_eq!(
            result.findings[1].origin,
            SpellOrigin::Annotation {
                page: 1,
                name: "libellus:3".to_string(),
                subtype: "FreeText".to_string(),
            }
        );
    }
}
