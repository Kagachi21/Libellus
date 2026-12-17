//! The invariants the whole product depends on, asserted with no display, no
//! network and no native library.
//!
//! Every test here is written to fail loudly on the specific defect it guards,
//! because these are the invariants every later batch inherits. A wrong answer in
//! this file is a wrong answer in the writer, the viewer and the CLI at once.

use std::path::PathBuf;

use libellus_core::error::ErrorCode;
use libellus_core::geom::{PdfRect, Rotation};
use libellus_core::history::History;
use libellus_core::job::Segment;
use libellus_core::limits;
use libellus_core::ops;
use libellus_core::plan::{
    identity, AnnotFootprint, DocumentModel, HistoryPolicy, MetadataDraft, Uid,
};
use libellus_core::session::Session;
use libellus_core::source::{SourceKey, SourceRef};

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

fn source(path: &str, page_count: u32) -> SourceRef {
    let path_buf = PathBuf::from(path);
    SourceRef::new(
        SourceKey::of_path(&path_buf),
        path_buf,
        page_count,
    )
}

/// A three-page document from one source. The identity plan, which is the only
/// way a session starts.
fn three_pages() -> DocumentModel {
    identity(&[source("a.pdf", 3)])
}

fn code_of(model: &DocumentModel) -> Option<ErrorCode> {
    model.validate().err().map(|error| error.code)
}

// ---------------------------------------------------------------------------
// The eight invariants of `native/docs/ARCHITECTURE.md` §3.1
// ---------------------------------------------------------------------------

#[test]
fn a_valid_plan_passes_every_invariant() {
    let model = three_pages();
    assert!(model.validate().is_ok(), "{:?}", model.validate().err());
    assert_eq!(model.pages.len(), 3);
    assert_eq!(model.sources.len(), 1);
}

#[test]
fn i1_an_empty_plan_is_refused() {
    let mut model = three_pages();
    model.pages.clear();
    assert_eq!(code_of(&model), Some(ErrorCode::EmptyPlan));
}

#[test]
fn i2_a_page_must_name_a_source_the_model_lists() {
    let mut model = three_pages();
    model.pages[0].source_key = SourceKey::of_path(&PathBuf::from("elsewhere.pdf"));
    assert_eq!(code_of(&model), Some(ErrorCode::InvalidPlan));
}

#[test]
fn i3_a_page_index_must_exist_in_its_source() {
    let mut model = three_pages();
    // The source has three pages, so 0, 1 and 2 are valid and 3 is not.
    assert!(model.pages[2].source_index == 2);
    model.pages[2].source_index = 3;
    assert_eq!(code_of(&model), Some(ErrorCode::PageIndexOutOfRange));
}

#[test]
fn i4_rotation_cannot_hold_a_fifth_value() {
    // I4 is not a runtime check: it holds because the type has four values and no
    // other constructor. Asserting it here means a later refactor that widens the
    // type fails this test rather than the invariant.
    assert_eq!(Rotation::ALL_VALUES.len(), 4);
    assert!(Rotation::try_from(45_u16).is_err());
    for (index, rotation) in Rotation::ALL_VALUES.iter().enumerate() {
        assert_eq!(rotation.degrees() as usize, index * 90);
    }
}

#[test]
fn i5_two_pages_may_not_share_a_uid() {
    let mut model = three_pages();
    let duplicate = model.pages[0].uid;
    model.pages[1].uid = duplicate;
    assert_eq!(code_of(&model), Some(ErrorCode::InvalidPlan));
}

#[test]
fn i6_no_operation_removes_a_source() {
    // I6 is enforced by `ops` rather than by `validate`, because an older undo
    // snapshot may still reference a source the current plan does not use.
    let model = identity(&[source("a.pdf", 2), source("b.pdf", 2)]);
    let only_a: Vec<Uid> = vec![model.pages[0].uid, model.pages[1].uid];

    let after_delete = ops::delete(&model, &only_a).expect("delete two pages");
    assert_eq!(after_delete.pages.len(), 2);
    assert_eq!(after_delete.sources.len(), 2, "delete kept both sources");

    let extracted = ops::extract_subset(&model, &only_a).expect("extract");
    assert_eq!(extracted.sources.len(), 1, "extract kept only what it uses");
    assert!(extracted.validate().is_ok());
}

#[test]
fn i7_an_annotation_must_belong_to_a_page_in_the_plan() {
    let mut model = three_pages();
    model
        .annots
        .insert(Uid::from_raw(9_999_999), vec![AnnotFootprint::default()]);
    assert_eq!(code_of(&model), Some(ErrorCode::InvalidPlan));
}

