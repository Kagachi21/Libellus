//! Suggestions for one word.
//!
//! The order is deliberate: the pack's own `REP` table first, because it encodes
//! the mistakes this language actually makes ("teh" for "the"), then the four
//! edit operations of distance one. A candidate is accepted only when the
//! checker would accept it, so a suggestion can never be a word the pack does not
//! know.
//!
//! This is not a general edit-distance search. Distance two would be correct and
//! would cost a second pass over every candidate of the first, for typos that are
//! rarer than the ones this finds, and the menu a user sees holds five entries.
//! The bound [`MAX_CANDIDATE_CHECKS`] exists so a pathological pack cannot make
//! one right-click take a second.

use std::collections::HashSet;

use super::Dictionary;

/// How many candidates one call will test against the affix tables.
const MAX_CANDIDATE_CHECKS: usize = 4_000;

impl Dictionary {
    /// Up to `limit` replacements for `word`, best first.
    ///
    /// Candidates are generated from the lowercased word and re-cased for
    /// display, because case is a property of the position the word occupies,
    /// not of the word: a typo at the start of a sentence should be offered with
    /// its capital.
    pub fn suggest(&self, word: &str, limit: usize) -> Vec<String> {
        if limit == 0 {
            return Vec::new();
        }
        let base = word.to_lowercase();
        if base.is_empty() {
            return Vec::new();
        }

        let mut candidates: Vec<String> = Vec::new();
        for (from, to) in &self.replacements {
            if !from.is_empty() && base.contains(from.as_str()) {
                candidates.push(base.replace(from.as_str(), to));
            }
        }

        let chars: Vec<char> = base.chars().collect();
        for index in 0..chars.len().saturating_sub(1) {
            let mut swapped = chars.clone();
            swapped.swap(index, index + 1);
            candidates.push(swapped.into_iter().collect());
        }
        for index in 0..chars.len() {
            for replacement in &self.try_chars {
                let mut substituted = chars.clone();
                substituted[index] = *replacement;
                candidates.push(substituted.into_iter().collect());
            }
        }
        for index in 0..chars.len() {
            let mut deleted = chars.clone();
            deleted.remove(index);
            candidates.push(deleted.into_iter().collect());
        }
        for index in 0..=chars.len() {
            for insertion in &self.try_chars {
                let mut inserted = chars.clone();
                inserted.insert(index, *insertion);
                candidates.push(inserted.into_iter().collect());
            }
        }

        let mut seen = HashSet::new();
        let mut suggestions = Vec::new();
        let mut checks = 0;
        for candidate in candidates {
            if candidate == base || !seen.insert(candidate.clone()) {
                continue;
            }
            if checks >= MAX_CANDIDATE_CHECKS {
                break;
            }
            checks += 1;
            if !self.contains(&candidate) || self.is_no_suggest(&candidate) {
                continue;
            }
            suggestions.push(self.display_case(&candidate, word));
            if suggestions.len() >= limit {
                break;
            }
        }
        suggestions
    }

    /// Re-applies the original word's casing to a suggestion.
    ///
    /// A `KEEPCASE` entry keeps its own spelling: the pack is saying that the
    /// casing is part of the word, so capitalising it would offer a word the
    /// pack would then reject.
    fn display_case(&self, candidate: &str, original: &str) -> String {
        if self.is_keep_case(candidate) {
            return candidate.to_string();
        }
        let letters: Vec<char> = original.chars().filter(|ch| ch.is_alphabetic()).collect();
        if letters.len() > 1 && letters.iter().all(|ch| ch.is_uppercase()) {
            return candidate.to_uppercase();
        }
        if letters.first().is_some_and(|ch| ch.is_uppercase()) {
            let mut chars = candidate.chars();
            return match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            };
        }
        candidate.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictionary(aff: &str, dic: &str) -> Dictionary {
        Dictionary::from_parts(aff, dic).expect("a pack")
    }

    #[test]
    fn a_transposition_is_offered_first_and_found() {
        let pack = dictionary("SET UTF-8\nTRY etaoinshrdlu\n", "2\nthe\ncat\n");
        assert_eq!(pack.suggest("teh", 5), vec!["the".to_string()]);
    }

    #[test]
    fn the_pack_replacement_table_is_consulted() {
        let pack = dictionary("SET UTF-8\nREP 1\nREP teh the\n", "1\nthe\n");
        let suggestions = pack.suggest("teh", 3);
        assert_eq!(suggestions.first(), Some(&"the".to_string()));
    }

    #[test]
    fn a_capitalised_typo_is_offered_capitalised() {
        let pack = dictionary("SET UTF-8\nTRY etaoinshrdlu\n", "1\nthe\n");
        assert_eq!(pack.suggest("Teh", 3), vec!["The".to_string()]);
    }

    #[test]
    fn a_no_suggest_entry_is_never_offered() {
        let pack = dictionary("SET UTF-8\nNOSUGGEST N\nTRY etaoinshrdlu\n", "1\nthe/N\n");
        assert!(pack.suggest("teh", 5).is_empty());
    }

    #[test]
    fn the_limit_is_respected() {
        let pack = dictionary("SET UTF-8\nTRY abcdefghijklmnopqrstuvwxyz\n", "3\ncat\ncot\ncut\n");
        assert_eq!(pack.suggest("cxt", 1).len(), 1);
    }

    #[test]
    fn a_suggestion_is_never_a_word_the_checker_rejects() {
        let pack = dictionary("SET UTF-8\nTRY etaoinshrdlu\n", "2\nthe\ncat\n");
        for suggestion in pack.suggest("teh", 10) {
            assert!(pack.contains(&suggestion), "{suggestion} must be a known word");
        }
    }
}
