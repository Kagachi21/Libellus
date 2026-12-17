//! Line-level text comparison for FR-68.

use crate::traits::TextLine;

use super::TextDiff;

/// Above this many cells the LCS table is skipped and the page is reported as a
/// wholesale replacement. A 2000-line page against a 2000-line page is four
/// million cells; beyond that the table costs more memory than the answer is
/// worth.
const MAX_LCS_CELLS: usize = 4_000_000;

/// The text of each extracted line, in order.
pub fn lines(lines: &[TextLine]) -> Vec<String> {
    lines.iter().map(|line| line.text.clone()).collect()
}

/// Compares two pages' line lists.
///
/// The diff is a longest-common-subsequence walk: lines that appear in both in
/// the same order are matched; the rest are reported as removed or added. Order
/// matters, so a paragraph moved from the top of the page to the bottom is a
/// change even when the words are identical.
pub fn diff(old: &[String], new: &[String]) -> TextDiff {
    if old == new {
        return TextDiff::default();
    }
    let n = old.len();
    let m = new.len();
    if n.saturating_mul(m) > MAX_LCS_CELLS {
        return TextDiff {
            changed: true,
            removed: old.to_vec(),
            added: new.to_vec(),
        };
    }

    // table[i][j] = LCS length of old[i..] and new[j..]
    let mut table = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if old[i] == new[j] {
                table[i + 1][j + 1].saturating_add(1)
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }

    let mut removed: Vec<String> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut j = 0usize;
    while i < n && j < m {
        if old[i] == new[j] {
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            removed.push(old[i].clone());
            i += 1;
        } else {
            added.push(new[j].clone());
            j += 1;
        }
    }
    while i < n {
        removed.push(old[i].clone());
        i += 1;
    }
    while j < m {
        added.push(new[j].clone());
        j += 1;
    }

    TextDiff {
        changed: true,
        removed,
        added,
    }
}

/// True when the two pages' line lists differ in any way.
pub fn is_changed(old: &[String], new: &[String]) -> bool {
    old != new
}
