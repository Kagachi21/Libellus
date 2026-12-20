//! The studio shell: sidebar, topbar, and the view router.
//!
//! This is the UI/UX from the Libellus design (`Libellus.html`): a 280 px
//! sidebar with grouped destinations, a 64 px topbar with a breadcrumb and a
//! command search, and a content area that shows one view at a time. Every
//! view is a thin surface over real state: the cards resolve to registry
//! commands, the export cards open the export dialog on a format, the overlay
//! and document-tool cards open their dialogs at a section. Nothing here draws
//! a result it does not have.

use eframe::egui::{self, Align2, Color32, FontId, Margin, Rect, RichText, Sense, Stroke, Vec2};

use crate::format;
use crate::input::commands::{self, CommandId};
use crate::render::viewer_state::ViewerState;
use crate::state::notifications::NoticeKind;
use crate::state::ui::{DocumentToolsSection, Mode, OverlayKind, SettingsPanel, ToolKind, View};
use crate::state::AppState;
use crate::theme;
use crate::ui::shell;

use libellus_core::export::job::ExportFormat;

const SIDEBAR_W: f32 = 280.0;
const SIDEBAR_COLLAPSED_W: f32 = 72.0;
const TOPBAR_H: f32 = 64.0;

/// What a card asks for. Collected while drawing and applied after, so a view
/// can iterate state while it paints.
enum Act {
    Run(CommandId),
    View(View),
    Export(ExportFormat),
    Tools(ToolKind),
    Overlay(OverlayKind),
    DocTools(DocumentToolsSection),
    Protect,
    NewDoc,
    /// Office → PDF, optionally for one preselected format.
    Office(Option<libellus_core::OfficeFormat>),
    Open(std::path::PathBuf),
    ToggleTheme,
    AskAi,
    LoadPack,
    SaveTheme,
}

pub fn show(ctx: &egui::Context, state: &mut AppState, viewer: &mut ViewerState) {
    // A drop is a gesture on any view: it opens the file and lands in the editor.
    let dropped = ctx.input(|input| {
        input
            .raw
            .dropped_files
            .first()
            .and_then(|file| file.path.clone())
    });
    if let Some(path) = dropped {
        state.open_path(&path);
        state.show_view(View::Editor);
    }

    let dark = theme::is_dark(state.prefs.theme);
    let p = theme::palette(dark);

    sidebar(ctx, state, dark);
    topbar(ctx, state, dark);

    if state.ui.studio.view == View::Editor {
        if state.tabs.is_empty() {
            editor_empty(ctx, state, dark);
        } else {
            shell::show(ctx, state, viewer);
        }
    } else {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.bg))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::NONE
                            .inner_margin(Margin::same(24))
                            .show(ui, |ui| view_body(ui, state, dark));
                    });
            });
    }

    toast(ctx, state, dark);
}

// ---------------------------------------------------------------------------
// Sidebar
// ---------------------------------------------------------------------------

struct NavEntry {
    view: View,
    icon: &'static str,
}

fn nav_sections() -> [(&'static str, Vec<NavEntry>); 3] {
    [
        (
            "UTAMA",
            vec![
                NavEntry { view: View::Home, icon: "🏠" },
                NavEntry { view: View::Files, icon: "📁" },
                NavEntry { view: View::Tools, icon: "🧰" },
            ],
        ),
        (
            "UNGGULAN",
            vec![
                NavEntry { view: View::Editor, icon: "✏️" },
                NavEntry { view: View::Convert, icon: "🔄" },
                NavEntry { view: View::Ocr, icon: "🔍" },
                NavEntry { view: View::Sign, icon: "✍️" },
                NavEntry { view: View::Forms, icon: "📋" },
                NavEntry { view: View::Protect, icon: "🔐" },
                NavEntry { view: View::Ai, icon: "🤖" },
            ],
        ),
        (
            "LAINNYA",
            vec![
                NavEntry { view: View::Cloud, icon: "☁️" },
                NavEntry { view: View::Settings, icon: "⚙️" },
            ],
        ),
    ]
}

fn sidebar(ctx: &egui::Context, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let collapsed = state.ui.studio.sidebar_collapsed;
    let width = if collapsed { SIDEBAR_COLLAPSED_W } else { SIDEBAR_W };
    let mut switch_to: Option<View> = None;
    let recents = state.prefs.recents.len();

    egui::SidePanel::left("studio-sidebar")
        .resizable(false)
        .exact_width(width)
        .frame(egui::Frame::NONE.fill(p.surface))
        .show(ctx, |ui| {
            // Right border.
            let full = ui.max_rect();
            ui.painter().line_segment(
                [
                    egui::pos2(full.right(), full.top()),
                    egui::pos2(full.right(), full.bottom()),
                ],
                Stroke::new(1.0, p.line),
            );

            // Header: logo + wordmark.
            egui::Frame::NONE
                .inner_margin(Margin {
                    left: if collapsed { 16 } else { 20 },
                    right: 16,
                    top: 0,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.set_height(TOPBAR_H);
                    ui.horizontal_centered(|ui| {
                        let (logo_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                        theme::gradient_panel(ui.painter(), logo_rect, 12.0, dark);
                        ui.painter().text(
                            logo_rect.center(),
                            Align2::CENTER_CENTER,
                            "📖",
                            FontId::proportional(20.0),
                            Color32::WHITE,
                        );
                        if !collapsed {
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("Libellus")
                                        .size(18.0)
                                        .strong()
                                        .color(p.accent),
                                );
                                ui.label(
                                    RichText::new("PDF STUDIO")
                                        .size(10.0)
                                        .color(p.text_faint),
                                );
                            });
                        }
                    });
                });
            ui.painter().line_segment(
                [
                    egui::pos2(full.left(), full.top() + TOPBAR_H),
                    egui::pos2(full.right(), full.top() + TOPBAR_H),
                ],
                Stroke::new(1.0, p.line),
            );

            // Footer: local storage card.
            if !collapsed {
                egui::TopBottomPanel::bottom("studio-sidebar-foot")
                    .frame(
                        egui::Frame::NONE
                            .fill(p.surface)
                            .inner_margin(Margin::same(16)),
                    )
                    .show_inside(ui, |ui| {
                        egui::Frame::NONE
                            .fill(p.surface_2)
                            .corner_radius(12.0)
                            .inner_margin(Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Penyimpanan lokal")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format!("{recents} berkas"))
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                        },
                                    );
                                });
                                ui.add_space(6.0);
                                let (bar, _) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 6.0),
                                    Sense::hover(),
                                );
                                ui.painter().rect_filled(bar, 3.0, p.line);
                                let fill = (recents as f32 / 10.0).clamp(0.06, 1.0);
                                let mut filled = bar;
                                filled.set_width(bar.width() * fill);
                                theme::gradient_rounded(
                                    ui.painter(),
                                    filled,
                                    3.0,
                                    p.accent,
                                    p.accent_light,
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("Semua diproses di perangkat ini.")
                                        .size(11.0)
                                        .color(p.text_faint),
                                );
                            });
                    });
            }

            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(p.surface))
                .show_inside(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::NONE
                                .inner_margin(Margin::symmetric(
                                    if collapsed { 12 } else { 12 },
                                    16,
                                ))
                                .show(ui, |ui| {
                                    for (title, entries) in nav_sections() {
                                        if !collapsed {
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(title)
                                                    .size(11.0)
                                                    .strong()
                                                    .color(p.text_faint),
                                            );
                                            ui.add_space(4.0);
                                        }
                                        for entry in entries {
                                            let active = state.ui.studio.view == entry.view;
                                            if nav_item(
                                                ui, p, dark, collapsed, active, entry.icon,
                                                entry.view.label(),
                                            ) {
                                                switch_to = Some(entry.view);
                                            }
                                            ui.add_space(2.0);
                                        }
                                        ui.add_space(12.0);
                                    }
                                });
                        });
                });
        });

    if let Some(view) = switch_to {
        state.show_view(view);
    }
}

