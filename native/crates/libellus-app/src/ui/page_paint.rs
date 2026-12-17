//! The page surface.
//!
//! A page is always white in both themes (`theme::PAGE`): it is a piece of
//! paper, not a panel that follows the window. The border and the gap belong to
//! the workspace; the page itself never takes an accent tint.
//!
//! Three states are painted explicitly. An empty slot says it is rendering, a
//! failed slot keeps its place and shows why, and a resident texture is drawn
//! without a second copy of the rotation maths. A blank that could mean either
//! "loading" or "broken" is the ambiguity this file removes.

use eframe::egui;

use libellus_core::color::Rgb;
use libellus_core::geom::{PageTransform, PdfPoint, PdfRect};

use crate::render::texture_cache::SlotState;
use crate::render::viewer_state::ViewerState;
use crate::theme;

/// One staged mark, drawn over the raster until it is written.
#[derive(Debug, Clone, Copy)]
pub struct MarkPaint {
    pub rect: PdfRect,
    pub colour: Rgb,
    pub opacity: f64,
}

/// The drag being drawn, in display points local to the page rectangle.
pub struct CapturePaint<'a> {
    pub points: &'a [(f32, f32)],
    pub colour: Rgb,
    pub opacity: f64,
}

/// One page's painting input.
pub struct PagePaint<'a> {
    pub uid: libellus_core::plan::Uid,
    pub number: u32,
    pub size: egui::Vec2,
    pub transform: PageTransform,
    pub marks: &'a [MarkPaint],
    pub capture: Option<CapturePaint<'a>>,
    pub viewer: &'a ViewerState,
    pub dark: bool,
}

pub fn show(ui: &mut egui::Ui, page: PagePaint<'_>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(page.size, egui::Sense::drag());
    let palette = theme::palette(page.dark);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::CornerRadius::same(theme::RADIUS_FOCUS), theme::PAGE);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(theme::RADIUS_FOCUS),
        egui::Stroke::new(theme::HAIRLINE, palette.line_strong),
        egui::StrokeKind::Inside,
    );

    if let Some(texture) = page.viewer.texture(page.uid) {
        // [VERIFY] `TextureHandle::id()` and `Painter::image` are the egui 0.31
        // pair for drawing an already-uploaded texture. If the pinned egui no
        // longer exposes `id()`, replace this with
        // `egui::Image::new(texture).fit_to_exact_size(page.size).ui(ui)` and
        // draw the border around the returned widget instead.
        painter.image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else if page.viewer.state(page.uid) == SlotState::Failed {
        let message = page
            .viewer
            .failure(page.uid)
            .map(|(_, message)| message.as_str())
            .unwrap_or("This page could not be drawn.");
        let badge = egui::Rect::from_center_size(
            rect.center(),
            egui::vec2((rect.width() - theme::SPACE_4).max(theme::SPACE_7 * 2.0), theme::SPACE_7),
        );
        painter.rect_filled(
            badge,
            egui::CornerRadius::same(theme::RADIUS_CONTROL),
            palette.danger,
        );
        ui.put(
            badge,
            egui::Label::new(
                egui::RichText::new(message)
                    .size(theme::TYPE_SMALL)
                    .color(theme::PAGE),
            )
            .wrap_mode(egui::TextWrapMode::Truncate),
        );
        return response;
    } else {
        let label = format!("Rendering page {}...", page.number);
        ui.put(
            rect,
            egui::Label::new(
                egui::RichText::new(label)
                    .size(theme::TYPE_SMALL)
                    .color(palette.text_muted),
            )
            .wrap_mode(egui::TextWrapMode::Truncate),
        );
    }

    if !page.marks.is_empty() {
        paint_marks(&painter, rect, page.transform, page.marks);
    }
    if let Some(capture) = page.capture {
        paint_capture(&painter, rect, page.transform, capture);
    }
    response
}

/// Draws staged footprints in the one display transform the product uses.
///
/// Mapping the four corners is deliberate: a rotated page turns a rectangle's
/// lower-left into a different display corner, and reading two corners by hand
/// would be a second transform hidden in a painter.
fn paint_marks(painter: &egui::Painter, area: egui::Rect, transform: PageTransform, marks: &[MarkPaint]) {
    let (display_w, display_h) = transform.display_size();
    if display_w <= 0.0 || display_h <= 0.0 {
        return;
    }
    let scale_x = area.width() / display_w as f32;
    let scale_y = area.height() / display_h as f32;

    for mark in marks {
        let corners = [
            (mark.rect.llx, mark.rect.lly),
            (mark.rect.llx, mark.rect.ury),
            (mark.rect.urx, mark.rect.lly),
            (mark.rect.urx, mark.rect.ury),
        ];
        let mut min_u = f64::INFINITY;
        let mut min_v = f64::INFINITY;
        let mut max_u = f64::NEG_INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for (x, y) in corners {
            let (u, v) = transform.to_display(PdfPoint::new(x, y));
            min_u = min_u.min(u);
            min_v = min_v.min(v);
            max_u = max_u.max(u);
            max_v = max_v.max(v);
        }
        let painted = egui::Rect::from_min_max(
            egui::pos2(
                area.min.x + min_u as f32 * scale_x,
                area.min.y + min_v as f32 * scale_y,
            ),
            egui::pos2(
                area.min.x + max_u as f32 * scale_x,
                area.min.y + max_v as f32 * scale_y,
            ),
        );

        let alpha = (mark.opacity.clamp(0.0, 1.0) * 255.0) as u8;
        let premultiply = |component: u8| {
            ((component as u16 * alpha as u16 / 255) as u8)
        };
        let fill = egui::Color32::from_rgba_premultiplied(
            premultiply(mark.colour.r),
            premultiply(mark.colour.g),
            premultiply(mark.colour.b),
            alpha,
        );
        let stroke = egui::Color32::from_rgb(mark.colour.r, mark.colour.g, mark.colour.b);
        painter.rect_filled(
            painted,
            egui::CornerRadius::same(theme::RADIUS_FOCUS),
            fill,
        );
        painter.rect_stroke(
            painted,
            egui::CornerRadius::same(theme::RADIUS_FOCUS),
            egui::Stroke::new(theme::HAIRLINE, stroke),
            egui::StrokeKind::Inside,
        );
    }
}

/// Draws the active drag without converting it here.
///
/// The points are already in `PageTransform`'s display frame. This function only
/// scales that frame onto the painted rectangle, so a page rotation cannot make
/// the preview disagree with the mark that will be written.
fn paint_capture(
    painter: &egui::Painter,
    area: egui::Rect,
    transform: PageTransform,
    capture: CapturePaint<'_>,
) {
    let (display_w, display_h) = transform.display_size();
    if display_w <= 0.0 || display_h <= 0.0 || capture.points.len() < 2 {
        return;
    }
    let scale_x = area.width() / display_w as f32;
    let scale_y = area.height() / display_h as f32;
    let alpha = (capture.opacity.clamp(0.0, 1.0) * 255.0) as u8;
    let premultiply = |component: u8| ((component as u16 * alpha as u16 / 255) as u8);
    let stroke = egui::Color32::from_rgba_premultiplied(
        premultiply(capture.colour.r),
        premultiply(capture.colour.g),
        premultiply(capture.colour.b),
        alpha,
    );
    let to_screen = |point: (f32, f32)| {
        egui::pos2(
            area.min.x + point.0 * scale_x,
            area.min.y + point.1 * scale_y,
        )
    };
    for pair in capture.points.windows(2) {
        painter.line_segment(
            [to_screen(pair[0]), to_screen(pair[1])],
            egui::Stroke::new(2.0, stroke),
        );
    }
}
