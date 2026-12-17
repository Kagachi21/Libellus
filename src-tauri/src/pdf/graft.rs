//! The page graft engine.
//!
//! Invariant this module protects, in order of how easy each is to break:
//!
//! 1. **The remap map is created fresh for every page entry** (ARCHITECTURE
//!    §2.4). Sharing it across entries makes a duplicated page produce two
//!    `/Kids` entries pointing at one object, which has one `/Parent`; readers
//!    then disagree about the page count and rotation applied to one duplicate
//!    appears on both. This is the single easiest bug to reintroduce, so the
//!    map is a local variable inside the loop and is never passed in.
//! 2. **`/Parent` is never copied.** It is re-pointed at the new `/Pages` node.
//!    Skipping it is also what stops the copier walking back up the tree.
//! 3. **A copied page is self-sufficient.** `/Resources`, `/MediaBox`,
//!    `/CropBox` and `/Rotate` are resolved through the source page's `/Parent`
//!    chain and written onto the copy, because the copy's new ancestors do not
//!    have them.
//! 4. **Effective rotation is inherited plus planned, normalised once.** A
//!    source page at 270 with a planned 180 yields 90, not 450.
//! 5. Object ids are allocated with `Document::add_object` and the return value
//!    is used only as an id. `max_id` is never touched.
//!
//! Nothing here rasterises, recompresses or interprets content streams. Content
//! bytes are copied verbatim.

use std::collections::{BTreeMap, HashMap};

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::AppError;
use crate::pdf::plan::PlanDoc;
use crate::pdf::{MAX_COPY_DEPTH, MAX_GRAFT_BYTES, describe_bytes};

/// The page attributes a page may inherit from its ancestors (PDF 32000-1
/// §7.7.3.4). A grafted page must carry all four itself.
const INHERITABLE: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// Loads every distinct source the plan references, once.
///
/// One parse per source rather than one per page entry is what keeps a 200-page
/// split into 20 files inside its time budget (M8).
pub fn load_sources(
    plan: &PlanDoc,
    store: &crate::source_store::SourceStore,
) -> Result<HashMap<String, Document>, AppError> {
    let mut needed: Vec<&str> = Vec::new();
    for page in &plan.pages {
        if !needed.contains(&page.source_key.as_str()) {
            needed.push(page.source_key.as_str());
        }
    }

    let mut documents: HashMap<String, Document> = HashMap::with_capacity(needed.len());
    for key in needed {
        let bytes = store.read_bytes(key)?;
        if bytes.len() as u64 > MAX_GRAFT_BYTES {
            return Err(AppError::too_large(
                format!(
                    "This build cannot rebuild a document larger than {}.",
                    describe_bytes(MAX_GRAFT_BYTES)
                ),
                Some(format!("{} is {}", key, describe_bytes(bytes.len() as u64))),
            ));
        }
        let document = Document::load_mem(&bytes).map_err(|error| {
            AppError::damaged(
                "One of the source files could not be read.",
                Some(format!("{key}: {error}")),
            )
        })?;
        documents.insert(String::from(key), document);
    }

    Ok(documents)
}

