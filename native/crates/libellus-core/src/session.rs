//! A session: one document plus its undo stack, with one mutation entry point.
//!
//! The invariant this module protects: **`commit` is the only way a
//! `DocumentModel` changes.** Every edit — rotate, reorder, delete, annotate,
//! retitle — goes through it, which is what makes "every operation is exactly one
//! undo step" true by construction rather than by discipline. A second mutation
//! path is the defect (`native/docs/ARCHITECTURE.md` §11.2).
//!
//! `commit` also validates before it records. A candidate model that fails an
//! invariant is refused and the history is untouched, so a bug produces a
//! reported error instead of an undo level nobody can explain.
//!
//! The persisted shape is versioned and every field is `#[serde(default)]`, so a
//! file written by a newer build loads with defaults instead of failing
//! (ADR-16). History is deliberately **not** persisted: PRD §8 is explicit that
//! undo does not survive a restart, because a session that appears to restore
//! everything invites the user to believe the *file* is saved when it is not.

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, ErrorCode};
use crate::history::History;
use crate::plan::{DocumentModel, MODEL_SCHEMA_VERSION};

/// The version of the session file shape.
///
/// 2 made `keywords` three-state (`Option<Vec<String>>`), so that clearing a
/// document's keywords is expressible at all. Version 1 could only say "these are
/// the keywords", which is why a version-1 file is migrated rather than read
/// literally — see [`migrate_v1_keywords`].
///
/// Version 2 also removed the wrapper's own `save_point`: the model carries it,
/// and a file with the value at the top level *and* inside `model` is one fact
/// stored twice. See [`migrate_v1_save_point`].
pub const SCHEMA_VERSION: u32 = 2;

fn schema_version_default() -> u32 {
    SCHEMA_VERSION
}

/// `session-<id>.json`.
///
/// Written only when the user explicitly saves a session. `save_point` — the
/// history position at the last write, carried so a reopened session can say
/// whether the document was clean when it was put away — lives on the model and
/// only there. It used to be a field of this struct as well, which put
/// `"save_point"` at the top level and again inside `"model"`: two copies of one
/// fact, which `Session::mark_saved` then had to keep in step. The model keeps it
/// because the model is what a payload, a debug dump or a recovery file holds; a
/// wrapper that contains the model gains nothing by repeating a field of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionFile {
    #[serde(default = "schema_version_default")]
    pub schema_version: u32,
    #[serde(default)]
    pub model: DocumentModel,
    /// The top-level `save_point` a **version-1** file carried.
    ///
    /// Private and never serialised: it exists so [`migrate_v1_save_point`] can
    /// move the value into the model, and nothing else may read or write it. A
    /// version-2 file has no such key, so this is `None` for everything this build
    /// writes.
    ///
    /// `rename` is what makes the field work at all: without it serde would read a
    /// key called `legacy_save_point`, which no file has ever carried, and every
    /// version-1 value would arrive as `None` and be lost. `alias` adds the second
    /// spelling because a file written by an older build may carry either: this
    /// crate has always written `snake_case`, and a session file is a document a
    /// person can open and edit, so accepting both costs one attribute and cannot
    /// hurt a file that has neither.
    #[serde(default, skip_serializing, rename = "save_point", alias = "savePoint")]
    legacy_save_point: Option<usize>,
}

impl Default for SessionFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            model: DocumentModel::default(),
            legacy_save_point: None,
        }
    }
}

/// One open document and its history.
#[derive(Debug, Clone)]
pub struct Session {
    model: DocumentModel,
    history: History,
}

impl Session {
    /// Starts a session on a freshly built model. The model is the save point.
    pub fn new(model: DocumentModel) -> Self {
        let history = History::new(model.clone());
        Self { model, history }
    }

    /// The current document. Read-only by design: a caller that needs a change
    /// calls `commit`.
    pub fn model(&self) -> &DocumentModel {
        &self.model
    }

