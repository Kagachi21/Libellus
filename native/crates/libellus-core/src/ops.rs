//! Plan operations.
//!
//! The invariant this module protects: **every operation takes `&DocumentModel`
//! and returns a new `DocumentModel`.** Nothing here mutates its input, ever.
//! That is what makes the undo stack a list of snapshots instead of a list of
//! inverse operations, and it is why a bug in an operation can never corrupt the
//! state the user is looking at — it can only produce a wrong new state, which
//! one undo discards.
//!
//! A second invariant: **an operation never removes a source.** An older undo
//! snapshot may still reference it (I6 in `native/docs/ARCHITECTURE.md` §3.1), so
//! `delete` drops pages and their annotations, and leaves `sources` alone.
//!
//! Rotation is always folded mod 360 through `Rotation::add`, so a page rotated
//! four times returns to `/Rotate 0` and a source page already at `R270` plus a
//! plan rotation of `R180` is `R90`, not `450`.

use std::collections::BTreeSet;

use crate::error::{CoreError, ErrorCode};
use crate::geom::Rotation;
use crate::job::Segment;
use crate::plan::{next_uid, AnnotMap, DocumentModel, PageEntry, Uid};
use crate::source::{SourceKey, SourceRef};

// ---------------------------------------------------------------------------
// Rotation
// ---------------------------------------------------------------------------

/// Adds `by` to every selected page's plan rotation, folded mod 360.
pub fn rotate(model: &DocumentModel, uids: &[Uid], by: Rotation) -> DocumentModel {
    let mut next = model.clone();
    for entry in next.pages.iter_mut() {
        if uids.contains(&entry.uid) {
            entry.rotation = entry.rotation.add(by);
        }
    }
    next
}

/// Sets every selected page's plan rotation to exactly `rotation`.
///
/// Used by "reset rotation" and by a numeric rotation field. `rotate` composes;
/// this replaces. Two functions because the difference is the bug: composing
/// where replacing was meant turns a `R90` page into `R180` on a second click.
pub fn set_rotation(model: &DocumentModel, uids: &[Uid], rotation: Rotation) -> DocumentModel {
    let mut next = model.clone();
    for entry in next.pages.iter_mut() {
        if uids.contains(&entry.uid) {
            entry.rotation = rotation;
        }
    }
    next
}

// ---------------------------------------------------------------------------
// Deletion
// ---------------------------------------------------------------------------

/// Removes the selected pages, and their annotations, keeping plan order.
///
/// Refuses to empty the plan. A document with zero pages is not a document, and
/// every later stage would have to special-case it; refusing at the operation is
/// cheaper and gives the UI something specific to say.
pub fn delete(model: &DocumentModel, uids: &[Uid]) -> Result<DocumentModel, CoreError> {
    let remaining: Vec<PageEntry> = model
        .pages
        .iter()
        .filter(|entry| !uids.contains(&entry.uid))
        .cloned()
        .collect();

    if remaining.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("Deleting these pages would leave the document with no pages.")
            .with_detail(format!(
                "pages={} selected={}",
                model.pages.len(),
                uids.len()
            )));
    }

    let mut next = model.clone();
    next.pages = remaining;
    for uid in uids {
        next.annots.remove(uid);
    }
    Ok(next)
}

// ---------------------------------------------------------------------------
// Duplication
// ---------------------------------------------------------------------------

/// Inserts a copy of every selected page immediately after the last selected
/// page, in plan order, and clones each page's annotations under the new `uid`.
///
/// "After the last selected page" is the behaviour the batch bar promises: the
/// copies appear where the user is looking, not at the end of a 500-page
/// document.
pub fn duplicate(model: &DocumentModel, uids: &[Uid]) -> DocumentModel {
    let mut next = model.clone();

    let last_selected = match next.pages.iter().rposition(|entry| uids.contains(&entry.uid)) {
        Some(index) => index,
        // Nothing selected is a no-op, not an error: a toolbar button that can be
        // clicked with an empty selection must not produce a failed job.
        None => return next,
    };

    let originals: Vec<PageEntry> = next
        .pages
        .iter()
        .filter(|entry| uids.contains(&entry.uid))
        .cloned()
        .collect();

    let mut copies: Vec<PageEntry> = Vec::with_capacity(originals.len());
    for original in &originals {
        copies.push(original.with_fresh_uid());
    }

    // Annotations follow their page. Cloned by value so editing the copy's
    // highlight cannot touch the original's.
    let mut cloned_annots: Vec<(Uid, Vec<crate::plan::AnnotFootprint>)> = Vec::new();
    for (original, copy) in originals.iter().zip(copies.iter()) {
        if let Some(list) = next.annots.get(&original.uid) {
            cloned_annots.push((copy.uid, list.clone()));
        }
    }
    for (uid, list) in cloned_annots {
        next.annots.insert(uid, list);
    }

    let tail = next.pages.split_off(last_selected + 1);
    next.pages.extend(copies);
    next.pages.extend(tail);
    next
}

