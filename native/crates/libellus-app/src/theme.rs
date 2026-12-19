//! The design tokens, and the one function that installs them into egui.
//!
//! The values come from the Libellus UI design (`Libellus.html`): a violet
//! primary (`#6C5CE7`) with a teal accent (`#00B894`), soft lavender surfaces,
//! 8/12/16/24 px radii, and a dark theme on a deep indigo ground. Every colour
//! in the product is a `const Color32` here, so a hex literal anywhere else
//! means one of them has drifted.
//!
//! The page surface stays `#FFFFFF` in both themes: a PDF is a piece of paper,
//! so tinting it is a lie about the document.

// A token table is allowed to hold a token nothing reads yet.
#![allow(dead_code)]

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use eframe::egui::{self, Color32, Stroke, Vec2};

use crate::state::prefs::{AccentChoice, ThemeChoice};

// ---------------------------------------------------------------------------
// Scale
// ---------------------------------------------------------------------------

/// The hairline.
pub const HAIRLINE: f32 = 1.0;

/// The four-pixel unit and the seven permitted multiples of it.
pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_5: f32 = 24.0;
pub const SPACE_6: f32 = 32.0;
pub const SPACE_7: f32 = 48.0;

/// The radii from the design: 8 / 12 / 16 / 24.
pub const RADIUS_SM: u8 = 8;
pub const RADIUS_MD: u8 = 12;
pub const RADIUS_LG: u8 = 16;
pub const RADIUS_XL: u8 = 24;

pub const RADIUS_FOCUS: u8 = 8;
pub const RADIUS_CONTROL: u8 = 8;
pub const RADIUS_PANEL: u8 = 16;

/// The focus ring width: 2 px solid accent, never removed.
pub const FOCUS_RING_WIDTH: f32 = 2.0;

/// Motion, in milliseconds.
pub const MOTION_MS: u64 = 120;

/// Type sizes.
pub const TYPE_SMALL: f32 = 11.0;
pub const TYPE_TAB: f32 = 12.0;
pub const TYPE_UI: f32 = 13.0;
pub const TYPE_BODY: f32 = 14.0;
pub const TYPE_HEADING: f32 = 20.0;
pub const TYPE_TITLE: f32 = 24.0;
/// The wordmark's size.
pub const TYPE_DISPLAY: f32 = 28.0;

/// The page surface, in both themes.
pub const PAGE: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

/// One theme's colours, named the way the design's CSS variables name them.
#[derive(Clone, Copy)]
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
    /// The violet primary.
    pub accent: Color32,
    pub accent_contrast: Color32,
    pub accent_wash: Color32,
    pub accent_light: Color32,
    pub accent_dark: Color32,
    /// The teal secondary.
    pub secondary: Color32,
    pub secondary_light: Color32,
    pub canvas: Color32,
    pub danger: Color32,
    pub success: Color32,
}

/// Light theme: the design's default.
pub const LIGHT: Palette = Palette {
    dark: false,
    bg: Color32::from_rgb(0xFA, 0xFA, 0xFF),
    surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    surface_2: Color32::from_rgb(0xF0, 0xF2, 0xFF),
    line: Color32::from_rgb(0xDF, 0xE6, 0xE9),
    line_strong: Color32::from_rgb(0xB2, 0xBE, 0xC3),
    text: Color32::from_rgb(0x2D, 0x34, 0x36),
    text_muted: Color32::from_rgb(0x63, 0x6E, 0x72),
    text_faint: Color32::from_rgb(0xB2, 0xBE, 0xC3),
    accent: Color32::from_rgb(0x6C, 0x5C, 0xE7),
    accent_contrast: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    // rgba(108, 92, 231, 0.10) premultiplied.
    accent_wash: Color32::from_rgba_premultiplied(0x0B, 0x09, 0x17, 0x1A),
    accent_light: Color32::from_rgb(0xA2, 0x9B, 0xFE),
    accent_dark: Color32::from_rgb(0x5A, 0x4B, 0xD1),
    secondary: Color32::from_rgb(0x00, 0xB8, 0x94),
    secondary_light: Color32::from_rgb(0x55, 0xEF, 0xC4),
    canvas: Color32::from_rgb(0xE8, 0xEA, 0xF6),
    danger: Color32::from_rgb(0xE1, 0x70, 0x55),
    success: Color32::from_rgb(0x00, 0xB8, 0x94),
};

