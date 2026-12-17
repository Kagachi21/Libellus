//! Keyboard reachability: the focus order, and the caption a control is labelled
//! by.
//!
//! **No accessibility tree is claimed.** `native/docs/PLAN.md` T-33 names the
//! fallback for AccessKit wiring — "ship without the accessibility tree; keyboard
//! reachability still meets G-1, with no parity claim" — and that is the branch
//! taken here. PRD v1.1 §2 already refuses the parity claim for the same reason:
//! AccessKit's platform coverage is partial, and a partial tree that announces
//! half a window is worse than a documented absence. `README.md` states it, and
//! `native/docs/ACCESSIBILITY.md` records what the keyboard can actually reach.
//!
//! What is here instead is the part that does not depend on a platform API: the
//! order focus moves in, written down once so a new control has an obvious place
//! to go, and a caption helper so a field is never a bare box.

// The tab order is a record rather than a mechanism: egui derives the actual order
// from widget placement, so nothing reads this table at run time. It is read by the
// test below and by `native/docs/ACCESSIBILITY.md`, and a table that is deleted
// because the compiler cannot see its reader is a table nobody writes down again.
#![allow(dead_code)]

use eframe::egui;

/// One stop in the tab order.
pub struct FocusStop {
    /// A stable name for the stop, used by tests and by the record in
    /// `native/docs/ACCESSIBILITY.md`. Not an egui `Id`: the widget that owns the
    /// stop decides its own id, and two of them change with the open document.
    pub id: &'static str,
    /// What the stop is, in the words the interface uses for it.
    pub label: &'static str,
}

/// The tab order, in the order a keyboard user meets it.
///
/// Top to bottom through the shell, then the overlays, because that is the order
/// the eye reads the window and a focus order that disagrees with the layout is
/// the first thing a keyboard-only user notices. The canvas is a stop even when it
/// is empty: a region the keyboard cannot reach is a region the keyboard cannot
/// tell you about.
pub const FOCUS_ORDER: [FocusStop; 6] = [
    FocusStop {
        id: "tab-strip",
        label: "Document tabs",
    },
    FocusStop {
        id: "toolbar",
        label: "Toolbar",
    },
    FocusStop {
        id: "canvas",
        label: "Document canvas",
    },
    FocusStop {
        id: "status-bar",
        label: "Status bar",
    },
    FocusStop {
        id: "palette-input",
        label: "Command palette search field",
    },
    FocusStop {
        id: "palette-results",
        label: "Command palette results",
    },
];

/// Draws a caption above a control and returns it.
///
/// The caption is the control's accessible name as far as this build is
/// concerned, which is why it is drawn rather than hidden: a label only a screen
/// reader can see is a label nobody proof-reads, and the caption is also the only
/// thing telling a sighted keyboard user what the field below it is for.
pub fn describe(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(egui::RichText::new(text).size(crate::theme::TYPE_SMALL))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_focus_stop_is_named_once_and_described() {
        let mut seen = HashSet::new();
        for stop in FOCUS_ORDER {
            assert!(!stop.id.is_empty());
            assert!(!stop.label.is_empty(), "{} has no label", stop.id);
            assert!(
                seen.insert(stop.id),
                "{} appears twice in the tab order",
                stop.id
            );
        }
    }

    #[test]
    fn the_tab_strip_is_the_first_stop_and_the_status_bar_precedes_the_overlays() {
        // The order is the contract: a shell that puts the canvas before the tab
        // strip has the keyboard walking the window backwards.
        assert_eq!(FOCUS_ORDER[0].id, "tab-strip");
        let canvas = FOCUS_ORDER.iter().position(|s| s.id == "canvas").unwrap();
        let status = FOCUS_ORDER.iter().position(|s| s.id == "status-bar").unwrap();
        let palette = FOCUS_ORDER
            .iter()
            .position(|s| s.id == "palette-input")
            .unwrap();
        assert!(canvas < status);
        assert!(status < palette, "overlays come after the shell");
    }
}