// ---------------------------------------------------------------------------
// Reordering
// ---------------------------------------------------------------------------

/// Moves the selected pages so that the block starts at plan index `to`.
///
/// `to` is clamped into range, so a drag past the end inserts at the end rather
/// than failing. Selection order is preserved within the moved block, because the
/// user selected them in the order they appear, not in the order they clicked.
pub fn move_pages(model: &DocumentModel, uids: &[Uid], to: usize) -> DocumentModel {
    let mut next = model.clone();

    let selected: Vec<PageEntry> = next
        .pages
        .iter()
        .filter(|entry| uids.contains(&entry.uid))
        .cloned()
        .collect();
    if selected.is_empty() {
        return next;
    }

    let mut rest: Vec<PageEntry> = next
        .pages
        .iter()
        .filter(|entry| !uids.contains(&entry.uid))
        .cloned()
        .collect();

    let at = to.min(rest.len());
    let tail = rest.split_off(at);
    rest.extend(selected);
    rest.extend(tail);
    next.pages = rest;
    next
}

// ---------------------------------------------------------------------------
// Reversal
// ---------------------------------------------------------------------------

/// Reverses the selected pages where they stand.
///
/// `native/docs/ARCHITECTURE.md` §2.2 lists `reverse` among this module's
/// operations, and this is the plain reading of it: the selection keeps its span —
/// pages 2 to 4 of six stay pages 2 to 4 — and the entries inside that span swap
/// ends. Everything outside it keeps its position, because a reversal that also
/// moved the block would be [`move_pages`] under another name.
///
/// **Annotations are carried over untouched**, not reversed with their pages. The
/// map is keyed by `uid` and a `uid` does not move; a mark does not belong to a
/// different page because the page is now read in the opposite order.
///
/// A selection of one page, or of none, returns the model unchanged rather than an
/// error: this is a toolbar action and can be invoked with any selection.
pub fn reverse(model: &DocumentModel, uids: &[Uid]) -> DocumentModel {
    let mut next = model.clone();

    let positions: Vec<usize> = next
        .pages
        .iter()
        .enumerate()
        .filter(|(_, entry)| uids.contains(&entry.uid))
        .map(|(index, _)| index)
        .collect();

    if positions.len() < 2 {
        return next;
    }

    // The entries are collected first and written back reversed, so the immutable
    // borrow of `next.pages` ends before the first assignment. Swapping pairs from
    // both ends would be the other way to write it; this one reads as what it does.
    let selected: Vec<PageEntry> = positions
        .iter()
        .map(|index| next.pages[*index].clone())
        .collect();
    for (position, entry) in positions.iter().zip(selected.into_iter().rev()) {
        next.pages[*position] = entry;
    }

    next
}

// ---------------------------------------------------------------------------
// Extraction
// ---------------------------------------------------------------------------

/// Builds a new document from the selected pages, in plan order, with the
/// sources they actually use and the annotations they carry.
///
/// The source document is untouched: `extract` reads a plan, it does not write a
/// file. The caller decides the destination and the suggested name.
pub fn extract_subset(model: &DocumentModel, uids: &[Uid]) -> Result<DocumentModel, CoreError> {
    let pages: Vec<PageEntry> = model
        .pages
        .iter()
        .filter(|entry| uids.contains(&entry.uid))
        .cloned()
        .collect();

    if pages.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("No pages were selected to extract.")
            .with_detail("extract_subset received an empty selection"));
    }

    let mut used: BTreeSet<&SourceKey> = BTreeSet::new();
    for entry in &pages {
        used.insert(&entry.source_key);
    }

    let sources: Vec<SourceRef> = model
        .sources
        .iter()
        .filter(|source| used.contains(&source.key))
        .cloned()
        .collect();

    let mut annots = AnnotMap::new();
    for entry in &pages {
        if let Some(list) = model.annots.get(&entry.uid) {
            annots.insert(entry.uid, list.clone());
        }
    }

    let title = format!("{} - extract", model.display_title());

    Ok(DocumentModel {
        schema_version: crate::plan::MODEL_SCHEMA_VERSION,
        id: format!("{}-extract-{}", model.id, next_uid().raw()),
        title,
        sources,
        pages,
        metadata: model.metadata.clone(),
        annots,
        // A new document has not been saved anywhere yet, so its save point is
        // the empty history it starts with.
        save_point: 0,
        history_policy: model.history_policy,
    })
}