/// Dark theme: the design's `[data-theme="dark"]`.
pub const DARK: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x1A, 0x1B, 0x2E),
    surface: Color32::from_rgb(0x25, 0x26, 0x42),
    surface_2: Color32::from_rgb(0x23, 0x24, 0x40),
    line: Color32::from_rgb(0x3A, 0x3B, 0x5C),
    line_strong: Color32::from_rgb(0x4E, 0x4F, 0x78),
    text: Color32::from_rgb(0xE8, 0xEA, 0xF6),
    text_muted: Color32::from_rgb(0xA0, 0xA3, 0xC0),
    text_faint: Color32::from_rgb(0x6C, 0x6E, 0x8A),
    accent: Color32::from_rgb(0x8E, 0x7C, 0xF3),
    accent_contrast: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    // rgba(142, 124, 243, 0.16) premultiplied.
    accent_wash: Color32::from_rgba_premultiplied(0x17, 0x14, 0x27, 0x29),
    accent_light: Color32::from_rgb(0xA2, 0x9B, 0xFE),
    accent_dark: Color32::from_rgb(0x6C, 0x5C, 0xE7),
    secondary: Color32::from_rgb(0x00, 0xB8, 0x94),
    secondary_light: Color32::from_rgb(0x55, 0xEF, 0xC4),
    canvas: Color32::from_rgb(0x2D, 0x2E, 0x4A),
    danger: Color32::from_rgb(0xFF, 0x76, 0x75),
    success: Color32::from_rgb(0x55, 0xEF, 0xC4),
};

/// The accent chosen for this process, written by [`set_accent`] when the
/// preference changes. An atomic rather than a parameter because twenty call
/// sites draw with `palette(dark)` and none of them should have to know where
/// the preference came from.
static ACTIVE_ACCENT: AtomicU8 = AtomicU8::new(0);

/// The accent each choice draws, light theme first and dark theme second.
const ACCENT_LIGHT: [Color32; 4] = [
    Color32::from_rgb(0x6C, 0x5C, 0xE7),
    Color32::from_rgb(0x00, 0xB8, 0x94),
    Color32::from_rgb(0xE1, 0x70, 0x55),
    Color32::from_rgb(0x09, 0x84, 0xE3),
];
const ACCENT_DARK: [Color32; 4] = [
    Color32::from_rgb(0x8E, 0x7C, 0xF3),
    Color32::from_rgb(0x2D, 0xD4, 0xBF),
    Color32::from_rgb(0xFF, 0x8A, 0x65),
    Color32::from_rgb(0x4D, 0xA3, 0xFF),
];

/// The swatch an appearance panel draws for `choice` on a `dark` ground.
pub fn accent_swatch(choice: AccentChoice, dark: bool) -> Color32 {
    if dark {
        ACCENT_DARK[choice as usize]
    } else {
        ACCENT_LIGHT[choice as usize]
    }
}

/// Selects the accent every later `palette` call reads.
pub fn set_accent(choice: AccentChoice) {
    ACTIVE_ACCENT.store(choice as u8, Ordering::Relaxed);
}

/// The accent currently installed.
pub fn active_accent() -> AccentChoice {
    match ACTIVE_ACCENT.load(Ordering::Relaxed) {
        1 => AccentChoice::Teal,
        2 => AccentChoice::Orange,
        3 => AccentChoice::Blue,
        _ => AccentChoice::Violet,
    }
}

/// `base` with `accent` substituted and its three derived tokens recomputed.
/// The violet default keeps the exact `LIGHT`/`DARK` constants; the other
/// accents derive their wash, light and dark shades from the swatch.
fn with_accent(base: Palette, accent: Color32, dark: bool) -> Palette {
    let mut palette = base;
    palette.accent = accent;
    let alpha = if dark { 0x29_u32 } else { 0x1A_u32 };
    let channel = |value: u8| ((value as u32 * alpha + 127) / 255) as u8;
    palette.accent_wash = Color32::from_rgba_premultiplied(
        channel(accent.r()),
        channel(accent.g()),
        channel(accent.b()),
        alpha as u8,
    );
    palette.accent_light = mix(accent, Color32::WHITE, 0.30);
    palette.accent_dark = mix(accent, Color32::BLACK, 0.18);
    palette
}

fn table() -> &'static [Palette; 8] {
    static TABLE: OnceLock<[Palette; 8]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [LIGHT; 8];
        table[0] = LIGHT;
        table[4] = DARK;
        for index in 1..4 {
            table[index] = with_accent(LIGHT, ACCENT_LIGHT[index], false);
            table[4 + index] = with_accent(DARK, ACCENT_DARK[index], true);
        }
        table
    })
}

/// The palette for one theme and accent. Pure, so a test can read any
/// combination without touching the process-wide selection.
pub fn palette_for(dark: bool, choice: AccentChoice) -> &'static Palette {
    &table()[if dark { 4 } else { 0 } + choice as usize]
}

pub fn palette(dark: bool) -> &'static Palette {
    palette_for(dark, active_accent())
}

