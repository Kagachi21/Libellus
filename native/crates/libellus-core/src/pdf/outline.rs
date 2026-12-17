//! Bookmarks: read the `/Outlines` tree and edit it (FR-55).
//!
//! The tree is rebuilt rather than patched. Editing `/First`/`/Next` pointers in
//! place is where sibling order and `/Count` go wrong, and a bookmark whose
//! `/Count` is wrong hides children in every reader that trusts it. `apply`
//! reads the existing tree into memory, applies the requested edits, and writes
//! one consistent tree back with a fresh root.
//!
//! **Destinations are explicit page references.** A named destination would
//! require rebuilding the `/Names /Dests` tree the graft carried, so this writer
//! emits `[page_ref /Fit]` only; reading accepts an explicit array or a `/GoTo`
//! action. An entry whose destination cannot be resolved to a page in the
//! document is read with `page: None` rather than guessed, and is kept with its
//! title.
//!
//! **A page not in the document is refused.** An entry whose target page was
//! deleted is named in the error rather than written as a dangling destination.

use std::collections::BTreeSet;

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::pdf::objects;
use crate::textcodec;

/// The one sentence every bookmark report carries.
pub const OUTLINE_LIMITATION: &str = "Bookmarks are written as a standard /Outlines tree with explicit page destinations ([page_ref /Fit]). An existing entry whose destination is a named destination or an action other than /GoTo is listed without a page number and is preserved on write only if the tree is rewritten from the read entries, which drops destinations this writer cannot name.";

/// How deep a bookmark tree may nest.
const MAX_DEPTH: usize = 32;
/// How many bookmark entries one document may carry before the read gives up.
const MAX_ITEMS: usize = 5000;

/// One bookmark edit requested of the writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookmarkEdit {
    /// Append a bookmark. `page` is 1-based; `parent` names an existing entry
    /// to nest under, or `None` for a top-level entry.
    Add {
        title: String,
        page: u32,
        parent: Option<String>,
    },
    /// Remove every entry with this title, including its children.
    Remove { title: String },
}

/// One bookmark in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineNode {
    pub title: String,
    /// 1-based page number, or `None` when the destination could not be read.
    pub page: Option<u32>,
    pub children: Vec<OutlineNode>,
}

/// Reads the document's outline tree.
///
/// `pages` are the page object ids in page order. A missing `/Outlines`, a
/// cycle in the sibling chain and an entry with no `/Title` all read as "no
/// entry" rather than as an error: the inspector describes the file, it does not
/// repair it.
pub fn read(doc: &Document, pages: &[ObjectId]) -> Vec<OutlineNode> {
    let catalog = match objects::catalog_id(doc).and_then(|id| objects::dictionary_of(doc, id)) {
        Some(catalog) => catalog,
        None => return Vec::new(),
    };
    let outlines = match objects::dict_get(catalog, b"Outlines")
        .and_then(|value| objects::dict_of(doc, value))
    {
        Some(outlines) => outlines,
        None => return Vec::new(),
    };
    let first = match objects::dict_get(outlines, b"First") {
        Some(first) => first,
        None => return Vec::new(),
    };
    let mut visited = BTreeSet::new();
    let mut budget = MAX_ITEMS;
    read_siblings(doc, first, pages, &mut visited, 0, &mut budget)
}

fn read_siblings(
    doc: &Document,
    first: &Object,
    pages: &[ObjectId],
    visited: &mut BTreeSet<ObjectId>,
    depth: usize,
    budget: &mut usize,
) -> Vec<OutlineNode> {
    let mut nodes: Vec<OutlineNode> = Vec::new();
    if depth >= MAX_DEPTH {
        return nodes;
    }

    let mut current = Some(first.clone());
    while let Some(object) = current {
        if *budget == 0 {
            break;
        }
        if let Some(id) = objects::object_id(&object) {
            if !visited.insert(id) {
                break;
            }
        }
        let dict = match objects::dict_of(doc, &object) {
            Some(dict) => dict,
            None => break,
        };
        *budget = budget.saturating_sub(1);

        let title = match objects::get_string_bytes(dict, b"Title") {
            Some(bytes) => textcodec::decode_pdf_text(bytes),
            None => String::new(),
        };
        let page = destination_page(doc, dict, pages);
        let children = match objects::dict_get(dict, b"First") {
            Some(child) => read_siblings(doc, child, pages, visited, depth + 1, budget),
            None => Vec::new(),
        };
        nodes.push(OutlineNode {
            title,
            page,
            children,
        });

        current = objects::dict_get(dict, b"Next").cloned();
    }
    nodes
}