// ---------------------------------------------------------------------------
// Insertion
// ---------------------------------------------------------------------------

/// Inserts pages taken from other files at plan index `at`.
///
/// `new_sources` are the sources those pages come from; a source already present
/// in the model is not added twice, because the plan refers to a source by key
/// and a duplicate entry in `sources` would make `validate`'s index ambiguous.
pub fn insert_from(
    model: &DocumentModel,
    new_sources: &[SourceRef],
    entries: &[(SourceKey, u32)],
    at: usize,
) -> Result<DocumentModel, CoreError> {
    if entries.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("No pages were selected to insert.")
            .with_detail("insert_from received an empty page list"));
    }

    let mut next = model.clone();

    for source in new_sources {
        let already_present = next.sources.iter().any(|known| known.key == source.key);
        if !already_present {
            next.sources.push(source.clone());
        }
    }

    let known: BTreeSet<&SourceKey> = next.sources.iter().map(|source| &source.key).collect();
    let mut inserted: Vec<PageEntry> = Vec::with_capacity(entries.len());
    for (key, index) in entries {
        if !known.contains(key) {
            return Err(CoreError::new(ErrorCode::InvalidPlan)
                .with_message("A page to insert comes from a file this document does not list.")
                .with_detail(format!("key={}", key.as_str())));
        }
        inserted.push(PageEntry::new(next_uid(), key.clone(), *index, Rotation::R0));
    }

    let at = at.min(next.pages.len());
    let tail = next.pages.split_off(at);
    next.pages.extend(inserted);
    next.pages.extend(tail);
    Ok(next)
}

// ---------------------------------------------------------------------------
// Splitting
// ---------------------------------------------------------------------------

