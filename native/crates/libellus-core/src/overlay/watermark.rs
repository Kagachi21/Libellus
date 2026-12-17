//! Text and image stamps.
//!
//! A stamp is baked into the page's content stream, wrapped in `q`/`Q`, with the
//! page's existing streams untouched. `native/docs/PRD-v1.1-native.md` §3.2 chose
//! that over an optional-content layer, and the reason still holds: OCG visibility
//! is honoured inconsistently, so a layer can print a watermark the user believed
//! hidden, which is a worse failure than a permanent one. The consequence is
//! stated to the user before applying and is not repeated here.
//!
//! **Text width is estimated, not measured.** Centring needs the width of the
//! string, which needs Helvetica's advance-width table, which is not built. The
//! estimate below is a per-character class table; it is within a few percent for
//! Latin text and it is named `estimate_` so no caller mistakes it for a
//! measurement. The visible consequence is a centred stamp that can sit a few
//! points off centre, never a stamp in the wrong corner.

use crate::color::Rgb;
use crate::error::{CoreError, ErrorCode};
use crate::geom::PdfPoint;
use crate::pdf::content::ContentBuilder;

use super::{
    image_origin, page_angle, text_origin, PageContext, Placement, RenderedOverlay, ALPHA_RESOURCE,
    FONT_RESOURCE,
};

/// A text stamp: one string, repeated once per page unless it tiles.
///
/// **No opacity field.** The overlay owns it, because one page has one stamp and
/// one transparency: a copy on the stamp and a copy on the spec is the same fact
/// stored twice, and the two drift the first time a caller edits one of them.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStamp {
    pub text: String,
    pub font_size: f64,
    pub colour: Rgb,
    /// Repeat across the page instead of once. Text only: a tiled image is a
    /// pattern, which is a different object with different tiling rules.
    pub tile: bool,
}

impl TextStamp {
    /// 24 pt, mid grey. The 20 % opacity of §3.2 belongs to the overlay, so the
    /// caller passes it there.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            font_size: 24.0,
            colour: Rgb::grey(128),
            tile: false,
        }
    }
}

/// An image stamp, sized in points at placement time.
///
/// The size is the caller's, not the image's: a 3000-pixel scan placed at its
/// natural size would cover the page, and the dialog asks for a width and a
/// height because that is the decision a person actually makes.
///
/// `image` is the decoded bytes the write path embeds as the image XObject.
/// A stamp with `image: None` is refused by the writer rather than drawn as a
/// blank `/Im0 Do`, because a resource name with no object behind it produces a
/// stamp that reports no error and shows nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageStamp {
    pub width_pt: f64,
    pub height_pt: f64,
    /// The XObject name the caller registered in the page's resources.
    pub resource_name: String,
    /// The image the writer embeds, or `None` when only a placement was asked for.
    pub image: Option<crate::pdf::xobject::InputImage>,
}

impl ImageStamp {
    pub fn new(width_pt: f64, height_pt: f64) -> Self {
        Self {
            width_pt,
            height_pt,
            resource_name: "Im0".to_string(),
            image: None,
        }
    }

    /// A stamp that carries the image bytes the writer will embed.
    pub fn with_image(
        width_pt: f64,
        height_pt: f64,
        image: crate::pdf::xobject::InputImage,
    ) -> Self {
        Self {
            width_pt,
            height_pt,
            resource_name: "Im0".to_string(),
            image: Some(image),
        }
    }
}

/// The width `text` will occupy at `font_size`, in points, estimated.
///
/// Character classes rather than a 256-entry table: the table is the correct
/// answer and it is not written, and an invented table would be wrong silently
/// and permanently, while this is wrong by a few percent and says so.
pub fn estimate_text_width(text: &str, font_size: f64) -> f64 {
    text.chars().map(|ch| char_em(ch) * font_size).sum()
}

fn char_em(ch: char) -> f64 {
    match ch {
        ' ' => 0.28,
        'i' | 'l' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ';' | ':' | '\'' | '!' | '|' => 0.28,
        'm' | 'w' | 'M' | 'W' => 0.85,
        'A'..='Z' => 0.66,
        '0'..='9' => 0.556,
        _ => 0.5,
    }
}

