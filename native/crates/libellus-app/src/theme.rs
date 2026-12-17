//! The design tokens, and the one function that installs them into egui.
//!
//! Every colour in the product is a `const Color32` here. That is a rule with a
//! reason rather than a style preference: with the values in one file a reviewer
//! can compare them against `src/styles/tokens.css` — the shipped product's own
//! token file — and see that the two products are the same design. A hex literal
//! anywhere else means one of them has drifted, so a grep for one is the check
//! (`native/docs/PLAN.md` T-33 acceptance 6).
//!
//! Two tokens are not negotiable. The page surface is `#FFFFFF` in both themes
//! (`src/styles/viewer.css` opens with that sentence, and PRD v1.0 B-8 gives the
//! reason: a PDF is a piece of paper, so tinting it is a lie about the document),
//! and there is no emoji font family at all — a coloured glyph in a toolbar is the
//! single most visible way for this interface to look generated
//! (`native/docs/ADR.md` ADR-13, "the emoji font removal is a hard requirement").
//!
//! The radii are three, not two: `src/styles/tokens.css` carries a 2 px focus
//! radius beside the 4 px control and 8 px panel radii, while `docs/PRD.md` §10
//! admits only the latter two. The token file is what the shipped product draws
//! with, so it wins here and the difference is reported rather than hidden.

// A token table is allowed to hold a token nothing reads yet: `PAGE` is required by
// PRD v1.0 B-8 and consumed by the page painter that arrives with T-34, and
// `RADIUS_FOCUS` is the focus ring's own radius, which egui derives from the
// control's until a painter draws it. Without this, a build of this crate would
// report every one of them as dead code, which is true and not a defect.
#![allow(dead_code)]

use eframe::egui::{self, Color32, Stroke, Vec2};

use crate::state::prefs::ThemeChoice;

// ---------------------------------------------------------------------------
// Scale
// ---------------------------------------------------------------------------

/// The hairline. One physical pixel at any scale is the painter's problem; this
/// is the logical width a border is specified at.
pub const HAIRLINE: f32 = 1.0;

/// The four-pixel unit and the seven permitted multiples of it
/// (`docs/PRD.md` §10: "any value outside this set is a defect").
pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_5: f32 = 24.0;
pub const SPACE_6: f32 = 32.0;
pub const SPACE_7: f32 = 48.0;

/// The three radii, in the unit `egui::CornerRadius` takes.
///
/// [VERIFY] egui 0.31 renamed `Rounding` to `CornerRadius` and moved it from
/// `f32` to `u8`; `apply` below sets `widgets.*.corner_radius` with it. If the
/// pinned version predates that rename, change the five assignments in `apply` to
/// `widgets.*.rounding = egui::Rounding::same(RADIUS_CONTROL as f32)` and leave
/// these constants alone.
pub const RADIUS_FOCUS: u8 = 2;
pub const RADIUS_CONTROL: u8 = 4;
pub const RADIUS_PANEL: u8 = 8;

/// The focus ring, from `docs/PRD.md` §7.4: 2 px solid accent, 3:1 minimum
/// contrast, never removed.
pub const FOCUS_RING_WIDTH: f32 = 2.0;

/// Motion, in milliseconds. PRD v1.0 §10 permits 120-150 and forbids anything
/// longer; 120 is the floor of that range because a page turn is not an
/// animation.
pub const MOTION_MS: u64 = 120;

/// Type sizes on the 4 px-derived scale of `docs/PRD.md` §10.
pub const TYPE_SMALL: f32 = 11.0;
pub const TYPE_TAB: f32 = 12.0;
pub const TYPE_UI: f32 = 13.0;
pub const TYPE_BODY: f32 = 14.0;
pub const TYPE_HEADING: f32 = 20.0;
/// The wordmark's size, from `src/styles/tokens.css` (`--text-28`). The PRD's type
/// row stops at 20 px, and the wordmark is the one place the shipped product goes
/// above it.
pub const TYPE_DISPLAY: f32 = 28.0;

/// The page surface, in both themes. See the module note.
pub const PAGE: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

/// One theme's colours, named the way `src/styles/tokens.css` names them so the
/// two files can be read side by side.
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub surface: Color32,
    pub surface_2: Color32,
    pub line: Color32,
    pub line_strong: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_contrast: Color32,
    pub accent_wash: Color32,
    pub canvas: Color32,
    pub danger: Color32,
    pub success: Color32,
}

