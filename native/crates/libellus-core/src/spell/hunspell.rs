//! The `.aff` and `.dic` readers.
//!
//! This module parses and matches; it does not decide what a word is. The
//! algorithm lives in `mod.rs`, so a parsing bug and a checking bug cannot hide
//! behind each other.
//!
//! **Scope, stated because a partial Hunspell reader that looks complete is a
//! false positive machine.** Supported: `SET` (UTF-8 only), `FLAG` in all three
//! modes, `PFX`/`SFX` with conditions, strip and add, the cross product,
//! `NEEDAFFIX`, `FORBIDDENWORD`, `ONLYINCOMPOUND`, `NOSUGGEST`, `KEEPCASE`,
//! `TRY`, `REP`, `WORDCHARS`. Not supported: compound rules, two-level
//! suffixes, `COMPLEXPREFIXES`, `ICONV`/`OCONV`, `MAP`, `PHONE`, `BREAK`.
//!
//! The consequence of each omission is the same and is worth naming once: a word
//! that only the omitted rule would have accepted is reported as a misspelling.
//! A false positive is an annoyance; a false negative would let a real typo
//! through, which is the failure the feature exists to prevent. Every omission
//! therefore errs in the safe direction, and none of them can corrupt a document.

use std::collections::HashMap;

use crate::error::{CoreError, ErrorCode};

/// How flags are written in the `.dic` and `.aff` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlagMode {
    /// One character per flag. The default.
    Char,
    /// Two characters per flag (`FLAG long`).
    Long,
    /// Decimal numbers separated by commas (`FLAG num`).
    Num,
}

/// One affix rule, in the form the `.aff` file writes it.
///
/// `strip` and `add` are the raw fields: to derive a form, remove `strip` from
/// the stem and append `add`. `0` in the file means empty and is parsed to
/// empty here, so no caller has to know about that spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AffixRule {
    pub(crate) strip: String,
    pub(crate) add: String,
    pub(crate) condition: Condition,
    pub(crate) cross: bool,
}

/// A rule condition: the simplified regular expression Hunspell writes in the
/// fourth field of a `PFX`/`SFX` line.
///
/// Only three constructs occur in practice: a literal, `.` for any one
/// character, and a bracketed class, optionally negated. Anything else is kept
/// as a literal, which makes the rule stricter rather than looser, so an
/// unparsed construct cannot accept a word the file did not intend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Condition {
    tokens: Vec<ConditionToken>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConditionToken {
    Any,
    Literal(char),
    Class { negated: bool, ranges: Vec<(char, char)> },
}

impl Condition {
    /// The empty condition. Hunspell writes `.` for "no condition", and a
    /// missing fourth field means the same thing.
    pub(crate) fn any() -> Self {
        Self {
            tokens: vec![ConditionToken::Any],
        }
    }

    pub(crate) fn parse(text: &str) -> Self {
        let mut tokens = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '.' => tokens.push(ConditionToken::Any),
                '[' => {
                    let mut negated = false;
                    let mut ranges = Vec::new();
                    if chars.peek() == Some(&'^') {
                        chars.next();
                        negated = true;
                    }
                    let mut previous: Option<char> = None;
                    while let Some(inner) = chars.next() {
                        if inner == ']' {
                            break;
                        }
                        if inner == '-' {
                            // A hyphen binds the previous character to the next
                            // one. At the end of the class it is a literal, and
                            // the character before it is still a member.
                            if let (Some(from), Some(&to)) = (previous, chars.peek()) {
                                if to != ']' {
                                    chars.next();
                                    ranges.push((from, to));
                                    previous = None;
                                    continue;
                                }
                            }
                            if let Some(from) = previous.take() {
                                ranges.push((from, from));
                            }
                            ranges.push(('-', '-'));
                            continue;
                        }
                        if let Some(from) = previous.take() {
                            ranges.push((from, from));
                        }
                        previous = Some(inner);
                    }
                    if let Some(last) = previous {
                        ranges.push((last, last));
                    }
                    tokens.push(ConditionToken::Class { negated, ranges });
                }
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        tokens.push(ConditionToken::Literal(escaped));
                    }
                }
                other => tokens.push(ConditionToken::Literal(other)),
            }
        }
        if tokens.is_empty() {
            return Self::any();
        }
        Self { tokens }
    }

    /// Matches at the start of `stem`, which is where a `PFX` condition looks.
    pub(crate) fn matches_prefix(&self, stem: &str) -> bool {
        let chars: Vec<char> = stem.chars().collect();
        if chars.len() < self.tokens.len() {
            return false;
        }
        self.matches(&chars[..self.tokens.len()])
    }

    /// Matches at the end of `stem`, which is where an `SFX` condition looks.
    pub(crate) fn matches_suffix(&self, stem: &str) -> bool {
        let chars: Vec<char> = stem.chars().collect();
        if chars.len() < self.tokens.len() {
            return false;
        }
        self.matches(&chars[chars.len() - self.tokens.len()..])
    }

    fn matches(&self, window: &[char]) -> bool {
        self.tokens.iter().zip(window).all(|(token, ch)| match token {
            ConditionToken::Any => true,
            ConditionToken::Literal(expected) => expected == ch,
            ConditionToken::Class { negated, ranges } => {
                let inside = ranges.iter().any(|(from, to)| from <= ch && ch <= to);
                inside != *negated
            }
        })
    }
}

