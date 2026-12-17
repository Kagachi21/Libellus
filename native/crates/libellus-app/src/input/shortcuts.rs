//! The key bindings, and the words that name them.
//!
//! One table, keyed by a `ShortcutId` that `input/commands.rs` refers to. The
//! split is deliberate: the command registry says what the product *does*, this
//! file says which chord *does it*, and the shortcut sheet joins the two. A
//! registry that carried its own chords would be a second table the sheet could
//! disagree with, and `docs/PRD.md` F-3 is explicit that the sheet is generated
//! from the live bindings rather than from a hardcoded duplicate list.
//!
//! Two bindings may share a chord. `Ctrl+R` and `Ctrl+Shift+R` rotate the view in
//! Pages mode and the selected pages in Organize mode (`docs/PRD.md` §7.2 and
//! §7.3), so the same chord names two commands and dispatch takes the first one
//! that is enabled. That is why `input/keyboard.rs` scans the registry in order
//! instead of looking a chord up in a map.
//!
//! `Mod` is egui's `Modifiers::COMMAND`, which is ctrl on Windows and Linux and
//! the command key on macOS. The label is resolved the same way, so a sheet that
//! says "Ctrl+S" on Windows says "Cmd+S" on a Mac without a second table.

use eframe::egui;

/// One command's chord, or one of several for a command that has more than one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutId {
    Open,
    Save,
    SaveCopy,
    CloseTab,
    Quit,
    Undo,
    Redo,
    ZoomIn,
    ZoomOut,
    ZoomFitWidth,
    RotateViewClockwise,
    RotateViewCounterClockwise,
    RotatePageClockwise,
    RotatePageCounterClockwise,
    DeletePages,
    DuplicatePages,
    ExtractPages,
    Search,
    Palette,
    Shortcuts,
    Settings,
    NextTab,
    PreviousTab,
}

impl ShortcutId {
    /// Every id, so a test can assert each one is bound.
    #[allow(dead_code)]
    pub const ALL: [ShortcutId; 23] = [
        ShortcutId::Open,
        ShortcutId::Save,
        ShortcutId::SaveCopy,
        ShortcutId::CloseTab,
        ShortcutId::Quit,
        ShortcutId::Undo,
        ShortcutId::Redo,
        ShortcutId::ZoomIn,
        ShortcutId::ZoomOut,
        ShortcutId::ZoomFitWidth,
        ShortcutId::RotateViewClockwise,
        ShortcutId::RotateViewCounterClockwise,
        ShortcutId::RotatePageClockwise,
        ShortcutId::RotatePageCounterClockwise,
        ShortcutId::DeletePages,
        ShortcutId::DuplicatePages,
        ShortcutId::ExtractPages,
        ShortcutId::Search,
        ShortcutId::Palette,
        ShortcutId::Shortcuts,
        ShortcutId::Settings,
        ShortcutId::NextTab,
        ShortcutId::PreviousTab,
    ];
}

/// A key and the modifiers held with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub key: egui::Key,
    pub modifiers: egui::Modifiers,
    /// The key's name as a person reads it. Carried rather than derived because
    /// `Key`'s own `Debug` name is not a label: it prints `Num0` and `Slash`,
    /// which a shortcut sheet must not.
    pub key_label: &'static str,
}

impl Chord {
    /// `Mod` plus a key.
    pub const fn command(key: egui::Key, key_label: &'static str) -> Chord {
        Chord {
            key,
            modifiers: egui::Modifiers::COMMAND,
            key_label,
        }
    }

    /// `Mod+Shift` plus a key.
    pub const fn command_shift(key: egui::Key, key_label: &'static str) -> Chord {
        Chord {
            key,
            modifiers: egui::Modifiers {
                shift: true,
                ..egui::Modifiers::COMMAND
            },
            key_label,
        }
    }

    /// A key with no modifier, for Delete.
    pub const fn plain(key: egui::Key, key_label: &'static str) -> Chord {
        Chord {
            key,
            modifiers: egui::Modifiers::NONE,
            key_label,
        }
    }

    /// Whether this chord has the `Mod` key in it, which is what lets a shortcut
    /// reach the app while a text field has focus.
    pub fn has_command(&self) -> bool {
        self.modifiers.command
    }

