//! FR-101: propose redaction candidates from extracted text.
//!
//! Detection proposes; it never removes anything. A caller must confirm an
//! explicit set of candidate ids before the boxes are sent to FR-99, whose
//! remover and proof are the only ones this crate has.
//!
//! Matching works on `Vec<char>` from one `TextLine`, so a byte offset never has
//! to be translated into a glyph index. The line's `text` is built from its
//! `chars` by the renderer, so the two sequences correspond one to one.

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::source::SourceKey;
use crate::traits::{TextLine, TextProvider};

/// Why a 16-digit run is a NIK when both NIK and card are requested.
///
/// Without this rule the same run would produce two candidates with the same
/// box, and a confirmation of one would silently redact twice.
pub const CANDIDATE_PRIORITY: &str =
    "A run of exactly 16 digits is reported as a NIK when both NIK and card are requested; card detection takes a 16-digit run only when NIK is not requested.";

pub const CANDIDATE_LIMITATION: &str =
    "Candidates are pattern matches in extracted text. Nothing is redacted until an explicit set of candidate ids is confirmed.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    Nik,
    Email,
    Card,
}

impl CandidateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nik => "nik",
            Self::Email => "email",
            Self::Card => "card",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "nik" => Some(Self::Nik),
            "email" => Some(Self::Email),
            "card" => Some(Self::Card),
            _ => None,
        }
    }

    /// Parses a comma list, keeping one entry per kind in the order given.
    pub fn parse_list(text: &str) -> CoreResult<Vec<Self>> {
        let mut out = Vec::new();
        for part in text.split(',') {
            let kind = part.trim();
            if kind.is_empty() {
                continue;
            }
            let Some(kind) = Self::parse(kind) else {
                return Err(CandidateRefusal::UnknownKind {
                    kind: kind.to_string(),
                }
                .error());
            };
            if !out.contains(&kind) {
                out.push(kind);
            }
        }
        if out.is_empty() {
            return Err(CandidateRefusal::NoKinds.error());
        }
        Ok(out)
    }
}

/// One proposed redaction, with the box of the matched glyphs.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// 1-based in the order a scan emitted it. A confirmation names this id.
    pub id: u32,
    pub page: u32,
    pub kind: CandidateKind,
    pub text: String,
    pub box_: PdfRect,
}

/// One scan over the requested pages.
#[derive(Debug, Clone, PartialEq)]
pub struct CandidateScan {
    pub candidates: Vec<Candidate>,
    /// Pages with no text layer. Reported, not refused: a scan still succeeds.
    pub pages_without_text: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateRefusal {
    UnknownKind { kind: String },
    NoKinds,
    EmptyConfirmation,
    UnknownId { id: u32 },
    DuplicateId { id: u32 },
}

impl CandidateRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownKind { .. } => "unknown_candidate_kind",
            Self::NoKinds => "no_candidate_kinds",
            Self::EmptyConfirmation => "empty_confirmation_set",
            Self::UnknownId { .. } => "unknown_candidate_id",
            Self::DuplicateId { .. } => "duplicate_candidate_id",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::UnknownKind { kind } => format!(
                "`{kind}` is not a candidate kind. Name nik, email or card."
            ),
            Self::NoKinds => {
                "No candidate kind was named. Use nik, email or card.".to_string()
            }
            Self::EmptyConfirmation => "No candidate was confirmed, so nothing was redacted. Pass at least one candidate id with --confirm.".to_string(),
            Self::UnknownId { id } => {
                format!("Candidate {id} was not in this scan, so nothing was redacted.")
            }
            Self::DuplicateId { id } => {
                format!("Candidate {id} was confirmed twice, so nothing was redacted.")
            }
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

/// Scans pages through the one `TextProvider` seam.
pub fn scan(
    provider: &dyn TextProvider,
    key: &SourceKey,
    pages: &[u32],
    kinds: &[CandidateKind],
) -> CoreResult<CandidateScan> {
    let mut candidates = Vec::new();
    let mut pages_without_text = Vec::new();

    for &page in pages {
        let lines = provider.extract(key, page.saturating_sub(1))?;
        if lines.iter().all(TextLine::is_empty) {
            pages_without_text.push(page);
            continue;
        }
        for line in &lines {
            for found in matches_in_line(line, kinds) {
                candidates.push(Candidate {
                    id: count(candidates.len() + 1),
                    page,
                    kind: found.kind,
                    text: found.text,
                    box_: found.box_,
                });
            }
        }
    }

    Ok(CandidateScan {
        candidates,
        pages_without_text,
    })
}

/// Resolves confirmed ids to candidates, refusing an empty or invalid set.
pub fn select(scan: &CandidateScan, ids: &[u32]) -> CoreResult<Vec<Candidate>> {
    if ids.is_empty() {
        return Err(CandidateRefusal::EmptyConfirmation.error());
    }
    let mut seen = Vec::new();
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if seen.contains(&id) {
            return Err(CandidateRefusal::DuplicateId { id }.error());
        }
        seen.push(id);
        let candidate = scan
            .candidates
            .iter()
            .find(|candidate| candidate.id == id)
            .ok_or_else(|| CandidateRefusal::UnknownId { id }.error())?;
        out.push(candidate.clone());
    }
    Ok(out)
}