/// Everything the `.aff` file contributes.
#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedAff {
    pub(crate) flag_mode: Option<FlagMode>,
    pub(crate) prefixes: HashMap<String, Vec<AffixRule>>,
    pub(crate) suffixes: HashMap<String, Vec<AffixRule>>,
    pub(crate) need_affix: Option<String>,
    pub(crate) forbidden: Option<String>,
    pub(crate) only_in_compound: Option<String>,
    pub(crate) no_suggest: Option<String>,
    pub(crate) keep_case: Option<String>,
    pub(crate) try_chars: Vec<char>,
    pub(crate) replacements: Vec<(String, String)>,
    pub(crate) word_chars: Vec<char>,
}

impl ParsedAff {
    pub(crate) fn flag_mode(&self) -> FlagMode {
        self.flag_mode.unwrap_or(FlagMode::Char)
    }
}

/// Parses an `.aff` file.
///
/// A non-UTF-8 `SET` is refused rather than decoded on a guess: ISO-8859-1
/// dictionaries exist, and mis-decoding one turns every accented word into a
/// misspelling. The message names the encoding so the user knows what to
/// convert, which is the only action that fixes it.
pub(crate) fn parse_aff(text: &str) -> Result<ParsedAff, CoreError> {
    let mut aff = ParsedAff::default();
    let mut prefix_cross = true;
    let mut suffix_cross = true;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let Some(directive) = fields.next() else {
            continue;
        };
        match directive {
            "SET" => {
                let encoding = fields.next().unwrap_or("").to_ascii_uppercase();
                if encoding != "UTF-8" && encoding != "UTF8" {
                    return Err(CoreError::new(ErrorCode::Unsupported)
                        .with_message(format!(
                            "This spelling pack is stored as {}, and Libellus reads UTF-8 packs only.",
                            encoding
                        ))
                        .with_detail("convert the .aff and .dic files to UTF-8"));
                }
            }
            "FLAG" => {
                aff.flag_mode = match fields.next() {
                    Some("long") => Some(FlagMode::Long),
                    Some("num") => Some(FlagMode::Num),
                    _ => Some(FlagMode::Char),
                };
            }
            "TRY" => {
                if let Some(chars) = fields.next() {
                    aff.try_chars = chars.chars().collect();
                }
            }
            "WORDCHARS" => {
                if let Some(chars) = fields.next() {
                    aff.word_chars = chars.chars().collect();
                }
            }
            "REP" => {
                // The first REP line carries a count; it has one field.
                let from = fields.next();
                let to = fields.next();
                if let (Some(from), Some(to)) = (from, to) {
                    if !from.chars().all(|ch| ch.is_ascii_digit()) {
                        aff.replacements.push((from.to_string(), to.to_string()));
                    }
                }
            }
            "NEEDAFFIX" | "PSEUDOROOT" => aff.need_affix = fields.next().map(str::to_string),
            "FORBIDDENWORD" => aff.forbidden = fields.next().map(str::to_string),
            "ONLYINCOMPOUND" => aff.only_in_compound = fields.next().map(str::to_string),
            "NOSUGGEST" => aff.no_suggest = fields.next().map(str::to_string),
            "KEEPCASE" => aff.keep_case = fields.next().map(str::to_string),
            "PFX" | "SFX" => {
                let is_prefix = directive == "PFX";
                let rest: Vec<&str> = fields.collect();
                if rest.len() < 3 {
                    continue;
                }
                let flag = rest[0];
                // A header is `SFX S Y 3`: the cross flag and a rule count. A
                // rule is `SFX S y ies [^aeiou]y`: strip, add, condition. The
                // count is what tells them apart, because a strip of `Y` is
                // legal and must not be read as a header.
                let is_header = matches!(rest[1], "Y" | "N")
                    && rest[2].chars().all(|ch| ch.is_ascii_digit());
                if is_header {
                    let cross = rest[1] == "Y";
                    if is_prefix {
                        prefix_cross = cross;
                    } else {
                        suffix_cross = cross;
                    }
                    continue;
                }
                let rule = AffixRule {
                    strip: empty_if_zero(rest[1]),
                    add: empty_if_zero(rest[2]),
                    condition: rest
                        .get(3)
                        .map(|condition| Condition::parse(condition))
                        .unwrap_or_else(Condition::any),
                    cross: if is_prefix { prefix_cross } else { suffix_cross },
                };
                let table = if is_prefix {
                    &mut aff.prefixes
                } else {
                    &mut aff.suffixes
                };
                table.entry(flag.to_string()).or_default().push(rule);
            }
            _ => {}
        }
    }

    if aff.try_chars.is_empty() {
        aff.try_chars = "etaoinsrhldcumfpgwybvkxjqz".chars().collect();
    }
    Ok(aff)
}