#[allow(clippy::too_many_arguments)]
fn nav_item(
    ui: &mut egui::Ui,
    p: &theme::Palette,
    dark: bool,
    collapsed: bool,
    active: bool,
    icon: &str,
    label: &str,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 38.0), Sense::click());
    let painter = ui.painter();
    if active {
        theme::gradient_panel(painter, rect, 12.0, dark);
    } else if resp.hovered() {
        painter.rect_filled(rect, 12.0, p.surface_2);
    }
    let fg = if active {
        Color32::WHITE
    } else if resp.hovered() {
        p.text
    } else {
        p.text_muted
    };
    let icon_x = if collapsed { rect.center().x } else { rect.left() + 24.0 };
    painter.text(
        egui::pos2(icon_x, rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(17.0),
        fg,
    );
    if !collapsed {
        painter.text(
            egui::pos2(rect.left() + 46.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(14.0),
            fg,
        );
    }
    resp.clicked()
}

// ---------------------------------------------------------------------------
// Topbar
// ---------------------------------------------------------------------------

fn topbar(ctx: &egui::Context, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;

    egui::TopBottomPanel::top("studio-topbar")
        .exact_height(TOPBAR_H)
        .frame(
            egui::Frame::NONE
                .fill(p.surface)
                .inner_margin(Margin {
                    left: 24,
                    right: 24,
                    top: 0,
                    bottom: 0,
                }),
        )
        .show(ctx, |ui| {
            let full = ui.max_rect();
            ui.painter().line_segment(
                [
                    egui::pos2(full.left(), full.bottom()),
                    egui::pos2(full.right(), full.bottom()),
                ],
                Stroke::new(1.0, p.line),
            );
            ui.horizontal_centered(|ui| {
                // Sidebar toggle.
                if icon_button(ui, p, "☰", "Tampilkan atau sembunyikan sidebar").clicked() {
                    state.ui.studio.sidebar_collapsed = !state.ui.studio.sidebar_collapsed;
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Libellus").size(14.0).color(p.text_muted));
                ui.label(RichText::new("›").size(14.0).color(p.text_faint));
                ui.label(
                    RichText::new(state.ui.studio.view.label())
                        .size(14.0)
                        .strong()
                        .color(p.text),
                );
                ui.add_space(16.0);

                // Search box: opens the command palette.
                let reserved = 250.0;
                let search_w = (ui.available_width() - reserved).clamp(160.0, 480.0);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(search_w, 40.0), Sense::click());
                let painter = ui.painter();
                painter.rect_filled(rect, 12.0, p.bg);
                painter.rect_stroke(
                    rect,
                    12.0,
                    Stroke::new(1.5, if resp.hovered() { p.accent } else { p.line }),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    egui::pos2(rect.left() + 16.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    "🔍",
                    FontId::proportional(14.0),
                    p.text_faint,
                );
                painter.text(
                    egui::pos2(rect.left() + 40.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    "Cari file, alat, atau bantuan... (Ctrl+K)",
                    FontId::proportional(14.0),
                    p.text_faint,
                );
                if resp.clicked() {
                    act = Some(Act::Run(CommandId::Palette));
                }

                // Right cluster.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Avatar.
                    let (avatar, avatar_resp) =
                        ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                    ui.painter().circle_filled(avatar.center(), 20.0, p.accent);
                    ui.painter().text(
                        avatar.center(),
                        Align2::CENTER_CENTER,
                        format::initial(&state.prefs.profile_name),
                        FontId::proportional(15.0),
                        Color32::WHITE,
                    );
                    if avatar_resp.clicked() {
                        act = Some(Act::View(View::Settings));
                        state.ui.studio.settings_panel = SettingsPanel::About;
                    }
                    ui.add_space(4.0);

                    // Notifications: opens the centre. A badge counts unread
                    // entries so the bell says something before it is opened.
                    let bell = icon_button(ui, p, "🔔", "Notifikasi");
                    let unread = state.ui.notifications.unread();
                    if unread > 0 {
                        let badge = bell.rect.right_top() + Vec2::new(-4.0, 4.0);
                        ui.painter()
                            .circle_filled(badge, 8.0, Color32::from_rgb(0xE5, 0x48, 0x4D));
                        ui.painter().text(
                            badge,
                            Align2::CENTER_CENTER,
                            if unread > 9 {
                                "9+".to_string()
                            } else {
                                unread.to_string()
                            },
                            FontId::proportional(10.0),
                            Color32::WHITE,
                        );
                    }
                    if bell.clicked() {
                        act = Some(Act::Run(CommandId::Notifications));
                    }

                    // Theme toggle.
                    let glyph = if dark { "☀️" } else { "🌙" };
                    if icon_button(ui, p, glyph, "Ganti tema").clicked() {
                        act = Some(Act::ToggleTheme);
                    }

                    // New file menu.
                    ui.menu_button("📄+", |ui| {
                        ui.set_min_width(220.0);
                        if ui.button("📄  Dokumen kosong baru").clicked() {
                            act = Some(Act::NewDoc);
                            ui.close_menu();
                        }
                        if ui.button("🖼️  Gambar → PDF").clicked() {
                            act = Some(Act::Run(CommandId::ImportImage));
                            ui.close_menu();
                        }
                        if ui.button("📷  Scan halaman").clicked() {
                            act = Some(Act::Run(CommandId::Scan));
                            ui.close_menu();
                        }
                        if ui.button("📝  Office → PDF").clicked() {
                            act = Some(Act::Office(None));
                            ui.close_menu();
                        }
                        if ui.button("🖥️  Tangkap layar").clicked() {
                            act = Some(Act::Run(CommandId::Capture));
                            ui.close_menu();
                        }
                        if ui.button("📑  Gabung file").clicked() {
                            act = Some(Act::Run(CommandId::Merge));
                            ui.close_menu();
                        }
                    });
                    ui.add_space(4.0);

                    // Open file.
                    if icon_button(ui, p, "📂", "Buka file").clicked() {
                        act = Some(Act::Run(CommandId::Open));
                    }
                });
            });
        });

    if let Some(a) = act {
        apply(state, a);
    }
}

fn icon_button(ui: &mut egui::Ui, p: &theme::Palette, glyph: &str, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 8.0, p.surface_2);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(18.0),
        if resp.hovered() { p.accent } else { p.text_muted },
    );
    resp.on_hover_text(tip)
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

fn view_body(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    match state.ui.studio.view {
        View::Home => home_view(ui, state, dark),
        View::Files => files_view(ui, state, dark),
        View::Tools => tools_view(ui, state, dark),
        View::Convert => convert_view(ui, state, dark),
        View::Ocr => ocr_view(ui, state, dark),
        View::Sign => sign_view(ui, state, dark),
        View::Forms => forms_view(ui, state, dark),
        View::Protect => protect_view(ui, state, dark),
        View::Ai => ai_view(ui, state, dark),
        View::Cloud => cloud_view(ui, state, dark),
        View::Settings => settings_view(ui, state, dark),
        View::Editor => {}
    }
}

/// Refuses an action that needs an open document, in both places the user
/// looks: the transient toast and the notification centre.
fn need_document(state: &mut AppState) {
    let message = "Buka dokumen terlebih dahulu.";
    state.notify(NoticeKind::Info, message);
    state.ui.studio.toast = Some(message.to_string());
}

fn apply(state: &mut AppState, act: Act) {
    match act {
        Act::Run(id) => {
            state.run(id, None);
        }
        Act::View(view) => state.show_view(view),
        Act::Export(format) => {
            if state.tabs.is_empty() {
                need_document(state);
                state.show_view(View::Editor);
            } else {
                state.open_export(format, None);
            }
        }
        Act::Tools(kind) => {
            if state.tabs.is_empty() {
                need_document(state);
            } else {
                state.open_tools(kind, None);
            }
        }
        Act::Overlay(kind) => {
            if state.tabs.is_empty() {
                need_document(state);
            } else {
                state.open_overlay_kind(kind);
            }
        }
        Act::NewDoc => state.open_new_doc(None),
        Act::Office(format) => state.open_office(None, format),
        Act::Protect => {
            if state.tabs.is_empty() {
                need_document(state);
            } else {
                state.open_protect(None);
            }
        }
        Act::DocTools(section) => {
            if state.tabs.is_empty() {
                need_document(state);
            } else {
                state.open_document_tools_section(section);
            }
        }
        Act::Open(path) => {
            state.open_path(&path);
            state.show_view(View::Editor);
        }
        Act::ToggleTheme => state.toggle_theme(),
        Act::SaveTheme => {}
        Act::LoadPack => match state.refresh_assistant_pack() {
            Ok(()) => state.ui.assistant.notice = None,
            Err(reason) => state.ui.assistant.notice = Some(reason),
        },
        Act::AskAi => {
            state.ui.assistant.operation = crate::state::ui::AssistantOperation::Ask;
            state.ui.assistant.question = state.ui.studio.ai_question.clone();
            match state.run_assistant() {
                Ok(report) => {
                    state.ui.studio.ai_answer = Some(report);
                    state.ui.assistant.notice = None;
                }
                Err(reason) => {
                    state.ui.studio.ai_answer = Some(reason.clone());
                    state.ui.assistant.notice = Some(reason);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Shared widgets
// ---------------------------------------------------------------------------

fn view_header(ui: &mut egui::Ui, p: &theme::Palette, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(theme::TYPE_TITLE).strong().color(p.text));
    ui.add_space(2.0);
    ui.label(RichText::new(subtitle).size(14.0).color(p.text_muted));
    ui.add_space(16.0);
}

fn section_title(ui: &mut egui::Ui, p: &theme::Palette, title: &str, link: Option<&str>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(18.0).strong().color(p.text));
        if let Some(link) = link {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(egui::Label::new(RichText::new(link).size(13.0).color(p.accent)).sense(Sense::click()))
                    .clicked()
                {
                    clicked = true;
                }
            });
        }
    });
    ui.add_space(8.0);
    clicked
}

fn quick_card(
    ui: &mut egui::Ui,
    p: &theme::Palette,
    width: f32,
    icon: &str,
    tint: Color32,
    title: &str,
    desc: &str,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 132.0), Sense::click());
    let painter = ui.painter();
    let fill = if resp.hovered() { p.surface_2 } else { p.surface };
    painter.rect_filled(rect, 16.0, fill);
    painter.rect_stroke(
        rect,
        16.0,
        Stroke::new(
            1.5,
            if resp.hovered() { p.accent_light } else { p.line },
        ),
        egui::StrokeKind::Inside,
    );
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + 46.0),
        Vec2::splat(56.0),
    );
    painter.rect_filled(icon_rect, 12.0, tint);
    painter.text(
        icon_rect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(26.0),
        p.text,
    );
    painter.text(
        egui::pos2(rect.center().x, rect.top() + 92.0),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(14.0),
        p.text,
    );
    painter.text(
        egui::pos2(rect.center().x, rect.top() + 112.0),
        Align2::CENTER_CENTER,
        desc,
        FontId::proportional(12.0),
        p.text_faint,
    );
    resp.clicked()
}

