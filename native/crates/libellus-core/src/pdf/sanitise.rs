//! Sanitising before sharing (FR-46).
//!
//! The four hazards the acceptance criterion names are removed here and nowhere
//! else: metadata (except `/Producer`, which is preserved verbatim and never
//! replaced with a Libellus string), document scripts, hidden optional-content
//! layers and embedded files.
//!
//! **Ordering matters and is enforced by the write path.** The graft copies
//! `/Names`, `/Outlines` and `/EmbeddedFiles` from the source, so a pass placed
//! before the graft would have its work undone. `save::write_document` calls this
//! after `metadata::apply` and immediately before serialisation.
//!
//! **What it does not do.** Page content, annotations and form data are not
//! touched: sanitising a file is not redaction, and a hidden layer's marks are
//! still in the content stream. `SANITISE_LIMITATION` says so in one sentence and
//! every report prints it by value.

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::CoreResult;
use crate::pdf::objects;
use crate::textcodec;

/// The one sentence every sanitiser report carries.
pub const SANITISE_LIMITATION: &str = "Sanitise removes metadata except /Producer, document scripts, hidden optional-content layers and embedded files. Page content, annotations and form data are not touched: removing a layer hides its marks, it does not redact them.";

/// What to remove. Every field is a separate hazard so a caller can ask for one
/// without the others; the CLI asks for all four.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SanitiseSpec {
    pub metadata: bool,
    pub scripts: bool,
    pub hidden_layers: bool,
    pub embedded_files: bool,
}

impl SanitiseSpec {
    /// All four hazards, which is what `sanitise <in> -o <out>` applies.
    pub const fn all() -> Self {
        Self {
            metadata: true,
            scripts: true,
            hidden_layers: true,
            embedded_files: true,
        }
    }

    /// True when at least one hazard is selected.
    pub const fn any(&self) -> bool {
        self.metadata || self.scripts || self.hidden_layers || self.embedded_files
    }
}

impl Default for SanitiseSpec {
    fn default() -> Self {
        Self::all()
    }
}

/// What one sanitiser pass removed. `changed` is false for a no-op, and the CLI
/// writes no file in that case (T-38 acceptance 6).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SanitiseReport {
    pub metadata_fields_removed: u32,
    pub xmp_removed: bool,
    /// The source's `/Producer`, read before the removal and preserved verbatim.
    pub producer_preserved: Option<String>,
    pub scripts_removed: u32,
    pub layers_removed: u32,
    pub embedded_files_removed: u32,
    pub changed: bool,
}

/// Removes the selected hazards from `doc`.
///
/// `pages` are the output page ids, used only for per-page `/AA` action
/// dictionaries and `/AF` associated files. A document with no catalog is not an
/// error: there is simply nothing to sanitise.
pub fn apply(
    doc: &mut Document,
    pages: &[ObjectId],
    spec: &SanitiseSpec,
) -> CoreResult<SanitiseReport> {
    let mut report = SanitiseReport::default();
    if !spec.any() {
        return Ok(report);
    }

    if spec.metadata {
        sanitise_metadata(doc, &mut report);
    }
    if spec.scripts {
        sanitise_scripts(doc, pages, &mut report);
    }
    if spec.hidden_layers {
        sanitise_hidden_layers(doc, &mut report);
    }
    if spec.embedded_files {
        sanitise_embedded_files(doc, pages, &mut report);
    }

    report.changed = report.metadata_fields_removed > 0
        || report.xmp_removed
        || report.scripts_removed > 0
        || report.layers_removed > 0
        || report.embedded_files_removed > 0;
    Ok(report)
}

// ---------------------------------------------------------------------------
// Metadata
// ---------------------------------------------------------------------------