    /// Whether this chord is the one in `input`.
    ///
    /// Compared field by field rather than by `==` on `Modifiers`: egui's value
    /// also carries `mac_cmd`, and a Mac reports both `mac_cmd` and `command` for
    /// the same physical key, so a structural comparison would fail on exactly the
    /// platform this is meant to work on.
    pub fn matches(&self, key: egui::Key, modifiers: egui::Modifiers) -> bool {
        key == self.key
            && modifiers.alt == self.modifiers.alt
            && modifiers.shift == self.modifiers.shift
            && modifiers.command == self.modifiers.command
    }

    /// Whether this chord was pressed in this frame.
    pub fn pressed(&self, input: &egui::InputState) -> bool {
        input.key_pressed(self.key) && self.matches(self.key, input.modifiers)
    }

    /// The chord as a person reads it: "Ctrl+Shift+S", "Delete".
    pub fn label(&self) -> String {
        let mut text = String::new();
        if self.modifiers.command {
            text.push_str(mod_label());
            text.push('+');
        }
        if self.modifiers.alt {
            text.push_str("Alt+");
        }
        if self.modifiers.shift {
            text.push_str("Shift+");
        }
        text.push_str(self.key_label);
        text
    }
}

/// What the `Mod` key is called on this platform.
pub fn mod_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    }
}

/// One row of the binding table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub id: ShortcutId,
    pub chord: Chord,
}

impl Binding {
    const fn new(id: ShortcutId, chord: Chord) -> Self {
        Self { id, chord }
    }
}

/// Every default binding.
///
/// The chords are `docs/PRD.md` §7.1-§7.3's, plus three that the PRD implies rather
/// than spells out: the rotate pair is bound twice because the same chord means the
/// view in Pages mode and the pages in Organize, `Shortcuts` answers to both
/// `Ctrl+/` and `F1`, and zoom-in takes `Ctrl+=` as well as `Ctrl++` because the
/// plus key needs Shift on most layouts.
///
/// A `static` rather than a `const`, so `chords` can hand out references into it.
/// A `const` array is a value, and borrowing one yields a reference into a
/// temporary that dies at the end of the expression.
pub static BINDINGS: [Binding; 25] = [
    Binding::new(ShortcutId::Open, Chord::command(egui::Key::O, "O")),
    Binding::new(ShortcutId::Save, Chord::command(egui::Key::S, "S")),
    Binding::new(ShortcutId::SaveCopy, Chord::command_shift(egui::Key::S, "S")),
    Binding::new(ShortcutId::CloseTab, Chord::command(egui::Key::W, "W")),
    Binding::new(ShortcutId::Quit, Chord::command(egui::Key::Q, "Q")),
    Binding::new(ShortcutId::Undo, Chord::command(egui::Key::Z, "Z")),
    Binding::new(ShortcutId::Redo, Chord::command_shift(egui::Key::Z, "Z")),
    Binding::new(ShortcutId::ZoomIn, Chord::command(egui::Key::Plus, "+")),
    // The second way to zoom in, because `Ctrl++` needs Shift on most layouts and
    // a chord with Shift is a different chord. Without this, B-4's keyboard path
    // works only on a keyboard with a dedicated plus key.
    Binding::new(ShortcutId::ZoomIn, Chord::command(egui::Key::Equals, "=")),
    Binding::new(ShortcutId::ZoomOut, Chord::command(egui::Key::Minus, "-")),
    Binding::new(ShortcutId::ZoomFitWidth, Chord::command(egui::Key::Num0, "0")),
    Binding::new(
        ShortcutId::RotateViewClockwise,
        Chord::command_shift(egui::Key::R, "R"),
    ),
    Binding::new(
        ShortcutId::RotateViewCounterClockwise,
        Chord::command(egui::Key::R, "R"),
    ),
    Binding::new(
        ShortcutId::RotatePageClockwise,
        Chord::command_shift(egui::Key::R, "R"),
    ),
    Binding::new(
        ShortcutId::RotatePageCounterClockwise,
        Chord::command(egui::Key::R, "R"),
    ),
    Binding::new(ShortcutId::DeletePages, Chord::plain(egui::Key::Delete, "Delete")),
    Binding::new(ShortcutId::DuplicatePages, Chord::command(egui::Key::D, "D")),
    Binding::new(ShortcutId::ExtractPages, Chord::command(egui::Key::E, "E")),
    Binding::new(ShortcutId::Search, Chord::command(egui::Key::F, "F")),
    Binding::new(ShortcutId::Palette, Chord::command(egui::Key::K, "K")),
    Binding::new(ShortcutId::Shortcuts, Chord::command(egui::Key::Slash, "/")),
    Binding::new(ShortcutId::Shortcuts, Chord::plain(egui::Key::F1, "F1")),
    Binding::new(ShortcutId::Settings, Chord::command(egui::Key::Comma, ",")),
    Binding::new(ShortcutId::NextTab, Chord::command(egui::Key::Tab, "Tab")),
    Binding::new(
        ShortcutId::PreviousTab,
        Chord::command_shift(egui::Key::Tab, "Tab"),
    ),
];