/// A responsive grid of `quick_card`s.
fn quick_grid(
    ui: &mut egui::Ui,
    p: &theme::Palette,
    min_w: f32,
    cards: &[(&str, Color32, &str, &str)],
) -> Option<usize> {
    let gap = 16.0;
    let avail = ui.available_width();
    let cols = (((avail + gap) / (min_w + gap)).floor() as usize).clamp(1, 6);
    let width = ((avail - gap * (cols.saturating_sub(1) as f32)) / cols as f32).max(80.0);
    let mut clicked = None;
    for (row_index, row) in cards.chunks(cols).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (col_index, (icon, tint, title, desc)) in row.iter().enumerate() {
                if quick_card(ui, p, width, icon, *tint, title, desc) {
                    clicked = Some(row_index * cols + col_index);
                }
            }
        });
        ui.add_space(gap);
    }
    clicked
}

fn file_row(
    ui: &mut egui::Ui,
    p: &theme::Palette,
    icon: &str,
    tint: Color32,
    name: &str,
    meta: &str,
    tip: &str,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 68.0), Sense::click());
    let painter = ui.painter();
    let fill = if resp.hovered() { p.surface_2 } else { p.surface };
    painter.rect_filled(rect, 12.0, fill);
    painter.rect_stroke(
        rect,
        12.0,
        Stroke::new(1.5, if resp.hovered() { p.accent_light } else { p.line }),
        egui::StrokeKind::Inside,
    );
    let icon_rect = Rect::from_min_size(rect.left_top() + Vec2::new(14.0, 12.0), Vec2::splat(44.0));
    painter.rect_filled(icon_rect, 8.0, tint);
    painter.text(
        icon_rect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(20.0),
        p.text,
    );
    painter.text(
        egui::pos2(rect.left() + 72.0, rect.center().y - 9.0),
        Align2::LEFT_CENTER,
        name,
        FontId::proportional(14.0),
        p.text,
    );
    painter.text(
        egui::pos2(rect.left() + 72.0, rect.center().y + 11.0),
        Align2::LEFT_CENTER,
        meta,
        FontId::proportional(12.0),
        p.text_faint,
    );
    resp.on_hover_text(tip).clicked()
}

fn chip(ui: &mut egui::Ui, p: &theme::Palette, active: bool, label: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(16.0 + label.len() as f32 * 7.5, 32.0),
        Sense::click(),
    );
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 8.0, p.accent_wash);
        painter.rect_stroke(rect, 8.0, Stroke::new(1.5, p.accent), egui::StrokeKind::Inside);
    } else {
        painter.rect_filled(rect, 8.0, p.surface);
        painter.rect_stroke(rect, 8.0, Stroke::new(1.5, p.line), egui::StrokeKind::Inside);
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.0),
        if active { p.accent } else { p.text },
    );
    resp.clicked()
}

fn pill(ui: &mut egui::Ui, text: &str, primary: bool, accent: Color32) -> egui::Response {
    let text = RichText::new(text).size(14.0).strong();
    if primary {
        ui.add(
            egui::Button::new(text.color(accent))
                .fill(Color32::WHITE)
                .corner_radius(12.0)
                .min_size(Vec2::new(0.0, 40.0)),
        )
    } else {
        ui.add(
            egui::Button::new(text.color(Color32::WHITE))
                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 50))
                .stroke(Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 110)))
                .corner_radius(12.0)
                .min_size(Vec2::new(0.0, 40.0)),
        )
    }
}

fn accent_button(ui: &mut egui::Ui, p: &theme::Palette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(14.0).strong().color(Color32::WHITE))
            .fill(p.accent)
            .corner_radius(12.0)
            .min_size(Vec2::new(0.0, 40.0)),
    )
}

fn info_card(ui: &mut egui::Ui, p: &theme::Palette, icon: &str, title: &str, body: &str) {
    egui::Frame::NONE
        .fill(p.surface)
        .corner_radius(16.0)
        .stroke(Stroke::new(1.5, p.line))
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon).size(22.0));
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(15.0).strong().color(p.text));
                    ui.add_space(2.0);
                    ui.label(RichText::new(body).size(13.0).color(p.text_muted));
                });
            });
        });
}

// ---------------------------------------------------------------------------
// Home
// ---------------------------------------------------------------------------

fn home_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    let now = format::now_ms();

    // Hero.
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 196.0), Sense::hover());
    theme::gradient_panel(ui.painter(), rect, 24.0, dark);
    {
        let painter = ui.painter().with_clip_rect(rect);
        painter.text(
            egui::pos2(rect.right() - 28.0, rect.bottom() + 10.0),
            Align2::RIGHT_BOTTOM,
            "📖",
            FontId::proportional(150.0),
            Color32::from_rgba_unmultiplied(255, 255, 255, 28),
        );
    }
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(40.0, 34.0))),
        |ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Selamat datang di Libellus 📖")
                        .size(28.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "\"Little Book\" untuk pekerjaan besar. Edit, konversi, tandatangani, dan kelola PDF Anda dengan keindahan dan kekuatan.",
                    )
                    .size(14.0)
                    .color(Color32::from_white_alpha(235)),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if pill(ui, "📂  Buka PDF", true, p.accent).clicked() {
                        act = Some(Act::Run(CommandId::Open));
                    }
                    if pill(ui, "🧰  Jelajahi Alat", false, p.accent).clicked() {
                        act = Some(Act::View(View::Tools));
                    }
                    if pill(ui, "🤖  Tanya AI", false, p.accent).clicked() {
                        act = Some(Act::View(View::Ai));
                    }
                });
            });
        },
    );
    ui.add_space(24.0);

    // Quick actions.
    if section_title(ui, &p, "Aksi Cepat", Some("Lihat semua →")) {
        act = Some(Act::View(View::Tools));
    }
    let cards: [(&str, Color32, &str, &str); 8] = [
        ("📑", Color32::from_rgb(0xE8, 0xF5, 0xE9), "Gabung PDF", "Beberapa file → satu PDF"),
        ("✂️", Color32::from_rgb(0xE3, 0xF2, 0xFD), "Pisah PDF", "Ekstrak halaman"),
        ("🗜️", Color32::from_rgb(0xFF, 0xF3, 0xE0), "Kompres", "Kecilkan ukuran file"),
        ("🔄", Color32::from_rgb(0xF3, 0xE5, 0xF5), "Konversi", "PDF ↔ Word/Excel/PPT"),
        ("🔍", Color32::from_rgb(0xE0, 0xF7, 0xFA), "OCR", "Scan jadi teks"),
        ("✍️", Color32::from_rgb(0xFF, 0xF8, 0xE1), "Tanda Tangan", "Sign & kirim dokumen"),
        ("🔐", Color32::from_rgb(0xFF, 0xEB, 0xEE), "Proteksi", "Password & redaksi"),
        ("📋", Color32::from_rgb(0xE8, 0xEA, 0xF6), "Formulir", "Buat form interaktif"),
    ];
    let quick_actions = [
        Act::Run(CommandId::Merge),
        Act::Run(CommandId::Split),
        Act::Run(CommandId::Compress),
        Act::View(View::Convert),
        Act::View(View::Ocr),
        Act::View(View::Sign),
        Act::View(View::Protect),
        Act::View(View::Forms),
    ];
    if let Some(index) = quick_grid(ui, &p, 160.0, &cards) {
        act = Some(match quick_actions.into_iter().nth(index) {
            Some(a) => a,
            None => Act::View(View::Tools),
        });
    }
    ui.add_space(12.0);

    // Recents.
    if section_title(ui, &p, "Terakhir Dibuka", Some("Lihat semua →")) {
        act = Some(Act::View(View::Files));
    }
    if state.prefs.recents.is_empty() {
        info_card(
            ui,
            &p,
            "📂",
            "Belum ada file",
            "Buka PDF pertama Anda — seret file ke jendela ini atau pilih Buka PDF.",
        );
    } else {
        let recents: Vec<(std::path::PathBuf, String, u32, i64)> = state
            .prefs
            .recents
            .iter()
            .take(5)
            .map(|entry| {
                (
                    entry.path.clone(),
                    entry.file_name(),
                    entry.page_count,
                    entry.last_opened_ms,
                )
            })
            .collect();
        let icons = [("📕", Color32::from_rgb(0xFF, 0xEB, 0xEE)), ("📘", Color32::from_rgb(0xE3, 0xF2, 0xFD)), ("📗", Color32::from_rgb(0xE8, 0xF5, 0xE9)), ("📙", Color32::from_rgb(0xFF, 0xF3, 0xE0)), ("📔", Color32::from_rgb(0xF3, 0xE5, 0xF5))];
        for (index, (path, name, pages, opened)) in recents.iter().enumerate() {
            let (icon, tint) = icons[index % icons.len()];
            let meta = format!(
                "{} halaman • {}",
                pages,
                format::relative_time(now, *opened)
            );
            if file_row(ui, &p, icon, tint, name, &meta, &path.to_string_lossy()) {
                act = Some(Act::Open(path.clone()));
            }
            ui.add_space(8.0);
        }
    }
    ui.add_space(24.0);

    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