fn sanitise_metadata(doc: &mut Document, report: &mut SanitiseReport) {
    let info_id = objects::trailer_get(doc, b"Info").and_then(objects::object_id);
    if let Some(info_id) = info_id {
        report.producer_preserved = objects::dictionary_of(doc, info_id)
            .and_then(|dict| objects::get_string_bytes(dict, b"Producer"))
            .map(textcodec::decode_pdf_text);

        let keys: Vec<Vec<u8>> = objects::dictionary_of(doc, info_id)
            .map(|dict| {
                objects::dict_entries(dict)
                    .map(|(key, _)| key.to_vec())
                    .filter(|key| key.as_slice() != b"Producer")
                    .collect()
            })
            .unwrap_or_default();

        if let Some(dict) = objects::dictionary_mut(doc, info_id) {
            for key in keys {
                if objects::dict_remove(dict, &key) {
                    report.metadata_fields_removed = report.metadata_fields_removed.saturating_add(1);
                }
            }
        }
    }

    // XMP is metadata too. It is a catalog stream, not an Info key, so it is
    // removed separately and reported separately.
    let catalog_id = match objects::catalog_id(doc) {
        Some(id) => id,
        None => return,
    };
    let had_xmp = objects::dictionary_of(doc, catalog_id)
        .and_then(|catalog| objects::dict_get(catalog, b"Metadata"))
        .is_some();
    if had_xmp {
        if let Some(catalog) = objects::dictionary_mut(doc, catalog_id) {
            if objects::dict_remove(catalog, b"Metadata") {
                report.xmp_removed = true;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Scripts
// ---------------------------------------------------------------------------

fn sanitise_scripts(doc: &mut Document, pages: &[ObjectId], report: &mut SanitiseReport) {
    let catalog_id = match objects::catalog_id(doc) {
        Some(id) => id,
        None => return,
    };

    // `/Names /JavaScript`: the name tree of document-level scripts.
    let removed_javascript = with_catalog_subdict(doc, catalog_id, b"Names", |names| {
        objects::dict_remove(names, b"JavaScript")
    });
    if removed_javascript {
        report.scripts_removed = report.scripts_removed.saturating_add(1);
    }

    // `/OpenAction`: removed when it is an action dictionary other than a plain
    // destination. An array or a name is a destination and stays; a dictionary
    // with `/S` is an action, and a JavaScript one is the case this exists for.
    let open_action_is_script = objects::dictionary_of(doc, catalog_id)
        .and_then(|catalog| objects::dict_get(catalog, b"OpenAction"))
        .map(|value| is_non_destination_action(doc, value))
        .unwrap_or(false);
    if open_action_is_script {
        if let Some(catalog) = objects::dictionary_mut(doc, catalog_id) {
            if objects::dict_remove(catalog, b"OpenAction") {
                report.scripts_removed = report.scripts_removed.saturating_add(1);
            }
        }
    }

    // `/AA`: additional actions on the catalog and on each page. Any action in
    // an additional-actions dictionary runs without a user gesture, so the whole
    // dictionary goes rather than one named entry.
    let had_catalog_aa = objects::dictionary_of(doc, catalog_id)
        .and_then(|catalog| objects::dict_get(catalog, b"AA"))
        .is_some();
    if had_catalog_aa {
        if let Some(catalog) = objects::dictionary_mut(doc, catalog_id) {
            if objects::dict_remove(catalog, b"AA") {
                report.scripts_removed = report.scripts_removed.saturating_add(1);
            }
        }
    }

    for page_id in pages {
        let had_aa = objects::dictionary_of(doc, *page_id)
            .and_then(|page| objects::dict_get(page, b"AA"))
            .is_some();
        if !had_aa {
            continue;
        }
        if let Some(page) = objects::dictionary_mut(doc, *page_id) {
            if objects::dict_remove(page, b"AA") {
                report.scripts_removed = report.scripts_removed.saturating_add(1);
            }
        }
    }
}

/// True when the value is an action dictionary that is not a destination.
fn is_non_destination_action(doc: &Document, value: &Object) -> bool {
    match objects::resolve(doc, value) {
        Some(Object::Dictionary(_)) => {
            let dict = match objects::dict_of(doc, value) {
                Some(dict) => dict,
                None => return false,
            };
            match objects::get_name(dict, b"S") {
                Some(name) => name != "GoTo",
                None => false,
            }
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Hidden optional-content layers
// ---------------------------------------------------------------------------

fn sanitise_hidden_layers(doc: &mut Document, report: &mut SanitiseReport) {
    let catalog_id = match objects::catalog_id(doc) {
        Some(id) => id,
        None => return,
    };
    let value = match objects::dictionary_of(doc, catalog_id)
        .and_then(|catalog| objects::dict_get(catalog, b"OCProperties"))
    {
        Some(value) => value.clone(),
        None => return,
    };
    let oc_id = objects::object_id(&value);
    let mut oc = match objects::dict_of(doc, &value) {
        Some(dict) => dict.clone(),
        None => return,
    };

    // The default configuration's `/OFF` array names the layers that start off.
    let off: Vec<ObjectId> = objects::dict_of(doc, objects::dict_get(&oc, b"D").unwrap_or(&Object::Null))
        .and_then(|defaults| objects::get_array(defaults, b"OFF"))
        .map(|items| items.iter().filter_map(objects::object_id).collect())
        .unwrap_or_default();
    if off.is_empty() {
        return;
    }

    // Remove the off layers from `/OCGs`, the document's list of all layers.
    let mut removed: Vec<ObjectId> = Vec::new();
    if let Some(ocgs) = objects::get_array(&oc, b"OCGs") {
        let kept: Vec<Object> = ocgs
            .iter()
            .filter(|item| match objects::object_id(item) {
                Some(id) if off.contains(&id) => {
                    removed.push(id);
                    false
                }
                _ => true,
            })
            .cloned()
            .collect();
        objects::set_object(&mut oc, b"OCGs", objects::array_object(kept));
    }

    // And from `/D /Order`, which may nest arrays of layer references.
    if let Some(defaults_value) = objects::dict_get(&oc, b"D").cloned() {
        let defaults_id = objects::object_id(&defaults_value);
        let mut defaults = match objects::dict_of(doc, &defaults_value) {
            Some(dict) => dict.clone(),
            None => return,
        };
        if let Some(order) = objects::dict_get(&defaults, b"Order").cloned() {
            let kept = prune_order(&order, &off, &mut removed);
            objects::set_object(&mut defaults, b"Order", kept);
        }
        // The off list is emptied: every layer still present is on.
        objects::set_object(&mut defaults, b"OFF", objects::array_object(Vec::new()));
        write_back(doc, oc_id, catalog_id, b"OCProperties", &oc, Some((defaults_id, &defaults)));
    } else {
        write_back(doc, oc_id, catalog_id, b"OCProperties", &oc, None);
    }

    report.layers_removed = report.layers_removed.saturating_add(removed.len() as u32);
}

/// Removes references to `off` layers from an `/Order` array, recursing into
/// nested arrays. Returns the new array.
fn prune_order(order: &Object, off: &[ObjectId], removed: &mut Vec<ObjectId>) -> Object {
    match order {
        Object::Array(items) => {
            let kept: Vec<Object> = items
                .iter()
                .filter_map(|item| match item {
                    Object::Array(_) => Some(prune_order(item, off, removed)),
                    other => match objects::object_id(other) {
                        Some(id) if off.contains(&id) => {
                            if !removed.contains(&id) {
                                removed.push(id);
                            }
                            None
                        }
                        _ => Some(other.clone()),
                    },
                })
                .collect();
            objects::array_object(kept)
        }
        other => other.clone(),
    }
}

/// Writes the optional-content dictionary back, and optionally the `/D`
/// defaults dictionary inside it. Handles both a referenced dictionary and a
/// direct one.
fn write_back(
    doc: &mut Document,
    oc_id: Option<ObjectId>,
    catalog_id: ObjectId,
    catalog_key: &[u8],
    oc: &Dictionary,
    defaults: Option<(Option<ObjectId>, &Dictionary)>,
) {
    let mut oc = oc.clone();
    if let Some((defaults_id, defaults_dict)) = defaults {
        match defaults_id {
            Some(id) => {
                objects::set_object_at(doc, id, objects::dict_object(defaults_dict.clone()));
            }
            None => {
                objects::set_object(&mut oc, b"D", objects::dict_object(defaults_dict.clone()));
            }
        }
    }
    match oc_id {
        Some(id) => {
            objects::set_object_at(doc, id, objects::dict_object(oc));
        }
        None => {
            if let Some(catalog) = objects::dictionary_mut(doc, catalog_id) {
                objects::set_object(catalog, catalog_key, objects::dict_object(oc));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Embedded files
// ---------------------------------------------------------------------------

fn sanitise_embedded_files(doc: &mut Document, pages: &[ObjectId], report: &mut SanitiseReport) {
    let catalog_id = match objects::catalog_id(doc) {
        Some(id) => id,
        None => return,
    };

    let removed_tree = with_catalog_subdict(doc, catalog_id, b"Names", |names| {
        objects::dict_remove(names, b"EmbeddedFiles")
    });
    if removed_tree {
        report.embedded_files_removed = report.embedded_files_removed.saturating_add(1);
    }

    // `/AF` is the associated-files array, on the catalog and on pages.
    let mut owners: Vec<ObjectId> = vec![catalog_id];
    owners.extend_from_slice(pages);
    for owner in owners {
        let count = objects::dictionary_of(doc, owner)
            .and_then(|dict| objects::get_array(dict, b"AF"))
            .map(|items| items.len() as u32)
            .unwrap_or(0);
        if count == 0 {
            continue;
        }
        let removed = objects::dictionary_of(doc, owner)
            .and_then(|dict| objects::dict_get(dict, b"AF"))
            .is_some();
        if !removed {
            continue;
        }
        if let Some(dict) = objects::dictionary_mut(doc, owner) {
            if objects::dict_remove(dict, b"AF") {
                report.embedded_files_removed = report.embedded_files_removed.saturating_add(count);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Removes `key` from a sub-dictionary of the catalog, handling both a
/// referenced dictionary and a direct one. Returns whether the key was present.
fn with_catalog_subdict(
    doc: &mut Document,
    catalog_id: ObjectId,
    subdict_key: &[u8],
    edit: impl FnOnce(&mut Dictionary) -> bool,
) -> bool {
    let value = match objects::dictionary_of(doc, catalog_id)
        .and_then(|catalog| objects::dict_get(catalog, subdict_key))
    {
        Some(value) => value.clone(),
        None => return false,
    };
    let id = objects::object_id(&value);
    let mut dict = match objects::dict_of(doc, &value) {
        Some(dict) => dict.clone(),
        None => return false,
    };
    if !edit(&mut dict) {
        return false;
    }
    match id {
        Some(id) => {
            objects::set_object_at(doc, id, objects::dict_object(dict));
        }
        None => {
            if let Some(catalog) = objects::dictionary_mut(doc, catalog_id) {
                objects::set_object(catalog, subdict_key, objects::dict_object(dict));
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::Document;

    fn doc_with_info() -> (Document, ObjectId) {
        let mut doc = Document::with_version("1.7");
        let mut info = Dictionary::new();
        objects::set_object(&mut info, b"Title", objects::string_object(b"Secret".to_vec()));
        objects::set_object(&mut info, b"Author", objects::string_object(b"Someone".to_vec()));
        objects::set_object(
            &mut info,
            b"Producer",
            objects::string_object(b"Source Tool".to_vec()),
        );
        let info_id = objects::add_object(&mut doc, objects::dict_object(info));
        objects::trailer_set(&mut doc, b"Info", objects::ref_of(info_id));
        (doc, info_id)
    }

    #[test]
    fn metadata_is_cleared_but_the_producer_survives() {
        let (mut doc, info_id) = doc_with_info();
        let report = apply(&mut doc, &[], &SanitiseSpec::all()).expect("sanitise");
        assert_eq!(report.metadata_fields_removed, 2);
        assert_eq!(report.producer_preserved.as_deref(), Some("Source Tool"));
        assert!(report.changed);

        let info = objects::dictionary_of(&doc, info_id).expect("info survives");
        assert!(objects::dict_get(info, b"Title").is_none());
        assert!(objects::dict_get(info, b"Author").is_none());
        assert!(objects::dict_get(info, b"Producer").is_some());
    }

    #[test]
    fn a_document_with_nothing_to_remove_reports_unchanged() {
        let mut doc = Document::with_version("1.7");
        let report = apply(&mut doc, &[], &SanitiseSpec::all()).expect("sanitise");
        assert!(!report.changed);
    }

    #[test]
    fn an_empty_spec_removes_nothing() {
        let (mut doc, info_id) = doc_with_info();
        let spec = SanitiseSpec {
            metadata: false,
            scripts: false,
            hidden_layers: false,
            embedded_files: false,
        };
        let report = apply(&mut doc, &[], &spec).expect("sanitise");
        assert!(!report.changed);
        let info = objects::dictionary_of(&doc, info_id).expect("info");
        assert!(objects::dict_get(info, b"Title").is_some());
    }
}