/// Builds the output document from the plan.
///
/// `on_page` is called after each page with `(done, total)` so the caller can
/// emit progress; cancellation is checked between pages and unwinds before any
/// bytes are written.
pub fn graft_plan(
    plan: &PlanDoc,
    documents: &HashMap<String, Document>,
    cancelled: &dyn Fn() -> bool,
    mut on_page: impl FnMut(u32, u32),
) -> Result<Document, AppError> {
    let total = plan.pages.len() as u32;
    let mut out = Document::with_version("1.7");

    // The /Pages node is created first, empty, so every copied page can point
    // its /Parent at it before its kids exist.
    let pages_id = out.add_object(Object::Dictionary(Dictionary::new()));
    let mut kids: Vec<Object> = Vec::with_capacity(plan.pages.len());

    for (position, entry) in plan.pages.iter().enumerate() {
        if cancelled() {
            return Err(AppError::cancelled());
        }

        let source = documents.get(&entry.source_key).ok_or_else(|| {
            AppError::source_missing(
                "A source file is no longer available.",
                Some(entry.source_key.clone()),
            )
        })?;

        let page_id = source_page_id(source, entry.source_index)?;

        // INVARIANT 1: fresh per page entry. Never hoisted out of this loop.
        let mut remap: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();

        let mut page_dictionary = {
            let original = match source.get_object(page_id) {
                Ok(Object::Dictionary(dictionary)) => dictionary,
                _ => {
                    return Err(AppError::damaged(
                        "A page in the source file is not a page object.",
                        Some(format!(
                            "page {} of {}",
                            entry.source_index + 1,
                            entry.source_key
                        )),
                    ))
                }
            };
            copy_dictionary(source, &mut out, original, &mut remap, 0)?
        };

        // INVARIANT 3: resolve anything the page inherited from its ancestors,
        // because the copy's new ancestors do not carry it.
        for key in INHERITABLE {
            if page_dictionary.has(key) {
                continue;
            }
            if let Some(inherited) = inherited_value(source, page_id, key) {
                let copied = copy_value(source, &mut out, &inherited, &mut remap, 0)?;
                page_dictionary.set(key.to_vec(), copied);
            }
        }

        // INVARIANT 4: inherited rotation plus planned rotation, normalised once.
        let source_rotation = read_rotation(&page_dictionary);
        let effective = normalise_rotation(source_rotation + i64::from(entry.rotation));
        page_dictionary.set("Rotate", Object::Integer(effective));

        // Annotations travel with the page, minus their back-references. A
        // dangling /P or /Parent makes some viewers refuse the page outright,
        // and a failed remap drops the whole array rather than the document.
        drop_dangling_annotations(&mut out, &mut page_dictionary);

        // INVARIANT 2: /Parent points at the new tree, never the old one.
        page_dictionary.set("Parent", Object::Reference(pages_id));

        let new_page_id = out.add_object(Object::Dictionary(page_dictionary));
        kids.push(Object::Reference(new_page_id));

        on_page(position as u32 + 1, total);
    }

    let kid_count = kids.len() as i64;
    let mut pages_dictionary = Dictionary::new();
    pages_dictionary.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dictionary.set("Kids", Object::Array(kids));
    pages_dictionary.set("Count", Object::Integer(kid_count));
    if let Ok(slot) = out.get_object_mut(pages_id) {
        *slot = Object::Dictionary(pages_dictionary);
    }

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = out.add_object(Object::Dictionary(catalog));
    out.trailer.set("Root", Object::Reference(catalog_id));

    // /Producer is preserved from the first source rather than replaced with a
    // Libellus string (T-04.8); every other field comes from the draft.
    let preserved_producer = plan
        .sources
        .iter()
        .find_map(|source| documents.get(&source.key))
        .and_then(crate::pdf::meta::producer_of);
    crate::pdf::meta::apply_draft(&mut out, &plan.metadata, preserved_producer.as_deref());

    Ok(out)
}

/// The 1-based convention of `get_pages()` is asserted here once so no other
/// module repeats the `+1` / `-1` arithmetic.
fn source_page_id(source: &Document, zero_based_index: u32) -> Result<ObjectId, AppError> {
    let pages = source.get_pages();
    let one_based = zero_based_index.saturating_add(1);
    match pages.get(&one_based) {
        Some(id) => Ok(*id),
        None => Err(AppError::page_index_out_of_range(
            "This file changed and can no longer be edited as opened.",
            Some(format!(
                "asked for page {} of a {} page file",
                one_based,
                pages.len()
            )),
        )),
    }
}

/// Copies one indirect object into `out`, memoising its new id.
///
/// A placeholder id is registered *before* the body is copied, so a reference
/// cycle between two objects terminates instead of recursing forever.
fn copy_indirect(
    source: &Document,
    out: &mut Document,
    id: ObjectId,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    depth: u32,
) -> Result<ObjectId, AppError> {
    if let Some(existing) = remap.get(&id) {
        return Ok(*existing);
    }
    if depth > MAX_COPY_DEPTH {
        return Err(AppError::damaged(
            "The page tree of this file is nested too deeply to copy.",
            None,
        ));
    }

    let original = match source.get_object(id) {
        Ok(object) => object.clone(),
        Err(_) => {
            return Err(AppError::damaged(
                "A page refers to an object that is not in the file.",
                None,
            ))
        }
    };

    let placeholder = out.add_object(Object::Null);
    remap.insert(id, placeholder);

    let copied = copy_value(source, out, &original, remap, depth + 1)?;
    match out.get_object_mut(placeholder) {
        Ok(slot) => {
            *slot = copied;
            Ok(placeholder)
        }
        Err(_) => Err(AppError::internal(
            "A copied object disappeared from the output document.",
            None,
        )),
    }
}