/// Produces one document per segment.
///
/// Segments are 1-based and inclusive, matching what the user types. A segment
/// that names a page the plan does not have is refused before anything is
/// written, so a split cannot produce three good files and one truncated one.
pub fn split_segments(
    model: &DocumentModel,
    segments: &[Segment],
) -> Result<Vec<DocumentModel>, CoreError> {
    if segments.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("No ranges were given, so the split would produce no files.")
            .with_detail("split_segments received an empty segment list"));
    }

    if segments.len() > crate::limits::MAX_SPLIT_FILES {
        return Err(CoreError::new(ErrorCode::TooLarge)
            .with_message(crate::limits::MAX_SPLIT_FILES_MESSAGE)
            .with_detail(format!("segments={}", segments.len())));
    }

    let total = model.pages.len() as u32;
    let mut outputs: Vec<DocumentModel> = Vec::with_capacity(segments.len());

    for (position, segment) in segments.iter().enumerate() {
        if segment.first == 0 {
            return Err(CoreError::new(ErrorCode::PageIndexOutOfRange)
                .with_message("Page numbers start at 1, and a range began at 0.")
                .with_detail(format!("segment={position} first=0")));
        }
        if segment.last < segment.first {
            return Err(CoreError::new(ErrorCode::PageIndexOutOfRange)
                .with_message("A range ended before it began.")
                .with_detail(format!(
                    "segment={position} first={} last={}",
                    segment.first, segment.last
                )));
        }
        if segment.last > total {
            return Err(CoreError::new(ErrorCode::PageIndexOutOfRange)
                .with_message(format!(
                    "A range asked for page {}, but the document has {total} page(s).",
                    segment.last
                ))
                .with_detail(format!(
                    "segment={position} last={} pages={total}",
                    segment.last
                )));
        }

        let from = (segment.first - 1) as usize;
        let to = segment.last as usize;
        let pages: Vec<PageEntry> = model.pages[from..to].to_vec();

        let mut used: BTreeSet<&SourceKey> = BTreeSet::new();
        for entry in &pages {
            used.insert(&entry.source_key);
        }
        let sources: Vec<SourceRef> = model
            .sources
            .iter()
            .filter(|source| used.contains(&source.key))
            .cloned()
            .collect();

        let mut annots = AnnotMap::new();
        for entry in &pages {
            if let Some(list) = model.annots.get(&entry.uid) {
                annots.insert(entry.uid, list.clone());
            }
        }

        let title = if segment.filename.is_empty() {
            format!("{} - {}:{}", model.display_title(), segment.first, segment.last)
        } else {
            crate::format::stem_of(std::path::Path::new(&segment.filename))
        };

        outputs.push(DocumentModel {
            schema_version: crate::plan::MODEL_SCHEMA_VERSION,
            id: format!("{}-split-{}", model.id, position + 1),
            title,
            sources,
            pages,
            metadata: model.metadata.clone(),
            annots,
            save_point: 0,
            history_policy: model.history_policy,
        });
    }

    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::identity;
    use std::path::PathBuf;

    fn source(path: &str, page_count: u32) -> SourceRef {
        SourceRef::new(
            SourceKey::of_path(&PathBuf::from(path)),
            PathBuf::from(path),
            page_count,
        )
    }

    fn three_pages() -> DocumentModel {
        identity(&[source("a.pdf", 3)])
    }

    #[test]
    fn every_operation_returns_a_new_value() {
        let model = three_pages();
        let before = model.clone();
        let uid = model.pages[0].uid;

        let _ = rotate(&model, &[uid], Rotation::R90);
        let _ = set_rotation(&model, &[uid], Rotation::R180);
        let _ = duplicate(&model, &[uid]);
        let _ = move_pages(&model, &[uid], 2);
        let _ = reverse(&model, &[uid]);
        let _ = delete(&model, &[uid]);
        let _ = extract_subset(&model, &[uid]);
        let _ = split_segments(
            &model,
            &[Segment::new(1, 1, "one.pdf"), Segment::new(2, 3, "rest.pdf")],
        );
        let _ = insert_from(
            &model,
            &[source("b.pdf", 2)],
            &[(SourceKey::of_path(&PathBuf::from("b.pdf")), 0)],
            1,
        );

        assert_eq!(model, before, "the input model was mutated");
    }

    #[test]
    fn delete_refuses_to_empty_the_plan() {
        let model = identity(&[source("one.pdf", 1)]);
        let result = delete(&model, &[model.pages[0].uid]);
        assert_eq!(
            result.err().map(|error| error.code),
            Some(ErrorCode::EmptyPlan)
        );
    }

    #[test]
    fn delete_keeps_every_source() {
        let model = identity(&[source("a.pdf", 2), source("b.pdf", 2)]);
        let victim = model.pages[0].uid;
        let after = delete(&model, &[victim]).expect("delete one page");
        assert_eq!(after.pages.len(), 3);
        assert_eq!(after.sources.len(), 2, "a source is never removed");
    }

    #[test]
    fn duplicate_inserts_after_the_last_selected_page() {
        let model = three_pages();
        let first = model.pages[0].uid;
        let third = model.pages[2].uid;
        let after = duplicate(&model, &[first, third]);

        assert_eq!(after.pages.len(), 5);
        // p0, p1, p2, copy(p0), copy(p2)
        assert_eq!(after.pages[3].source_index, 0);
        assert_eq!(after.pages[4].source_index, 2);
        assert_ne!(after.pages[3].uid, first);
        assert_ne!(after.pages[4].uid, third);
        assert_eq!(after.pages[1].uid, model.pages[1].uid);
    }

    #[test]
    fn duplicate_clones_the_annotation_entry_under_a_fresh_uid() {
        let mut model = three_pages();
        let uid = model.pages[0].uid;
        model.annots.insert(
            uid,
            vec![crate::plan::AnnotFootprint {
                id: "libellus:1".to_string(),
                rect: crate::geom::PdfRect::new(10.0, 10.0, 40.0, 20.0),
            }],
        );

        let after = duplicate(&model, &[uid]);
        let copy_uid = after.pages[1].uid;
        assert!(after.annots.contains_key(&uid), "the original kept its entry");
        assert!(after.annots.contains_key(&copy_uid), "the copy has its own entry");
        assert_eq!(after.annots[&copy_uid].len(), 1);
        assert_eq!(after.annots[&copy_uid][0].id, "libellus:1");
    }

    #[test]
    fn rotation_folds_mod_360() {
        let mut model = three_pages();
        let uid = model.pages[0].uid;
        model.pages[0].rotation = Rotation::R270;

        let once = rotate(&model, &[uid], Rotation::R180);
        assert_eq!(once.pages[0].rotation, Rotation::R90);

        let mut acc = model.clone();
        for _ in 0..4 {
            acc = rotate(&acc, &[uid], Rotation::R90);
        }
        assert_eq!(acc.pages[0].rotation, Rotation::R270);
    }

    #[test]
    fn move_pages_keeps_the_block_order_and_clamps_the_target() {
        let model = identity(&[source("a.pdf", 5)]);
        let moved: Vec<Uid> = vec![model.pages[0].uid, model.pages[1].uid];

        let after = move_pages(&model, &moved, 2);
        assert_eq!(after.pages.len(), 5);
        assert_eq!(after.pages[2].uid, moved[0]);
        assert_eq!(after.pages[3].uid, moved[1]);

        let past_end = move_pages(&model, &moved, 99);
        assert_eq!(past_end.pages.len(), 5);
        assert_eq!(past_end.pages[3].uid, moved[0]);
    }

    #[test]
    fn reverse_swaps_the_selection_where_it_stands() {
        let mut model = identity(&[source("a.pdf", 6)]);
        // `next_uid` is process-global and monotonic, so a test cannot assume the
        // plan it just built holds 1..=6. The identities are stamped here so the
        // expected order below is a fact rather than a function of test order.
        for (index, entry) in model.pages.iter_mut().enumerate() {
            entry.uid = Uid::from_raw(index as u64 + 1);
        }
        let before = model.clone();

        // Pages 2, 3 and 4 of six, by identity.
        let after = reverse(
            &model,
            &[Uid::from_raw(2), Uid::from_raw(3), Uid::from_raw(4)],
        );

        let uids: Vec<u64> = after.pages.iter().map(|entry| entry.uid.raw()).collect();
        assert_eq!(uids, vec![1, 4, 3, 2, 5, 6]);
        assert_eq!(after.pages.len(), 6, "a reversal removes nothing");
        assert_eq!(model, before, "the input model was mutated");
    }

    #[test]
    fn reverse_keeps_each_page_on_its_own_annotations() {
        let mut model = three_pages();
        let second = model.pages[1].uid;
        model.annots.insert(
            second,
            vec![crate::plan::AnnotFootprint {
                id: "libellus:2".to_string(),
                rect: crate::geom::PdfRect::new(5.0, 5.0, 25.0, 15.0),
            }],
        );

        // Reversing the first two pages moves the annotated page from index 1 to
        // index 0. The map is keyed by identity and is not reversed with it.
        let after = reverse(&model, &[model.pages[0].uid, second]);
        assert_eq!(after.pages[0].uid, second);
        assert_eq!(after.annots.len(), 1);
        assert_eq!(after.annots[&second][0].id, "libellus:2");
        assert!(after.validate().is_ok());
    }

    #[test]
    fn reverse_of_one_page_or_none_changes_nothing() {
        let model = three_pages();
        let uid = model.pages[1].uid;
        assert_eq!(reverse(&model, &[uid]), model);
        assert_eq!(reverse(&model, &[]), model);
    }

    #[test]
    fn extract_keeps_only_the_sources_it_uses() {
        let model = identity(&[source("a.pdf", 2), source("b.pdf", 2)]);
        let only_b = model.pages[3].uid;
        let extracted = extract_subset(&model, &[only_b]).expect("extract");

        assert_eq!(extracted.pages.len(), 1);
        assert_eq!(extracted.sources.len(), 1);
        assert!(extracted.validate().is_ok());
    }

    #[test]
    fn split_produces_one_document_per_segment() {
        let model = identity(&[source("a.pdf", 5)]);
        let outputs = split_segments(
            &model,
            &[
                Segment::new(1, 2, "a_1-2.pdf"),
                Segment::new(3, 5, "a_3-5.pdf"),
            ],
        )
        .expect("split");

        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].pages.len(), 2);
        assert_eq!(outputs[1].pages.len(), 3);
        assert_eq!(outputs[0].title, "a_1-2");
        for output in &outputs {
            assert!(output.validate().is_ok());
        }
    }

    #[test]
    fn split_refuses_a_range_past_the_end() {
        let model = identity(&[source("a.pdf", 2)]);
        let result = split_segments(&model, &[Segment::new(1, 5, "a.pdf")]);
        assert_eq!(
            result.err().map(|error| error.code),
            Some(ErrorCode::PageIndexOutOfRange)
        );
    }

    #[test]
    fn insert_from_adds_the_source_once() {
        let model = three_pages();
        let other = source("b.pdf", 2);
        let key = other.key.clone();
        let after = insert_from(&model, &[other], &[(key.clone(), 1)], 0).expect("insert");

        assert_eq!(after.pages.len(), 4);
        assert_eq!(after.sources.len(), 2);
        assert_eq!(after.pages[0].source_index, 1);
        assert!(after.validate().is_ok());

        let again = insert_from(&after, &[source("b.pdf", 2)], &[(key, 0)], 0).expect("insert");
        assert_eq!(again.sources.len(), 2, "the same key is not listed twice");
    }
}