/// Whether a theme choice draws dark.
///
/// The design opens in its light theme, so `System` resolves to light until an
/// OS query exists. The settings view says so rather than implying it tracks.
pub fn is_dark(choice: ThemeChoice) -> bool {
    match choice {
        ThemeChoice::System | ThemeChoice::Light => false,
        ThemeChoice::Dark => true,
    }
}

// ---------------------------------------------------------------------------
// Gradients
// ---------------------------------------------------------------------------

/// The three stops of the primary gradient: `#6C5CE7 → #8E7CF3 → #A29BFE`.
pub fn gradient_stops(dark: bool) -> (Color32, Color32, Color32) {
    let p = palette(dark);
    let mid = mix(p.accent, p.accent_light, 0.5);
    (p.accent, mid, p.accent_light)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
    )
}

/// Paints a horizontal gradient inside a rounded rectangle.
///
/// A mesh fan around the rounded perimeter, so the corners stay round; a plain
/// quad mesh over the bounding box would square them off.
pub fn gradient_rounded(
    painter: &egui::Painter,
    rect: egui::Rect,
    radius: f32,
    from: Color32,
    to: Color32,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let r = radius
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5)
        .max(0.0);
    let corners = [
        (egui::pos2(rect.left() + r, rect.top() + r), 180.0_f32),
        (egui::pos2(rect.right() - r, rect.top() + r), 270.0),
        (egui::pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (egui::pos2(rect.left() + r, rect.bottom() - r), 90.0),
    ];
    let steps = 6;
    let mut pts: Vec<egui::Pos2> = Vec::new();
    for (center, start) in corners {
        for i in 0..=steps {
            let a = (start + 90.0 * (i as f32 / steps as f32)).to_radians();
            pts.push(egui::pos2(
                center.x + r * a.cos(),
                center.y + r * a.sin(),
            ));
        }
    }
    let width = rect.width().max(1.0);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), mix(from, to, 0.5));
    for p in &pts {
        let t = (p.x - rect.left()) / width;
        mesh.colored_vertex(*p, mix(from, to, t));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + ((i + 1) % n));
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The three-stop primary gradient as a rounded panel.
pub fn gradient_panel(painter: &egui::Painter, rect: egui::Rect, radius: f32, dark: bool) {
    let (a, mid, b) = gradient_stops(dark);
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let r = radius
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5)
        .max(0.0);
    let corners = [
        (egui::pos2(rect.left() + r, rect.top() + r), 180.0_f32),
        (egui::pos2(rect.right() - r, rect.top() + r), 270.0),
        (egui::pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (egui::pos2(rect.left() + r, rect.bottom() - r), 90.0),
    ];
    let steps = 6;
    let mut pts: Vec<egui::Pos2> = Vec::new();
    for (center, start) in corners {
        for i in 0..=steps {
            let ang = (start + 90.0 * (i as f32 / steps as f32)).to_radians();
            pts.push(egui::pos2(center.x + r * ang.cos(), center.y + r * ang.sin()));
        }
    }
    let width = rect.width().max(1.0);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), mid);
    for p in &pts {
        let t = ((p.x - rect.left()) / width).clamp(0.0, 1.0);
        let colour = if t < 0.5 {
            mix(a, mid, t * 2.0)
        } else {
            mix(mid, b, (t - 0.5) * 2.0)
        };
        mesh.colored_vertex(*p, colour);
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + ((i + 1) % n));
    }
    painter.add(egui::Shape::mesh(mesh));
}

// ---------------------------------------------------------------------------
// Installation
// ---------------------------------------------------------------------------