/// Copies one value, remapping every reference it contains.
fn copy_value(
    source: &Document,
    out: &mut Document,
    value: &Object,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    depth: u32,
) -> Result<Object, AppError> {
    if depth > MAX_COPY_DEPTH {
        return Err(AppError::damaged(
            "The page tree of this file is nested too deeply to copy.",
            None,
        ));
    }

    match value {
        Object::Reference(id) => Ok(Object::Reference(copy_indirect(
            source,
            out,
            *id,
            remap,
            depth + 1,
        )?)),
        Object::Array(items) => {
            let mut copied = Vec::with_capacity(items.len());
            for item in items {
                copied.push(copy_value(source, out, item, remap, depth + 1)?);
            }
            Ok(Object::Array(copied))
        }
        Object::Dictionary(dictionary) => Ok(Object::Dictionary(copy_dictionary(
            source,
            out,
            dictionary,
            remap,
            depth + 1,
        )?)),
        Object::Stream(stream) => {
            // Clone the stream and swap in a remapped dictionary: the content
            // bytes are shared state-free, and the clone keeps whatever
            // compression metadata lopdf tracks privately.
            let dictionary = copy_dictionary(source, out, &stream.dict, remap, depth + 1)?;
            let mut copied = stream.clone();
            copied.dict = dictionary;
            Ok(Object::Stream(copied))
        }
        other => Ok(other.clone()),
    }
}

/// Copies a dictionary, skipping `/Parent` at every level.
fn copy_dictionary(
    source: &Document,
    out: &mut Document,
    dictionary: &Dictionary,
    remap: &mut BTreeMap<ObjectId, ObjectId>,
    depth: u32,
) -> Result<Dictionary, AppError> {
    if depth > MAX_COPY_DEPTH {
        return Err(AppError::damaged(
            "The page tree of this file is nested too deeply to copy.",
            None,
        ));
    }

    let mut copied = Dictionary::new();
    for (key, value) in dictionary.iter() {
        if key.as_slice() == b"Parent" {
            continue;
        }
        copied.set(key.clone(), copy_value(source, out, value, remap, depth + 1)?);
    }
    Ok(copied)
}

/// Walks the source page's `/Parent` chain looking for an inheritable attribute.
fn inherited_value(source: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = Some(page_id);
    let mut hops = 0u32;

    while let Some(id) = current {
        if hops > MAX_COPY_DEPTH {
            return None;
        }
        hops += 1;

        let dictionary = match source.get_object(id) {
            Ok(Object::Dictionary(dictionary)) => dictionary,
            _ => return None,
        };

        if let Ok(value) = dictionary.get(key) {
            return Some(value.clone());
        }

        current = match dictionary.get(b"Parent") {
            Ok(Object::Reference(parent)) => Some(*parent),
            _ => None,
        };
    }

    None
}

fn read_rotation(dictionary: &Dictionary) -> i64 {
    match dictionary.get(b"Rotate") {
        Ok(Object::Integer(value)) => *value,
        _ => 0,
    }
}

/// Normalises any rotation to one of `{0, 90, 180, 270}`.
///
/// A source file carrying a non-multiple of 90 is malformed; it is rounded down
/// rather than rejected, because rejecting would refuse a file the viewer can
/// still display.
pub fn normalise_rotation(value: i64) -> i64 {
    let wrapped = ((value % 360) + 360) % 360;
    wrapped - (wrapped % 90)
}