pub(crate) fn render_text(
    stamp: &TextStamp,
    placement: &Placement,
    opacity: f64,
    context: &PageContext,
) -> Result<RenderedOverlay, CoreError> {
    if !stamp.font_size.is_finite() || !(6.0..=96.0).contains(&stamp.font_size) {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("The stamp's font size is outside 6 to 96 points.")
            .with_detail(format!("font size {}", stamp.font_size)));
    }

    let transform = context.transform();
    let (r, g, b) = stamp.colour.as_f64();
    let angle = page_angle(placement, context.rotation).to_radians();
    let (sin, cos) = angle.sin_cos();

    let mut builder = ContentBuilder::new();
    builder.save_state();
    let needs_alpha = opacity < 1.0;
    if needs_alpha {
        builder.set_graphics_state(ALPHA_RESOURCE);
    }
    builder.set_fill_colour(r, g, b);

    let width = estimate_text_width(&stamp.text, stamp.font_size);
    let mut substitutions = 0usize;

    for origin in origins(stamp, placement, context, &transform, width) {
        builder.begin_text();
        builder.set_font(FONT_RESOURCE, stamp.font_size);
        builder.set_text_matrix(cos, sin, -sin, cos, origin.x, origin.y);
        substitutions += builder.show_text(&stamp.text);
        builder.end_text();
    }

    builder.restore_state();

    Ok(RenderedOverlay {
        content: builder.into_bytes(),
        needs_alpha,
        needs_font: true,
        substitutions,
    })
}

/// One origin, or a grid of them when the stamp tiles.
///
/// Tiling is done in page space rather than display space, because the grid is a
/// property of the sheet that gets printed, not of the window it is previewed in.
/// The step is derived from the text's own size so a longer stamp does not
/// overlap its neighbour.
fn origins(
    stamp: &TextStamp,
    placement: &Placement,
    context: &PageContext,
    transform: &crate::geom::PageTransform,
    width: f64,
) -> Vec<PdfPoint> {
    if !stamp.tile {
        return vec![text_origin(transform, placement, width, stamp.font_size)];
    }

    let step_x = (width + stamp.font_size * 4.0).max(48.0);
    let step_y = stamp.font_size * 6.0;
    let mut points = Vec::new();
    let mut y = step_y;
    while y < context.height_pt {
        let mut x = step_x / 2.0;
        while x < context.width_pt {
            points.push(PdfPoint::new(x, y));
            x += step_x;
        }
        y += step_y;
    }
    points
}