fn files_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    let now = format::now_ms();
    view_header(ui, &p, "📁 File Saya", "Semua dokumen terakhir Anda dalam satu tempat");

    ui.horizontal(|ui| {
        let _ = chip(ui, &p, true, "Semua");
        ui.label(
            RichText::new(format!("{} file", state.prefs.recents.len()))
                .size(13.0)
                .color(p.text_faint),
        );
    });
    ui.add_space(16.0);

    if state.prefs.recents.is_empty() {
        info_card(
            ui,
            &p,
            "📂",
            "Belum ada file",
            "File yang Anda buka akan tercatat di sini. Pilih Buka PDF untuk memulai.",
        );
        ui.add_space(16.0);
        if accent_button(ui, &p, "📂  Buka PDF").clicked() {
            act = Some(Act::Run(CommandId::Open));
        }
    } else {
        let recents: Vec<(std::path::PathBuf, String, u32, i64)> = state
            .prefs
            .recents
            .iter()
            .map(|entry| {
                (
                    entry.path.clone(),
                    entry.file_name(),
                    entry.page_count,
                    entry.last_opened_ms,
                )
            })
            .collect();
        let icons = [("📕", Color32::from_rgb(0xFF, 0xEB, 0xEE)), ("📘", Color32::from_rgb(0xE3, 0xF2, 0xFD)), ("📗", Color32::from_rgb(0xE8, 0xF5, 0xE9)), ("📙", Color32::from_rgb(0xFF, 0xF3, 0xE0)), ("📔", Color32::from_rgb(0xF3, 0xE5, 0xF5))];
        for (index, (path, name, pages, opened)) in recents.iter().enumerate() {
            let (icon, tint) = icons[index % icons.len()];
            let meta = format!(
                "{} halaman • {} • {}",
                pages,
                format::relative_time(now, *opened),
                path.to_string_lossy()
            );
            if file_row(ui, &p, icon, tint, name, &meta, &path.to_string_lossy()) {
                act = Some(Act::Open(path.clone()));
            }
            ui.add_space(8.0);
        }
    }

    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

struct ToolCard {
    icon: &'static str,
    title: &'static str,
    desc: &'static str,
    act: fn() -> Act,
}

struct ToolCategory {
    icon: &'static str,
    tint: Color32,
    title: &'static str,
    subtitle: &'static str,
    tools: Vec<ToolCard>,
}

fn tool_categories() -> Vec<ToolCategory> {
    vec![
        ToolCategory {
            icon: "📄",
            tint: Color32::from_rgb(0xE8, 0xF5, 0xE9),
            title: "Pembuatan & Konversi",
            subtitle: "Buat & ubah format",
            tools: vec![
                ToolCard { icon: "📄", title: "Buat PDF Baru", desc: "Dokumen kosong atau dari gambar, scan, tangkapan layar", act: || Act::NewDoc },
                ToolCard { icon: "📝", title: "PDF → Word", desc: "DOCX yang bisa diedit", act: || Act::Export(ExportFormat::Docx) },
                ToolCard { icon: "📊", title: "PDF → Excel", desc: "Tabel terstruktur", act: || Act::Export(ExportFormat::Xlsx) },
                ToolCard { icon: "📽️", title: "PDF → PowerPoint", desc: "Slide yang rapi", act: || Act::Export(ExportFormat::Pptx) },
                ToolCard { icon: "🖼️", title: "PDF → Gambar", desc: "PNG/JPG per halaman", act: || Act::Export(ExportFormat::Png) },
                ToolCard { icon: "🔤", title: "PDF → Teks", desc: "TXT, Markdown, HTML", act: || Act::Run(CommandId::ExportText) },
                ToolCard { icon: "📝→📄", title: "Word ke PDF", desc: "DOCX lewat konverter pilihan Anda", act: || Act::Office(Some(libellus_core::OfficeFormat::Docx)) },
                ToolCard { icon: "📊→📄", title: "Excel ke PDF", desc: "XLSX lewat konverter pilihan Anda", act: || Act::Office(Some(libellus_core::OfficeFormat::Xlsx)) },
                ToolCard { icon: "📽️→📄", title: "PPT ke PDF", desc: "PPTX lewat konverter pilihan Anda", act: || Act::Office(Some(libellus_core::OfficeFormat::Pptx)) },
            ],
        },
        ToolCategory {
            icon: "✏️",
            tint: Color32::from_rgb(0xE3, 0xF2, 0xFD),
            title: "Edit Konten",
            subtitle: "Teks, gambar, layout",
            tools: vec![
                ToolCard { icon: "📝", title: "Edit Teks", desc: "Ganti teks, font, ukuran, warna, alignment", act: || Act::Run(CommandId::EditText) },
                ToolCard { icon: "🖼️", title: "Edit Gambar", desc: "Ganti, crop, putar, ubah ukuran, opacity", act: || Act::Run(CommandId::EditImage) },
                ToolCard { icon: "🔢", title: "Header & Footer", desc: "Nomor halaman otomatis", act: || Act::Overlay(OverlayKind::HeaderFooter) },
                ToolCard { icon: "💧", title: "Watermark", desc: "Teks atau gambar", act: || Act::Overlay(OverlayKind::Text) },
                ToolCard { icon: "🏷️", title: "Stempel", desc: "Approved, draft, custom", act: || Act::Overlay(OverlayKind::Stamp) },
                ToolCard { icon: "🔢", title: "Bates Numbering", desc: "Untuk dokumen hukum", act: || Act::Overlay(OverlayKind::Bates) },
                ToolCard { icon: "📑", title: "Nomor Halaman", desc: "Format bebas, mulai dari N", act: || Act::Overlay(OverlayKind::PageNumber) },
                ToolCard { icon: "🖼️", title: "Gambar Latar", desc: "Warna atau JPEG di belakang halaman", act: || Act::Overlay(OverlayKind::Background) },
            ],
        },
        ToolCategory {
            icon: "📑",
            tint: Color32::from_rgb(0xFF, 0xF3, 0xE0),
            title: "Organisasi",
            subtitle: "Halaman & file",
            tools: vec![
                ToolCard { icon: "➕", title: "Gabung PDF", desc: "Banyak file jadi satu", act: || Act::Tools(ToolKind::Merge) },
                ToolCard { icon: "✂️", title: "Pisah PDF", desc: "Pecah per halaman/range", act: || Act::Tools(ToolKind::Split) },
                ToolCard { icon: "↔️", title: "Atur Ulang Halaman", desc: "Pindah, putar, ekstrak, hapus", act: || Act::Run(CommandId::Organize) },
                ToolCard { icon: "➕", title: "Sisipkan Halaman", desc: "Dari PDF lain ke dokumen ini", act: || Act::Run(CommandId::InsertPages) },
                ToolCard { icon: "✂️", title: "Crop Halaman", desc: "Ubah CropBox", act: || Act::Run(CommandId::CropPages) },
                ToolCard { icon: "🗜️", title: "Kompres", desc: "Web/Office/Print ready", act: || Act::Tools(ToolKind::Compress) },
                ToolCard { icon: "🗂️", title: "Batch Convert & Compress", desc: "Satu operasi untuk banyak file", act: || Act::Run(CommandId::Batch) },
                ToolCard { icon: "🔖", title: "Bookmark", desc: "Daftar isi interaktif", act: || Act::DocTools(DocumentToolsSection::Bookmarks) },
                ToolCard { icon: "📎", title: "Lampiran (Portfolio)", desc: "Tambah, daftar, ekstrak file terlampir", act: || Act::Run(CommandId::Attachments) },
                ToolCard { icon: "🔗", title: "Tautan", desc: "Link halaman atau URL", act: || Act::DocTools(DocumentToolsSection::Links) },
            ],
        },
        ToolCategory {
            icon: "🔍",
            tint: Color32::from_rgb(0xE0, 0xF7, 0xFA),
            title: "OCR",
            subtitle: "Teks dari gambar",
            tools: vec![
                ToolCard { icon: "📷", title: "Scan → Teks", desc: "Searchable & editable", act: || Act::View(View::Ocr) },
                ToolCard { icon: "✨", title: "Perbaikan Scan", desc: "Deskew, despeckle, sharpen", act: || Act::Run(CommandId::Scan) },
            ],
        },
        ToolCategory {
            icon: "💬",
            tint: Color32::from_rgb(0xFF, 0xF8, 0xE1),
            title: "Review & Kolaborasi",
            subtitle: "Tim & komentar",
            tools: vec![
                ToolCard { icon: "🖍️", title: "Markup Tools", desc: "Highlight, underline, notes", act: || Act::Run(CommandId::Annotate) },
                ToolCard { icon: "💬", title: "Komentar", desc: "Panel komentar dokumen", act: || Act::Run(CommandId::Comments) },
                ToolCard { icon: "⚖️", title: "Bandingkan Dokumen", desc: "Deteksi perbedaan", act: || Act::Run(CommandId::Compare) },
                ToolCard { icon: "☁️", title: "Kolaborasi Cloud", desc: "Real-time review", act: || Act::View(View::Cloud) },
            ],
        },
        ToolCategory {
            icon: "📋",
            tint: Color32::from_rgb(0xF3, 0xE5, 0xF5),
            title: "Formulir",
            subtitle: "Form interaktif",
            tools: vec![
                ToolCard { icon: "🤖", title: "Deteksi Otomatis", desc: "Form dari dokumen statis", act: || Act::View(View::Forms) },
                ToolCard { icon: "☑️", title: "Elemen Kontrol", desc: "Text, checkbox, radio, dropdown", act: || Act::DocTools(DocumentToolsSection::Fields) },
                ToolCard { icon: "🧮", title: "Kalkulasi & Validasi", desc: "Rumus & format input", act: || Act::View(View::Forms) },
            ],
        },
        ToolCategory {
            icon: "🔐",
            tint: Color32::from_rgb(0xFF, 0xEB, 0xEE),
            title: "Keamanan",
            subtitle: "Proteksi & sign",
            tools: vec![
                ToolCard { icon: "🔑", title: "Password & Enkripsi", desc: "Batasi akses & izin", act: || Act::View(View::Protect) },
                ToolCard { icon: "⬛", title: "Redaksi Permanen", desc: "Hapus data sensitif", act: || Act::DocTools(DocumentToolsSection::Redact) },
                ToolCard { icon: "✍️", title: "Tanda Tangan Digital", desc: "Sertifikat PKCS#12", act: || Act::DocTools(DocumentToolsSection::Sign) },
                ToolCard { icon: "🧹", title: "Sanitasi Dokumen", desc: "Bersihkan metadata", act: || Act::Tools(ToolKind::Sanitise) },
                ToolCard { icon: "🗂️", title: "Edit Metadata", desc: "Judul, penulis, subjek", act: || Act::Tools(ToolKind::Metadata) },
            ],
        },
        ToolCategory {
            icon: "🤖",
            tint: Color32::from_rgb(0xE8, 0xEA, 0xF6),
            title: "AI & Aksesibilitas",
            subtitle: "Pintar & inklusif",
            tools: vec![
                ToolCard { icon: "🧠", title: "Asisten AI", desc: "Ringkas, tanya, ekstrak", act: || Act::View(View::Ai) },
                ToolCard { icon: "♿", title: "PDF/UA", desc: "Tag struktur, alt text, urutan baca", act: || Act::Run(CommandId::Ua) },
                ToolCard { icon: "🖨️", title: "Preflight", desc: "CMYK, resolusi, PDF/A, PDF/X", act: || Act::Run(CommandId::Preflight) },
                ToolCard { icon: "🖨️", title: "Cetak", desc: "Impose ke lembar siap cetak", act: || Act::Run(CommandId::Print) },
            ],
        },
    ]
}