/// `:root[data-theme="dark"]` in `src/styles/tokens.css`, which is also the
/// default theme there and here: a document workspace is used with the lights
/// off, and the page reads brighter against it.
pub const DARK: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x0D, 0x0E, 0x10),
    surface: Color32::from_rgb(0x14, 0x16, 0x1A),
    surface_2: Color32::from_rgb(0x1A, 0x1D, 0x22),
    line: Color32::from_rgb(0x26, 0x2A, 0x31),
    line_strong: Color32::from_rgb(0x34, 0x3A, 0x44),
    text: Color32::from_rgb(0xE7, 0xE8, 0xEA),
    text_muted: Color32::from_rgb(0x9A, 0xA1, 0xAC),
    text_faint: Color32::from_rgb(0x6F, 0x76, 0x81),
    accent: Color32::from_rgb(0xC8, 0xA1, 0x5A),
    accent_contrast: Color32::from_rgb(0x0D, 0x0E, 0x10),
    // `rgba(200, 161, 90, 0.08)`, premultiplied because that is the form
    // `Color32` stores: 200*0.08 = 16, 161*0.08 = 13, 90*0.08 = 7, alpha 20.
    accent_wash: Color32::from_rgba_premultiplied(0x10, 0x0D, 0x07, 0x14),
    canvas: Color32::from_rgb(0x08, 0x09, 0x0A),
    danger: Color32::from_rgb(0xC4, 0x57, 0x3F),
    success: Color32::from_rgb(0x5F, 0x9E, 0x6B),
};

/// `:root[data-theme="light"]` in the same file.
pub const LIGHT: Palette = Palette {
    dark: false,
    bg: Color32::from_rgb(0xF4, 0xF3, 0xF0),
    surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    surface_2: Color32::from_rgb(0xFA, 0xF9, 0xF7),
    line: Color32::from_rgb(0xE2, 0xE0, 0xDA),
    line_strong: Color32::from_rgb(0xCF, 0xCC, 0xC4),
    text: Color32::from_rgb(0x1B, 0x1C, 0x1E),
    text_muted: Color32::from_rgb(0x63, 0x66, 0x6C),
    text_faint: Color32::from_rgb(0x8C, 0x90, 0x96),
    accent: Color32::from_rgb(0x8A, 0x6A, 0x2A),
    accent_contrast: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    // `rgba(138, 106, 42, 0.08)` premultiplied: 138*0.08 = 11, 106*0.08 = 8,
    // 42*0.08 = 3, alpha 20.
    accent_wash: Color32::from_rgba_premultiplied(0x0B, 0x08, 0x03, 0x14),
    canvas: Color32::from_rgb(0xE8, 0xE7, 0xE3),
    danger: Color32::from_rgb(0xA6, 0x3A, 0x25),
    success: Color32::from_rgb(0x3F, 0x7A, 0x4C),
};

pub fn palette(dark: bool) -> &'static Palette {
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

/// Whether a theme choice draws dark.
///
/// `System` resolves to dark, and that is a stated limit rather than a decision:
/// the OS query is `dark-light`, which `native/docs/ARCHITECTURE.md` §2.4 lists
/// for the app and which this build does not depend on. Dark is the product's own
/// default (`src/styles/tokens.css`: "Dark is the default"), so a `System` choice
/// that has not yet detected anything draws the theme the product would have
/// chosen anyway. The settings dialog says so rather than implying it tracks.
pub fn is_dark(choice: ThemeChoice) -> bool {
    match choice {
        ThemeChoice::System | ThemeChoice::Dark => true,
        ThemeChoice::Light => false,
    }
}

// ---------------------------------------------------------------------------
// Installation
// ---------------------------------------------------------------------------