#[test]
fn i8_an_annotation_rectangle_must_be_normalised() {
    let mut model = three_pages();
    let uid = model.pages[0].uid;

    model.annots.insert(
        uid,
        vec![AnnotFootprint {
            id: "libellus:1".to_string(),
            // llx > urx: inverted, so a reader would draw nothing.
            rect: PdfRect::new(100.0, 10.0, 50.0, 40.0),
        }],
    );
    assert_eq!(code_of(&model), Some(ErrorCode::InvalidPlan));

    // The same footprint, normalised, is accepted.
    model.annots.insert(
        uid,
        vec![AnnotFootprint {
            id: "libellus:1".to_string(),
            rect: PdfRect::new(50.0, 10.0, 100.0, 40.0),
        }],
    );
    assert!(model.validate().is_ok());
}

// ---------------------------------------------------------------------------
// Rotation
// ---------------------------------------------------------------------------

#[test]
fn four_quarter_turns_return_to_the_original_rotation() {
    let model = three_pages();
    let uid = model.pages[0].uid;
    assert_eq!(model.pages[0].rotation, Rotation::R0);

    let mut accumulated = model.clone();
    for _ in 0..4 {
        accumulated = ops::rotate(&accumulated, &[uid], Rotation::R90);
    }
    assert_eq!(accumulated.pages[0].rotation, Rotation::R0);
}

#[test]
fn a_source_at_two_seventy_plus_one_eighty_is_ninety() {
    let mut model = three_pages();
    let uid = model.pages[0].uid;
    model.pages[0].rotation = Rotation::R270;

    let after = ops::rotate(&model, &[uid], Rotation::R180);
    assert_eq!(after.pages[0].rotation, Rotation::R90);
    assert_eq!(after.pages[0].rotation.degrees(), 90);
}

#[test]
fn set_rotation_replaces_rather_than_composes() {
    let mut model = three_pages();
    let uid = model.pages[0].uid;
    model.pages[0].rotation = Rotation::R90;

    let after = ops::set_rotation(&model, &[uid], Rotation::R90);
    assert_eq!(after.pages[0].rotation, Rotation::R90);
}

// ---------------------------------------------------------------------------
// Duplication and deletion
// ---------------------------------------------------------------------------

#[test]
fn duplicate_inserts_after_the_last_selected_page() {
    let model = identity(&[source("a.pdf", 5)]);
    let selected = vec![model.pages[0].uid, model.pages[3].uid];

    let after = ops::duplicate(&model, &selected);
    assert_eq!(after.pages.len(), 7);

    // The original order survives up to and including the last selected page,
    // then the two copies, then the tail.
    assert_eq!(after.pages[0].uid, model.pages[0].uid);
    assert_eq!(after.pages[3].uid, model.pages[3].uid);
    assert_eq!(after.pages[4].source_index, 0);
    assert_eq!(after.pages[5].source_index, 3);
    assert_eq!(after.pages[6].uid, model.pages[4].uid);
    assert_ne!(after.pages[4].uid, model.pages[0].uid);
    assert!(after.validate().is_ok());
}

#[test]
fn duplicate_copies_the_annotation_entry_under_the_fresh_uid() {
    let mut model = three_pages();
    let uid = model.pages[0].uid;
    model.annots.insert(
        uid,
        vec![AnnotFootprint {
            id: "libellus:1".to_string(),
            rect: PdfRect::new(10.0, 10.0, 40.0, 20.0),
        }],
    );

    let after = ops::duplicate(&model, &[uid]);
    let copy_uid = after.pages[1].uid;
    assert_eq!(after.annots.get(&copy_uid).map(|list| list.len()), Some(1));
    assert_eq!(after.annots.get(&uid).map(|list| list.len()), Some(1));
    assert!(after.validate().is_ok());
}

#[test]
fn deleting_the_last_page_is_refused() {
    let model = identity(&[source("one.pdf", 1)]);
    let result = ops::delete(&model, &[model.pages[0].uid]);
    assert_eq!(
        result.err().map(|error| error.code),
        Some(ErrorCode::EmptyPlan)
    );
}

#[test]
fn deleting_pages_drops_their_annotations_and_keeps_the_rest() {
    let mut model = three_pages();
    let doomed = model.pages[1].uid;
    let kept = model.pages[0].uid;
    let footprint = AnnotFootprint {
        id: "libellus:2".to_string(),
        rect: PdfRect::new(1.0, 1.0, 2.0, 2.0),
    };
    model.annots.insert(doomed, vec![footprint.clone()]);
    model.annots.insert(kept, vec![footprint]);

    let after = ops::delete(&model, &[doomed]).expect("delete");
    assert_eq!(after.pages.len(), 2);
    assert!(!after.annots.contains_key(&doomed));
    assert!(after.annots.contains_key(&kept));
    assert!(after.validate().is_ok());
}

// ---------------------------------------------------------------------------
// Purity
// ---------------------------------------------------------------------------