/// Installs the fonts, the visuals and the spacing for `choice`.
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
    visuals.extreme_bg_color = theme.surface_2;
    visuals.faint_bg_color = theme.surface_2;
    visuals.override_text_color = Some(theme.text);
    visuals.window_stroke = Stroke::new(HAIRLINE, theme.line);
    visuals.window_corner_radius = egui::CornerRadius::same(RADIUS_PANEL);
    visuals.menu_corner_radius = egui::CornerRadius::same(RADIUS_MD);
    visuals.hyperlink_color = theme.accent;
    visuals.error_fg_color = theme.danger;
    visuals.selection.bg_fill = theme.accent_wash;
    visuals.selection.stroke = Stroke::new(FOCUS_RING_WIDTH, theme.accent);
    visuals.window_shadow = egui::Shadow::NONE;
    visuals.popup_shadow = egui::Shadow::NONE;

    visuals.widgets.noninteractive.bg_fill = theme.surface;
    visuals.widgets.noninteractive.weak_bg_fill = theme.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(HAIRLINE, theme.line);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(HAIRLINE, theme.text);

    visuals.widgets.inactive.bg_fill = theme.surface;
    visuals.widgets.inactive.weak_bg_fill = theme.surface_2;
    visuals.widgets.inactive.fg_stroke = Stroke::new(HAIRLINE, theme.text);
    visuals.widgets.inactive.bg_stroke = Stroke::new(HAIRLINE, theme.line);

    visuals.widgets.hovered.weak_bg_fill = theme.surface_2;
    visuals.widgets.hovered.bg_fill = theme.surface_2;
    visuals.widgets.hovered.bg_stroke = Stroke::new(HAIRLINE, theme.accent_light);
    visuals.widgets.hovered.fg_stroke = Stroke::new(HAIRLINE, theme.text);

    visuals.widgets.active.weak_bg_fill = theme.accent_wash;
    visuals.widgets.active.bg_fill = theme.accent_wash;
    visuals.widgets.active.bg_stroke = Stroke::new(HAIRLINE, theme.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(HAIRLINE, theme.text);

    visuals.widgets.open.weak_bg_fill = theme.surface_2;
    visuals.widgets.open.bg_stroke = Stroke::new(HAIRLINE, theme.line_strong);

    let corner = egui::CornerRadius::same(RADIUS_CONTROL);
    visuals.widgets.noninteractive.corner_radius = corner;
    visuals.widgets.inactive.corner_radius = corner;
    visuals.widgets.hovered.corner_radius = corner;
    visuals.widgets.active.corner_radius = corner;
    visuals.widgets.open.corner_radius = corner;

    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(SPACE_2, SPACE_2);
        style.spacing.button_padding = Vec2::new(SPACE_3, SPACE_2);
        style.spacing.interact_size = Vec2::new(SPACE_7, SPACE_6 * 0.75);
        style.animation_time = if reduced_motion {
            0.0
        } else {
            MOTION_MS as f32 / 1000.0
        };
    });
}

/// Installs the design's UI face when the OS has it, with the bundled fonts as
/// fallback.
///
/// The design is set in Segoe UI on Windows; on other systems the bundled face
/// stays. The emoji face is registered last so the sidebar and card icons draw
/// as glyphs instead of missing-glyph boxes.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let candidates: [(&str, &str); 3] = [
        ("LibellusUI", "C:/Windows/Fonts/segoeui.ttf"),
        ("LibellusSymbol", "C:/Windows/Fonts/seguisym.ttf"),
        ("LibellusEmoji", "C:/Windows/Fonts/seguiemj.ttf"),
    ];
    let mut loaded: Vec<&str> = Vec::new();
    for (name, path) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.to_string(), egui::FontData::from_owned(bytes).into());
            loaded.push(name);
        }
    }
    if !loaded.is_empty() {
        let proportional = fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default();
        // The UI face first, then the symbol and emoji faces, then whatever the
        // bundled set already had as fallback.
        let mut next: Vec<String> = loaded.iter().map(|name| name.to_string()).collect();
        next.extend(proportional.iter().cloned());
        *proportional = next;
    }

    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_surface_is_white_in_both_themes() {
        assert_eq!(PAGE, Color32::WHITE);
        assert!(DARK.dark);
        assert!(!LIGHT.dark);
        assert_ne!(DARK.bg, LIGHT.bg);
    }

    #[test]
    fn a_system_choice_draws_the_product_default() {
        assert!(!is_dark(ThemeChoice::System));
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
    fn each_accent_changes_the_palette_and_violet_is_the_design_token() {
        let violet_light = palette_for(false, AccentChoice::Violet);
        assert_eq!(violet_light.accent, LIGHT.accent);
        assert_eq!(violet_light.accent_wash, LIGHT.accent_wash);
        let violet_dark = palette_for(true, AccentChoice::Violet);
        assert_eq!(violet_dark.accent, DARK.accent);

        let teal = palette_for(false, AccentChoice::Teal);
        assert_eq!(teal.accent, Color32::from_rgb(0x00, 0xB8, 0x94));
        assert_ne!(teal.accent, violet_light.accent);
        assert_ne!(teal.accent_wash, violet_light.accent_wash);
        assert_ne!(teal.accent_light, violet_light.accent_light);

        let blue_dark = palette_for(true, AccentChoice::Blue);
        assert_eq!(blue_dark.accent, Color32::from_rgb(0x4D, 0xA3, 0xFF));
        assert_eq!(blue_dark.bg, DARK.bg, "an accent changes the accent, not the ground");
    }

    #[test]
    fn the_primary_is_the_design_violet() {
        assert_eq!(LIGHT.accent, Color32::from_rgb(0x6C, 0x5C, 0xE7));
        assert_eq!(LIGHT.secondary, Color32::from_rgb(0x00, 0xB8, 0x94));
        assert_eq!(LIGHT.bg, Color32::from_rgb(0xFA, 0xFA, 0xFF));
        assert_eq!(DARK.bg, Color32::from_rgb(0x1A, 0x1B, 0x2E));
    }
}