/// The chords bound to `id`, in table order.
pub fn chords(id: ShortcutId) -> impl Iterator<Item = &'static Chord> {
    BINDINGS.iter().filter(move |binding| binding.id == id).map(|binding| &binding.chord)
}

/// The label for every chord bound to `id`, joined the way a sheet shows them.
///
/// An unbound id yields an empty string rather than a placeholder, because the
/// only caller that can see one is the sheet, and a sheet that prints "Ctrl+?"
/// for a missing binding is a sheet claiming a key that does nothing. A test
/// below asserts no id is unbound.
pub fn label(id: ShortcutId) -> String {
    let labels: Vec<String> = chords(id).map(|chord| chord.label()).collect();
    labels.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn every_shortcut_id_is_bound_at_least_once() {
        for id in ShortcutId::ALL {
            assert!(
                chords(id).next().is_some(),
                "{id:?} has no binding, so its sheet row would be blank"
            );
        }
    }

    #[test]
    fn every_binding_names_a_shortcut_that_exists_and_has_a_label() {
        for binding in BINDINGS {
            assert!(ShortcutId::ALL.contains(&binding.id));
            assert!(!binding.chord.key_label.is_empty());
            assert!(!binding.chord.label().is_empty());
        }
    }

    #[test]
    fn a_letter_chord_is_labelled_with_its_own_key() {
        // Catches a typo where the key and the label drift apart, which is the one
        // failure a reader cannot see: the sheet would say Ctrl+D and the binding
        // would fire on E.
        for binding in BINDINGS {
            let debug = format!("{:?}", binding.chord.key);
            if debug.len() == 1 && debug.chars().all(|c| c.is_ascii_uppercase()) {
                assert_eq!(
                    binding.chord.key_label.to_ascii_uppercase(),
                    debug,
                    "label and key disagree for {:?}",
                    binding.id
                );
            }
        }
    }

    #[test]
    fn only_the_rotate_pair_shares_a_chord() {
        // The one deliberate duplicate. Any other means two commands claim one
        // key and only the earlier one can ever fire.
        let mut seen: HashMap<(String, bool, bool, bool), Vec<ShortcutId>> = HashMap::new();
        for binding in BINDINGS.iter() {
            let chord = binding.chord;
            let key = (
                format!("{:?}", chord.key),
                chord.modifiers.command,
                chord.modifiers.shift,
                chord.modifiers.alt,
            );
            seen.entry(key).or_default().push(binding.id);
        }

        let shared: Vec<&Vec<ShortcutId>> = seen.values().filter(|ids| ids.len() > 1).collect();
        assert_eq!(shared.len(), 2, "the rotate pair shares two chords");
        for ids in shared {
            assert_eq!(ids.len(), 2);
            assert!(
                ids.contains(&ShortcutId::RotateViewClockwise)
                    || ids.contains(&ShortcutId::RotateViewCounterClockwise),
                "the shared chord must be one of the rotate pair, found {ids:?}"
            );
        }
    }

    #[test]
    fn the_palette_is_mod_k_and_the_sheet_answers_to_two_chords() {
        let palette = chords(ShortcutId::Palette).next().expect("bound");
        assert_eq!(palette.key, egui::Key::K);
        assert!(palette.has_command());

        let sheet = label(ShortcutId::Shortcuts);
        assert!(sheet.contains("F1"));
        assert!(sheet.contains('/'));
    }

    #[test]
    fn a_chord_matches_only_the_modifiers_it_names() {
        let chord = Chord::command(egui::Key::S, "S");
        assert!(chord.matches(egui::Key::S, egui::Modifiers::COMMAND));
        assert!(!chord.matches(egui::Key::S, egui::Modifiers::NONE));
        assert!(!chord.matches(
            egui::Key::S,
            egui::Modifiers {
                shift: true,
                ..egui::Modifiers::COMMAND
            }
        ));
        assert!(!chord.matches(egui::Key::O, egui::Modifiers::COMMAND));
    }

    #[test]
    fn a_bare_key_does_not_claim_the_mod_key() {
        let delete = Chord::plain(egui::Key::Delete, "Delete");
        assert!(!delete.has_command());
        assert_eq!(delete.label(), "Delete");
    }
}