fn tools_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(
        ui,
        &p,
        "🧰 Semua Alat",
        "8 kategori, 30+ alat profesional untuk kebutuhan PDF Anda",
    );

    let gap = 20.0;
    let avail = ui.available_width();
    let cols = (((avail + gap) / (320.0 + gap)).floor() as usize).clamp(1, 3);
    let width = ((avail - gap * (cols.saturating_sub(1) as f32)) / cols as f32).max(240.0);
    let categories = tool_categories();

    for row in categories.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for category in row {
                let (rect, resp) = ui.allocate_exact_size(
                    Vec2::new(width, 76.0 + category.tools.len() as f32 * 58.0 + 20.0),
                    Sense::hover(),
                );
                let painter = ui.painter();
                painter.rect_filled(rect, 16.0, p.surface);
                painter.rect_stroke(rect, 16.0, Stroke::new(1.5, p.line), egui::StrokeKind::Inside);

                // Header.
                let icon_rect = Rect::from_min_size(
                    rect.left_top() + Vec2::new(20.0, 18.0),
                    Vec2::splat(48.0),
                );
                painter.rect_filled(icon_rect, 12.0, category.tint);
                painter.text(
                    icon_rect.center(),
                    Align2::CENTER_CENTER,
                    category.icon,
                    FontId::proportional(24.0),
                    p.text,
                );
                painter.text(
                    egui::pos2(rect.left() + 82.0, rect.top() + 32.0),
                    Align2::LEFT_CENTER,
                    category.title,
                    FontId::proportional(16.0),
                    p.text,
                );
                painter.text(
                    egui::pos2(rect.left() + 82.0, rect.top() + 52.0),
                    Align2::LEFT_CENTER,
                    category.subtitle,
                    FontId::proportional(12.0),
                    p.text_faint,
                );
                painter.line_segment(
                    [
                        egui::pos2(rect.left() + 1.0, rect.top() + 78.0),
                        egui::pos2(rect.right() - 1.0, rect.top() + 78.0),
                    ],
                    Stroke::new(1.0, p.line),
                );

                // Rows.
                let mut row_rect = Rect::from_min_size(
                    rect.left_top() + Vec2::new(10.0, 86.0),
                    Vec2::new(width - 20.0, 52.0),
                );
                for tool in &category.tools {
                    let item = ui.interact(
                        row_rect,
                        ui.id().with((category.title, tool.title)),
                        Sense::click(),
                    );
                    let painter = ui.painter();
                    if item.hovered() {
                        painter.rect_filled(row_rect, 8.0, p.surface_2);
                    }
                    let ti = Rect::from_min_size(
                        row_rect.left_top() + Vec2::new(8.0, 8.0),
                        Vec2::splat(36.0),
                    );
                    painter.rect_filled(ti, 8.0, p.surface_2);
                    painter.text(
                        ti.center(),
                        Align2::CENTER_CENTER,
                        tool.icon,
                        FontId::proportional(16.0),
                        p.text,
                    );
                    painter.text(
                        egui::pos2(row_rect.left() + 54.0, row_rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        tool.title,
                        FontId::proportional(13.0),
                        p.text,
                    );
                    painter.text(
                        egui::pos2(row_rect.left() + 54.0, row_rect.center().y + 9.0),
                        Align2::LEFT_CENTER,
                        tool.desc,
                        FontId::proportional(11.0),
                        p.text_faint,
                    );
                    painter.text(
                        egui::pos2(row_rect.right() - 8.0, row_rect.center().y),
                        Align2::RIGHT_CENTER,
                        "›",
                        FontId::proportional(14.0),
                        p.text_faint,
                    );
                    if item.clicked() {
                        act = Some((tool.act)());
                    }
                    row_rect = row_rect.translate(Vec2::new(0.0, 58.0));
                }
                let _ = resp;
            }
        });
        ui.add_space(gap);
    }

    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// Convert
// ---------------------------------------------------------------------------

fn convert_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(
        ui,
        &p,
        "🔄 Konversi Dua Arah",
        "Ubah format dengan tata letak terjaga",
    );
    let cards: [(&str, Color32, &str, &str); 11] = [
        ("📄→📝", Color32::from_rgb(0xE3, 0xF2, 0xFD), "PDF ke Word", "DOCX yang bisa diedit"),
        ("📄→📊", Color32::from_rgb(0xE8, 0xF5, 0xE9), "PDF ke Excel", "Tabel terstruktur"),
        ("📄→📽️", Color32::from_rgb(0xFF, 0xF3, 0xE0), "PDF ke PowerPoint", "Slide yang rapi"),
        ("📄→🖼️", Color32::from_rgb(0xF3, 0xE5, 0xF5), "PDF ke PNG/JPG", "Per halaman"),
        ("🔤", Color32::from_rgb(0xE8, 0xEA, 0xF6), "PDF ke Teks", "TXT, Markdown, HTML"),
        ("📝→📄", Color32::from_rgb(0xE0, 0xF7, 0xFA), "Word ke PDF", "DOCX lewat konverter pilihan Anda"),
        ("📊→📄", Color32::from_rgb(0xFF, 0xF8, 0xE1), "Excel ke PDF", "XLSX lewat konverter pilihan Anda"),
        ("📽️→📄", Color32::from_rgb(0xFF, 0xEB, 0xEE), "PPT ke PDF", "PPTX lewat konverter pilihan Anda"),
        ("🖼️→📄", Color32::from_rgb(0xE0, 0xF7, 0xFA), "Gambar ke PDF", "Multi-foto jadi satu"),
        ("📷→📄", Color32::from_rgb(0xFF, 0xF8, 0xE1), "Scan ke PDF", "Satu halaman per scan"),
        ("📑", Color32::from_rgb(0xFF, 0xEB, 0xEE), "Gabung ke PDF", "Beberapa file jadi satu"),
    ];
    let actions = [
        Act::Export(ExportFormat::Docx),
        Act::Export(ExportFormat::Xlsx),
        Act::Export(ExportFormat::Pptx),
        Act::Export(ExportFormat::Png),
        Act::Run(CommandId::ExportText),
        Act::Office(Some(libellus_core::OfficeFormat::Docx)),
        Act::Office(Some(libellus_core::OfficeFormat::Xlsx)),
        Act::Office(Some(libellus_core::OfficeFormat::Pptx)),
        Act::Run(CommandId::ImportImage),
        Act::Run(CommandId::Scan),
        Act::Run(CommandId::Merge),
    ];
    if let Some(index) = quick_grid(ui, &p, 220.0, &cards) {
        if let Some(a) = actions.into_iter().nth(index) {
            act = Some(a);
        }
    }

    info_card(
        ui,
        &p,
        "ℹ️",
        "Konversi berjalan lokal",
        "Semua konversi diproses di perangkat ini. Format Office yang tidak didukung ditolak dengan pesan yang jelas alih-alih menghasilkan file rusak.",
    );

    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// OCR
