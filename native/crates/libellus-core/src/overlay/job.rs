//! The job spec shared by the CLI and the GUI.
//!
//! A watermark request is not a UI fact: the same five content kinds, the same
//! nine anchors and the same limits have to apply whether the request came from
//! `libellus-cli watermark`, a batch job or the overlay dialog. Keeping the spec
//! here means there is one definition to validate and one place to change when
//! a limit changes. The surfaces only collect strings and paths; this module
//! decides whether they are a job.
//!
//! The module reads no clock. `date` is either the caller's value or `None`
//! meaning "let the surface fill it in"; core never invents a date.

use std::path::PathBuf;

use super::bates::{self, BatesSpec};
use super::stamp::StampKind;
use super::{parse_anchor, header_footer};

/// Anchor used when a caller names none.
pub const DEFAULT_WATERMARK_ANCHOR: &str = "centre";
/// Opacity in percent. The overlay engine receives the fraction.
pub const DEFAULT_WATERMARK_OPACITY: f64 = 20.0;
/// Font size for text and stamps. Header/footer and Bates have their own
/// defaults in the modules that render them.
pub const DEFAULT_WATERMARK_FONT_SIZE: f64 = 24.0;

/// What a watermark job bakes into the page.
///
/// One enum for the single-file command, the batch job and the dialog, so
/// "a Bates label is a page number with a fixed width" and "a stamp is a text
/// stamp with a computed string" are decided once.
#[derive(Debug, Clone, PartialEq)]
pub enum WatermarkContent {
    /// A typed string, repeated on every selected page.
    Text(String),
    /// Approved, Draft, or a custom line, with a date appended.
    Stamp {
        kind: String,
        /// The custom body; refused for Approved and Draft.
        text: Option<String>,
    },
    /// A PNG or JPEG at an anchor, sized in millimetres.
    Image {
        file: PathBuf,
        width_mm: Option<f64>,
        height_mm: Option<f64>,
    },
    /// Three header slots and three footer slots: left, centre, right.
    HeaderFooter {
        header: [Option<String>; 3],
        footer: [Option<String>; 3],
        margin_mm: f64,
    },
    /// A fixed-width counter with a prefix and suffix.
    Bates {
        prefix: String,
        suffix: String,
        width: u8,
        start_at: u32,
    },
}

impl WatermarkContent {
    /// The size a form should show when it first offers this content kind.
    ///
    /// Fetching the default from the renderer's own module prevents the old bug
    /// where header/footer and Bates inherited the text watermark's 24 pt.
    pub fn default_font_size(&self) -> f64 {
        match self {
            Self::HeaderFooter { .. } => header_footer::DEFAULT_FONT_SIZE,
            Self::Bates { .. } => bates::DEFAULT_FONT_SIZE,
            _ => DEFAULT_WATERMARK_FONT_SIZE,
        }
    }
}

/// The parameters shared by `watermark` and `batch --job watermark`.
#[derive(Debug, Clone)]
pub struct WatermarkJobSpec {
    pub content: WatermarkContent,
    pub anchor: String,
    /// Percent, `0.0..=100.0`. The core sees the fraction.
    pub opacity: f64,
    pub font_size: f64,
    pub pages: Option<String>,
    /// The `{date}` token's value or a stamp's date. `None` lets the surface
    /// read its own clock; the report says when it did.
    pub date: Option<String>,
}

impl WatermarkJobSpec {
    /// Builds a spec with the shared defaults for this content kind.
    pub fn new(content: WatermarkContent) -> Self {
        Self {
            font_size: content.default_font_size(),
            content,
            anchor: DEFAULT_WATERMARK_ANCHOR.to_string(),
            opacity: DEFAULT_WATERMARK_OPACITY,
            pages: None,
            date: None,
        }
    }

    /// Refuses a parameter outside the range the overlay engine accepts.
    ///
    /// Called by the parser, by `BatchJob::watermark` and by the dialog, so a
    /// spec built by hand is validated the same way as one typed on a command
    /// line.
    pub fn validate(&self) -> Result<(), String> {
        if parse_anchor(&self.anchor).is_none() {
            return Err(format!(
                "`{}` is not an anchor. Use top-left, top-centre, top-right, middle-left, centre, middle-right, bottom-left, bottom-centre or bottom-right.",
                self.anchor
            ));
        }
        if !self.opacity.is_finite() || !(0.0..=100.0).contains(&self.opacity) {
            return Err(format!(
                "opacity must be between 0 and 100 percent, and `{}` is not.",
                self.opacity
            ));
        }
        if !self.font_size.is_finite() || !(6.0..=96.0).contains(&self.font_size) {
            return Err(format!(
                "font size must be between 6 and 96 points, and `{}` is not.",
                self.font_size
            ));
        }
        match &self.content {
            WatermarkContent::Text(text) => {
                if text.is_empty() {
                    return Err("--text cannot be empty.".to_string());
                }
            }
            WatermarkContent::Stamp { kind, text } => {
                let parsed = StampKind::parse(kind).ok_or_else(|| {
                    format!("`{kind}` is not a stamp. Use approved, draft or custom.")
                })?;
                match (parsed.default_text(), text.as_deref()) {
                    (Some(_), Some(_)) => {
                        return Err(format!(
                            "a `{}` stamp carries its own text; use --stamp custom with --text for a custom line.",
                            parsed.as_str()
                        ))
                    }
                    (None, Some(value)) if value.trim().is_empty() => {
                        return Err("--stamp custom needs --text \"the stamp\".".to_string())
                    }
                    (None, None) => {
                        return Err("--stamp custom needs --text \"the stamp\".".to_string())
                    }
                    _ => {}
                }
            }
            WatermarkContent::Image {
                file,
                width_mm,
                height_mm,
            } => {
                if file.as_os_str().is_empty() {
                    return Err("--image needs a file.".to_string());
                }
                for (flag, value) in [("--width", width_mm), ("--height", height_mm)] {
                    if let Some(value) = value {
                        if !value.is_finite() || *value <= 0.0 {
                            return Err(format!(
                                "`{flag}` must be a positive size in millimetres, and `{value}` is not."
                            ));
                        }
                    }
                }
            }
            WatermarkContent::HeaderFooter {
                header,
                footer,
                margin_mm,
            } => {
                let empty = header
                    .iter()
                    .chain(footer.iter())
                    .all(|slot| slot.as_deref().map(str::trim).unwrap_or("").is_empty());
                if empty {
                    return Err(
                        "a header or footer block needs at least one non-empty slot.".to_string()
                    );
                }
                if !margin_mm.is_finite() || *margin_mm < 0.0 {
                    return Err(format!(
                        "`--margin` must be zero or more millimetres, and `{margin_mm}` is not."
                    ));
                }
            }
            WatermarkContent::Bates {
                width, start_at, ..
            } => {
                BatesSpec::new("", *width, *start_at)?;
            }
        }
        Ok(())
    }
}

/// The page-size default a Bates form uses before the user types a width.
pub const DEFAULT_BATES_WIDTH: u8 = 6;

/// True when this content needs a date before it can be rendered.
pub fn needs_date(content: &WatermarkContent) -> bool {
    match content {
        WatermarkContent::Stamp { .. } => true,
        WatermarkContent::HeaderFooter { header, footer, .. } => header
            .iter()
            .chain(footer.iter())
            .any(|slot| slot.as_deref().map(|text| text.contains("{date}")).unwrap_or(false)),
        _ => false,
    }
}

/// The renderer's own Bates width limit, re-exported so the form and the CLI
/// refuse the same value.
pub use bates::MAX_BATES_WIDTH;
