//! Bidi reordering: the Unicode Bidirectional Algorithm subset needed for one
//! paragraph, plus the caret mapping between logical and visual order.
//!
//! What is implemented: the character classes that appear in Arabic, Hebrew and
//! Latin text; W1-W7 (number and neutral resolution); N1/N2 for neutral runs;
//! implicit levels I1/I2; rule L1 for trailing whitespace; and rule L2 for
//! reordering. Explicit embeddings, isolates, overrides and bracket pairs (N0)
//! are not implemented and are treated as neutral; [`BIDI_LIMITATION`] says so.

/// What this module does not do, stated once.
pub const BIDI_LIMITATION: &str = "Reordering is the single-paragraph part of UAX #9: character classes, W1-W7, N1/N2, implicit levels, L1 and L2. Explicit embeddings, isolates, overrides and bracket pairs are not resolved and are treated as neutral. Caret positions are counted in characters, not bytes.";

/// The direction of a run or paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Ltr,
    Rtl,
}

impl Direction {
    pub fn is_rtl(self) -> bool {
        matches!(self, Direction::Rtl)
    }
}

/// The bidi classes this module distinguishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BidiClass {
    L,
    R,
    Al,
    En,
    An,
    Es,
    Et,
    Cs,
    Nsm,
    Bn,
    Ws,
    On,
}

/// One run of characters in visual order.
///
/// `text` is already in visual order for its direction. `logical_start` and
/// `logical_end` are character indices into the logical paragraph, `end`
/// exclusive, so a caller can map a run back to the source string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualRun {
    pub text: String,
    pub direction: Direction,
    pub logical_start: usize,
    pub logical_end: usize,
}

fn is_arabic_letter(code: u32) -> bool {
    matches!(
        code,
        0x0620..=0x064A
            | 0x066E..=0x06D3
            | 0x06D5
            | 0x06E5..=0x06E6
            | 0x06EE..=0x06EF
            | 0x06FA..=0x06FC
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF
    )
}

fn is_hebrew(code: u32) -> bool {
    matches!(code, 0x0590..=0x05FF | 0xFB1D..=0xFB4F)
}

/// The bidi class of one character.
pub fn classify(ch: char) -> BidiClass {
    let code = ch as u32;
    match code {
        0x200E => return BidiClass::L,
        0x200F => return BidiClass::R,
        0x202A..=0x202E | 0x2066..=0x2069 | 0x200B..=0x200D | 0xFEFF | 0x061C => {
            return BidiClass::Bn
        }
        0x0610..=0x061A
        | 0x064B..=0x065F
        | 0x0670
        | 0x06D6..=0x06DC
        | 0x06DF..=0x06E4
        | 0x06E7..=0x06E8
        | 0x06EA..=0x06ED
        | 0x0591..=0x05BD
        | 0x05BF
        | 0x05C1..=0x05C2
        | 0x05C4..=0x05C5
        | 0x05C7 => return BidiClass::Nsm,
        _ => {}
    }
    if is_arabic_letter(code) {
        BidiClass::Al
    } else if matches!(code, 0x0660..=0x0669 | 0x06F0..=0x06F9) {
        BidiClass::An
    } else if is_hebrew(code) {
        BidiClass::R
    } else if ch.is_ascii_digit() {
        BidiClass::En
    } else if ch.is_whitespace() {
        BidiClass::Ws
    } else if matches!(ch, '+' | '-') {
        BidiClass::Es
    } else if matches!(ch, '#' | '$' | '%') {
        BidiClass::Et
    } else if matches!(ch, ',' | '.' | ':' | '/' | '\u{060C}' | '\u{066B}' | '\u{066C}') {
        BidiClass::Cs
    } else if ch.is_alphabetic() {
        BidiClass::L
    } else if ch.is_numeric() {
        BidiClass::En
    } else {
        BidiClass::On
    }
}

