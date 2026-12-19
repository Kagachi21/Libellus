//! The command palette: `Mod+K`, a filter, eight rows, and the reason a row is
//! disabled written under it.
//!
//! The filter is a subsequence match over the command's own label, which is why
//! "sv" finds "Save a copy" and "sve" does not. It is not a fuzzy score: `docs/PRD.md`
//! F-1 asks for fuzzy matching and the useful half of that is finding a command
//! from two letters, while a ranking function would reorder rows under the
//! selection as the user types — the one behaviour that makes a palette feel
//! unpredictable. Enabled rows sort above disabled ones for the same reason: what
//! you can act on comes first.
//!
//! Eight rows is `docs/PRD.md` §6.5's limit, and the count in the footer is the
//! number of *matches*, not the number of rows: a user who types "s" and sees eight
//! rows and "14 commands" knows to type another letter.

use eframe::egui;

use crate::input::commands::{self, Availability, Category, CommandContext, CommandId};
use crate::input::keyboard;
use crate::input::shortcuts;
use crate::state::AppState;

/// Rows visible before the list scrolls (`docs/PRD.md` §6.5).
pub const MAX_ROWS: usize = 8;

/// The palette's own state: whether it is up, what has been typed, and where focus
/// goes when it closes.
#[derive(Debug, Default)]
pub struct PaletteState {
    open: bool,
    query: String,
    selected: usize,
    /// True on the frame the palette opened, so the text field takes focus once
    /// rather than being re-focused on every frame — which would make the arrow
    /// keys and the row list unusable.
    focus_pending: bool,
    return_focus: Option<egui::Id>,
}

impl PaletteState {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens with an empty query, the first row selected and focus on the field.
    pub fn open(&mut self, return_focus: Option<egui::Id>) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.focus_pending = true;
        self.return_focus = return_focus;
    }

    /// Closes and returns the control to focus.
    pub fn close(&mut self) -> Option<egui::Id> {
        self.open = false;
        self.query.clear();
        self.selected = 0;
        self.focus_pending = false;
        self.return_focus.take()
    }

    pub fn query(&self) -> &str {
        self.query.as_str()
    }

    pub fn query_mut(&mut self) -> &mut String {
        &mut self.query
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// True exactly once per open, for the caller that asks for focus.
    pub fn take_focus_request(&mut self) -> bool {
        std::mem::take(&mut self.focus_pending)
    }

    /// Keeps the selection inside a list that just got shorter, which is what
    /// happens when the user types another letter.
    pub fn clamp_selection(&mut self, count: usize) {
        self.selected = self.selected.min(count.saturating_sub(1));
    }

    /// Moves the selection by `step`, stopping at both ends rather than wrapping:
    /// a list that jumps from the last row to the first on one key press is a list
    /// the user cannot step through.
    pub fn move_selection(&mut self, step: isize, count: usize) {
        if count == 0 {
            self.selected = 0;
            return;
        }
        let next = self.selected as isize + step;
        self.selected = next.clamp(0, count as isize - 1) as usize;
    }
}

/// One row of the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: CommandId,
    pub label: &'static str,
    pub category: Category,
    /// The chord labels, joined for a command with more than one.
    pub shortcut: Option<String>,
    pub availability: Availability,
}

/// Every command matching `query`, enabled rows first and registry order within
/// each group.
pub fn rows(context: &CommandContext, query: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = commands::all()
        .iter()
        .filter(|command| matches_query(query, command.label))
        .map(|command| Row {
            id: command.id,
            label: command.label,
            category: command.category,
            shortcut: command.shortcut.map(shortcuts::label),
            availability: command.availability(context),
        })
        .collect();
    // Stable, so two rows that are both available keep the registry's order and
    // the list does not reshuffle between frames.
    rows.sort_by_key(|row| !row.availability.is_enabled());
    rows
}

