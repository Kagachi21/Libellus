//! Libellus text primitives — FR-106.
//!
//! A leaf crate with no dependency on `libellus-core`, no pdfium, no egui and
//! no external crate at all. Four modules, four jobs:
//!
//! - [`bidi`] — the single-paragraph part of UAX #9: character classes,
//!   W1-W7, N1/N2, implicit levels, L1 and L2, plus the caret mapping between
//!   logical and visual order.
//! - [`shape`] — Arabic joining and presentation forms, and right-to-left
//!   detection.
//! - [`metrics`] — advance widths and vertical ratios from a TrueType file.
//! - [`subset`] — TrueType parsing and glyph subsetting into a complete sfnt.
//!
//! `libellus-core` is the only caller. The crate is separate so the shaping
//! and bidi rules can be tested without a PDF, a document or a renderer.

#![forbid(unsafe_code)]

pub mod bidi;
pub mod metrics;
pub mod shape;
pub mod subset;

pub use bidi::{
    logical_to_visual, paragraph_direction, visual_order, visual_string, visual_to_logical,
    BidiClass, Direction, VisualRun, BIDI_LIMITATION,
};
pub use metrics::FontMetrics;
pub use shape::{has_rtl, shape_arabic, unshape_arabic, SHAPING_LIMITATION};
pub use subset::{subset, SubsetFont};

/// What this crate does not do, stated once.
pub const TEXT_LIMITATION: &str = "Arabic letters are shaped through their Unicode presentation forms without lam-alef ligatures or mark positioning; bidi covers the single-paragraph part of UAX #9 without explicit embeddings or isolates; metrics and subsetting read TrueType glyf/loca faces only.";

/// A refusal from shaping, metrics or subsetting, with a stable code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextRefusal {
    NotTrueType,
    TableMissing(&'static str),
    TableDamaged(&'static str),
    CmapMissing,
    GlyphMissing(char),
    TextEmpty,
    TooManyGlyphs(usize),
}

impl TextRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            TextRefusal::NotTrueType => "not_truetype",
            TextRefusal::TableMissing(_) => "font_table_missing",
            TextRefusal::TableDamaged(_) => "font_table_damaged",
            TextRefusal::CmapMissing => "font_cmap_missing",
            TextRefusal::GlyphMissing(_) => "glyph_missing",
            TextRefusal::TextEmpty => "text_empty",
            TextRefusal::TooManyGlyphs(_) => "too_many_glyphs",
        }
    }

    pub fn message(&self) -> String {
        match self {
            TextRefusal::NotTrueType => {
                "The face is not a TrueType sfnt: only glyf/loca outlines are read.".to_string()
            }
            TextRefusal::TableMissing(table) => {
                format!("The face has no {table} table.")
            }
            TextRefusal::TableDamaged(table) => {
                format!("The face's {table} table is damaged.")
            }
            TextRefusal::CmapMissing => {
                "The face has no Unicode cmap, so its characters cannot be mapped to glyphs."
                    .to_string()
            }
            TextRefusal::GlyphMissing(ch) => {
                format!("The face has no glyph for U+{:04X} ({ch}).", *ch as u32)
            }
            TextRefusal::TextEmpty => "There is no text to measure or subset.".to_string(),
            TextRefusal::TooManyGlyphs(count) => format!(
                "The text needs {count} glyphs and a TrueType face can address at most 65535."
            ),
        }
    }
}

impl std::fmt::Display for TextRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} ({})", self.message(), self.code())
    }
}

impl std::error::Error for TextRefusal {}