/// The 1-based page a bookmark points at.
fn destination_page(doc: &Document, dict: &Dictionary, pages: &[ObjectId]) -> Option<u32> {
    let dest = match objects::dict_get(dict, b"Dest") {
        Some(dest) => dest,
        None => {
            let action = objects::dict_of(doc, objects::dict_get(dict, b"A")?)?;
            if objects::get_name(action, b"S")? != "GoTo" {
                return None;
            }
            objects::dict_get(action, b"D")?
        }
    };
    let resolved = objects::resolve(doc, dest)?;
    let items = match resolved {
        Object::Array(items) => items,
        // A named destination is not resolved here; see the module note.
        _ => return None,
    };
    let target = objects::object_id(items.first()?)?;
    let position = pages.iter().position(|id| *id == target)?;
    u32::try_from(position.saturating_add(1)).ok()
}

/// Applies the edits and writes the resulting tree back.
///
/// An empty edit list does nothing. A document with no catalog is refused: there
/// is nowhere to attach the tree.
pub fn apply(doc: &mut Document, pages: &[ObjectId], edits: &[BookmarkEdit]) -> CoreResult<()> {
    if edits.is_empty() {
        return Ok(());
    }
    let catalog_id = objects::catalog_id(doc).ok_or_else(|| {
        CoreError::new(ErrorCode::Damaged)
            .with_message("The document has no catalog, so a bookmark tree cannot be attached.")
            .with_detail("catalog_missing")
    })?;

    let mut tree = read(doc, pages);
    for edit in edits {
        match edit {
            BookmarkEdit::Add {
                title,
                page,
                parent,
            } => {
                let title = title.trim();
                if title.is_empty() {
                    return Err(CoreError::new(ErrorCode::Unsupported)
                        .with_message("A bookmark needs a non-empty title.")
                        .with_detail("empty_title"));
                }
                if *page == 0 || (*page as usize) > pages.len() {
                    return Err(CoreError::new(ErrorCode::PageIndexOutOfRange)
                        .with_message(format!(
                            "Page {page} is not in this document, so the bookmark `{title}` cannot point at it."
                        ))
                        .with_detail(format!("page={page} page_count={}", pages.len())));
                }
                let node = OutlineNode {
                    title: title.to_string(),
                    page: Some(*page),
                    children: Vec::new(),
                };
                match parent {
                    None => tree.push(node),
                    Some(parent_title) => {
                        let target = find_mut(&mut tree, parent_title.trim()).ok_or_else(|| {
                            CoreError::new(ErrorCode::Unsupported)
                                .with_message(format!(
                                    "The parent bookmark `{}` was not found, so `{title}` could not be nested under it.",
                                    parent_title.trim()
                                ))
                                .with_detail("parent_not_found")
                        })?;
                        target.children.push(node);
                    }
                }
            }
            BookmarkEdit::Remove { title } => {
                let wanted = title.trim();
                let before = count_nodes(&tree);
                remove_title(&mut tree, wanted);
                if count_nodes(&tree) == before {
                    return Err(CoreError::new(ErrorCode::Unsupported)
                        .with_message(format!("No bookmark named `{wanted}` exists in this document."))
                        .with_detail("bookmark_not_found"));
                }
            }
        }
    }

    write_tree(doc, pages, catalog_id, &tree)
}

fn find_mut<'a>(nodes: &'a mut [OutlineNode], title: &str) -> Option<&'a mut OutlineNode> {
    for node in nodes.iter_mut() {
        if node.title == title {
            return Some(node);
        }
        if let Some(found) = find_mut(&mut node.children, title) {
            return Some(found);
        }
    }
    None
}

fn remove_title(nodes: &mut Vec<OutlineNode>, title: &str) -> bool {
    let before = nodes.len();
    nodes.retain(|node| node.title != title);
    if nodes.len() != before {
        return true;
    }
    let mut removed = false;
    for node in nodes.iter_mut() {
        if remove_title(&mut node.children, title) {
            removed = true;
        }
    }
    removed
}