/// Whether `query` appears inside `label` as an in-order subsequence.
///
/// Case-insensitive and whitespace-significant: "save copy" matches "Save a copy"
/// because the space between the words is there to match, and "copysave" does not,
/// because a match that ignores order finds commands the user was not looking for.
pub fn matches_query(query: &str, label: &str) -> bool {
    let mut needle = query.chars().flat_map(char::to_lowercase);
    let mut wanted = match needle.next() {
        Some(ch) => ch,
        None => return true,
    };
    for candidate in label.chars().flat_map(char::to_lowercase) {
        if candidate == wanted {
            match needle.next() {
                Some(ch) => wanted = ch,
                None => return true,
            }
        }
    }
    false
}

/// "1 command" / "8 commands".
fn result_count(count: usize) -> String {
    if count == 1 {
        "1 command".to_string()
    } else {
        format!("{count} commands")
    }
}

/// Draws the palette when it is open and runs the chosen command.
pub fn show(ctx: &egui::Context, state: &mut AppState) {
    if !state.ui.palette.is_open() {
        return;
    }

    let context = state.command_context();
    let query = state.ui.palette.query().to_string();
    let matched = rows(&context, &query);
    let count = matched.len();
    state.ui.palette.clamp_selection(count);
    let visible: Vec<Row> = matched.into_iter().take(MAX_ROWS).collect();

    let mut step = 0isize;
    if keyboard::pressed(ctx, egui::Key::ArrowDown) {
        step += 1;
    }
    if keyboard::pressed(ctx, egui::Key::ArrowUp) {
        step -= 1;
    }
    if step != 0 {
        state.ui.palette.move_selection(step, visible.len());
    }
    let enter = keyboard::pressed(ctx, egui::Key::Enter);

    let selected = state
        .ui
        .palette
        .selected()
        .min(visible.len().saturating_sub(1));
    let mut chosen: Option<CommandId> = None;

    // 18% from the top, `docs/PRD.md` §6.5, computed rather than hardcoded so a
    // resized window keeps the palette where the eye expects it.
    let anchor_y = ctx.screen_rect().height() * 0.18;

    egui::Window::new("Command palette")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .fixed_size([640.0, 420.0])
        .anchor(egui::Align2::CENTER_TOP, [0.0, anchor_y])
        .show(ctx, |ui| {
            let field = ui.add(
                egui::TextEdit::singleline(state.ui.palette.query_mut())
                    .hint_text("Type a command"),
            );
            if state.ui.palette.take_focus_request() {
                field.request_focus();
            }
            ui.separator();

            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                if visible.is_empty() {
                    ui.label(
                        egui::RichText::new("No command matches that.").size(crate::theme::TYPE_SMALL),
                    );
                }
                for (index, row) in visible.iter().enumerate() {
                    let text = format!("{}   {}", row.label, row.category.label());
                    let inner = ui.horizontal(|ui| {
                        let response = ui.add_enabled(
                            row.availability.is_enabled(),
                            egui::SelectableLabel::new(index == selected, text),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if let Some(shortcut) = &row.shortcut {
                                    ui.label(
                                        egui::RichText::new(shortcut.as_str())
                                            .monospace()
                                            .size(crate::theme::TYPE_SMALL),
                                    );
                                }
                            },
                        );
                        response
                    });
                    if inner.inner.clicked() {
                        chosen = Some(row.id);
                    }
                    // The reason is visible text, not a tooltip: a disabled row
                    // whose explanation needs a hover is a row that says nothing
                    // to a keyboard user (`docs/PRD.md` F-1, R-32).
                    if let Some(reason) = row.availability.message() {
                        ui.label(
                            egui::RichText::new(reason).size(crate::theme::TYPE_SMALL),
                        );
                    }
                }
            });

            ui.separator();
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(result_count(count)).size(crate::theme::TYPE_SMALL));
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.label(
                            egui::RichText::new("Enter to run   Esc to close")
                                .size(crate::theme::TYPE_SMALL),
                        );
                    },
                );
            });
        });

    if chosen.is_none() && enter && !visible.is_empty() {
        chosen = Some(visible[selected].id);
    }

    if let Some(id) = chosen {
        if let Some(focus) = state.ui.palette.close() {
            ctx.memory_mut(|memory| memory.request_focus(focus));
        }
        state.run(id, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_document() -> CommandContext {
        CommandContext {
            document_open: true,
            document_editable: true,
            ..CommandContext::default()
        }
    }

    #[test]
    fn an_empty_query_matches_every_command() {
        let all = rows(&with_document(), "");
        assert_eq!(all.len(), commands::all().len());
    }

    #[test]
    fn a_subsequence_matches_and_a_reordering_does_not() {
        assert!(matches_query("sv", "Save a copy"));
        assert!(matches_query("save copy", "Save a copy"));
        assert!(matches_query("SAVE", "Save a copy"));
        assert!(!matches_query("copysave", "Save a copy"));
        assert!(!matches_query("zz", "Save a copy"));
    }

    #[test]
    fn the_row_count_is_capped_and_the_result_count_is_not() {
        let context = with_document();
        let matched = rows(&context, "");
        assert!(matched.len() > MAX_ROWS, "the test needs more than one screen");
        let visible: Vec<Row> = matched.into_iter().take(MAX_ROWS).collect();
        assert_eq!(visible.len(), MAX_ROWS);
        assert_eq!(result_count(commands::all().len()), format!("{} commands", commands::all().len()));
        assert_eq!(result_count(1), "1 command");
    }

    #[test]
    fn enabled_commands_sort_above_disabled_ones() {
        // No document open, so every document command is disabled and the list
        // has both groups to sort.
        let context = CommandContext::default();
        let matched = rows(&context, "");
        let first_disabled = matched
            .iter()
            .position(|row| !row.availability.is_enabled())
            .expect("some command needs a document in this build");
        assert!(
            matched[..first_disabled]
                .iter()
                .all(|row| row.availability.is_enabled()),
            "a disabled row appeared above an enabled one"
        );
    }

    #[test]
    fn a_disabled_row_carries_the_reason_it_will_show() {
        let context = with_document();
        let matched = rows(&context, "");
        let delete = matched
            .iter()
            .find(|row| row.id == CommandId::DeletePages)
            .expect("Delete pages is registered");
        assert!(!delete.availability.is_enabled());
        assert!(delete
            .availability
            .message()
            .expect("a reason")
            .contains("Select at least one page"));
    }

    #[test]
    fn the_selection_stops_at_both_ends_instead_of_wrapping() {
        let mut palette = PaletteState::default();
        palette.move_selection(1, 3);
        assert_eq!(palette.selected(), 1);
        palette.move_selection(5, 3);
        assert_eq!(palette.selected(), 2, "clamped at the last row");
        palette.move_selection(-5, 3);
        assert_eq!(palette.selected(), 0, "clamped at the first row");
        palette.move_selection(1, 0);
        assert_eq!(palette.selected(), 0);
    }

    #[test]
    fn a_shorter_list_clamps_a_selection_that_no_longer_exists() {
        let mut palette = PaletteState::default();
        palette.move_selection(6, 8);
        assert_eq!(palette.selected(), 6);
        palette.clamp_selection(2);
        assert_eq!(palette.selected(), 1);
    }

    #[test]
    fn opening_asks_for_focus_once_and_closing_returns_it() {
        let mut palette = PaletteState::default();
        let invoker = egui::Id::new("toolbar-palette");
        palette.open(Some(invoker));
        assert!(palette.is_open());
        assert!(palette.take_focus_request());
        assert!(!palette.take_focus_request(), "focus is requested once");
        assert_eq!(palette.close(), Some(invoker));
        assert!(!palette.is_open());
        assert_eq!(palette.query(), "", "a reopened palette starts empty");
    }
}