fn empty_if_zero(field: &str) -> String {
    if field == "0" {
        String::new()
    } else {
        field.to_string()
    }
}

/// One dictionary entry: the stem and the flags that were written after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) stem: String,
    pub(crate) flags: Vec<String>,
}

/// Parses a `.dic` file into entries.
///
/// A leading count line is skipped when it parses as a number, because half the
/// dictionaries in circulation have the wrong count in it and the number is not
/// needed: the entries are the list.
pub(crate) fn parse_dic(text: &str, flag_mode: FlagMode) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if index == 0 && line.trim().chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        // The morphological fields start at the first tab or space. A space can
        // also appear inside a morphological field, so only the head matters.
        let head = line
            .split(|ch: char| ch == '\t' || ch == ' ')
            .next()
            .unwrap_or("");
        let (stem, flag_text) = match head.split_once('/') {
            Some((stem, flags)) => (stem, flags),
            None => (head, ""),
        };
        if stem.is_empty() {
            continue;
        }
        entries.push(Entry {
            stem: stem.to_string(),
            flags: split_flags(flag_text, flag_mode),
        });
    }
    entries
}

fn split_flags(text: &str, mode: FlagMode) -> Vec<String> {
    match mode {
        FlagMode::Char => text.chars().map(|ch| ch.to_string()).collect(),
        FlagMode::Long => text
            .chars()
            .collect::<Vec<_>>()
            .chunks(2)
            .map(|pair| pair.iter().collect())
            .collect(),
        FlagMode::Num => text
            .split(',')
            .filter(|flag| !flag.is_empty())
            .map(str::to_string)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suffix_condition_matches_the_end_of_the_stem() {
        let condition = Condition::parse("[^aeiou]y");
        assert!(condition.matches_suffix("happy"));
        assert!(!condition.matches_suffix("boy"));
        assert!(!condition.matches_suffix("y"));
    }

    #[test]
    fn a_prefix_condition_matches_the_start_of_the_stem() {
        let condition = Condition::parse("[aeiou]");
        assert!(condition.matches_prefix("open"));
        assert!(!condition.matches_prefix("close"));
    }

    #[test]
    fn a_negated_class_rejects_its_own_members() {
        let condition = Condition::parse("[^abc]x");
        assert!(condition.matches_suffix("dx"));
        assert!(!condition.matches_suffix("ax"));
    }

    #[test]
    fn a_class_range_binds_its_endpoints() {
        let condition = Condition::parse("[a-c]z");
        assert!(condition.matches_suffix("bz"));
        assert!(!condition.matches_suffix("dz"));
    }

    #[test]
    fn the_count_line_of_a_dictionary_is_not_an_entry() {
        let entries = parse_dic("2\ncat/S\ndog\n", FlagMode::Char);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].stem, "cat");
        assert_eq!(entries[0].flags, vec!["S".to_string()]);
        assert!(entries[1].flags.is_empty());
    }

    #[test]
    fn flags_split_by_the_declared_mode() {
        assert_eq!(split_flags("ABC", FlagMode::Long), vec!["AB", "C"]);
        assert_eq!(split_flags("12,34", FlagMode::Num), vec!["12", "34"]);
        assert_eq!(split_flags("ab", FlagMode::Char), vec!["a", "b"]);
    }

    #[test]
    fn a_non_utf8_pack_is_refused_with_the_encoding_named() {
        let err = parse_aff("SET ISO8859-1\n").expect_err("refused");
        assert_eq!(err.code, ErrorCode::Unsupported);
        assert!(err.message.contains("ISO8859-1"));
    }

    #[test]
    fn an_affix_header_sets_the_cross_flag_for_its_rules() {
        let aff = parse_aff("SFX S Y 1\nSFX S y ies [^aeiou]y\n").expect("parsed");
        let rules = aff.suffixes.get("S").expect("rule table");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].cross);
        assert_eq!(rules[0].strip, "y");
        assert_eq!(rules[0].add, "ies");
    }

    #[test]
    fn a_zero_field_is_an_empty_strip_or_add() {
        let aff = parse_aff("SFX S N 1\nSFX S 0 s .\n").expect("parsed");
        let rule = &aff.suffixes["S"][0];
        assert!(rule.strip.is_empty());
        assert_eq!(rule.add, "s");
        assert!(!rule.cross);
    }
}
