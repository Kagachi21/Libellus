//! The full marks a write needs, kept outside the page plan.
//!
//! `DocumentModel` carries only a footprint per annotation: an `/NM` string and
//! a rectangle, because a 50-level undo stack must not clone every quad and
//! stroke on every edit. The footprint is enough for the plan's invariants, but
//! it is not enough to write a mark. This store holds the missing payload, keyed
//! by the same serial that `/NM` carries.
//!
//! A write resolves each footprint through this store. A footprint with no mark
//! is a refusal, never a skip: a save that silently omits one highlight is
//! indistinguishable to the user from a document that never had it.

use std::collections::BTreeMap;

use super::model::{Annotation, AnnotationId};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct AnnotationStore {
    by_id: BTreeMap<AnnotationId, Annotation>,
}

impl AnnotationStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a mark, replacing one with the same id.
    pub fn insert(&mut self, annotation: Annotation) -> Option<Annotation> {
        self.by_id.insert(annotation.id, annotation)
    }

    pub fn get(&self, id: AnnotationId) -> Option<&Annotation> {
        self.by_id.get(&id)
    }

    pub fn remove(&mut self, id: AnnotationId) -> Option<Annotation> {
        self.by_id.remove(&id)
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// Every stored mark, in serial order. The save path compares these against
    /// the plan's footprints to find marks the user deleted.
    pub fn iter(&self) -> impl Iterator<Item = &Annotation> {
        self.by_id.values()
    }

    /// The next serial no stored mark uses.
    ///
    /// Serial allocation lives here because the store is the authority on which
    /// serials exist. A caller that guessed from a mark's position in a page
    /// would reuse a serial after a reorder, and `/NM` replacement would then
    /// overwrite the wrong mark on save.
    pub fn next_id(&self) -> AnnotationId {
        self.next_id_after(0)
    }

    /// The next serial above both the store and `floor`.
    ///
    /// `floor` is for serials that were seen in a file but not adopted, such as
    /// a broken Libellus mark. They must still never be reused.
    pub fn next_id_after(&self, floor: u64) -> AnnotationId {
        let highest = self
            .by_id
            .keys()
            .next_back()
            .copied()
            .unwrap_or_default()
            .0;
        AnnotationId(highest.max(floor).saturating_add(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgb;
    use crate::geom::PdfRect;

    fn note(id: u64) -> Annotation {
        let mut annotation = Annotation::note(
            AnnotationId(id),
            PdfRect::new(0.0, 0.0, 20.0, 20.0),
            Default::default(),
        );
        annotation.colour = Rgb::RED;
        annotation
    }

    #[test]
    fn a_mark_is_found_by_its_serial() {
        let mut store = AnnotationStore::new();
        store.insert(note(7));
        assert_eq!(store.get(AnnotationId(7)).map(|mark| mark.colour), Some(Rgb::RED));
        assert!(store.get(AnnotationId(8)).is_none());
    }

    #[test]
    fn the_next_id_is_above_every_stored_serial() {
        let mut store = AnnotationStore::new();
        assert_eq!(store.next_id(), AnnotationId(1));
        store.insert(note(7));
        store.insert(note(2));
        assert_eq!(store.next_id(), AnnotationId(8));
    }

    #[test]
    fn a_seen_but_unadopted_serial_is_not_reused() {
        let store = AnnotationStore::new();
        assert_eq!(store.next_id_after(41), AnnotationId(42));
    }

    #[test]
    fn replacing_a_serial_keeps_one_mark() {
        let mut store = AnnotationStore::new();
        assert!(store.insert(note(7)).is_none());
        assert!(store.insert(note(7)).is_some());
        assert_eq!(store.len(), 1);
        assert!(store.remove(AnnotationId(7)).is_some());
        assert!(store.is_empty());
    }

    #[test]
    fn iteration_is_in_serial_order() {
        let mut store = AnnotationStore::new();
        store.insert(note(7));
        store.insert(note(2));
        let serials: Vec<u64> = store.iter().map(|mark| mark.id.0).collect();
        assert_eq!(serials, vec![2, 7]);
    }
}