// ---------------------------------------------------------------------------

fn ocr_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(
        ui,
        &p,
        "🔍 OCR — Optical Character Recognition",
        "Ubah scan & foto menjadi teks digital yang bisa dicari dan diedit",
    );

    // Drop-zone style card: opens the file dialog.
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(760.0), 180.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 16.0, if resp.hovered() { p.surface_2 } else { p.surface });
    painter.rect_stroke(
        rect,
        16.0,
        Stroke::new(
            2.0,
            if resp.hovered() { p.accent } else { p.line },
        ),
        egui::StrokeKind::Inside,
    );
    painter.text(
        egui::pos2(rect.center().x, rect.center().y - 28.0),
        Align2::CENTER_CENTER,
        "📷",
        FontId::proportional(44.0),
        p.text,
    );
    painter.text(
        egui::pos2(rect.center().x, rect.center().y + 18.0),
        Align2::CENTER_CENTER,
        "Seret & letakkan dokumen hasil scan",
        FontId::proportional(16.0),
        p.text,
    );
    painter.text(
        egui::pos2(rect.center().x, rect.center().y + 40.0),
        Align2::CENTER_CENTER,
        "atau klik untuk memilih file • PDF, JPG, PNG",
        FontId::proportional(13.0),
        p.text_faint,
    );
    if resp.clicked() {
        act = Some(Act::Run(CommandId::Ocr));
    }
    ui.add_space(16.0);

    info_card(
        ui,
        &p,
        "🧩",
        "Status OCR",
        &state.ui.notice.clone().unwrap_or_else(|| {
            "OCR membutuhkan paket model bahasa lokal. Pilih \"Make searchable (OCR)\" untuk melihat paket yang terpasang dan pesan yang jelas bila belum ada.".to_string()
        }),
    );
    ui.add_space(16.0);

    // The three design cards.
    let gap = 16.0;
    let avail = ui.available_width();
    let cols = (((avail + gap) / (260.0 + gap)).floor() as usize).clamp(1, 3);
    let width = ((avail - gap * (cols.saturating_sub(1) as f32)) / cols as f32).max(200.0);
    let blocks: [(&str, Color32, &str, &str, &str); 3] = [
        ("🌐", Color32::from_rgb(0xE0, 0xF7, 0xFA), "Multi-Bahasa", "Deteksi otomatis dari teks dokumen", "Bahasa terdeteksi dari isi dokumen"),
        ("✨", Color32::from_rgb(0xE8, 0xF5, 0xE9), "Perbaikan Scan", "Kualitas maksimal", "Deskew • Denoise • Sharpen"),
        ("📤", Color32::from_rgb(0xFF, 0xF3, 0xE0), "Output", "Hasil akhir", "Searchable PDF • Teks bisa disalin"),
    ];
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (icon, tint, title, subtitle, body) in blocks {
            let (card, _) = ui.allocate_exact_size(Vec2::new(width, 132.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(card, 16.0, p.surface);
            painter.rect_stroke(card, 16.0, Stroke::new(1.5, p.line), egui::StrokeKind::Inside);
            let ir = Rect::from_min_size(card.left_top() + Vec2::new(18.0, 16.0), Vec2::splat(44.0));
            painter.rect_filled(ir, 12.0, tint);
            painter.text(ir.center(), Align2::CENTER_CENTER, icon, FontId::proportional(22.0), p.text);
            painter.text(
                egui::pos2(card.left() + 72.0, card.top() + 30.0),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(15.0),
                p.text,
            );
            painter.text(
                egui::pos2(card.left() + 72.0, card.top() + 50.0),
                Align2::LEFT_CENTER,
                subtitle,
                FontId::proportional(12.0),
                p.text_faint,
            );
            painter.text(
                egui::pos2(card.left() + 18.0, card.bottom() - 28.0),
                Align2::LEFT_CENTER,
                body,
                FontId::proportional(13.0),
                p.text_muted,
            );
        }
    });

    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// Sign
// ---------------------------------------------------------------------------

fn sign_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(
        ui,
        &p,
        "✍️ Tanda Tangan Elektronik & Digital",
        "Tanda tangani dan validasi keaslian dokumen",
    );
    let cards: [(&str, Color32, &str, &str); 3] = [
        ("🖊️", Color32::from_rgb(0xE8, 0xF5, 0xE9), "Tanda Tangan Saya", "Gambar atau nama, cepat"),
        ("📨", Color32::from_rgb(0xE3, 0xF2, 0xFD), "Tanda Tangan Sertifikat", "PKCS#12, /Sig field"),
        ("🛡️", Color32::from_rgb(0xFF, 0xF8, 0xE1), "Validasi", "Periksa tanda tangan di dokumen"),
    ];
    let actions = [
        Act::Overlay(OverlayKind::QuickSign),
        Act::DocTools(DocumentToolsSection::Sign),
        Act::Run(CommandId::DocumentTools),
    ];
    if let Some(index) = quick_grid(ui, &p, 220.0, &cards) {
        if let Some(a) = actions.into_iter().nth(index) {
            act = Some(a);
        }
    }
    ui.add_space(8.0);
    info_card(
        ui,
        &p,
        "📜",
        "Riwayat tanda tangan",
        "Setiap tanda tangan yang ditandatangani dengan sertifikat dicatat di /Sig field dokumen. Buka Document tools → Sign untuk melihat bidang yang ada dan menandatangani.",
    );
    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// Forms
// ---------------------------------------------------------------------------

fn forms_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(
        ui,
        &p,
        "📋 Formulir Interaktif",
        "Buat form yang bisa diisi langsung di PDF",
    );
    let cards: [(&str, Color32, &str, &str); 3] = [
        ("🤖", Color32::from_rgb(0xF3, 0xE5, 0xF5), "Deteksi Otomatis", "Form dari dokumen statis"),
        ("☑️", Color32::from_rgb(0xE3, 0xF2, 0xFD), "Elemen Kontrol", "Text, checkbox, radio, dropdown"),
        ("🧮", Color32::from_rgb(0xE8, 0xF5, 0xE9), "Kalkulasi & Validasi", "Rumus & format input"),
    ];
    let actions = [
        Act::DocTools(DocumentToolsSection::Fields),
        Act::DocTools(DocumentToolsSection::Fields),
        Act::DocTools(DocumentToolsSection::Fields),
    ];
    if let Some(index) = quick_grid(ui, &p, 220.0, &cards) {
        if let Some(a) = actions.into_iter().nth(index) {
            act = Some(a);
        }
    }
    ui.add_space(8.0);
    info_card(
        ui,
        &p,
        "📊",
        "Respons Formulir",
        "Isi field yang sudah ada atau tambahkan field baru dari Document tools → Fields. Perubahan ditulis saat Save.",
    );
    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// Protect
// ---------------------------------------------------------------------------

fn protect_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(
        ui,
        &p,
        "🔐 Keamanan Dokumen",
        "Proteksi, redaksi, dan sanitasi file PDF",
    );
    let cards: [(&str, Color32, &str, &str); 4] = [
        ("🔒", Color32::from_rgb(0xFF, 0xEB, 0xEE), "Password Pembuka", "Enkripsi saat Save"),
        ("🚫", Color32::from_rgb(0xFF, 0xF3, 0xE0), "Batasi Izin", "Cetak, salin, edit"),
        ("⬛", Color32::from_rgb(0xE8, 0xEA, 0xF6), "Redaksi Permanen", "Hapus teks & gambar"),
        ("🧹", Color32::from_rgb(0xE8, 0xF5, 0xE9), "Sanitasi Metadata", "Bersihkan jejak tersembunyi"),
    ];
    let actions = [
        Act::Protect,
        Act::Protect,
        Act::DocTools(DocumentToolsSection::Redact),
        Act::Tools(ToolKind::Sanitise),
    ];
    if let Some(index) = quick_grid(ui, &p, 200.0, &cards) {
        if let Some(a) = actions.into_iter().nth(index) {
            act = Some(a);
        }
    }
    ui.add_space(8.0);
    info_card(
        ui,
        &p,
        "ℹ️",
        "Keamanan dokumen",
        "Enkripsi dan izin diterapkan saat menyimpan. Redaksi menghapus isi, bukan menutupnya dengan kotak hitam.",
    );
    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// AI
// ---------------------------------------------------------------------------