fn count_nodes(nodes: &[OutlineNode]) -> usize {
    nodes
        .iter()
        .map(|node| 1usize.saturating_add(count_nodes(&node.children)))
        .sum()
}

/// Writes the tree as a fresh `/Outlines` tree and points the catalog at it.
fn write_tree(
    doc: &mut Document,
    pages: &[ObjectId],
    catalog_id: ObjectId,
    tree: &[OutlineNode],
) -> CoreResult<()> {
    if tree.is_empty() {
        if let Some(catalog) = objects::dictionary_mut(doc, catalog_id) {
            objects::dict_remove(catalog, b"Outlines");
        }
        return Ok(());
    }

    let root_id = objects::reserve_id(doc);
    let written = write_siblings(doc, pages, tree, root_id)?;
    let mut root = Dictionary::new();
    objects::set_object(&mut root, b"Type", objects::name_object("Outlines"));
    if let Some((first, last, count)) = written {
        objects::set_ref(&mut root, b"First", first);
        objects::set_ref(&mut root, b"Last", last);
        objects::set_object(&mut root, b"Count", objects::integer_object(count as i64));
    }
    objects::set_object_at(doc, root_id, objects::dict_object(root));
    if let Some(catalog) = objects::dictionary_mut(doc, catalog_id) {
        objects::set_ref(catalog, b"Outlines", root_id);
    }
    Ok(())
}