pub(crate) fn render_image(
    stamp: &ImageStamp,
    placement: &Placement,
    opacity: f64,
    context: &PageContext,
) -> Result<RenderedOverlay, CoreError> {
    if !stamp.width_pt.is_finite()
        || !stamp.height_pt.is_finite()
        || stamp.width_pt <= 0.0
        || stamp.height_pt <= 0.0
    {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("An image stamp needs a positive width and height.")
            .with_detail(format!("{} x {}", stamp.width_pt, stamp.height_pt)));
    }

    let transform = context.transform();
    let origin = image_origin(&transform, placement, stamp.width_pt, stamp.height_pt);

    let mut builder = ContentBuilder::new();
    builder.save_state();
    let needs_alpha = opacity < 1.0;
    if needs_alpha {
        builder.set_graphics_state(ALPHA_RESOURCE);
    }
    builder.translate(origin.x, origin.y);
    if placement.rotation_degrees != 0.0 {
        // Rotate about the image's own centre, so a rotated stamp stays where the
        // anchor put it instead of swinging out on its lower-left corner.
        builder.translate(stamp.width_pt / 2.0, stamp.height_pt / 2.0);
        builder.rotate_degrees(placement.rotation_degrees);
        builder.translate(-stamp.width_pt / 2.0, -stamp.height_pt / 2.0);
    }
    builder.scale(stamp.width_pt, stamp.height_pt);
    builder.draw_xobject(&stamp.resource_name);
    builder.restore_state();

    Ok(RenderedOverlay {
        content: builder.into_bytes(),
        needs_alpha,
        needs_font: false,
        substitutions: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rotation;
    use crate::overlay::{Anchor, PageSelection};

    fn context() -> PageContext {
        PageContext {
            width_pt: 595.0,
            height_pt: 842.0,
            rotation: Rotation::R0,
            number: 1,
            total: 10,
            date: "11 December 2026".to_string(),
        }
    }

    #[test]
    fn the_width_estimate_is_ordered_by_glyph_class() {
        let narrow = estimate_text_width("illl", 10.0);
        let wide = estimate_text_width("WWWW", 10.0);
        assert!(narrow < wide);
        assert!((narrow - 4.0 * 2.8).abs() < 1e-9);
    }

    #[test]
    fn a_stamp_is_one_text_object_at_the_anchor() {
        let stamp = TextStamp::new("DRAFT");
        let rendered = render_text(&stamp, &Placement::new(Anchor::Centre), 0.2, &context())
            .expect("rendered");
        let text = String::from_utf8(rendered.content).expect("utf-8");
        assert_eq!(text.matches("BT\n").count(), 1);
        assert!(text.contains("/F1 24 Tf"));
        assert!(text.contains("(DRAFT) Tj"));
        assert!(rendered.needs_alpha);
        assert!(rendered.needs_font);
    }

    #[test]
    fn a_tiled_stamp_produces_more_than_one_text_object() {
        let mut stamp = TextStamp::new("DRAFT");
        stamp.tile = true;
        stamp.font_size = 24.0;
        let rendered = render_text(&stamp, &Placement::new(Anchor::Centre), 0.2, &context())
            .expect("rendered");
        let text = String::from_utf8(rendered.content).expect("utf-8");
        assert!(text.matches("BT\n").count() > 1);
    }

    #[test]
    fn a_rotated_page_rotates_the_text_by_the_same_amount() {
        let stamp = TextStamp::new("DRAFT");
        let mut page = context();
        page.rotation = Rotation::R90;
        let rendered = render_text(&stamp, &Placement::new(Anchor::BottomCentre), 1.0, &page)
            .expect("rendered");
        let text = String::from_utf8(rendered.content).expect("utf-8");
        // cos 90 = 0, sin 90 = 1: the text runs bottom-to-top in page space, which
        // reads horizontally on a page written at /Rotate 90.
        assert!(text.contains("0 1 -1 0 "), "{text}");
    }

    #[test]
    fn a_font_size_outside_the_range_is_refused() {
        let mut stamp = TextStamp::new("DRAFT");
        stamp.font_size = 200.0;
        assert!(render_text(&stamp, &Placement::new(Anchor::Centre), 1.0, &context()).is_err());
    }

    #[test]
    fn an_image_stamp_scales_the_unit_square_to_its_size() {
        let stamp = ImageStamp::new(120.0, 60.0);
        let rendered =
            render_image(&stamp, &Placement::new(Anchor::TopLeft), 0.5, &context()).expect("rendered");
        let text = String::from_utf8(rendered.content).expect("utf-8");
        assert!(text.contains("120 0 0 60 0 0 cm"));
        assert!(text.contains("/Im0 Do"));
        assert!(!rendered.needs_font);
        assert!(rendered.needs_alpha);
    }

    #[test]
    fn an_image_without_a_size_is_refused() {
        let stamp = ImageStamp::new(0.0, 60.0);
        assert!(render_image(&stamp, &Placement::new(Anchor::TopLeft), 1.0, &context()).is_err());
    }

    #[test]
    fn a_spec_carries_its_own_page_selection() {
        let spec = super::super::OverlaySpec {
            content: super::super::OverlayContent::Text(TextStamp::new("DRAFT")),
            placement: Placement::new(Anchor::Centre),
            pages: PageSelection::All,
            opacity: 0.2,
        };
        assert!(spec.pages.selects(7));
    }
}