fn ai_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(
        ui,
        &p,
        "🤖 Asisten AI Libellus",
        "Tanyakan apa saja tentang dokumen Anda — diproses lokal, tanpa unggah",
    );

    // Chat card.
    egui::Frame::NONE
        .fill(p.surface)
        .corner_radius(16.0)
        .stroke(Stroke::new(1.5, p.line))
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let ir = Rect::from_min_size(ui.cursor().min, Vec2::splat(44.0));
                let (_, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                ui.painter().rect_filled(ir, 12.0, Color32::from_rgb(0xE8, 0xEA, 0xF6));
                ui.painter().text(ir.center(), Align2::CENTER_CENTER, "🧠", FontId::proportional(22.0), p.text);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Chat dengan Dokumen").size(15.0).strong().color(p.text));
                    ui.label(RichText::new("Ringkas, tanya jawab, ekstrak poin").size(12.0).color(p.text_faint));
                });
            });
            ui.add_space(12.0);

            // Pack loader.
            ui.horizontal(|ui| {
                ui.label(RichText::new("Paket model lokal").size(12.0).color(p.text_muted));
                ui.add(
                    egui::TextEdit::singleline(&mut state.ui.assistant.pack_dir)
                        .id(egui::Id::new("ai-pack-dir"))
                        .desired_width(320.0)
                        .hint_text("folder berisi pack.json"),
                );
                if ui.button("Muat paket").clicked() {
                    act = Some(Act::LoadPack);
                }
                if !state.ui.assistant.languages.is_empty() {
                    ui.label(RichText::new(state.ui.assistant.loaded_pack.clone()).size(12.0).color(p.success));
                }
            });
            ui.add_space(12.0);

            // Conversation.
            let question = state.ui.studio.ai_question.trim().to_string();
            if !question.is_empty() {
                egui::Frame::NONE
                    .fill(p.surface_2)
                    .corner_radius(12.0)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(format!("Anda: {question}")).size(14.0).color(p.text));
                    });
                ui.add_space(10.0);
            }
            if let Some(answer) = state.ui.studio.ai_answer.clone() {
                let is_error = state.ui.assistant.notice.is_some();
                let (bg, fg) = if is_error {
                    (p.surface_2, p.danger)
                } else {
                    (p.accent, Color32::WHITE)
                };
                egui::Frame::NONE
                    .fill(bg)
                    .corner_radius(12.0)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(format!("Libellus AI: {answer}")).size(14.0).color(fg));
                    });
                ui.add_space(10.0);
            }

            ui.horizontal(|ui| {
                let input_w = (ui.available_width() - 120.0).max(160.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.ui.studio.ai_question)
                        .id(egui::Id::new("ai-question"))
                        .desired_width(input_w)
                        .hint_text("Tanya tentang dokumen ini..."),
                );
                if accent_button(ui, &p, "Kirim ➤").clicked() {
                    act = Some(Act::AskAi);
                }
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new("Jawaban disusun dari teks dokumen dan paket lokal Anda. Tidak ada panggilan jaringan.")
                    .size(12.0)
                    .color(p.text_faint),
            );
        });
    ui.add_space(16.0);

    let cards: [(&str, Color32, &str, &str); 3] = [
        ("📋", Color32::from_rgb(0xE8, 0xF5, 0xE9), "Ringkas Dokumen", "Panjang → pendek"),
        ("🎯", Color32::from_rgb(0xE3, 0xF2, 0xFD), "Ekstrak Poin", "Data & insight"),
        ("🌐", Color32::from_rgb(0xFF, 0xF3, 0xE0), "Terjemahkan", "Lewat paket lokal"),
    ];
    if let Some(index) = quick_grid(ui, &p, 200.0, &cards) {
        match index {
            0 => {
                state.ui.assistant.operation = crate::state::ui::AssistantOperation::Summary;
                act = Some(Act::AskAi);
            }
            1 => {
                state.ui.assistant.operation = crate::state::ui::AssistantOperation::Ask;
                act = Some(Act::AskAi);
            }
            _ => {
                state.ui.assistant.operation = crate::state::ui::AssistantOperation::Translate;
                act = Some(Act::AskAi);
            }
        }
    }

    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// Cloud
// ---------------------------------------------------------------------------

fn cloud_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(
        ui,
        &p,
        "☁️ Cloud & Kolaborasi",
        "Simpan, bagikan, review bersama tim",
    );
    let cards: [(&str, Color32, &str, &str); 4] = [
        ("📗", Color32::from_rgb(0xE8, 0xF5, 0xE9), "Google Drive", "2-way sync"),
        ("📘", Color32::from_rgb(0xE3, 0xF2, 0xFD), "OneDrive", "Microsoft 365"),
        ("📙", Color32::from_rgb(0xF3, 0xE5, 0xF5), "Dropbox", "Smart sync"),
        ("📕", Color32::from_rgb(0xFF, 0xF3, 0xE0), "SharePoint", "Enterprise"),
    ];
    if quick_grid(ui, &p, 180.0, &cards).is_some() {
        act = Some(Act::Run(CommandId::Connections));
    }
    ui.add_space(8.0);
    info_card(
        ui,
        &p,
        "👥",
        "Aktivitas Tim",
        "Buka \"Cloud and services\" untuk memasang client id penyedia, masuk dengan PKCE, lalu mengambil atau mengunggah file. Build bawaan belum menghubungkan transport dan keychain; aplikasi ini tidak mengirim data tanpa persetujuan Anda.",
    );
    if let Some(a) = act {
        apply(state, a);
    }
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

fn settings_view(ui: &mut egui::Ui, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    view_header(ui, &p, "⚙️ Pengaturan", "Tema, tampilan, akun lokal, dan keamanan");

    let gap = 24.0;
    let avail = ui.available_width();
    let nav_w = 220.0_f32.min(avail * 0.35);
    let panel_w = (avail - nav_w - gap).max(280.0);
    let mut panel = state.ui.studio.settings_panel;

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        // Nav.
        ui.allocate_ui_with_layout(
            Vec2::new(nav_w, 10.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(nav_w);
                for candidate in SettingsPanel::ALL {
                    let active = panel == candidate;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(nav_w, 40.0), Sense::click());
                    if active {
                        theme::gradient_panel(ui.painter(), rect, 12.0, dark);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 12.0, p.surface_2);
                    }
                    let fg = if active { Color32::WHITE } else if resp.hovered() { p.text } else { p.text_muted };
                    ui.painter().text(
                        egui::pos2(rect.left() + 16.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        candidate.label(),
                        FontId::proportional(14.0),
                        fg,
                    );
                    if resp.clicked() {
                        panel = candidate;
                    }
                    ui.add_space(4.0);
                }
            },
        );

        // Panel.
        egui::Frame::NONE
            .fill(p.surface)
            .corner_radius(16.0)
            .stroke(Stroke::new(1.5, p.line))
            .inner_margin(Margin::same(28))
            .show(ui, |ui| {
                ui.set_width(panel_w - 56.0);
                match panel {
                    SettingsPanel::General => settings_general(ui, state, &p, &mut act),
                    SettingsPanel::Account => settings_account(ui, state, &p, &mut act),
                    SettingsPanel::Appearance => settings_appearance(ui, state, &p),
                    SettingsPanel::Security => settings_security(ui, state, &p, &mut act),
                    SettingsPanel::Shortcuts => settings_shortcuts(ui, &p),
                    SettingsPanel::About => settings_about(ui, &p),
                }
            });
    });
    state.ui.studio.settings_panel = panel;

    if let Some(a) = act {
        apply(state, a);
    }
}

fn setting_row(ui: &mut egui::Ui, p: &theme::Palette, title: &str, desc: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(14.0).strong().color(p.text));
            ui.label(RichText::new(desc).size(12.0).color(p.text_faint));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add);
    });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);
}

fn settings_general(ui: &mut egui::Ui, state: &mut AppState, p: &theme::Palette, act: &mut Option<Act>) {
    ui.label(RichText::new("⚙️ Pengaturan Umum").size(20.0).strong().color(p.text));
    ui.add_space(16.0);
    setting_row(ui, p, "Folder simpan terakhir", "Titik awal dialog Simpan berikutnya", |ui| {
        match &state.prefs.last_save_dir {
            Some(dir) => {
                ui.label(RichText::new(dir.to_string_lossy().to_string()).size(12.0).color(p.text_muted));
                if ui.button("Lupakan").clicked() {
                    state.prefs.last_save_dir = None;
                }
            }
            None => {
                ui.label(RichText::new("Belum ada").size(12.0).color(p.text_faint));
            }
        }
    });
    setting_row(ui, p, "Berkas terakhir", "Daftar file yang pernah dibuka", |ui| {
        if !state.prefs.keep_recent_files {
            ui.label(RichText::new("Tidak dicatat (lihat Keamanan)").size(12.0).color(p.text_faint));
        } else if ui.button("Bersihkan daftar").clicked() {
            state.prefs.recents.clear();
            state.notify(NoticeKind::Info, "Daftar file terakhir dibersihkan.");
            state.ui.studio.toast = Some("Daftar file terakhir dibersihkan.".to_string());
        }
    });
    setting_row(ui, p, "Pintasan keyboard", "Daftar lengkap perintah dan tombolnya", |ui| {
        if ui.button("Lihat pintasan").clicked() {
            *act = Some(Act::Run(CommandId::Shortcuts));
        }
    });
}

fn settings_account(ui: &mut egui::Ui, state: &mut AppState, p: &theme::Palette, act: &mut Option<Act>) {
    ui.label(RichText::new("👤 Akun").size(20.0).strong().color(p.text));
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        let (avatar, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
        ui.painter().circle_filled(avatar.center(), 32.0, p.accent);
        ui.painter().text(
            avatar.center(),
            Align2::CENTER_CENTER,
            format::initial(&state.prefs.profile_name),
            FontId::proportional(24.0),
            Color32::WHITE,
        );
        ui.add_space(8.0);
        ui.vertical(|ui| {
            let shown = state.prefs.profile_name.trim();
            let title = if shown.is_empty() {
                "Pengguna lokal".to_string()
            } else {
                shown.to_string()
            };
            ui.label(RichText::new(title).size(18.0).strong().color(p.text));
            ui.label(
                RichText::new("Tidak ada akun yang terhubung. Libellus bekerja sepenuhnya di perangkat ini.")
                    .size(13.0)
                    .color(p.text_muted),
            );
        });
    });
    ui.add_space(16.0);
    setting_row(ui, p, "Nama tampilan", "Penulis default untuk komentar, markup, dan tanda tangan", |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.prefs.profile_name)
                .id(egui::Id::new("settings-profile-name"))
                .desired_width(200.0)
                .hint_text("Nama Anda"),
        );
    });
    setting_row(ui, p, "Sinkronisasi", "Akun dan cloud", |ui| {
        if ui.button("Koneksi & layanan").clicked() {
            *act = Some(Act::Run(CommandId::Connections));
        }
    });
}

