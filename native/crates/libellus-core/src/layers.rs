//! Optional-content groups: inventory, show and hide.
//!
//! A layer is a dictionary in the catalog's `/OCProperties`, not a thing this
//! product draws. Showing or hiding one changes the default state in `/D /OFF`
//! and names the group in each page's `/Resources /Properties` map under the
//! same `/OC /Name` the content already uses. No content stream is rewritten:
//! a hidden layer stays in the file and can be shown again later.
//!
//! A page whose decoded content has no `/OC` marked content is reported, not
//! repaired. Adding a `/Properties` entry to such a page is harmless but cannot
//! make a mark appear or disappear, and a report that omitted the fact would
//! look like a successful hide on a page with nothing to hide.

use std::collections::BTreeSet;

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::overlay::write::page_resources;
use crate::overlay::PageSelection;
use crate::pdf::objects;

/// One `/OCG` from `/OCProperties /OCGs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerInfo {
    pub name: String,
    pub object: ObjectId,
    /// False when the object is in `/D /OFF`.
    pub visible: bool,
}

/// One requested state change, by the name a reader sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerChange {
    pub name: String,
    pub visible: bool,
}

/// The layer changes a save must apply, and the pages that receive the property
/// map entries.
#[derive(Debug, Clone, Default)]
pub struct LayerMaterialisation {
    pub changes: Vec<LayerChange>,
    pub pages: Option<PageSelection>,
}

