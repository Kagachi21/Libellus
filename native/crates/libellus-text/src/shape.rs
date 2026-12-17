//! Arabic shaping and right-to-left detection.
//!
//! Shaping maps a joining Arabic letter to its Unicode presentation form
//! (isolated, final, initial or medial) from the Arabic Presentation Forms-B
//! block, chosen by whether the letter joins the previous and next
//! non-transparent letters. One input character becomes one output character,
//! so the character indices a bidi pass computed stay valid after shaping.
//!
//! What is not shaped: the lam-alef ligature, Persian, Urdu and other letters
//! outside the base Arabic block (they have no presentation forms there),
//! mark positioning, and Hebrew (which is reordered, not shaped).

/// What shaping does not cover, stated once.
pub const SHAPING_LIMITATION: &str = "Arabic letters are mapped to their Unicode presentation forms (isolated, final, initial, medial). The lam-alef ligature is not formed, letters outside the base Arabic block have no presentation forms and pass through, mark positioning is not adjusted, and Hebrew is reordered without shaping.";

struct ArabicLetter {
    base: char,
    isolated: char,
    final_form: Option<char>,
    initial: Option<char>,
    medial: Option<char>,
}

const ARABIC: &[ArabicLetter] = &[
    ArabicLetter { base: '\u{0621}', isolated: '\u{FE80}', final_form: None, initial: None, medial: None },
    ArabicLetter { base: '\u{0622}', isolated: '\u{FE81}', final_form: Some('\u{FE82}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0623}', isolated: '\u{FE83}', final_form: Some('\u{FE84}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0624}', isolated: '\u{FE85}', final_form: Some('\u{FE86}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0625}', isolated: '\u{FE87}', final_form: Some('\u{FE88}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0626}', isolated: '\u{FE89}', final_form: Some('\u{FE8A}'), initial: Some('\u{FE8B}'), medial: Some('\u{FE8C}') },
    ArabicLetter { base: '\u{0627}', isolated: '\u{FE8D}', final_form: Some('\u{FE8E}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0628}', isolated: '\u{FE8F}', final_form: Some('\u{FE90}'), initial: Some('\u{FE91}'), medial: Some('\u{FE92}') },
    ArabicLetter { base: '\u{0629}', isolated: '\u{FE93}', final_form: Some('\u{FE94}'), initial: None, medial: None },
    ArabicLetter { base: '\u{062A}', isolated: '\u{FE95}', final_form: Some('\u{FE96}'), initial: Some('\u{FE97}'), medial: Some('\u{FE98}') },
    ArabicLetter { base: '\u{062B}', isolated: '\u{FE99}', final_form: Some('\u{FE9A}'), initial: Some('\u{FE9B}'), medial: Some('\u{FE9C}') },
    ArabicLetter { base: '\u{062C}', isolated: '\u{FE9D}', final_form: Some('\u{FE9E}'), initial: Some('\u{FE9F}'), medial: Some('\u{FEA0}') },
    ArabicLetter { base: '\u{062D}', isolated: '\u{FEA1}', final_form: Some('\u{FEA2}'), initial: Some('\u{FEA3}'), medial: Some('\u{FEA4}') },
    ArabicLetter { base: '\u{062E}', isolated: '\u{FEA5}', final_form: Some('\u{FEA6}'), initial: Some('\u{FEA7}'), medial: Some('\u{FEA8}') },
    ArabicLetter { base: '\u{062F}', isolated: '\u{FEA9}', final_form: Some('\u{FEAA}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0630}', isolated: '\u{FEAB}', final_form: Some('\u{FEAC}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0631}', isolated: '\u{FEAD}', final_form: Some('\u{FEAE}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0632}', isolated: '\u{FEAF}', final_form: Some('\u{FEB0}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0633}', isolated: '\u{FEB1}', final_form: Some('\u{FEB2}'), initial: Some('\u{FEB3}'), medial: Some('\u{FEB4}') },
    ArabicLetter { base: '\u{0634}', isolated: '\u{FEB5}', final_form: Some('\u{FEB6}'), initial: Some('\u{FEB7}'), medial: Some('\u{FEB8}') },
    ArabicLetter { base: '\u{0635}', isolated: '\u{FEB9}', final_form: Some('\u{FEBA}'), initial: Some('\u{FEBB}'), medial: Some('\u{FEBC}') },
    ArabicLetter { base: '\u{0636}', isolated: '\u{FEBD}', final_form: Some('\u{FEBE}'), initial: Some('\u{FEBF}'), medial: Some('\u{FEC0}') },
    ArabicLetter { base: '\u{0637}', isolated: '\u{FEC1}', final_form: Some('\u{FEC2}'), initial: Some('\u{FEC3}'), medial: Some('\u{FEC4}') },
    ArabicLetter { base: '\u{0638}', isolated: '\u{FEC5}', final_form: Some('\u{FEC6}'), initial: Some('\u{FEC7}'), medial: Some('\u{FEC8}') },
    ArabicLetter { base: '\u{0639}', isolated: '\u{FEC9}', final_form: Some('\u{FECA}'), initial: Some('\u{FECB}'), medial: Some('\u{FECC}') },
    ArabicLetter { base: '\u{063A}', isolated: '\u{FECD}', final_form: Some('\u{FECE}'), initial: Some('\u{FECF}'), medial: Some('\u{FED0}') },
    ArabicLetter { base: '\u{0641}', isolated: '\u{FED1}', final_form: Some('\u{FED2}'), initial: Some('\u{FED3}'), medial: Some('\u{FED4}') },
    ArabicLetter { base: '\u{0642}', isolated: '\u{FED5}', final_form: Some('\u{FED6}'), initial: Some('\u{FED7}'), medial: Some('\u{FED8}') },
    ArabicLetter { base: '\u{0643}', isolated: '\u{FED9}', final_form: Some('\u{FEDA}'), initial: Some('\u{FEDB}'), medial: Some('\u{FEDC}') },
    ArabicLetter { base: '\u{0644}', isolated: '\u{FEDD}', final_form: Some('\u{FEDE}'), initial: Some('\u{FEDF}'), medial: Some('\u{FEE0}') },
    ArabicLetter { base: '\u{0645}', isolated: '\u{FEE1}', final_form: Some('\u{FEE2}'), initial: Some('\u{FEE3}'), medial: Some('\u{FEE4}') },
    ArabicLetter { base: '\u{0646}', isolated: '\u{FEE5}', final_form: Some('\u{FEE6}'), initial: Some('\u{FEE7}'), medial: Some('\u{FEE8}') },
    ArabicLetter { base: '\u{0647}', isolated: '\u{FEE9}', final_form: Some('\u{FEEA}'), initial: Some('\u{FEEB}'), medial: Some('\u{FEEC}') },
    ArabicLetter { base: '\u{0648}', isolated: '\u{FEED}', final_form: Some('\u{FEEE}'), initial: None, medial: None },
    ArabicLetter { base: '\u{0649}', isolated: '\u{FEEF}', final_form: Some('\u{FEF0}'), initial: None, medial: None },
    ArabicLetter { base: '\u{064A}', isolated: '\u{FEF1}', final_form: Some('\u{FEF2}'), initial: Some('\u{FEF3}'), medial: Some('\u{FEF4}') },
];

fn lookup(ch: char) -> Option<&'static ArabicLetter> {
    ARABIC.iter().find(|letter| letter.base == ch)
}

fn is_transparent(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
    )
}

/// Maps presentation forms back to their base letters, keeping the order.
///
/// The inverse of [`shape_arabic`] for the letters it shapes; a character
/// that is not a presentation form passes through unchanged.
pub fn unshape_arabic(text: &str) -> String {
    text.chars()
        .map(|ch| {
            ARABIC
                .iter()
                .find(|letter| {
                    letter.isolated == ch
                        || letter.final_form == Some(ch)
                        || letter.initial == Some(ch)
                        || letter.medial == Some(ch)
                })
                .map(|letter| letter.base)
                .unwrap_or(ch)
        })
        .collect()
}

/// True when `text` contains any right-to-left character.
pub fn has_rtl(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            ch as u32,
            0x0590..=0x05FF
                | 0x0600..=0x06FF
                | 0x0750..=0x077F
                | 0x08A0..=0x08FF
                | 0xFB1D..=0xFB4F
                | 0xFB50..=0xFDFF
                | 0xFE70..=0xFEFF
                | 0x200F
                | 0x202B..=0x202E
                | 0x2067..=0x2069
        )
    })
}

/// Maps each joining Arabic letter to its presentation form for its context.
///
/// The output has the same number of characters as the input; only characters
/// in the base Arabic block are replaced.
pub fn shape_arabic(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (index, &ch) in chars.iter().enumerate() {
        let Some(letter) = lookup(ch) else {
            out.push(ch);
            continue;
        };

        let mut previous = None;
        let mut at = index;
        while at > 0 {
            at -= 1;
            if !is_transparent(chars[at]) {
                previous = Some(chars[at]);
                break;
            }
        }
        let mut next = None;
        let mut at = index + 1;
        while at < chars.len() {
            if !is_transparent(chars[at]) {
                next = Some(chars[at]);
                break;
            }
            at += 1;
        }

        let joins_previous = letter.final_form.is_some()
            && previous
                .and_then(lookup)
                .is_some_and(|before| before.initial.is_some());
        let joins_next = letter.initial.is_some()
            && next
                .and_then(lookup)
                .is_some_and(|after| after.final_form.is_some());

        let form = match (joins_previous, joins_next) {
            (true, true) => letter.medial.unwrap_or(letter.isolated),
            (true, false) => letter.final_form.unwrap_or(letter.isolated),
            (false, true) => letter.initial.unwrap_or(letter.isolated),
            (false, false) => letter.isolated,
        };
        out.push(form);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_arabic_letter_takes_the_isolated_form() {
        assert_eq!(shape_arabic("\u{0633}"), "\u{FEB1}");
    }

    #[test]
    fn a_connected_word_takes_initial_medial_and_final_forms() {
        // "سلم": seen initial (FEB3), lam medial (FEE0), meem final (FEE2).
        let shaped: Vec<char> = shape_arabic("\u{0633}\u{0644}\u{0645}").chars().collect();
        assert_eq!(shaped, vec!['\u{FEB3}', '\u{FEE0}', '\u{FEE2}']);
    }

    #[test]
    fn a_right_joining_letter_does_not_join_the_next_letter() {
        // "رد": reh cannot join forward, so reh is isolated (FEAD) and dal,
        // whose previous letter cannot connect to it, is isolated too (FEA9).
        let shaped: Vec<char> = shape_arabic("\u{0631}\u{062F}").chars().collect();
        assert_eq!(shaped, vec!['\u{FEAD}', '\u{FEA9}']);
    }

    #[test]
    fn shaping_keeps_the_character_count() {
        let text = "abc \u{0633}\u{0644}\u{0627}\u{0645} 12";
        assert_eq!(shape_arabic(text).chars().count(), text.chars().count());
    }

    #[test]
    fn right_to_left_detection_covers_arabic_and_hebrew_and_not_latin() {
        assert!(has_rtl("\u{0633}\u{0644}\u{0627}\u{0645}"));
        assert!(has_rtl("\u{05E9}\u{05DC}\u{05D5}\u{05DD}"));
        assert!(!has_rtl("plain latin 123"));
    }
}