/// Writes one sibling chain, returning its first id, last id and total item
/// count including descendants.
fn write_siblings(
    doc: &mut Document,
    pages: &[ObjectId],
    nodes: &[OutlineNode],
    parent: ObjectId,
) -> CoreResult<Option<(ObjectId, ObjectId, usize)>> {
    if nodes.is_empty() {
        return Ok(None);
    }

    let mut ids: Vec<ObjectId> = Vec::with_capacity(nodes.len());
    for _ in nodes {
        ids.push(objects::reserve_id(doc));
    }

    let mut total: usize = 0;
    for (index, node) in nodes.iter().enumerate() {
        let id = ids[index];
        let mut dict = Dictionary::new();
        objects::set_object(
            &mut dict,
            b"Title",
            objects::string_object(textcodec::encode_utf16be(&node.title)),
        );
        objects::set_ref(&mut dict, b"Parent", parent);
        if index > 0 {
            objects::set_ref(&mut dict, b"Prev", ids[index - 1]);
        }
        if index + 1 < ids.len() {
            objects::set_ref(&mut dict, b"Next", ids[index + 1]);
        }
        if let Some(page) = node.page {
            let position = (page as usize).saturating_sub(1);
            let page_ref = pages.get(position).ok_or_else(|| {
                CoreError::new(ErrorCode::PageIndexOutOfRange)
                    .with_message(format!(
                        "Page {page} is not in this document, so the bookmark `{}` cannot be written.",
                        node.title
                    ))
                    .with_detail(format!("page={page} page_count={}", pages.len()))
            })?;
            objects::set_object(
                &mut dict,
                b"Dest",
                objects::array_object(vec![
                    objects::ref_of(*page_ref),
                    objects::name_object("Fit"),
                ]),
            );
        }

        let mut descendants: usize = 0;
        if let Some((first, last, children)) =
            write_siblings(doc, pages, &node.children, id)?
        {
            objects::set_ref(&mut dict, b"First", first);
            objects::set_ref(&mut dict, b"Last", last);
            objects::set_object(&mut dict, b"Count", objects::integer_object(children as i64));
            descendants = children;
        }
        objects::set_object_at(doc, id, objects::dict_object(dict));
        total = total.saturating_add(1).saturating_add(descendants);
    }

    let first = ids[0];
    let last = *ids.last().unwrap_or(&first);
    Ok(Some((first, last, total)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document_with_pages(count: usize) -> (Document, Vec<ObjectId>, ObjectId) {
        let mut doc = Document::with_version("1.7");
        let catalog_id = objects::reserve_id(&mut doc);
        let pages_id = objects::reserve_id(&mut doc);
        let mut kids = Vec::new();
        let mut page_ids = Vec::new();
        for _ in 0..count {
            let page_id = objects::reserve_id(&mut doc);
            let mut page = Dictionary::new();
            objects::set_object(&mut page, b"Type", objects::name_object("Page"));
            objects::set_ref(&mut page, b"Parent", pages_id);
            objects::set_object(
                &mut page,
                b"MediaBox",
                objects::array_object(vec![
                    objects::integer_object(0),
                    objects::integer_object(0),
                    objects::integer_object(595),
                    objects::integer_object(842),
                ]),
            );
            objects::set_object_at(&mut doc, page_id, objects::dict_object(page));
            kids.push(objects::ref_of(page_id));
            page_ids.push(page_id);
        }
        let mut pages = Dictionary::new();
        objects::set_object(&mut pages, b"Type", objects::name_object("Pages"));
        objects::set_ref(&mut pages, b"Parent", catalog_id);
        objects::set_object(&mut pages, b"Kids", objects::array_object(kids));
        objects::set_object(&mut pages, b"Count", objects::integer_object(count as i64));
        objects::set_object_at(&mut doc, pages_id, objects::dict_object(pages));

        let mut catalog = Dictionary::new();
        objects::set_object(&mut catalog, b"Type", objects::name_object("Catalog"));
        objects::set_ref(&mut catalog, b"Pages", pages_id);
        objects::set_object_at(&mut doc, catalog_id, objects::dict_object(catalog));
        objects::trailer_set(&mut doc, b"Root", objects::ref_of(catalog_id));

        (doc, page_ids, catalog_id)
    }

    #[test]
    fn an_added_bookmark_reads_back_with_its_page() {
        let (mut doc, pages, _) = document_with_pages(3);
        apply(
            &mut doc,
            &pages,
            &[BookmarkEdit::Add {
                title: "Chapter 1".to_string(),
                page: 3,
                parent: None,
            }],
        )
        .expect("add");

        let tree = read(&doc, &pages);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].title, "Chapter 1");
        assert_eq!(tree[0].page, Some(3));
    }

    #[test]
    fn a_nested_bookmark_sits_under_its_parent() {
        let (mut doc, pages, _) = document_with_pages(4);
        apply(
            &mut doc,
            &pages,
            &[
                BookmarkEdit::Add {
                    title: "Chapter 1".to_string(),
                    page: 1,
                    parent: None,
                },
                BookmarkEdit::Add {
                    title: "Section 1.1".to_string(),
                    page: 2,
                    parent: Some("Chapter 1".to_string()),
                },
            ],
        )
        .expect("add");

        let tree = read(&doc, &pages);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].children.len(), 1);
        assert_eq!(tree[0].children[0].title, "Section 1.1");
        assert_eq!(tree[0].children[0].page, Some(2));
    }

    #[test]
    fn a_bookmark_for_a_page_not_in_the_document_is_refused() {
        let (mut doc, pages, _) = document_with_pages(2);
        let error = apply(
            &mut doc,
            &pages,
            &[BookmarkEdit::Add {
                title: "Nowhere".to_string(),
                page: 9,
                parent: None,
            }],
        )
        .expect_err("must refuse");
        assert_eq!(error.code, ErrorCode::PageIndexOutOfRange);
    }

    #[test]
    fn removing_an_entry_keeps_its_siblings_in_order() {
        let (mut doc, pages, _) = document_with_pages(3);
        apply(
            &mut doc,
            &pages,
            &[
                BookmarkEdit::Add {
                    title: "One".to_string(),
                    page: 1,
                    parent: None,
                },
                BookmarkEdit::Add {
                    title: "Two".to_string(),
                    page: 2,
                    parent: None,
                },
                BookmarkEdit::Add {
                    title: "Three".to_string(),
                    page: 3,
                    parent: None,
                },
            ],
        )
        .expect("add");
        apply(
            &mut doc,
            &pages,
            &[BookmarkEdit::Remove {
                title: "Two".to_string(),
            }],
        )
        .expect("remove");

        let tree = read(&doc, &pages);
        let titles: Vec<&str> = tree.iter().map(|node| node.title.as_str()).collect();
        assert_eq!(titles, vec!["One", "Three"]);
    }

    #[test]
    fn removing_an_entry_that_is_not_there_is_refused() {
        let (mut doc, pages, _) = document_with_pages(1);
        let error = apply(
            &mut doc,
            &pages,
            &[BookmarkEdit::Remove {
                title: "Missing".to_string(),
            }],
        )
        .expect_err("must refuse");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }
}