/// Drops `/Annots` when any annotation cannot be carried across cleanly, and
/// removes the `/P` and `/Parent` back-references from the ones that can.
///
/// The rule is deliberate: an annotation whose back-reference dangles makes some
/// viewers refuse the page, and losing an annotation is a smaller failure than
/// losing the page.
fn drop_dangling_annotations(out: &mut Document, page: &mut Dictionary) {
    let annotation_ids: Vec<ObjectId> = match page.get(b"Annots") {
        Ok(Object::Array(items)) => {
            let mut ids = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Object::Reference(id) => ids.push(*id),
                    _ => {
                        // A direct annotation dictionary is legal but rare; we
                        // cannot rewrite it safely, so the array is dropped.
                        page.remove(b"Annots");
                        return;
                    }
                }
            }
            ids
        }
        Ok(_) => {
            page.remove(b"Annots");
            return;
        }
        Err(_) => return,
    };

    let mut all_clean = true;
    for id in annotation_ids {
        match out.get_object_mut(id) {
            Ok(Object::Dictionary(dictionary)) => {
                dictionary.remove(b"P");
                dictionary.remove(b"Parent");
            }
            _ => all_clean = false,
        }
    }

    if !all_clean {
        page.remove(b"Annots");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_wraps_and_stays_on_the_ladder() {
        assert_eq!(normalise_rotation(0), 0);
        assert_eq!(normalise_rotation(90), 90);
        assert_eq!(normalise_rotation(360), 0);
        assert_eq!(normalise_rotation(-90), 270);
        assert_eq!(normalise_rotation(450), 90);
        assert_eq!(normalise_rotation(270 + 180), 90);
        assert_eq!(normalise_rotation(45), 0);
        assert_eq!(normalise_rotation(-45), 270);
    }

    #[test]
    fn a_two_page_document_grafts_with_distinct_ids() {
        // Build a minimal two-page source in memory rather than from a fixture:
        // fixtures are binary and cannot be authored without a compiler.
        let mut source = Document::with_version("1.7");
        let pages_id = source.add_object(Object::Dictionary(Dictionary::new()));
        let mut page_ids = Vec::new();
        for _ in 0..2 {
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set("MediaBox", Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(595),
                Object::Integer(842),
            ]));
            page_ids.push(source.add_object(Object::Dictionary(page)));
        }
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set(
            "Kids",
            Object::Array(page_ids.iter().map(|id| Object::Reference(*id)).collect()),
        );
        pages.set("Count", Object::Integer(2));
        if let Ok(slot) = source.get_object_mut(pages_id) {
            *slot = Object::Dictionary(pages);
        }
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = source.add_object(Object::Dictionary(catalog));
        source.trailer.set("Root", Object::Reference(catalog_id));

        let mut documents = HashMap::new();
        documents.insert(String::from("k1"), source);

        let plan = PlanDoc {
            sources: vec![crate::pdf::plan::SourceRef {
                key: String::from("k1"),
                path: String::from("/tmp/a.pdf"),
                page_count: 2,
                encrypted: false,
                editable: true,
                stability: String::from("linked"),
            }],
            // Page 1 twice: the duplicate must not share object ids.
            pages: vec![
                crate::pdf::plan::PageEntry {
                    uid: String::from("a"),
                    source_key: String::from("k1"),
                    source_index: 0,
                    rotation: 90,
                },
                crate::pdf::plan::PageEntry {
                    uid: String::from("b"),
                    source_key: String::from("k1"),
                    source_index: 0,
                    rotation: 0,
                },
            ],
            metadata: crate::pdf::plan::MetadataDraft::default(),
        };

        let out = graft_plan(&plan, &documents, &|| false, |_, _| {}).expect("graft");
        assert_eq!(out.get_pages().len(), 2);

        let ids: Vec<ObjectId> = out.get_pages().into_values().collect();
        assert_ne!(ids[0], ids[1], "duplicated pages must not share an object id");

        for id in ids {
            let page = match out.get_object(id) {
                Ok(Object::Dictionary(dictionary)) => dictionary,
                _ => continue,
            };
            assert!(page.has(b"MediaBox"), "inherited MediaBox must be written");
            let rotation = read_rotation(page);
            assert!(matches!(rotation, 0 | 90 | 180 | 270));
        }
    }
}