fn settings_appearance(ui: &mut egui::Ui, state: &mut AppState, p: &theme::Palette) {
    ui.label(RichText::new("🎨 Tampilan").size(20.0).strong().color(p.text));
    ui.add_space(16.0);
    setting_row(ui, p, "Tema", "Terang, gelap, atau ikuti sistem", |ui| {
        for (choice, label) in [
            (crate::state::prefs::ThemeChoice::Light, "☀️ Terang"),
            (crate::state::prefs::ThemeChoice::Dark, "🌙 Gelap"),
            (crate::state::prefs::ThemeChoice::System, "🔄 Sistem"),
        ] {
            if ui.selectable_label(state.prefs.theme == choice, label).clicked() {
                state.prefs.theme = choice;
            }
        }
    });
    if state.prefs.theme == crate::state::prefs::ThemeChoice::System {
        ui.label(
            RichText::new("Mode Sistem masih memakai tema terang sampai pengaturan OS dibaca.")
                .size(12.0)
                .color(p.text_faint),
        );
        ui.add_space(8.0);
    }
    let dark = theme::is_dark(state.prefs.theme);
    setting_row(ui, p, "Warna aksen", "Warna utama aplikasi", |ui| {
        for choice in crate::state::prefs::AccentChoice::ALL {
            let colour = theme::accent_swatch(choice, dark);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            ui.painter().circle_filled(rect.center(), 14.0, colour);
            if state.prefs.accent == choice {
                ui.painter()
                    .circle_stroke(rect.center(), 15.0, Stroke::new(2.0, p.text));
            }
            if resp.on_hover_text(choice.label()).clicked() {
                state.prefs.accent = choice;
            }
        }
    });
    setting_row(ui, p, "Animasi", "Efek transisi halus", |ui| {
        let mut reduced = state.prefs.reduced_motion;
        if ui.checkbox(&mut reduced, "").changed() {
            state.prefs.reduced_motion = reduced;
        }
    });
}

fn settings_security(ui: &mut egui::Ui, state: &mut AppState, p: &theme::Palette, act: &mut Option<Act>) {
    ui.label(RichText::new("🔐 Keamanan").size(20.0).strong().color(p.text));
    ui.add_space(16.0);
    setting_row(
        ui,
        p,
        "Simpan daftar berkas terakhir",
        "Matikan agar riwayat file tidak dicatat dan daftar yang ada dibersihkan",
        |ui| {
            let mut keep = state.prefs.keep_recent_files;
            if ui.checkbox(&mut keep, "").changed() {
                state.prefs.keep_recent_files = keep;
                if !keep {
                    state.prefs.recents.clear();
                }
            }
        },
    );
    setting_row(ui, p, "Enkripsi per dokumen", "AES-256 dan izin diatur dari dialog Proteksi saat menyimpan", |ui| {
        if ui.button("Buka Proteksi").clicked() {
            *act = Some(Act::Protect);
        }
    });

    ui.add_space(8.0);
    ui.label(RichText::new("Sertifikat digital").strong().color(p.text));
    ui.label(
        RichText::new("Dibaca dari penyimpanan sertifikat Windows (CurrentUser\\MY dan LocalMachine\\MY). Kunci privat tidak pernah diekspor.")
            .size(12.0)
            .color(p.text_faint),
    );
    ui.add_space(8.0);
    if state.ui.studio.security_certs.is_none() {
        state.refresh_security_certs();
    }
    let certs = state.ui.studio.security_certs.clone();
    match certs {
        Some(Ok(certificates)) => {
            let usable = certificates.iter().filter(|cert| cert.has_private_key).count();
            ui.label(
                RichText::new(format!(
                    "{usable} sertifikat dengan kunci privat dari {} terbaca.",
                    certificates.len()
                ))
                .size(13.0)
                .color(p.text_muted),
            );
            for certificate in certificates
                .iter()
                .filter(|cert| cert.has_private_key)
                .take(5)
            {
                ui.label(
                    RichText::new(format!("• {}", certificate.label()))
                        .size(12.0)
                        .color(p.text),
                );
            }
        }
        Some(Err(reason)) => {
            ui.label(RichText::new(reason).size(12.0).color(p.text_muted));
        }
        None => {}
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("Muat ulang").clicked() {
            state.refresh_security_certs();
        }
        if ui.button("Buka Tanda Tangan").clicked() {
            *act = Some(Act::DocTools(DocumentToolsSection::Sign));
        }
    });
    ui.add_space(8.0);
    ui.label(
        RichText::new(libellus_certstore::CERTSTORE_LIMITATION)
            .size(theme::TYPE_SMALL)
            .color(p.text_faint),
    );
}

fn settings_shortcuts(ui: &mut egui::Ui, p: &theme::Palette) {
    ui.label(RichText::new("⌨️ Pintasan Keyboard").size(20.0).strong().color(p.text));
    ui.add_space(16.0);
    for spec in commands::COMMANDS.iter() {
        if let Some(shortcut) = spec.shortcut {
            ui.horizontal(|ui| {
                ui.label(RichText::new(spec.label).size(13.0).color(p.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(crate::input::shortcuts::label(shortcut))
                            .size(12.0)
                            .monospace()
                            .color(p.text_muted),
                    );
                });
            });
            ui.add_space(2.0);
        }
    }
}

fn settings_about(ui: &mut egui::Ui, p: &theme::Palette) {
    ui.label(RichText::new("ℹ️ Tentang Libellus").size(20.0).strong().color(p.text));
    ui.add_space(16.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("📖").size(56.0));
        ui.label(RichText::new("Libellus").size(24.0).strong().color(p.accent));
        ui.label(
            RichText::new(format!("Versi {} (native Rust)", env!("CARGO_PKG_VERSION")))
                .size(13.0)
                .color(p.text_muted),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new("\"Libellus\" — Latin untuk \"buku kecil\". Kecil namun berisi kekuatan besar.")
                .size(13.0)
                .color(p.text_muted),
        );
    });
}

// ---------------------------------------------------------------------------
// Empty editor and toast
// ---------------------------------------------------------------------------

fn editor_empty(ctx: &egui::Context, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let mut act: Option<Act> = None;
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(p.bg))
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(90.0);
                ui.label(RichText::new("📖").size(56.0));
                ui.add_space(8.0);
                ui.label(RichText::new("Belum ada dokumen terbuka").size(22.0).strong().color(p.text));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Buka PDF, impor gambar, atau scan halaman untuk mulai mengedit.")
                        .size(14.0)
                        .color(p.text_muted),
                );
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    let width = ui.available_width();
                    ui.add_space((width - 430.0).max(0.0) * 0.5);
                    if accent_button(ui, &p, "📂  Buka PDF").clicked() {
                        act = Some(Act::Run(CommandId::Open));
                    }
                    if ui.button("🖼️  Impor gambar").clicked() {
                        act = Some(Act::Run(CommandId::ImportImage));
                    }
                    if ui.button("📷  Scan halaman").clicked() {
                        act = Some(Act::Run(CommandId::Scan));
                    }
                });
            });
        });
    if let Some(a) = act {
        apply(state, a);
    }
}

fn toast(ctx: &egui::Context, state: &mut AppState, dark: bool) {
    let p = theme::palette(dark);
    let Some(message) = state.ui.studio.toast.clone() else {
        return;
    };
    let screen = ctx.screen_rect();
    let width = 320.0_f32.min(screen.width() - 48.0);
    let pos = egui::pos2(screen.right() - width - 24.0, screen.bottom() - 86.0);
    let mut dismiss = false;
    egui::Area::new(egui::Id::new("studio-toast"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 56.0), Sense::click());
            let painter = ui.painter();
            painter.rect_filled(rect, 12.0, p.surface);
            painter.rect_stroke(rect, 12.0, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            let bar = Rect::from_min_size(rect.min, Vec2::new(4.0, rect.height()));
            painter.rect_filled(bar, 2.0, p.secondary);
            painter.text(
                egui::pos2(rect.left() + 18.0, rect.center().y),
                Align2::LEFT_CENTER,
                "✅",
                FontId::proportional(15.0),
                p.text,
            );
            let text_rect = Rect::from_min_max(
                egui::pos2(rect.left() + 42.0, rect.top() + 8.0),
                egui::pos2(rect.right() - 10.0, rect.bottom() - 8.0),
            );
            painter.with_clip_rect(text_rect).text(
                egui::pos2(text_rect.left(), text_rect.center().y),
                Align2::LEFT_CENTER,
                &message,
                FontId::proportional(13.0),
                p.text,
            );
            if resp.clicked() {
                dismiss = true;
            }
        });
    if dismiss {
        state.ui.studio.toast = None;
    }
}