/// Installs the fonts, the visuals and the spacing for `choice`.
///
/// Called from `app.rs` only when the effective theme or the reduced-motion flag
/// changes, not every frame: `set_visuals` and `set_fonts` rebuild caches, and a
/// per-frame call would throw away the galley cache on every repaint.
pub fn apply(ctx: &egui::Context, choice: ThemeChoice, reduced_motion: bool) {
    install_fonts(ctx);

    let theme = palette(is_dark(choice));
    let mut visuals = if theme.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.panel_fill = theme.bg;
    visuals.window_fill = theme.surface;
    visuals.extreme_bg_color = theme.canvas;
    visuals.faint_bg_color = theme.surface_2;
    visuals.override_text_color = Some(theme.text);
    visuals.window_stroke = Stroke::new(HAIRLINE, theme.line);
    // 8 px panels and modals, 4 px controls (`src/styles/tokens.css`). Same
    // `[VERIFY]` as the corner assignment below: the field was `window_rounding`
    // before 0.31.
    visuals.window_corner_radius = egui::CornerRadius::same(RADIUS_PANEL);
    visuals.hyperlink_color = theme.accent;
    visuals.error_fg_color = theme.danger;
    visuals.selection.bg_fill = theme.accent_wash;
    visuals.selection.stroke = Stroke::new(FOCUS_RING_WIDTH, theme.accent);

    visuals.widgets.noninteractive.bg_fill = theme.surface;
    visuals.widgets.noninteractive.weak_bg_fill = theme.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(HAIRLINE, theme.line);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(HAIRLINE, theme.text);

    visuals.widgets.inactive.bg_fill = theme.surface_2;
    visuals.widgets.inactive.weak_bg_fill = theme.surface_2;
    visuals.widgets.inactive.fg_stroke = Stroke::new(HAIRLINE, theme.text);
    visuals.widgets.inactive.bg_stroke = Stroke::new(HAIRLINE, theme.line);

    visuals.widgets.hovered.weak_bg_fill = theme.line;
    visuals.widgets.hovered.bg_stroke = Stroke::new(HAIRLINE, theme.line_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(HAIRLINE, theme.text);

    visuals.widgets.active.weak_bg_fill = theme.line_strong;
    visuals.widgets.active.bg_stroke = Stroke::new(HAIRLINE, theme.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(HAIRLINE, theme.text);

    visuals.widgets.open.weak_bg_fill = theme.surface_2;
    visuals.widgets.open.bg_stroke = Stroke::new(HAIRLINE, theme.line_strong);

    // One radius set, applied to every widget egui draws, so a control that egui
    // paints and a control this crate paints agree. See the `[VERIFY]` note on
    // the radius constants.
    let corner = egui::CornerRadius::same(RADIUS_CONTROL);
    visuals.widgets.noninteractive.corner_radius = corner;
    visuals.widgets.inactive.corner_radius = corner;
    visuals.widgets.hovered.corner_radius = corner;
    visuals.widgets.active.corner_radius = corner;
    visuals.widgets.open.corner_radius = corner;

    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(SPACE_2, SPACE_1);
        style.spacing.button_padding = Vec2::new(SPACE_2, SPACE_1);
        style.spacing.interact_size = Vec2::new(SPACE_7, SPACE_6 * 0.75);
        // Zero, not "a very short animation": a reduced-motion setting that still
        // animates for 40 ms is a setting that does not work.
        style.animation_time = if reduced_motion {
            0.0
        } else {
            MOTION_MS as f32 / 1000.0
        };
    });
}

/// Rebuilds the font set without the emoji families egui ships.
///
/// Built from `FontDefinitions::default()` rather than from scratch, because
/// "from scratch" means naming a font file this repository does not contain —
/// `native/docs/ADR.md` ADR-13 wants two bundled faces and neither exists as an
/// asset yet. Removing what is there gives the property that matters today: with
/// no emoji font registered, `Label::new("⚠")` cannot render a coloured glyph.
///
/// The families are filtered against the surviving font keys because egui resolves
/// each family by name; a family still naming a font that was removed is a warning
/// on every frame and, for a family that held nothing else, an empty list. The
/// final `retain` drops those families outright — egui's named emoji family is
/// exactly that case.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let emoji: Vec<String> = fonts
        .font_data
        .keys()
        .filter(|name| is_emoji_font(name.as_str()))
        .cloned()
        .collect();
    for name in &emoji {
        fonts.font_data.remove(name);
    }

    let present: Vec<String> = fonts.font_data.keys().cloned().collect();
    for family in fonts.families.values_mut() {
        family.retain(|name| present.iter().any(|key| key == name));
    }
    fonts.families.retain(|_, family| !family.is_empty());

    ctx.set_fonts(fonts);
}

/// Whether a font key names an emoji face.
///
/// Matched on the key rather than on a list of the four names egui currently
/// ships, so a version that adds a fifth emoji face is covered without an edit
/// here. Every default key is either a text face or contains "emoji".
fn is_emoji_font(name: &str) -> bool {
    name.to_ascii_lowercase().contains("emoji")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_surface_is_white_in_both_themes() {
        // PRD v1.0 B-8 and `src/styles/viewer.css`: the one colour that must not
        // follow the theme.
        assert_eq!(PAGE, Color32::WHITE);
        assert!(DARK.dark);
        assert!(!LIGHT.dark);
        assert_ne!(DARK.bg, LIGHT.bg);
    }

    #[test]
    fn a_system_choice_draws_the_product_default() {
        assert!(is_dark(ThemeChoice::System));
        assert!(is_dark(ThemeChoice::Dark));
        assert!(!is_dark(ThemeChoice::Light));
    }

    #[test]
    fn the_spacing_steps_are_the_permitted_set() {
        let steps = [
            SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_5, SPACE_6, SPACE_7,
        ];
        assert_eq!(steps, [4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0]);
        assert!(steps.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(HAIRLINE < SPACE_1, "a hairline is thinner than the unit");
    }

    #[test]
    fn the_emoji_faces_are_the_ones_whose_names_say_so() {
        assert!(is_emoji_font("NotoEmoji-Regular"));
        assert!(is_emoji_font("emoji-icon-font"));
        assert!(is_emoji_font("SomeFutureEmoji"));
        assert!(!is_emoji_font("Ubuntu-Light"));
        assert!(!is_emoji_font("Hack"));
    }
}