    /// The undo stack, for a menu that needs to know whether Undo is available.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Applies one change as exactly one undo step.
    ///
    /// `mutate` receives the current model and returns a new one; it must not
    /// mutate. The candidate is validated before it is recorded, so an operation
    /// that produces an invalid plan is refused rather than remembered.
    ///
    /// `label` is reserved for the undo menu in N-12 and is not stored yet.
    pub fn commit<F>(&mut self, _label: &str, mutate: F) -> Result<(), CoreError>
    where
        F: FnOnce(&DocumentModel) -> Result<DocumentModel, CoreError>,
    {
        let candidate = mutate(&self.model)?;
        candidate.validate()?;
        self.history.push(candidate.clone());
        self.model = candidate;
        Ok(())
    }

    /// Applies one change that cannot fail.
    ///
    /// Convenience over `commit` for the operations that return a model directly
    /// (`rotate`, `duplicate`, `move_pages`, `set_rotation`). Validation still
    /// runs, so a bug is still refused.
    pub fn commit_infallible<F>(&mut self, label: &str, mutate: F) -> Result<(), CoreError>
    where
        F: FnOnce(&DocumentModel) -> DocumentModel,
    {
        self.commit(label, |model| Ok(mutate(model)))
    }

    /// Steps back one change. Returns true when the document changed.
    pub fn undo(&mut self) -> bool {
        let snapshot = self.history.undo().cloned();
        match snapshot {
            Some(model) => {
                self.model = model;
                true
            }
            None => false,
        }
    }

    /// Steps forward one change. Returns true when the document changed.
    pub fn redo(&mut self) -> bool {
        let snapshot = self.history.redo().cloned();
        match snapshot {
            Some(model) => {
                self.model = model;
                true
            }
            None => false,
        }
    }

    /// True when the current state differs from the last written one.
    pub fn dirty(&self) -> bool {
        self.history.dirty()
    }

    /// True when Undo is available.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// True when Redo is available.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Records that the current state has been written to disk.
    ///
    /// Keeps the model's persisted marker in step with the history, so a session
    /// file written after this point reports clean.
    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
        self.model.save_point = self.history.save_point().unwrap_or(0);
    }

    /// Replaces the document and restarts history.
    ///
    /// Only for adopting a model that came from somewhere other than an edit —
    /// reopening a file, or a write that re-materialised the same plan. An edit
    /// must go through `commit`.
    ///
    /// History is reset rather than carried, because an adopted model need not be
    /// the stack's current entry, and an undo that jumped to a state this document
    /// never had is worse than no undo at all. There is no cheap proof that the two
    /// are the same plan, so the safe direction is the one that cannot mislead. The
    /// adopted model also becomes the save point, which is right for both callers:
    /// a reopened file and a freshly written one are both "as on disk".
    pub fn adopt(&mut self, model: DocumentModel) -> Result<(), CoreError> {
        model.validate()?;
        self.model = model;
        self.history = History::new(self.model.clone());
        Ok(())
    }

    /// The persisted shape.
    pub fn to_file(&self) -> SessionFile {
        // The history is authoritative while a session is live and the model's
        // `save_point` is only a copy of it, so the copy is stamped from the
        // history into the model that is about to be written. `mark_saved` does
        // the same for the live model; doing it here too means the file never
        // records a stale position, whichever order the two were called in.
        let mut model = self.model.clone();
        model.save_point = self.history.save_point().unwrap_or(0);
        SessionFile {
            schema_version: SCHEMA_VERSION,
            model,
            legacy_save_point: None,
        }
    }

    /// Restores a session from its persisted shape.
    ///
    /// A newer `schema_version` is loaded rather than rejected: every field has a
    /// default, so a file from a future build degrades to the fields this build
    /// understands. A model that fails its invariants is refused, because a
    /// session file describing an impossible plan is worse than no session file.
    ///
    /// An older one is migrated first. Defaults alone are not enough for that: a
    /// field that gained a meaning must have its old meaning restored explicitly,
    /// and `keywords` is exactly such a field; a field that moved must have its old
    /// home read before that home is forgotten, and `save_point` is that one. The
    /// order matters and is: the field migrations, then the version stamp.
    pub fn from_file(mut file: SessionFile) -> Result<Self, CoreError> {
        migrate_v1_keywords(&mut file);
        migrate_v1_save_point(&mut file);
        // The model has been through the migration, so it *is* the current shape
        // and says so. Without this, a version-1 file opened and re-saved would be
        // written back as a file this build just produced, carrying `0` — "written
        // before the field existed" — inside a wrapper that claims version 2. That
        // is the field lying in the opposite direction from the one it was added to
        // stop, and it is one line to prevent.
        file.model.schema_version = MODEL_SCHEMA_VERSION;
        file.model.validate()?;
        Ok(Self::new(file.model))
    }

    /// Serialises to pretty JSON.
    pub fn to_json(&self) -> Result<String, CoreError> {
        serde_json::to_string_pretty(&self.to_file()).map_err(CoreError::from)
    }

    /// Parses from JSON, tolerating missing fields.
    pub fn from_json(text: &str) -> Result<Self, CoreError> {
        let file: SessionFile = serde_json::from_str(text).map_err(|err| {
            CoreError::new(ErrorCode::Internal)
                .with_message("The session file could not be read.")
                .with_detail(err.to_string())
        })?;
        Self::from_file(file)
    }
}

