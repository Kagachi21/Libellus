//! Undo and redo over whole-plan snapshots.
//!
//! The invariant this module protects: **dirty is derived, never stored.** A
//! document is dirty exactly when the current snapshot is not the snapshot that
//! was last written. That is why undo past a save re-marks dirty and redo back to
//! it clears the marker without anybody having to maintain a flag: the position
//! relative to the save point *is* the flag.
//!
//! Snapshots rather than inverse operations, because every operation in `ops`
//! already returns a new model and a `PageEntry` is four fields. Fifty snapshots
//! of a 1000-page plan is about 2 MB (`native/docs/ARCHITECTURE.md` §9), which is a
//! rounding error next to one page texture, and it makes an operation that is
//! wrong merely wrong rather than corrupting.
//!
//! When the oldest snapshot falls off the end of the 50-level cap, the save point
//! becomes unreachable. `save_point` is therefore an `Option`: `None` means "the
//! saved state can no longer be returned to", which reads as permanently dirty
//! and is the honest answer.

use crate::limits;
use crate::plan::DocumentModel;

/// The undo stack.
#[derive(Debug, Clone)]
pub struct History {
    /// `states[0]` is the oldest snapshot; `states[cursor]` is the current one.
    states: Vec<DocumentModel>,
    cursor: usize,
    save_point: Option<usize>,
    capacity: usize,
}

impl History {
    /// A history holding `initial` as its only state, clean at the save point.
    pub fn new(initial: DocumentModel) -> Self {
        Self::with_capacity(initial, limits::MAX_UNDO_DEPTH)
    }

    /// A history with an explicit cap. A cap of 0 is treated as 1: a history that
    /// cannot hold the current state cannot answer `current()`.
    pub fn with_capacity(initial: DocumentModel, capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            states: vec![initial],
            cursor: 0,
            save_point: Some(0),
            capacity,
        }
    }

    /// The current state.
    pub fn current(&self) -> &DocumentModel {
        // `states` is never empty — `with_capacity` seeds it with one snapshot and
        // `push` only grows it — and `cursor` is only ever set to `len - 1` or
        // moved by one inside the bounds. Both facts are established in this
        // module and nowhere else, which is why the index is safe here and why
        // this is the only indexing in the file.
        &self.states[self.cursor]
    }

    /// Records a new state and discards any redo branch.
    ///
    /// Truncating the redo branch is what makes undo/redo linear: after an undo,
    /// making a change abandons the future that was undone, which is what every
    /// editor does and what the user expects.
    pub fn push(&mut self, next: DocumentModel) {
        self.states.truncate(self.cursor + 1);
        self.states.push(next);
        self.cursor = self.states.len() - 1;

        let max_states = self.capacity + 1;
        while self.states.len() > max_states {
            self.states.remove(0);
            self.cursor = self.cursor.saturating_sub(1);
            self.save_point = match self.save_point {
                Some(point) if point > 0 => Some(point - 1),
                // The saved state has just been discarded, so it can never be the
                // current state again. Permanently dirty is the honest reading.
                _ => None,
            };
        }
    }

    /// Steps back one state. `None` when already at the oldest.
    pub fn undo(&mut self) -> Option<&DocumentModel> {
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        self.states.get(self.cursor)
    }

    /// Steps forward one state. `None` when already at the newest.
    pub fn redo(&mut self) -> Option<&DocumentModel> {
        if self.cursor + 1 >= self.states.len() {
            return None;
        }
        self.cursor += 1;
        self.states.get(self.cursor)
    }

    /// True when there is something to undo.
    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    /// True when there is something to redo.
    pub fn can_redo(&self) -> bool {
        self.cursor + 1 < self.states.len()
    }

    /// True when the current state differs from the last written one.
    pub fn dirty(&self) -> bool {
        self.save_point != Some(self.cursor)
    }

    /// Marks the current state as the written one.
    pub fn mark_saved(&mut self) {
        self.save_point = Some(self.cursor);
    }

    /// The index of the saved state, when it is still reachable.
    pub fn save_point(&self) -> Option<usize> {
        self.save_point
    }

    /// The current index.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// How many states are held, which is at most `levels() + 1`.
    pub fn depth(&self) -> usize {
        self.states.len()
    }

    /// The undo levels this history is configured to hold.
    pub fn levels(&self) -> usize {
        self.capacity
    }

    /// How many undo steps are available right now.
    pub fn undo_steps(&self) -> usize {
        self.cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rotation;
    use crate::ops;
    use crate::plan::identity;
    use crate::source::{SourceKey, SourceRef};
    use std::path::PathBuf;

    fn model() -> DocumentModel {
        let path = PathBuf::from("a.pdf");
        let source = SourceRef::new(SourceKey::of_path(&path), path, 3);
        identity(&[source])
    }

    fn rotate_once(history: &History) -> DocumentModel {
        let uid = history.current().pages[0].uid;
        ops::rotate(history.current(), &[uid], Rotation::R90)
    }

    #[test]
    fn a_new_history_is_clean_and_cannot_undo() {
        let history = History::new(model());
        assert!(!history.dirty());
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.depth(), 1);
    }

    #[test]
    fn undo_past_the_save_point_marks_dirty_and_redo_clears_it() {
        let mut history = History::new(model());
        let first = rotate_once(&history);
        history.push(first);
        history.mark_saved();
        assert!(!history.dirty());

        let second = rotate_once(&history);
        history.push(second);
        assert!(history.dirty());

        let back = history.undo().cloned();
        assert!(back.is_some());
        assert!(!history.dirty(), "back at the save point");

        let further = history.undo().cloned();
        assert!(further.is_some());
        assert!(history.dirty(), "past the save point");

        let forward = history.redo().cloned();
        assert!(forward.is_some());
        assert!(!history.dirty(), "redo back to the save point");
    }

    #[test]
    fn fifty_levels_are_held_and_the_oldest_is_dropped() {
        let mut history = History::new(model());
        for _ in 0..80 {
            let next = rotate_once(&history);
            history.push(next);
        }

        assert_eq!(history.levels(), limits::MAX_UNDO_DEPTH);
        assert!(history.depth() <= limits::MAX_UNDO_DEPTH + 1);

        let mut steps = 0usize;
        while history.can_undo() {
            let _ = history.undo();
            steps += 1;
        }
        assert_eq!(steps, limits::MAX_UNDO_DEPTH);
    }

    #[test]
    fn pushing_after_an_undo_discards_the_redo_branch() {
        let mut history = History::new(model());
        let first = rotate_once(&history);
        history.push(first);
        let second = rotate_once(&history);
        history.push(second);
        assert!(!history.can_redo(), "a push discards nothing to redo");

        let _ = history.undo();
        assert!(history.can_redo());

        let replacement = rotate_once(&history);
        history.push(replacement);
        assert!(!history.can_redo(), "the undone future was abandoned");
    }

    #[test]
    fn losing_the_saved_state_reads_as_permanently_dirty() {
        let mut history = History::with_capacity(model(), 2);
        // The initial state is the save point; push past the cap until it is gone.
        for _ in 0..5 {
            let next = rotate_once(&history);
            history.push(next);
        }
        assert_eq!(history.save_point(), None);
        assert!(history.dirty());
    }
}