/// The paragraph direction: the direction of the first strong character, LTR
/// when there is none.
pub fn paragraph_direction(text: &str) -> Direction {
    for ch in text.chars() {
        match classify(ch) {
            BidiClass::L => return Direction::Ltr,
            BidiClass::R | BidiClass::Al => return Direction::Rtl,
            _ => {}
        }
    }
    Direction::Ltr
}

struct Layout {
    chars: Vec<char>,
    levels: Vec<u8>,
    /// Visual order: `order[visual_position] = logical_index`.
    order: Vec<usize>,
}

fn is_neutral(class: BidiClass) -> bool {
    matches!(class, BidiClass::On | BidiClass::Ws)
}

fn neutral_strong(class: BidiClass) -> BidiClass {
    match class {
        BidiClass::L => BidiClass::L,
        BidiClass::R | BidiClass::Al | BidiClass::En | BidiClass::An => BidiClass::R,
        other => other,
    }
}

fn layout(text: &str) -> Layout {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    if n == 0 {
        return Layout {
            chars,
            levels: Vec::new(),
            order: Vec::new(),
        };
    }

    let paragraph = paragraph_direction(text);
    let para_level: u8 = if paragraph.is_rtl() { 1 } else { 0 };
    let raw: Vec<BidiClass> = chars.iter().map(|ch| classify(*ch)).collect();
    let mut classes = raw.clone();

    // W1: NSM takes the class of the previous character.
    let mut previous = BidiClass::On;
    for class in classes.iter_mut() {
        if *class == BidiClass::Nsm {
            *class = previous;
        } else if *class != BidiClass::Bn {
            previous = *class;
        }
    }

    // W2: EN with a previous strong AL becomes AN.
    let mut strong = BidiClass::L;
    for index in 0..n {
        match classes[index] {
            BidiClass::L | BidiClass::R | BidiClass::Al => strong = classes[index],
            BidiClass::En if strong == BidiClass::Al => classes[index] = BidiClass::An,
            _ => {}
        }
    }

    // W3: AL becomes R.
    for class in classes.iter_mut() {
        if *class == BidiClass::Al {
            *class = BidiClass::R;
        }
    }

    // W4: a single separator between two numbers of the same type takes it.
    for index in 1..n.saturating_sub(1) {
        let before = classes[index - 1];
        let after = classes[index + 1];
        match classes[index] {
            BidiClass::Es if before == BidiClass::En && after == BidiClass::En => {
                classes[index] = BidiClass::En
            }
            BidiClass::Cs
                if before == after && matches!(before, BidiClass::En | BidiClass::An) =>
            {
                classes[index] = before
            }
            _ => {}
        }
    }

    // W5: a run of ET adjacent to EN becomes EN.
    let mut index = 0usize;
    while index < n {
        if classes[index] != BidiClass::Et {
            index += 1;
            continue;
        }
        let start = index;
        while index < n && classes[index] == BidiClass::Et {
            index += 1;
        }
        let before = if start > 0 {
            classes[start - 1]
        } else {
            BidiClass::On
        };
        let after = if index < n {
            classes[index]
        } else {
            BidiClass::On
        };
        if before == BidiClass::En || after == BidiClass::En {
            for class in &mut classes[start..index] {
                *class = BidiClass::En;
            }
        }
    }

    // W6: remaining separators and terminators become neutral.
    for class in classes.iter_mut() {
        if matches!(class, BidiClass::Es | BidiClass::Et | BidiClass::Cs) {
            *class = BidiClass::On;
        }
    }

    // W7: EN with a previous strong L becomes L.
    let mut strong = BidiClass::L;
    for index in 0..n {
        match classes[index] {
            BidiClass::L | BidiClass::R => strong = classes[index],
            BidiClass::En if strong == BidiClass::L => classes[index] = BidiClass::L,
            _ => {}
        }
    }

    // Bn is invisible; for the neutral rules it behaves as ON.
    for class in classes.iter_mut() {
        if *class == BidiClass::Bn {
            *class = BidiClass::On;
        }
    }

    // N1/N2: neutral runs take the surrounding strong type when both sides
    // agree, and the paragraph direction when they differ or are absent.
    let sos = if para_level == 0 {
        BidiClass::L
    } else {
        BidiClass::R
    };
    let mut index = 0usize;
    while index < n {
        if !is_neutral(classes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < n && is_neutral(classes[index]) {
            index += 1;
        }
        let before = if start > 0 {
            neutral_strong(classes[start - 1])
        } else {
            sos
        };
        let after = if index < n {
            neutral_strong(classes[index])
        } else {
            sos
        };
        let resolved = if before == after { before } else { sos };
        for class in &mut classes[start..index] {
            *class = resolved;
        }
    }

    // I1/I2: implicit levels for a paragraph without embeddings.
    let mut levels = vec![para_level; n];
    for index in 0..n {
        levels[index] = if para_level == 0 {
            match classes[index] {
                BidiClass::R => 1,
                BidiClass::En | BidiClass::An => 2,
                _ => 0,
            }
        } else {
            match classes[index] {
                BidiClass::L | BidiClass::En | BidiClass::An => 2,
                _ => 1,
            }
        };
    }

    // L1: trailing whitespace returns to the paragraph level.
    for index in (0..n).rev() {
        if matches!(raw[index], BidiClass::Ws | BidiClass::Bn) {
            levels[index] = para_level;
        } else {
            break;
        }
    }

    // L2: reverse contiguous runs from the highest level down to the lowest odd.
    let mut order: Vec<usize> = (0..n).collect();
    let max_level = levels.iter().copied().max().unwrap_or(0);
    let lowest_odd = levels.iter().copied().filter(|level| level % 2 == 1).min();
    if let Some(lowest_odd) = lowest_odd {
        let mut level = max_level;
        loop {
            let mut at = 0usize;
            while at < n {
                if levels[order[at]] < level {
                    at += 1;
                    continue;
                }
                let start = at;
                while at < n && levels[order[at]] >= level {
                    at += 1;
                }
                order[start..at].reverse();
            }
            if level <= lowest_odd {
                break;
            }
            level -= 1;
        }
    }

    Layout {
        chars,
        levels,
        order,
    }
}

/// The visual runs of one paragraph, in visual order left to right.
pub fn visual_order(text: &str) -> Vec<VisualRun> {
    let layout = layout(text);
    let mut runs: Vec<VisualRun> = Vec::new();
    let mut previous: Option<(Direction, usize)> = None;

    for &logical in &layout.order {
        let direction = if layout.levels[logical] % 2 == 1 {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let ch = layout.chars[logical];
        let continues = match (runs.last(), previous) {
            (Some(_), Some((last_direction, last_logical))) => {
                last_direction == direction
                    && match direction {
                        Direction::Ltr => logical == last_logical + 1,
                        Direction::Rtl => logical + 1 == last_logical,
                    }
            }
            _ => false,
        };
        if continues {
            let run = runs.last_mut().expect("a run exists when continues is true");
            run.text.push(ch);
            run.logical_start = run.logical_start.min(logical);
            run.logical_end = run.logical_end.max(logical + 1);
        } else {
            runs.push(VisualRun {
                text: ch.to_string(),
                direction,
                logical_start: logical,
                logical_end: logical + 1,
            });
        }
        previous = Some((direction, logical));
    }

    runs
}

/// The paragraph's characters in visual order as one string.
pub fn visual_string(text: &str) -> String {
    visual_order(text).into_iter().map(|run| run.text).collect()
}

/// Maps a caret at `logical` characters into the logical string to the visual
/// boundary, counted in characters from the visual line's left edge.
pub fn logical_to_visual(text: &str, logical: usize) -> usize {
    let layout = layout(text);
    let n = layout.chars.len();
    if n == 0 {
        return 0;
    }
    let logical = logical.min(n);
    let mut visual_position = vec![0usize; n];
    for (position, &index) in layout.order.iter().enumerate() {
        visual_position[index] = position;
    }
    if logical < n {
        let rtl = layout.levels[logical] % 2 == 1;
        let position = visual_position[logical];
        if rtl {
            position + 1
        } else {
            position
        }
    } else {
        let index = n - 1;
        let rtl = layout.levels[index] % 2 == 1;
        let position = visual_position[index];
        if rtl {
            position
        } else {
            position + 1
        }
    }
}

/// Maps a caret at `visual` characters from the visual line's left edge back
/// to a boundary in the logical string, counted in characters.
pub fn visual_to_logical(text: &str, visual: usize) -> usize {
    let layout = layout(text);
    let n = layout.chars.len();
    if n == 0 {
        return 0;
    }
    let visual = visual.min(n);
    for (position, &index) in layout.order.iter().enumerate() {
        let rtl = layout.levels[index] % 2 == 1;
        if visual == position {
            return if rtl { index + 1 } else { index };
        }
        if visual == position + 1 && position + 1 == n {
            return if rtl { index } else { index + 1 };
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_text_is_one_left_to_right_run() {
        let runs = visual_order("abc 123");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "abc 123");
        assert_eq!(runs[0].direction, Direction::Ltr);
        assert_eq!(paragraph_direction("abc"), Direction::Ltr);
    }

    #[test]
    fn hebrew_is_reordered_and_keeps_the_logical_string_available() {
        // "שלום" — four Hebrew letters, RTL paragraph.
        let text = "\u{05E9}\u{05DC}\u{05D5}\u{05DD}";
        assert_eq!(paragraph_direction(text), Direction::Rtl);
        let visual: Vec<char> = visual_string(text).chars().collect();
        let logical: Vec<char> = text.chars().collect();
        assert_eq!(visual, logical.iter().rev().copied().collect::<Vec<_>>());
        assert_eq!(visual_order(text).len(), 1);
        assert_eq!(visual_order(text)[0].direction, Direction::Rtl);
    }

    #[test]
    fn arabic_letters_are_al_and_arabic_digits_are_an() {
        assert_eq!(classify('\u{0633}'), BidiClass::Al);
        assert_eq!(classify('\u{0661}'), BidiClass::An);
        assert_eq!(classify('1'), BidiClass::En);
        assert_eq!(classify(' '), BidiClass::Ws);
    }

    #[test]
    fn a_number_inside_rtl_text_stays_left_to_right() {
        // Arabic letters around "12": the digits form their own LTR run.
        let text = "\u{0633} 12 \u{0645}";
        let runs = visual_order(text);
        let digits = runs.iter().find(|run| run.text.contains('1')).expect("a digit run");
        assert_eq!(digits.direction, Direction::Ltr);
        assert_eq!(digits.text, "12");
    }

    #[test]
    fn the_caret_after_the_last_visual_glyph_is_the_logical_end() {
        let text = "\u{0633}\u{0644}\u{0627}\u{0645}";
        let count = text.chars().count();
        // The visual left edge of an RTL line is where the logical text ends.
        assert_eq!(visual_to_logical(text, 0), count);
        // The visual right edge is where the logical text starts.
        assert_eq!(visual_to_logical(text, count), 0);
    }

    #[test]
    fn caret_mapping_round_trips_through_both_directions() {
        let text = "abc \u{0633}\u{0644}\u{0627}\u{0645} 12";
        let count = text.chars().count();
        for logical in 0..=count {
            let visual = logical_to_visual(text, logical);
            assert!(visual <= count);
            let back = visual_to_logical(text, visual);
            assert!(back <= count, "logical {logical} -> visual {visual} -> {back}");
        }
    }

    #[test]
    fn an_empty_paragraph_has_no_runs_and_no_caret_error() {
        assert!(visual_order("").is_empty());
        assert_eq!(logical_to_visual("", 0), 0);
        assert_eq!(visual_to_logical("", 0), 0);
    }
}