/// Makes a version-1 `keywords: []` mean "untouched" rather than "cleared".
///
/// Version 1 stored `keywords` as a plain `Vec<String>`, and `metadata::apply`
/// skipped the key when the list was empty — so an empty array never meant "clear",
/// it meant "this draft has nothing to say about keywords". Under the three-state
/// field it means the opposite, and reading an old file without this step would
/// delete the source's keywords on the next save: a data loss the user never asked
/// for, caused by a schema change rather than by an edit.
///
/// A non-empty array meant then what it means now, so only the empty case is
/// rewritten.
///
/// This runs on the typed struct rather than on the JSON, because `schema_version`
/// survives deserialisation and is what distinguishes an old `[]` from a new one.
/// Doing it here also covers a caller that builds a `SessionFile` by hand with an
/// old version number.
fn migrate_v1_keywords(file: &mut SessionFile) {
    if file.schema_version >= SCHEMA_VERSION {
        return;
    }
    let keywords = &mut file.model.metadata.keywords;
    if matches!(keywords, Some(list) if list.is_empty()) {
        *keywords = None;
    }
}

/// Moves a version-1 file's top-level `save_point` into the model.
///
/// Version 1 stored the history position twice: once at the top level and once on
/// the model inside it. The model kept it — a payload, a debug dump or a recovery
/// file holds a model and has no wrapper to read the value from — and the wrapper's
/// copy is gone, so a version-1 file's value has to be read before it is forgotten.
///
/// **Version 1 only.** A version-2 file written by a build that still had both
/// copies has `model.save_point` kept in step by `Session::mark_saved`, so the
/// model's value is the right one there and the top-level key, if it is present at
/// all, is the stale copy. Reading it would be trusting the duplicate over the
/// original.
fn migrate_v1_save_point(file: &mut SessionFile) {
    if file.schema_version >= SCHEMA_VERSION {
        return;
    }
    if let Some(save_point) = file.legacy_save_point.take() {
        file.model.save_point = save_point;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rotation;
    use crate::ops;
    use crate::plan::{identity, MetadataDraft};
    use crate::source::{SourceKey, SourceRef};
    use std::path::PathBuf;

    fn model() -> DocumentModel {
        let path = PathBuf::from("a.pdf");
        let source = SourceRef::new(SourceKey::of_path(&path), path, 3);
        identity(&[source])
    }

    #[test]
    fn commit_is_one_undo_step_and_undo_restores_the_previous_state() {
        let mut session = Session::new(model());
        let before = session.model().clone();
        let uid = before.pages[0].uid;

        session
            .commit("rotate", |current| Ok(ops::rotate(current, &[uid], Rotation::R90)))
            .expect("commit");
        assert_eq!(session.model().pages[0].rotation, Rotation::R90);
        assert!(session.dirty());

        assert!(session.undo());
        assert_eq!(session.model(), &before);
        assert!(!session.dirty());

        assert!(session.redo());
        assert_eq!(session.model().pages[0].rotation, Rotation::R90);
    }

    #[test]
    fn commit_refuses_an_invalid_candidate_without_touching_history() {
        let mut session = Session::new(model());
        let depth = session.history().depth();

        let result = session.commit("empty", |current| {
            let mut candidate = current.clone();
            candidate.pages.clear();
            Ok(candidate)
        });

        assert_eq!(result.err().map(|error| error.code), Some(ErrorCode::EmptyPlan));
        assert_eq!(session.history().depth(), depth);
        assert_eq!(session.model().pages.len(), 3);
    }

    #[test]
    fn mark_saved_clears_dirty_and_a_later_edit_sets_it_again() {
        let mut session = Session::new(model());
        let uid = session.model().pages[0].uid;
        session
            .commit_infallible("rotate", |current| ops::rotate(current, &[uid], Rotation::R90))
            .expect("commit");
        assert!(session.dirty());

        session.mark_saved();
        assert!(!session.dirty());
        assert_eq!(session.model().save_point, session.history().save_point().unwrap_or(0));

        session
            .commit_infallible("rotate", |current| ops::rotate(current, &[uid], Rotation::R90))
            .expect("commit");
        assert!(session.dirty());
    }

    #[test]
    fn a_session_round_trips_through_json() {
        let session = Session::new(model());
        let json = session.to_json().expect("serialise");
        let restored = Session::from_json(&json).expect("deserialise");
        assert_eq!(restored.model(), session.model());
        assert!(!restored.dirty());
    }

    #[test]
    fn a_json_missing_fields_loads_with_defaults() {
        // `title`, `metadata`, `annots` and `history_policy` are absent, and so
        // are most of the source's fields. Every one of them has a default.
        let partial = r#"{
            "schema_version": 1,
            "model": {
                "id": "session-1",
                "sources": [{"key": "0123456789abcdef", "path": "a.pdf", "page_count": 2}],
                "pages": [
                    {"uid": 1, "source_key": "0123456789abcdef", "source_index": 0, "rotation": 0},
                    {"uid": 2, "source_key": "0123456789abcdef", "source_index": 1, "rotation": 90}
                ],
                "save_point": 0
            },
            "save_point": 0
        }"#;

        let session = Session::from_json(partial).expect("load with defaults");
        assert_eq!(session.model().title, "");
        assert_eq!(session.model().metadata, MetadataDraft::default());
        assert!(session.model().annots.is_empty());
        assert_eq!(session.model().pages.len(), 2);
        assert_eq!(session.model().pages[1].rotation, Rotation::R90);
        assert_eq!(session.model().sources[0].page_count, 2);
        assert!(session.model().validate().is_ok());
    }

    #[test]
    fn a_version_one_session_cannot_ask_to_clear_the_keywords() {
        let legacy = r#"{
            "schema_version": 1,
            "model": {
                "id": "session-1",
                "sources": [{"key": "0123456789abcdef", "path": "a.pdf", "page_count": 1}],
                "pages": [{"uid": 1, "source_key": "0123456789abcdef", "source_index": 0, "rotation": 0}],
                "metadata": {"keywords": []}
            },
            "save_point": 0
        }"#;

        let session = Session::from_json(legacy).expect("load a version-1 file");
        assert_eq!(
            session.model().metadata.keywords,
            None,
            "an empty array in a version-1 file meant 'no keywords', not 'clear them'"
        );
    }

    #[test]
    fn a_current_session_can_ask_to_clear_the_keywords() {
        let current = r#"{
            "schema_version": 2,
            "model": {
                "id": "session-1",
                "sources": [{"key": "0123456789abcdef", "path": "a.pdf", "page_count": 1}],
                "pages": [{"uid": 1, "source_key": "0123456789abcdef", "source_index": 0, "rotation": 0}],
                "metadata": {"keywords": []}
            },
            "save_point": 0
        }"#;

        let session = Session::from_json(current).expect("load a current file");
        assert_eq!(
            session.model().metadata.keywords,
            Some(Vec::new()),
            "an empty array in the current shape is a deliberate clear"
        );
    }

    #[test]
    fn a_version_one_session_keeps_the_keywords_it_names() {
        let legacy = r#"{
            "schema_version": 1,
            "model": {
                "id": "session-1",
                "sources": [{"key": "0123456789abcdef", "path": "a.pdf", "page_count": 1}],
                "pages": [{"uid": 1, "source_key": "0123456789abcdef", "source_index": 0, "rotation": 0}],
                "metadata": {"keywords": ["finance", "2024"]}
            },
            "save_point": 0
        }"#;

        let session = Session::from_json(legacy).expect("load a version-1 file");
        assert_eq!(
            session.model().metadata.keywords,
            Some(vec!["finance".to_string(), "2024".to_string()]),
            "a non-empty array meant then what it means now"
        );
    }

    #[test]
    fn a_version_one_save_point_moves_into_the_model() {
        // The value used to live at the top level and only there. The model is now
        // its only home, so the migration has to carry it across.
        let legacy = r#"{
            "schema_version": 1,
            "model": {
                "id": "session-1",
                "sources": [{"key": "0123456789abcdef", "path": "a.pdf", "page_count": 1}],
                "pages": [{"uid": 1, "source_key": "0123456789abcdef", "source_index": 0, "rotation": 0}]
            },
            "save_point": 7
        }"#;

        let session = Session::from_json(legacy).expect("load a version-1 file");
        assert_eq!(session.model().save_point, 7);

        // §3 of `native/docs/ARCHITECTURE.md` claims these shapes are camelCase
        // while the code writes snake_case, so a file that believed the document is
        // accepted too. Both spellings name the same legacy key.
        let camel = legacy.replace("\"save_point\": 7", "\"savePoint\": 7");
        let session = Session::from_json(&camel).expect("load a camelCase version-1 file");
        assert_eq!(session.model().save_point, 7);
    }

    #[test]
    fn a_version_two_file_carries_the_save_point_only_in_the_model() {
        let mut file = SessionFile {
            schema_version: SCHEMA_VERSION,
            model: model(),
            legacy_save_point: None,
        };
        file.model.save_point = 7;

        let written = serde_json::to_string(&file).expect("serialise");
        let value: serde_json::Value = serde_json::from_str(&written).expect("parse");
        assert!(
            value.get("save_point").is_none() && value.get("legacy_save_point").is_none(),
            "the wrapper no longer carries a second copy, under either name: {written}"
        );
        assert_eq!(value["model"]["save_point"].as_u64(), Some(7));

        let reloaded = Session::from_json(&written).expect("load");
        assert_eq!(reloaded.model().save_point, 7);
    }

    #[test]
    fn a_version_one_file_is_written_back_as_the_current_shape() {
        let legacy = r#"{
            "schema_version": 1,
            "model": {
                "id": "session-1",
                "sources": [{"key": "0123456789abcdef", "path": "a.pdf", "page_count": 1}],
                "pages": [{"uid": 1, "source_key": "0123456789abcdef", "source_index": 0, "rotation": 0}],
                "metadata": {"keywords": []}
            },
            "save_point": 3
        }"#;

        let session = Session::from_json(legacy).expect("load a version-1 file");
        // Both migrations ran, so the in-memory model is the current shape.
        assert_eq!(session.model().schema_version, MODEL_SCHEMA_VERSION);
        assert_eq!(session.model().metadata.keywords, None);
        assert_eq!(session.model().save_point, 3);

        // And the file this build writes says so. `0` would mean "written before
        // the field existed", which is false of a file produced a moment ago.
        let written = session.to_json().expect("serialise");
        let value: serde_json::Value = serde_json::from_str(&written).expect("parse");
        assert_eq!(
            value["schema_version"].as_u64(),
            Some(u64::from(SCHEMA_VERSION))
        );
        assert_eq!(
            value["model"]["schema_version"].as_u64(),
            Some(u64::from(MODEL_SCHEMA_VERSION))
        );
        assert!(
            value.get("save_point").is_none() && value.get("legacy_save_point").is_none(),
            "no wrapper copy under either name: {written}"
        );

        let reloaded = Session::from_json(&written).expect("reload what was written");
        assert_eq!(reloaded.model().save_point, 3);
        assert_eq!(reloaded.model().schema_version, MODEL_SCHEMA_VERSION);
    }
}