/// Lists layers in `/OCGs` order with their default state.
pub fn list(doc: &Document) -> Vec<LayerInfo> {
    let Some((_, properties)) = oc_properties(doc) else {
        return Vec::new();
    };
    let Some(groups) = dict_get_resolved(doc, &properties, b"OCGs")
        .and_then(|value| match value {
            Object::Array(items) => Some(items),
            _ => None,
        })
    else {
        return Vec::new();
    };

    let hidden: BTreeSet<ObjectId> = dict_get_resolved(doc, &properties, b"D")
        .and_then(|value| match value {
            Object::Dictionary(dict) => dict_get_resolved(doc, dict, b"OFF"),
            _ => None,
        })
        .and_then(|value| match value {
            Object::Array(items) => Some(items),
            _ => None,
        })
        .map(|items| {
            items
                .iter()
                .filter_map(|item| match item {
                    Object::Reference(id) => Some(*id),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();

    let mut out = Vec::with_capacity(groups.len());
    for group in groups {
        let Object::Reference(id) = group else {
            continue;
        };
        let Some(dict) = objects::object_at(doc, *id).and_then(|object| match object {
            Object::Dictionary(dict) => Some(dict),
            Object::Stream(stream) => Some(&stream.dict),
            _ => None,
        }) else {
            continue;
        };
        let name = objects::get_string_bytes(dict, b"Name")
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_else(|| format!("OCG {}", id.0));
        out.push(LayerInfo {
            name,
            object: *id,
            visible: !hidden.contains(id),
        });
    }
    out
}

/// Applies `request` to the catalog and the selected pages.
pub fn apply(
    doc: &mut Document,
    page_ids: &[ObjectId],
    request: &LayerMaterialisation,
) -> CoreResult<()> {
    if request.changes.is_empty() {
        return Ok(());
    }

    let available = list(doc);
    let mut targets: Vec<(String, ObjectId, bool)> = Vec::new();
    for change in &request.changes {
        let layer = available
            .iter()
            .find(|layer| layer.name == change.name)
            .ok_or_else(|| {
                CoreError::new(ErrorCode::Unsupported)
                    .with_message(format!(
                        "The document has no layer named `{}`, so nothing was written.",
                        change.name
                    ))
                    .with_detail("layers --list shows the names in this file")
            })?;
        targets.push((layer.name.clone(), layer.object, change.visible));
    }

    set_default_state(doc, &targets)?;

    let Some(selection) = &request.pages else {
        return Ok(());
    };
    for (position, page_id) in page_ids.iter().enumerate() {
        let index = u32::try_from(position).unwrap_or(u32::MAX);
        if !selection.selects(index) {
            continue;
        }
        add_page_properties(doc, *page_id, &targets)?;
    }
    Ok(())
}

/// 1-based pages whose decoded content has no `/OC` marked-content operator.
pub fn pages_without_marked_content(doc: &Document, pages: &[ObjectId]) -> Vec<u32> {
    let mut out = Vec::new();
    for (position, page_id) in pages.iter().enumerate() {
        let page = match objects::dictionary_of(doc, *page_id) {
            Some(page) => page,
            None => continue,
        };
        let mut content = Vec::new();
        if let Some(entry) = objects::dict_get(page, b"Contents") {
            append_contents(doc, entry, &mut content);
        }
        if !has_oc_marked_content(&content) {
            out.push(u32::try_from(position).unwrap_or(u32::MAX).saturating_add(1));
        }
    }
    out
}

fn append_contents(doc: &Document, entry: &Object, out: &mut Vec<u8>) {
    match objects::resolve(doc, entry) {
        Some(Object::Array(items)) => {
            for item in items {
                if let Some(stream) = objects::as_stream(doc, item) {
                    let (bytes, _) = objects::stream_content(stream);
                    out.extend_from_slice(bytes.as_ref());
                    out.push(b'\n');
                }
            }
        }
        Some(other) => {
            if let Some(stream) = objects::as_stream(doc, other) {
                let (bytes, _) = objects::stream_content(stream);
                out.extend_from_slice(bytes.as_ref());
            }
        }
        None => {}
    }
}

fn has_oc_marked_content(content: &[u8]) -> bool {
    let needle = b"/OC";
    if content.len() < needle.len() {
        return false;
    }
    for at in 0..=content.len() - needle.len() {
        if &content[at..at + needle.len()] != needle {
            continue;
        }
        let before_ok = at == 0
            || content[at - 1].is_ascii_whitespace()
            || matches!(content[at - 1], b'[' | b'<' | b'/');
        let after_ok = content
            .get(at + needle.len())
            .map(|byte| byte.is_ascii_whitespace())
            .unwrap_or(false);
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

fn oc_properties(doc: &Document) -> Option<(Option<ObjectId>, Dictionary)> {
    let root = objects::catalog_id(doc)?;
    let catalog = objects::dictionary_of(doc, root)?;
    match objects::dict_get(catalog, b"OCProperties")? {
        Object::Dictionary(dict) => Some((None, dict.clone())),
        Object::Reference(id) => objects::dictionary_of(doc, *id).map(|dict| (Some(*id), dict.clone())),
        _ => None,
    }
}

fn dict_get_resolved<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let value = objects::dict_get(dict, key)?;
    objects::resolve(doc, value)
}

fn set_default_state(doc: &mut Document, targets: &[(String, ObjectId, bool)]) -> CoreResult<()> {
    let Some((owner, mut properties)) = oc_properties(doc) else {
        return Err(no_layers());
    };

    let (default_owner, mut default) = match objects::dict_get(&properties, b"D") {
        Some(Object::Reference(id)) => {
            let dict = objects::dictionary_of(doc, *id).cloned().unwrap_or_default();
            (Some(*id), dict)
        }
        Some(Object::Dictionary(dict)) => (None, dict.clone()),
        _ => (None, Dictionary::new()),
    };

    let mut off: Vec<Object> = match dict_get_resolved(doc, &default, b"OFF") {
        Some(Object::Array(items)) => items.clone(),
        _ => Vec::new(),
    };
    for (_, id, visible) in targets {
        off.retain(|item| !is_reference_to(item, *id));
        if !visible {
            off.push(objects::ref_of(*id));
        }
    }
    objects::set_object(&mut default, b"OFF", objects::array_object(off));

    if let Some(id) = default_owner {
        let dict = objects::dictionary_mut(doc, id).ok_or_else(no_layers)?;
        *dict = default;
    } else {
        objects::set_object(&mut properties, b"D", objects::dict_object(default));
    }

    if let Some(id) = owner {
        let dict = objects::dictionary_mut(doc, id).ok_or_else(no_layers)?;
        *dict = properties;
    } else {
        let root = objects::catalog_id(doc).ok_or_else(no_layers)?;
        let catalog = objects::dictionary_mut(doc, root).ok_or_else(no_layers)?;
        objects::set_object(catalog, b"OCProperties", objects::dict_object(properties));
    }
    Ok(())
}

fn add_page_properties(
    doc: &mut Document,
    page_id: ObjectId,
    targets: &[(String, ObjectId, bool)],
) -> CoreResult<()> {
    let (mut resources, _) = page_resources(doc, page_id)?;
    let mut properties = match dict_get_resolved(doc, &resources, b"Properties") {
        Some(Object::Dictionary(dict)) => dict.clone(),
        _ => Dictionary::new(),
    };
    for (name, id, _) in targets {
        objects::set_object(&mut properties, name.as_bytes(), objects::ref_of(*id));
    }
    objects::set_object(
        &mut resources,
        b"Properties",
        objects::dict_object(properties),
    );
    let page = objects::dictionary_mut(doc, page_id).ok_or_else(|| {
        CoreError::new(ErrorCode::Internal)
            .with_message("A page that was about to receive layers is no longer in the document.")
    })?;
    objects::set_object(page, b"Resources", objects::dict_object(resources));
    Ok(())
}

fn is_reference_to(object: &Object, id: ObjectId) -> bool {
    matches!(object, Object::Reference(found) if *found == id)
}

fn no_layers() -> CoreError {
    CoreError::new(ErrorCode::Unsupported)
        .with_message("This document has no layer dictionary, so nothing was written.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::objects::{add_object, array_object, dict_object, get_string_bytes, name_object, ref_of, string_object, trailer_set};

    fn layer(doc: &mut Document, name: &str) -> ObjectId {
        let mut dict = Dictionary::new();
        objects::set_object(&mut dict, b"Type", name_object("OCG"));
        objects::set_object(&mut dict, b"Name", string_object(name.as_bytes().to_vec()));
        add_object(doc, dict_object(dict))
    }

    fn document_with_layers() -> (Document, ObjectId, ObjectId, ObjectId) {
        let mut doc = Document::with_version("1.7");
        let watermark = layer(&mut doc, "Watermark");
        let notes = layer(&mut doc, "Notes");
        let mut default = Dictionary::new();
        objects::set_object(
            &mut default,
            b"OFF",
            array_object(vec![ref_of(watermark)]),
        );
        let default_id = add_object(&mut doc, dict_object(default));
        let mut properties = Dictionary::new();
        objects::set_object(
            &mut properties,
            b"OCGs",
            array_object(vec![ref_of(watermark), ref_of(notes)]),
        );
        objects::set_object(&mut properties, b"D", ref_of(default_id));
        let properties_id = add_object(&mut doc, dict_object(properties));
        let mut catalog = Dictionary::new();
        objects::set_object(&mut catalog, b"Type", name_object("Catalog"));
        objects::set_object(&mut catalog, b"OCProperties", ref_of(properties_id));
        let root = add_object(&mut doc, dict_object(catalog));
        trailer_set(&mut doc, b"Root", ref_of(root));
        (doc, root, watermark, notes)
    }

    #[test]
    fn a_layer_list_reports_default_state_in_ocgs_order() {
        let (doc, _, _, _) = document_with_layers();
        let found = list(&doc);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "Watermark");
        assert!(!found[0].visible);
        assert_eq!(found[1].name, "Notes");
        assert!(found[1].visible);
    }

    #[test]
    fn hiding_a_layer_adds_it_to_default_off() {
        let (mut doc, _, _, notes) = document_with_layers();
        let request = LayerMaterialisation {
            changes: vec![LayerChange {
                name: "Notes".to_string(),
                visible: false,
            }],
            pages: None,
        };
        apply(&mut doc, &[], &request).expect("applied");
        assert!(!list(&doc)[1].visible);
        let root = objects::catalog_id(&doc).expect("root");
        let catalog = objects::dictionary_of(&doc, root).expect("catalog");
        let properties = dict_get_resolved(&doc, catalog, b"OCProperties").expect("properties");
        let default = dict_get_resolved(&doc, objects::dict_of(&doc, properties).expect("dict"), b"D")
            .expect("default");
        let off = objects::dict_of(&doc, default).and_then(|dict| objects::get_array(dict, b"OFF"));
        assert!(off.is_some_and(|items| items.contains(&ref_of(notes))));
    }

    #[test]
    fn showing_a_layer_removes_it_from_default_off() {
        let (mut doc, _, watermark, _) = document_with_layers();
        let request = LayerMaterialisation {
            changes: vec![LayerChange {
                name: "Watermark".to_string(),
                visible: true,
            }],
            pages: None,
        };
        apply(&mut doc, &[], &request).expect("applied");
        assert!(list(&doc)[0].visible);
        let _ = watermark;
    }

    #[test]
    fn a_selected_page_receives_the_property_map_entry() {
        let (mut doc, _, watermark, _) = document_with_layers();
        let mut page = Dictionary::new();
        let page_id = add_object(&mut doc, dict_object(page));
        let request = LayerMaterialisation {
            changes: vec![LayerChange {
                name: "Watermark".to_string(),
                visible: false,
            }],
            pages: Some(PageSelection::All),
        };
        apply(&mut doc, &[page_id], &request).expect("applied");
        page = objects::dictionary_of(&doc, page_id).expect("page").clone();
        let resources = dict_get_resolved(&doc, &page, b"Resources").expect("resources");
        let resources = objects::dict_of(&doc, resources).expect("resources dict");
        let properties = dict_get_resolved(&doc, resources, b"Properties").expect("properties");
        let properties = objects::dict_of(&doc, properties).expect("properties dict");
        assert!(
            matches!(objects::dict_get(properties, b"Watermark"), Some(Object::Reference(id)) if *id == watermark)
        );
    }

    #[test]
    fn a_page_without_oc_operators_is_reported() {
        let (mut doc, _, _, _) = document_with_layers();
        let mut plain = Dictionary::new();
        objects::set_object(
            &mut plain,
            b"Contents",
            Object::Stream(objects::make_stream(Dictionary::new(), b"(hello) Tj".to_vec())),
        );
        let plain_id = add_object(&mut doc, dict_object(plain));
        let mut marked = Dictionary::new();
        objects::set_object(
            &mut marked,
            b"Contents",
            Object::Stream(objects::make_stream(
                Dictionary::new(),
                b"/OC /Watermark BDC\nEMC\n".to_vec(),
            )),
        );
        let marked_id = add_object(&mut doc, dict_object(marked));

        assert_eq!(
            pages_without_marked_content(&doc, &[plain_id, marked_id]),
            vec![1]
        );
    }

    #[test]
    fn an_unknown_layer_name_is_refused() {
        let (mut doc, _, _, _) = document_with_layers();
        let request = LayerMaterialisation {
            changes: vec![LayerChange {
                name: "Missing".to_string(),
                visible: false,
            }],
            pages: None,
        };
        let error = apply(&mut doc, &[], &request).expect_err("unknown layer");
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert!(error.message.contains("Missing"));
    }
}