struct Found {
    kind: CandidateKind,
    text: String,
    box_: PdfRect,
}

/// One non-overlapping match per span, in reading order.
fn matches_in_line(line: &TextLine, kinds: &[CandidateKind]) -> Vec<Found> {
    let chars: Vec<char> = line.chars.iter().map(|item| item.ch).collect();
    if chars.len() != line.chars.len() {
        return Vec::new();
    }

    let mut spans: Vec<(usize, usize, CandidateKind)> = Vec::new();
    if kinds.contains(&CandidateKind::Email) {
        spans.extend(email_spans(&chars));
    }
    if kinds.contains(&CandidateKind::Nik) || kinds.contains(&CandidateKind::Card) {
        spans.extend(number_spans(&chars, kinds));
    }
    spans.sort_by_key(|span| span.0);

    let mut kept: Vec<(usize, usize, CandidateKind)> = Vec::new();
    for span in spans {
        if kept.iter().any(|other| span.0 < other.1 && other.0 < span.1) {
            continue;
        }
        kept.push(span);
    }

    kept.into_iter()
        .map(|(start, end, kind)| {
            let text: String = chars[start..end].iter().collect();
            let mut left = line.chars[start].left;
            let mut bottom = line.chars[start].bottom;
            let mut right = line.chars[start].right;
            let mut top = line.chars[start].top;
            for item in &line.chars[start + 1..end] {
                left = left.min(item.left);
                bottom = bottom.min(item.bottom);
                right = right.max(item.right);
                top = top.max(item.top);
            }
            Found {
                kind,
                text,
                box_: PdfRect::new(left, bottom, right, top),
            }
        })
        .collect()
}

fn number_spans(chars: &[char], kinds: &[CandidateKind]) -> Vec<(usize, usize, CandidateKind)> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < chars.len() {
        if !(chars[at].is_ascii_digit() || is_group_separator(chars[at])) {
            at += 1;
            continue;
        }
        let mut end = at;
        while end < chars.len()
            && (chars[end].is_ascii_digit() || is_group_separator(chars[end]))
        {
            end += 1;
        }
        while end > at && is_group_separator(chars[end - 1]) {
            end -= 1;
        }
        while at < end && is_group_separator(chars[at]) {
            at += 1;
        }
        if at >= end {
            at += 1;
            continue;
        }

        let digits: Vec<char> = chars[at..end]
            .iter()
            .copied()
            .filter(char::is_ascii_digit)
            .collect();
        let is_nik = digits.len() == 16 && kinds.contains(&CandidateKind::Nik);
        let is_card = (13..=19).contains(&digits.len())
            && luhn(&digits)
            && kinds.contains(&CandidateKind::Card);
        if is_nik {
            out.push((at, end, CandidateKind::Nik));
        } else if is_card {
            out.push((at, end, CandidateKind::Card));
        }
        at = end;
    }
    out
}

fn is_group_separator(ch: char) -> bool {
    matches!(ch, ' ' | '-')
}

fn email_spans(chars: &[char]) -> Vec<(usize, usize, CandidateKind)> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < chars.len() {
        if chars[at] != '@' {
            at += 1;
            continue;
        }
        let at_sign = at;
        let mut start = at_sign;
        while start > 0 && is_local(chars[start - 1]) {
            start -= 1;
        }
        let mut end = at_sign + 1;
        while end < chars.len() && is_domain(chars[end]) {
            end += 1;
        }
        while end > at_sign + 1 && matches!(chars[end - 1], '.' | '-') {
            end -= 1;
        }

        let local: String = chars[start..at_sign].iter().collect();
        let domain: String = chars[at_sign + 1..end].iter().collect();
        if valid_email(&local, &domain) {
            out.push((start, end, CandidateKind::Email));
        }
        at = end.max(at_sign + 1);
    }
    out
}

fn is_local(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '%' | '+' | '-')
}