#[test]
fn every_operation_leaves_its_input_unchanged() {
    let model = three_pages();
    let before = model.clone();
    let uid = model.pages[0].uid;
    let other = source("b.pdf", 2);
    let other_key = other.key.clone();

    let _ = ops::rotate(&model, &[uid], Rotation::R90);
    let _ = ops::set_rotation(&model, &[uid], Rotation::R270);
    let _ = ops::duplicate(&model, &[uid]);
    let _ = ops::move_pages(&model, &[uid], 2);
    let _ = ops::reverse(&model, &[uid]);
    let _ = ops::delete(&model, &[uid]);
    let _ = ops::extract_subset(&model, &[uid]);
    let _ = ops::insert_from(&model, &[other], &[(other_key, 0)], 1);
    let _ = ops::split_segments(
        &model,
        &[Segment::new(1, 1, "one.pdf"), Segment::new(2, 3, "rest.pdf")],
    );

    assert_eq!(model, before, "an operation mutated its input");
}

// ---------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------

#[test]
fn undo_past_the_save_point_reports_dirty_and_redo_back_clears_it() {
    let model = three_pages();
    let uid = model.pages[0].uid;
    let mut history = History::new(model.clone());
    assert!(!history.dirty());

    let first = ops::rotate(history.current(), &[uid], Rotation::R90);
    history.push(first);
    history.mark_saved();
    assert!(!history.dirty());

    let second = ops::rotate(history.current(), &[uid], Rotation::R90);
    history.push(second);
    assert!(history.dirty(), "an edit after a save is dirty");

    assert!(history.undo().is_some());
    assert!(!history.dirty(), "back at the save point");

    assert!(history.undo().is_some());
    assert!(history.dirty(), "past the save point");

    assert!(history.redo().is_some());
    assert!(!history.dirty(), "redo back to the save point");
}

#[test]
fn history_holds_fifty_levels() {
    let model = three_pages();
    let uid = model.pages[0].uid;
    let mut history = History::new(model);

    for _ in 0..80 {
        let next = ops::rotate(history.current(), &[uid], Rotation::R90);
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

// ---------------------------------------------------------------------------
// Session serialisation
// ---------------------------------------------------------------------------

#[test]
fn a_session_round_trips_through_json() {
    let session = Session::new(three_pages());
    let json = session.to_json().expect("serialise the session");
    let restored = Session::from_json(&json).expect("deserialise the session");
    assert_eq!(restored.model(), session.model());
    assert!(!restored.dirty());
}

#[test]
fn a_json_missing_three_fields_loads_with_defaults() {
    // `title`, `metadata`, `annots` and `history_policy` are absent from the
    // model, and so are most of the source's fields. Every one of them carries
    // `#[serde(default)]`, so this must load rather than fail.
    let partial = r#"{
        "schema_version": 1,
        "model": {
            "id": "session-1",
            "sources": [{"key": "0123456789abcdef", "path": "a.pdf", "page_count": 2}],
            "pages": [
                {"uid": 1, "source_key": "0123456789abcdef", "source_index": 0, "rotation": 0},
                {"uid": 2, "source_key": "0123456789abcdef", "source_index": 1, "rotation": 270}
            ],
            "save_point": 0
        },
        "save_point": 0
    }"#;

    let session = Session::from_json(partial).expect("load with defaults");
    assert_eq!(session.model().title, "");
    assert_eq!(session.model().metadata, MetadataDraft::default());
    assert!(session.model().annots.is_empty());
    assert_eq!(session.model().history_policy, HistoryPolicy::Keep);
    assert_eq!(session.model().pages.len(), 2);
    assert_eq!(session.model().pages[1].rotation, Rotation::R270);
    assert!(session.model().validate().is_ok());
}

#[test]
fn a_session_commit_is_exactly_one_undo_step() {
    let mut session = Session::new(three_pages());
    let uid = session.model().pages[0].uid;
    let before = session.model().clone();

    session
        .commit("rotate", |current| Ok(ops::rotate(current, &[uid], Rotation::R90)))
        .expect("commit");
    assert_eq!(session.model().pages[0].rotation, Rotation::R90);
    assert!(session.dirty());

    assert!(session.undo());
    assert_eq!(session.model(), &before);
    assert!(!session.dirty());
}

#[test]
fn a_commit_that_produces_an_invalid_plan_is_refused() {
    let mut session = Session::new(three_pages());
    let depth = session.history().depth();

    let result = session.commit("empty", |current| {
        let mut candidate = current.clone();
        candidate.pages.clear();
        Ok(candidate)
    });

    assert_eq!(result.err().map(|error| error.code), Some(ErrorCode::EmptyPlan));
    assert_eq!(session.history().depth(), depth, "history was not touched");
    assert_eq!(session.model().pages.len(), 3);
}