fn is_domain(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-')
}

fn valid_email(local: &str, domain: &str) -> bool {
    if local.is_empty()
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
    {
        return false;
    }
    let Some((name, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    if name.is_empty() || name.starts_with('-') || name.ends_with('-') || name.contains("..") {
        return false;
    }
    tld.len() >= 2 && tld.chars().all(|ch| ch.is_ascii_alphabetic())
}

fn luhn(digits: &[char]) -> bool {
    if digits.len() < 13 || digits.len() > 19 {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for &digit in digits.iter().rev() {
        let mut value = u32::from(digit as u8 - b'0');
        if double {
            value *= 2;
            if value > 9 {
                value -= 9;
            }
        }
        sum += value;
        double = !double;
    }
    sum % 10 == 0
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::traits::TextChar;

    struct FixedProvider {
        pages: BTreeMap<u32, Vec<TextLine>>,
    }

    impl TextProvider for FixedProvider {
        fn extract(&self, _key: &SourceKey, index: u32) -> CoreResult<Vec<TextLine>> {
            Ok(self.pages.get(&index).cloned().unwrap_or_default())
        }
    }

    fn line(text: &str) -> TextLine {
        let chars = text
            .char_indices()
            .enumerate()
            .map(|(index, (_, ch))| {
                let left = index as f64 * 5.0;
                TextChar::new(ch, left, 700.0, left + 5.0, 710.0, None, None)
            })
            .collect();
        TextLine::new(text, chars)
    }

    #[test]
    fn a_sixteen_digit_run_is_a_nik() {
        let found = matches_in_line(&line("NIK 1234567890123456"), &[CandidateKind::Nik]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, CandidateKind::Nik);
        assert_eq!(found[0].text, "1234567890123456");
        assert_eq!(found[0].box_.llx, 20.0);
    }

    #[test]
    fn a_seventeen_digit_run_is_not_a_nik() {
        assert!(matches_in_line(&line("12345678901234567"), &[CandidateKind::Nik]).is_empty());
    }

    #[test]
    fn an_email_keeps_its_at_sign_and_domain() {
        let found = matches_in_line(&line("mail a.b+tag@contoh.co.id"), &[CandidateKind::Email]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "a.b+tag@contoh.co.id");
    }

    #[test]
    fn separators_without_digits_do_not_stall_the_scan() {
        assert!(matches_in_line(&line("   -   "), &[CandidateKind::Card]).is_empty());
    }

    #[test]
    fn a_trailing_full_stop_is_not_part_of_the_email() {
        let found = matches_in_line(&line("a@contoh.id."), &[CandidateKind::Email]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "a@contoh.id");
    }

    #[test]
    fn luhn_accepts_a_known_card_and_rejects_a_typo() {
        let good: Vec<char> = "4111111111111111".chars().collect();
        let bad: Vec<char> = "4111111111111112".chars().collect();
        assert!(luhn(&good));
        assert!(!luhn(&bad));
    }

    #[test]
    fn a_spaced_luhn_number_is_one_card_candidate() {
        let found = matches_in_line(
            &line("card 4111 1111 1111 1111"),
            &[CandidateKind::Card],
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, CandidateKind::Card);
        assert_eq!(found[0].text, "4111 1111 1111 1111");
    }

    #[test]
    fn a_sixteen_digit_run_with_both_kinds_is_one_nik() {
        let found = matches_in_line(
            &line("4111111111111111"),
            &[CandidateKind::Card, CandidateKind::Nik],
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, CandidateKind::Nik);
    }

    #[test]
    fn an_empty_confirmation_is_refused() {
        let scan = CandidateScan {
            candidates: Vec::new(),
            pages_without_text: Vec::new(),
        };
        assert_eq!(
            select(&scan, &[]).expect_err("a refusal").detail.as_deref(),
            Some(CandidateRefusal::EmptyConfirmation.code())
        );
    }

    #[test]
    fn a_page_without_a_text_layer_yields_no_candidate() {
        let mut pages = BTreeMap::new();
        pages.insert(0, vec![line("NIK 1234567890123456")]);
        pages.insert(1, Vec::new());
        let provider = FixedProvider { pages };
        let key = SourceKey::of_path(std::path::Path::new("in.pdf"));

        let scan = scan(&provider, &key, &[1, 2, 3], &[CandidateKind::Nik]).expect("scan");

        assert_eq!(scan.candidates.len(), 1);
        assert_eq!(scan.candidates[0].page, 1);
        assert_eq!(scan.pages_without_text, vec![2, 3]);
    }
}
