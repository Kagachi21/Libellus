//! The graft's acceptance instrument.
//!
//! Every fixture is built here, at test time, with `lopdf`. There are no fixture
//! PDFs on disk and no `tests/support` module: a fixture that has to be regenerated
//! by hand is a fixture nobody regenerates, and a binary blob in the repository is
//! the one file a reviewer cannot read.
//!
//! Each test is named for the defect it would catch rather than for the function it
//! calls, because a test named `graft_works` tells a future reader nothing about
//! what breaks when it goes red.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lopdf::{Dictionary, Document, Object, ObjectId};

use libellus_core::error::ErrorCode;
use libellus_core::geom::{PdfRect, Rotation};
use libellus_core::job::{CancelToken, Progress};
use libellus_core::pdf::atomic::CollisionPolicy;
use libellus_core::pdf::graft::{self, SourceSet};
use libellus_core::pdf::objects;
use libellus_core::pdf::save::{write_document, Materialisation};
use libellus_core::pdf::PdfCtx;
use libellus_core::plan::{identity, DocumentModel};
use libellus_core::source::{SourceKey, SourceRef};
use libellus_core::store::SourceStore;

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

const KEY_TYPE: &[u8] = b"Type";
const KEY_PARENT: &[u8] = b"Parent";
const KEY_KIDS: &[u8] = b"Kids";
const KEY_COUNT: &[u8] = b"Count";
const KEY_PAGES: &[u8] = b"Pages";
const KEY_CONTENTS: &[u8] = b"Contents";
const KEY_MEDIA_BOX: &[u8] = b"MediaBox";
const KEY_CROP_BOX: &[u8] = b"CropBox";
const KEY_RESOURCES: &[u8] = b"Resources";
const KEY_ROTATE: &[u8] = b"Rotate";
const KEY_ROOT: &[u8] = b"Root";
const KEY_OUTLINES: &[u8] = b"Outlines";
const KEY_NAMES: &[u8] = b"Names";
const KEY_DESTS: &[u8] = b"Dests";
const KEY_TITLE: &[u8] = b"Title";
const KEY_DEST: &[u8] = b"Dest";
const KEY_FIRST: &[u8] = b"First";
const KEY_LAST: &[u8] = b"Last";
const KEY_NEXT: &[u8] = b"Next";
const KEY_PREV: &[u8] = b"Prev";

const LETTER: (f64, f64) = (612.0, 792.0);

// ---------------------------------------------------------------------------
// Fixture builder
// ---------------------------------------------------------------------------

/// Builds a small, valid PDF one page at a time.
///
/// The `/MediaBox` lives on the `/Pages` node rather than on each page on purpose:
/// every page in every fixture therefore *inherits* it, which is the shape the
/// materialisation rule exists for.
struct Fixture {
    doc: Document,
    pages_id: ObjectId,
    page_ids: Vec<ObjectId>,
    pages_extra: Dictionary,
    catalog_extra: Dictionary,
}

impl Fixture {
    fn new() -> Self {
        let mut doc = Document::with_version("1.7");
        let pages_id = objects::reserve_id(&mut doc);
        Self {
            doc,
            pages_id,
            page_ids: Vec::new(),
            pages_extra: Dictionary::new(),
            catalog_extra: Dictionary::new(),
        }
    }

    fn page(&mut self, token: &str) -> &mut Self {
        self.page_rotated(token, 0)
    }

    fn page_rotated(&mut self, token: &str, rotate: i64) -> &mut Self {
        let contents = objects::add_object(
            &mut self.doc,
            Object::Stream(objects::make_stream(
                Dictionary::new(),
                format!("BT ({token}) Tj ET").into_bytes(),
            )),
        );

        let mut page = Dictionary::new();
        objects::set_object(&mut page, KEY_TYPE, objects::name_object("Page"));
        objects::set_ref(&mut page, KEY_PARENT, self.pages_id);
        objects::set_ref(&mut page, KEY_CONTENTS, contents);
        // `/Rotate 0` is written only when the caller asked for it, so a fixture
        // with no rotation has no `/Rotate` key at all — which is what a page
        // produced by most writers looks like.
        if rotate != 0 {
            objects::set_object(&mut page, KEY_ROTATE, objects::integer_object(rotate));
        }

        let id = objects::add_object(&mut self.doc, objects::dict_object(page));
        self.page_ids.push(id);
        self
    }

    /// Adds a `/CropBox` to one page, so "not defaulted to the media box" is
    /// observable.
    fn crop_box_on_page(&mut self, index: usize, rect: PdfRect) -> &mut Self {
        let page_id = match self.page_ids.get(index) {
            Some(id) => *id,
            None => return self,
        };
        if let Some(page) = objects::dictionary_mut(&mut self.doc, page_id) {
            objects::set_object(
                page,
                KEY_CROP_BOX,
                objects::array_object(objects::array_from_rect(rect)),
            );
        }
        self
    }

    /// Adds a flat `/Outlines` list, one item per `(title, page index)`.
    fn with_outlines(&mut self, items: &[(&str, usize)]) -> &mut Self {
        let outlines_id = objects::reserve_id(&mut self.doc);
        let mut ids: Vec<ObjectId> = Vec::with_capacity(items.len());
        for _ in items {
            ids.push(objects::reserve_id(&mut self.doc));
        }

        for (position, (title, page_index)) in items.iter().enumerate() {
            let page_id = match self.page_ids.get(*page_index) {
                Some(id) => *id,
                None => continue,
            };
            let item_id = match ids.get(position) {
                Some(id) => *id,
                None => continue,
            };

            let mut item = Dictionary::new();
            objects::set_object(
                &mut item,
                KEY_TITLE,
                objects::string_object(title.as_bytes().to_vec()),
            );
            objects::set_ref(&mut item, KEY_PARENT, outlines_id);
            if position > 0 {
                if let Some(previous) = ids.get(position - 1) {
                    objects::set_ref(&mut item, KEY_PREV, *previous);
                }
            }
            if let Some(next) = ids.get(position + 1) {
                objects::set_ref(&mut item, KEY_NEXT, *next);
            }
            objects::set_object(
                &mut item,
                KEY_DEST,
                objects::array_object(vec![
                    objects::ref_of(page_id),
                    objects::name_object("Fit"),
                ]),
            );
            objects::set_object_at(&mut self.doc, item_id, objects::dict_object(item));
        }

        let mut outlines = Dictionary::new();
        objects::set_object(&mut outlines, KEY_TYPE, objects::name_object("Outlines"));
        if let Some(first) = ids.first() {
            objects::set_ref(&mut outlines, KEY_FIRST, *first);
        }
        if let Some(last) = ids.last() {
            objects::set_ref(&mut outlines, KEY_LAST, *last);
        }
        objects::set_object(
            &mut outlines,
            KEY_COUNT,
            objects::integer_object(ids.len() as i64),
        );
        objects::set_object_at(&mut self.doc, outlines_id, objects::dict_object(outlines));

        objects::set_ref(&mut self.catalog_extra, KEY_OUTLINES, outlines_id);
        self
    }

    /// Adds a flat `/Names` `/Dests` tree, one entry per `(name, page index)`.
    fn with_named_dests(&mut self, pairs: &[(&str, usize)]) -> &mut Self {
        let mut names: Vec<Object> = Vec::new();
        for (name, page_index) in pairs {
            if let Some(page_id) = self.page_ids.get(*page_index) {
                names.push(objects::string_object(name.as_bytes().to_vec()));
                names.push(objects::array_object(vec![
                    objects::ref_of(*page_id),
                    objects::name_object("Fit"),
                ]));
            }
        }

        let mut dests = Dictionary::new();
        objects::set_object(&mut dests, KEY_NAMES, objects::array_object(names));

        let mut names_dict = Dictionary::new();
        objects::set_object(&mut names_dict, KEY_DESTS, objects::dict_object(dests));
        objects::set_object(
            &mut self.catalog_extra,
            KEY_NAMES,
            objects::dict_object(names_dict),
        );
        self
    }

    fn finish(mut self) -> Vec<u8> {
        let kids: Vec<Object> = self.page_ids.iter().map(|id| objects::ref_of(*id)).collect();
        let count = kids.len() as i64;

        let mut pages = self.pages_extra;
        objects::set_object(&mut pages, KEY_TYPE, objects::name_object("Pages"));
        objects::set_object(&mut pages, KEY_KIDS, objects::array_object(kids));
        objects::set_object(&mut pages, KEY_COUNT, objects::integer_object(count));
        if objects::dict_get(&pages, KEY_MEDIA_BOX).is_none() {
            objects::set_object(
                &mut pages,
                KEY_MEDIA_BOX,
                objects::array_object(objects::array_from_rect(PdfRect::new(
                    0.0, 0.0, LETTER.0, LETTER.1,
                ))),
            );
        }
        objects::set_object_at(&mut self.doc, self.pages_id, objects::dict_object(pages));

        let mut catalog = self.catalog_extra;
        objects::set_object(&mut catalog, KEY_TYPE, objects::name_object("Catalog"));
        objects::set_ref(&mut catalog, KEY_PAGES, self.pages_id);
        let catalog_id = objects::add_object(&mut self.doc, objects::dict_object(catalog));
        objects::trailer_set(&mut self.doc, KEY_ROOT, objects::ref_of(catalog_id));

        let mut bytes: Vec<u8> = Vec::new();
        self.doc.save_to(&mut bytes).expect("write the fixture");
        bytes
    }
}

/// A document of `tokens.len()` pages, each carrying its token in a content
/// stream and no `/Rotate` of its own.
fn token_fixture(tokens: &[&str]) -> Vec<u8> {
    let mut fixture = Fixture::new();
    for token in tokens {
        fixture.page(*token);
    }
    fixture.finish()
}

/// A document of `rotates.len()` pages, one per `/Rotate` value.
fn rotated_fixture(rotates: &[i64]) -> Vec<u8> {
    let mut fixture = Fixture::new();
    for (index, rotate) in rotates.iter().enumerate() {
        fixture.page_rotated(&format!("r{index}"), *rotate);
    }
    fixture.finish()
}

/// Three levels: the top `/Pages` carries `/Resources` and `/MediaBox`, the middle
/// one carries `/Rotate 270`, and the leaf page carries nothing but `/Parent`.
fn nested_inheritance_fixture() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");

    let fonts = objects::add_object(
        &mut doc,
        objects::dict_object({
            let mut dict = Dictionary::new();
            objects::set_object(
                &mut dict,
                b"Helvetica".as_slice(),
                objects::dict_object(Dictionary::new()),
            );
            dict
        }),
    );

    let top_id = objects::reserve_id(&mut doc);
    let middle_id = objects::reserve_id(&mut doc);
    let contents = objects::add_object(
        &mut doc,
        Object::Stream(objects::make_stream(
            Dictionary::new(),
            b"BT (nested) Tj ET".to_vec(),
        )),
    );

    let mut page = Dictionary::new();
    objects::set_object(&mut page, KEY_TYPE, objects::name_object("Page"));
    objects::set_ref(&mut page, KEY_PARENT, middle_id);
    objects::set_ref(&mut page, KEY_CONTENTS, contents);
    let page_id = objects::add_object(&mut doc, objects::dict_object(page));

    let mut middle = Dictionary::new();
    objects::set_object(&mut middle, KEY_TYPE, objects::name_object("Pages"));
    objects::set_ref(&mut middle, KEY_PARENT, top_id);
    objects::set_object(&mut middle, KEY_ROTATE, objects::integer_object(270));
    objects::set_object(
        &mut middle,
        KEY_KIDS,
        objects::array_object(vec![objects::ref_of(page_id)]),
    );
    objects::set_object_at(&mut doc, middle_id, objects::dict_object(middle));

    let mut top = Dictionary::new();
    objects::set_object(&mut top, KEY_TYPE, objects::name_object("Pages"));
    objects::set_ref(&mut top, KEY_RESOURCES, fonts);
    objects::set_object(
        &mut top,
        KEY_MEDIA_BOX,
        objects::array_object(objects::array_from_rect(PdfRect::new(0.0, 0.0, 595.0, 842.0))),
    );
    objects::set_object(
        &mut top,
        KEY_KIDS,
        objects::array_object(vec![objects::ref_of(middle_id)]),
    );
    objects::set_object_at(&mut doc, top_id, objects::dict_object(top));

    let mut catalog = Dictionary::new();
    objects::set_object(&mut catalog, KEY_TYPE, objects::name_object("Catalog"));
    objects::set_ref(&mut catalog, KEY_PAGES, top_id);
    let catalog_id = objects::add_object(&mut doc, objects::dict_object(catalog));
    objects::trailer_set(&mut doc, KEY_ROOT, objects::ref_of(catalog_id));

    let mut bytes: Vec<u8> = Vec::new();
    doc.save_to(&mut bytes).expect("write the fixture");
    bytes
}

// ---------------------------------------------------------------------------
// Reading a result
// ---------------------------------------------------------------------------

/// The dictionary an object id names, cloned so the caller is free to keep it.
///
/// Pages, outline items and annotations are all dictionaries, so one reader serves
/// all three.
fn dict_at(doc: &Document, page_id: ObjectId) -> Dictionary {
    objects::dictionary_of(doc, page_id)
        .cloned()
        .expect("the id must name a dictionary")
}

/// The token inside a page's content stream.
fn token_of(doc: &Document, page_id: ObjectId) -> String {
    let dict = dict_at(doc, page_id);
    let contents = objects::dict_get(&dict, KEY_CONTENTS).expect("/Contents");
    let stream = objects::as_stream(doc, contents).expect("a content stream");
    let text = String::from_utf8_lossy(&stream.content).into_owned();

    let start = match text.find('(') {
        Some(index) => index + 1,
        None => return String::new(),
    };
    let end = match text.get(start..).and_then(|rest| rest.find(')')) {
        Some(offset) => start + offset,
        None => text.len(),
    };
    text.get(start..end).unwrap_or("").to_string()
}

fn contents_id(doc: &Document, page_id: ObjectId) -> Option<ObjectId> {
    let dict = dict_at(doc, page_id);
    objects::dict_get(&dict, KEY_CONTENTS).and_then(objects::object_id)
}

fn rotate_of(doc: &Document, page_id: ObjectId) -> Option<i64> {
    let dict = dict_at(doc, page_id);
    objects::get_int(&dict, KEY_ROTATE)
}

fn media_of(doc: &Document, page_id: ObjectId) -> Option<PdfRect> {
    let dict = dict_at(doc, page_id);
    objects::get_array(&dict, KEY_MEDIA_BOX).and_then(|array| objects::rect_from_array(array))
}

fn parent_of(doc: &Document, page_id: ObjectId) -> Option<ObjectId> {
    let dict = dict_at(doc, page_id);
    objects::dict_get(&dict, KEY_PARENT).and_then(objects::object_id)
}

fn catalog_of(doc: &Document) -> Dictionary {
    let root = objects::trailer_get(doc, KEY_ROOT).expect("trailer /Root");
    objects::dict_of(doc, root).cloned().expect("a catalog")
}

/// The first element of a destination array, which is the page reference.
fn destination_page(doc: &Document, dest: &Object) -> Option<ObjectId> {
    match objects::resolve(doc, dest)? {
        Object::Array(items) => items.first().and_then(objects::object_id),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// A plan over in-memory sources
// ---------------------------------------------------------------------------

/// Parses each `(name, bytes)` pair and returns a source set plus the references a
/// plan needs.
///
/// The keys are derived from the names, so a test can address a source the same way
/// the plan does without a file ever existing.
fn sources_of(pairs: &[(&str, &[u8])]) -> (SourceSet, Vec<SourceRef>) {
    let mut set = SourceSet::new();
    let mut refs: Vec<SourceRef> = Vec::with_capacity(pairs.len());

    for (name, bytes) in pairs.iter().copied() {
        let context = PdfCtx::from_bytes(bytes, None).expect("the fixture must parse");
        let key = SourceKey::of_path(&PathBuf::from(name));
        refs.push(SourceRef::new(
            key.clone(),
            PathBuf::from(name),
            context.page_count() as u32,
        ));
        set.insert(key, context);
    }

    (set, refs)
}

// ---------------------------------------------------------------------------
// A real store, for the tests that must not be path-based
// ---------------------------------------------------------------------------

static DIR_SERIAL: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let serial = DIR_SERIAL.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "libellus-graft-{}-{}-{}",
            label,
            std::process::id(),
            serial
        ));
        let _ = fs::create_dir_all(&path);
        TempDir { path }
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Opens `path` through a real store and returns the store, the key and a plan.
///
/// The plan is built from the **store's** key and the parsed page count, because a
/// test that builds its own key would still pass if the store's pinning were
/// broken.
fn open_through_store(dir: &TempDir, path: &Path) -> (SourceStore, SourceKey, DocumentModel) {
    let mut store = SourceStore::new(dir.join("cache"));
    let opened = store.open(path).expect("pin the source");
    let bytes = store.read_bytes(&opened.key).expect("read the pin");
    let context = PdfCtx::from_bytes(&bytes, None).expect("parse the pin");

    let reference = SourceRef::new(
        opened.key.clone(),
        path.to_path_buf(),
        context.page_count() as u32,
    );

    (store, opened.key, identity(&[reference]))
}

// ---------------------------------------------------------------------------
// 1. Identity
// ---------------------------------------------------------------------------

#[test]
fn identity_plan_reproduces_every_page() {
    const PAGES: usize = 200;

    let tokens: Vec<String> = (0..PAGES).map(|index| format!("p{index:03}")).collect();
    let borrowed: Vec<&str> = tokens.iter().map(|token| token.as_str()).collect();
    let bytes = token_fixture(&borrowed);

    let (sources, refs) = sources_of(&[("a.pdf", &bytes)]);
    let model = identity(&refs);
    let output = graft::graft(&model, &sources).expect("graft");

    assert_eq!(output.pages.len(), PAGES);

    for (index, page_id) in output.pages.iter().enumerate() {
        assert_eq!(
            token_of(&output.doc, *page_id),
            tokens[index],
            "page {} carries the wrong content",
            index + 1
        );
        assert_eq!(
            media_of(&output.doc, *page_id),
            Some(PdfRect::new(0.0, 0.0, LETTER.0, LETTER.1)),
            "page {} lost its inherited media box",
            index + 1
        );
        assert_eq!(
            rotate_of(&output.doc, *page_id),
            Some(0),
            "page {} gained a rotation nobody asked for",
            index + 1
        );
    }
}

// ---------------------------------------------------------------------------
// 2. Reorder
// ---------------------------------------------------------------------------

#[test]
fn reorder_moves_content_not_just_page_objects() {
    let bytes = token_fixture(&["alpha", "beta", "gamma", "delta"]);
    let (sources, refs) = sources_of(&[("a.pdf", &bytes)]);

    let mut model = identity(&refs);
    let order = [2usize, 0, 3, 1];
    let reordered: Vec<_> = order
        .iter()
        .filter_map(|index| model.pages.get(*index).cloned())
        .collect();
    assert_eq!(reordered.len(), 4);
    model.pages = reordered;

    let output = graft::graft(&model, &sources).expect("graft");

    let expected = ["gamma", "alpha", "delta", "beta"];
    for (index, page_id) in output.pages.iter().enumerate() {
        assert_eq!(
            token_of(&output.doc, *page_id),
            expected[index],
            "output page {} holds the wrong page's content",
            index + 1
        );
    }
}

// ---------------------------------------------------------------------------
// 3. Rotation
// ---------------------------------------------------------------------------

#[test]
fn rotate_folds_once_and_floors() {
    // Four quarter turns are no turn at all: a source at 90 with the plan asking
    // for 270 is 360, which is 0.
    let bytes = rotated_fixture(&[90]);
    let (sources, refs) = sources_of(&[("a.pdf", &bytes)]);
    let mut model = identity(&refs);
    model.pages[0].rotation = Rotation::R270;
    let output = graft::graft(&model, &sources).expect("graft");
    assert_eq!(rotate_of(&output.doc, output.pages[0]), Some(0));

    // 270 + 180 is 450, which folds to 90. Neither 450 nor 270 is acceptable.
    let bytes = rotated_fixture(&[270]);
    let (sources, refs) = sources_of(&[("b.pdf", &bytes)]);
    let mut model = identity(&refs);
    model.pages[0].rotation = Rotation::R180;
    let output = graft::graft(&model, &sources).expect("graft");
    assert_eq!(rotate_of(&output.doc, output.pages[0]), Some(90));

    // A malformed source rotation floors towards zero rather than rounding to a
    // quarter turn the document did not ask for.
    let bytes = rotated_fixture(&[45]);
    let (sources, refs) = sources_of(&[("c.pdf", &bytes)]);
    let model = identity(&refs);
    let output = graft::graft(&model, &sources).expect("graft");
    assert_eq!(rotate_of(&output.doc, output.pages[0]), Some(0));

    // Every quarter turn survives unchanged when the source declares none.
    for rotation in Rotation::ALL_VALUES {
        let bytes = rotated_fixture(&[0]);
        let (sources, refs) = sources_of(&[("d.pdf", &bytes)]);
        let mut model = identity(&refs);
        model.pages[0].rotation = rotation;
        let output = graft::graft(&model, &sources).expect("graft");
        assert_eq!(
            rotate_of(&output.doc, output.pages[0]),
            Some(rotation.degrees() as i64),
            "{rotation:?} did not survive the fold"
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Duplicate
// ---------------------------------------------------------------------------

#[test]
fn duplicate_produces_independent_objects() {
    let bytes = token_fixture(&["p0", "p1", "p2", "p3", "p4", "p5"]);
    let (sources, refs) = sources_of(&[("a.pdf", &bytes)]);

    let mut model = identity(&refs);
    // Page 5, twice. The second entry has its own identity, which `validate`
    // requires and which is what makes it a second page rather than an alias.
    let duplicate = model.pages[4].with_fresh_uid();
    model.pages.push(duplicate);

    let mut output = graft::graft(&model, &sources).expect("graft");
    assert_eq!(output.pages.len(), 7);

    let original = output.pages[4];
    let copy = output.pages[6];
    assert_ne!(
        original, copy,
        "the duplicate reused the original's object id, so the two pages are one object"
    );

    // Both hang off the same /Pages node, and the count includes both.
    let pages_id = parent_of(&output.doc, original).expect("the original has a parent");
    assert_eq!(parent_of(&output.doc, copy), Some(pages_id));
    let pages_dict = dict_at(&output.doc, pages_id);
    assert_eq!(objects::get_int(&pages_dict, KEY_COUNT), Some(7));
    let kids = objects::get_array(&pages_dict, KEY_KIDS).expect("/Kids");
    assert_eq!(kids.len(), 7);

    // The content objects are distinct, not one stream referenced twice.
    let original_contents = contents_id(&output.doc, original).expect("contents");
    let copy_contents = contents_id(&output.doc, copy).expect("contents");
    assert_ne!(
        original_contents, copy_contents,
        "the two pages share one content stream, so editing one edits the other"
    );

    // And the proof: rewriting the copy's content leaves the original alone. This
    // is the assertion that would fail if the remap were per source rather than
    // per entry.
    let replacement = objects::add_object(
        &mut output.doc,
        Object::Stream(objects::make_stream(
            Dictionary::new(),
            b"BT (rewritten) Tj ET".to_vec(),
        )),
    );
    if let Some(dict) = objects::dictionary_mut(&mut output.doc, copy) {
        objects::set_ref(dict, KEY_CONTENTS, replacement);
    }

    assert_eq!(token_of(&output.doc, copy), "rewritten");
    assert_eq!(
        token_of(&output.doc, original),
        "p4",
        "editing the duplicate changed the page it was duplicated from"
    );
}

// ---------------------------------------------------------------------------
// 5. Inheritance
// ---------------------------------------------------------------------------

#[test]
fn inherited_resources_are_materialised() {
    let bytes = nested_inheritance_fixture();
    let (sources, refs) = sources_of(&[("nested.pdf", &bytes)]);
    let model = identity(&refs);
    let output = graft::graft(&model, &sources).expect("graft");

    let page_id = output.pages[0];
    let dict = dict_at(&output.doc, page_id);

    assert!(
        objects::dict_get(&dict, KEY_RESOURCES).is_some(),
        "the page came out of the tree with no /Resources of its own"
    );
    assert!(
        objects::object_id(objects::dict_get(&dict, KEY_RESOURCES).expect("/Resources")).is_some(),
        "/Resources must be a reference into the output document, not a dangling source id"
    );
    assert_eq!(
        media_of(&output.doc, page_id),
        Some(PdfRect::new(0.0, 0.0, 595.0, 842.0)),
        "the inherited /MediaBox was not written onto the page"
    );
    assert_eq!(
        rotate_of(&output.doc, page_id),
        Some(270),
        "the inherited /Rotate was not folded onto the page"
    );

    // `/CropBox` was declared nowhere, so it must still be absent. Defaulting it
    // to `/MediaBox` would erase the difference between "no crop" and "cropped to
    // the whole page".
    assert!(
        objects::dict_get(&dict, KEY_CROP_BOX).is_none(),
        "an absent /CropBox was invented"
    );

    // The copied /Resources must actually resolve: a reference into the source
    // document would parse but name nothing here.
    let resources = objects::dict_get(&dict, KEY_RESOURCES).expect("/Resources");
    assert!(objects::dict_of(&output.doc, resources).is_some());
}

#[test]
fn a_declared_crop_box_is_carried_verbatim() {
    let mut fixture = Fixture::new();
    fixture.page("one");
    fixture.crop_box_on_page(0, PdfRect::new(10.0, 20.0, 300.0, 400.0));
    let bytes = fixture.finish();

    let (sources, refs) = sources_of(&[("crop.pdf", &bytes)]);
    let model = identity(&refs);
    let output = graft::graft(&model, &sources).expect("graft");

    let dict = dict_at(&output.doc, output.pages[0]);
    let crop = objects::get_array(&dict, KEY_CROP_BOX).expect("/CropBox");
    let rect = objects::rect_from_array(crop).expect("four numbers");
    assert_eq!(rect, PdfRect::new(10.0, 20.0, 300.0, 400.0));
}

// ---------------------------------------------------------------------------
// 6. Outlines and names
// ---------------------------------------------------------------------------

#[test]
fn outlines_and_names_survive() {
    let mut fixture = Fixture::new();
    fixture.page("one");
    fixture.page("two");
    fixture.page("three");
    // Item 1 points at page 2, which stays in the plan. Item 2 points at page 1,
    // which this plan drops.
    fixture.with_outlines(&[("Chapter one", 1), ("Chapter gone", 0)]);
    fixture.with_named_dests(&[("to-one", 0), ("to-three", 2)]);
    let bytes = fixture.finish();

    let (sources, refs) = sources_of(&[("outlined.pdf", &bytes)]);
    let model = identity(&refs);

    // Drop source page 1: output is source pages 2 and 3.
    let mut partial = model.clone();
    partial.pages.remove(0);

    let output = graft::graft(&partial, &sources).expect("graft");
    assert_eq!(output.pages.len(), 2);

    let catalog = catalog_of(&output.doc);

    // --- /Outlines ---------------------------------------------------------
    let outlines_object = objects::dict_get(&catalog, KEY_OUTLINES)
        .expect("/Outlines was not carried onto the output catalog");
    let outlines = objects::dict_of(&output.doc, outlines_object).expect("an outline tree");

    let first_item_id = objects::dict_get(outlines, KEY_FIRST)
        .and_then(objects::object_id)
        .expect("the surviving item is still the first");
    let first_item = dict_at(&output.doc, first_item_id);

    let title = objects::get_string_bytes(&first_item, KEY_TITLE).expect("/Title");
    assert_eq!(String::from_utf8_lossy(title), "Chapter one");

    let dest = objects::dict_get(&first_item, KEY_DEST).expect("/Dest");
    assert_eq!(
        destination_page(&output.doc, dest),
        Some(output.pages[0]),
        "the bookmark points at the source page id instead of the output page"
    );

    // The dropped item took its link with it: nothing follows the survivor, and
    // the list still ends where it began.
    assert!(
        objects::dict_get(&first_item, KEY_NEXT).is_none(),
        "the surviving item still points at an item that is not in the output"
    );
    assert_eq!(
        objects::dict_get(outlines, KEY_LAST).and_then(objects::object_id),
        Some(first_item_id)
    );
    assert_eq!(objects::get_int(outlines, KEY_COUNT), Some(1));

    // --- /Names /Dests -----------------------------------------------------
    let names_object = objects::dict_get(&catalog, KEY_NAMES)
        .expect("/Names was not carried onto the output catalog");
    let names = objects::dict_of(&output.doc, names_object).expect("/Names dictionary");
    let dests_object = objects::dict_get(names, KEY_DESTS).expect("/Dests");
    let dests = objects::dict_of(&output.doc, dests_object).expect("/Dests dictionary");
    let entries = objects::get_array(dests, KEY_NAMES).expect("/Names array");

    // One pair survived: `to-three`. `to-one` pointed at the dropped page and went
    // with it rather than pointing at a stranger.
    assert_eq!(entries.len(), 2, "exactly one named destination should survive");
    let name = entries.first().and_then(objects::string_bytes);
    assert_eq!(
        name.map(|bytes| String::from_utf8_lossy(bytes).into_owned()),
        Some("to-three".to_string())
    );
    let surviving_dest = entries.get(1).expect("the destination");
    assert_eq!(
        destination_page(&output.doc, surviving_dest),
        Some(output.pages[1])
    );
}

#[test]
fn page_labels_are_carried_only_for_an_identity_plan() {
    let mut fixture = Fixture::new();
    fixture.page("one");
    fixture.page("two");
    let mut labels = Dictionary::new();
    objects::set_object(
        &mut labels,
        b"Nums".as_slice(),
        objects::array_object(vec![
            objects::integer_object(0),
            objects::dict_object({
                let mut style = Dictionary::new();
                objects::set_object(&mut style, b"S".as_slice(), objects::name_object("r"));
                style
            }),
        ]),
    );
    objects::set_object(
        &mut fixture.catalog_extra,
        b"PageLabels".as_slice(),
        objects::dict_object(labels),
    );
    let bytes = fixture.finish();

    let (sources, refs) = sources_of(&[("labels.pdf", &bytes)]);
    let model = identity(&refs);

    // Identity: the labels describe these pages, so they are carried.
    let output = graft::graft(&model, &sources).expect("graft");
    let catalog = catalog_of(&output.doc);
    assert!(
        objects::dict_get(&catalog, b"PageLabels".as_slice()).is_some(),
        "an identity plan must keep the source's page labels"
    );

    // Reordered: the ranges no longer describe the output, so the key is omitted
    // rather than written as a lie.
    let mut reordered = model.clone();
    reordered.pages.swap(0, 1);
    let output = graft::graft(&reordered, &sources).expect("graft");
    let catalog = catalog_of(&output.doc);
    assert!(
        objects::dict_get(&catalog, b"PageLabels".as_slice()).is_none(),
        "a reordered plan must not carry page labels that describe other pages"
    );

    // Partial: same reasoning.
    let mut partial = model.clone();
    let _removed = partial.pages.pop();
    let output = graft::graft(&partial, &sources).expect("graft");
    let catalog = catalog_of(&output.doc);
    assert!(
        objects::dict_get(&catalog, b"PageLabels".as_slice()).is_none(),
        "a partial extraction must not carry page labels that describe other pages"
    );
}

// ---------------------------------------------------------------------------
// 7. Double save
// ---------------------------------------------------------------------------

#[test]
fn double_save_rotation_is_not_applied_twice() {
    let dir = TempDir::new("double-save");
    let user = dir.join("input.pdf");
    fs::write(&user, token_fixture(&["s0", "s1", "s2", "s3"])).expect("write the fixture");

    let (mut store, _key, mut model) = open_through_store(&dir, &user);
    let cancel = CancelToken::new();
    let mut sink = |_: Progress| {};

    // Open, rotate page 3 by 90, save over the source.
    model.pages[2].rotation = Rotation::R90;
    let first = write_document(
        &model,
        &mut store,
        &user,
        CollisionPolicy::Replace,
        &cancel,
        &mut sink,
        &Materialisation::default(),
    )
    .expect("first save");
    assert!(first.is_some(), "a Replace over an existing file still writes");

    // Rotate page 3 again, from the same session, and save again. The pin still
    // holds the bytes the document was opened from, so this is 0 + 180.
    model.pages[2].rotation = Rotation::R180;
    let second = write_document(
        &model,
        &mut store,
        &user,
        CollisionPolicy::Replace,
        &cancel,
        &mut sink,
        &Materialisation::default(),
    )
    .expect("second save");
    assert!(second.is_some());

    // The defect this test exists for: a save path that re-read the user's file
    // would see the first save's `/Rotate 90` and write 270.
    let output = PdfCtx::from_path(&user, None).expect("the saved file must parse");
    let page_id = output.page_id(2).expect("page 3");
    assert_eq!(
        objects::get_int(&dict_at(&output.doc, page_id), KEY_ROTATE),
        Some(180),
        "the second save applied the rotation twice"
    );

    // The other pages were never rotated.
    for index in [0usize, 1, 3] {
        let page_id = output.page_id(index).expect("a page");
        assert_eq!(
            objects::get_int(&dict_at(&output.doc, page_id), KEY_ROTATE),
            Some(0)
        );
    }
}

// ---------------------------------------------------------------------------
// 8. KeepBoth
// ---------------------------------------------------------------------------

#[test]
fn keep_both_reports_the_path_it_wrote() {
    let dir = TempDir::new("keep-both");
    let user = dir.join("input.pdf");
    fs::write(&user, token_fixture(&["only"])).expect("write the fixture");

    let dest = dir.join("out.pdf");
    fs::write(&dest, b"a file the user already had").expect("seed the destination");

    let (mut store, _key, model) = open_through_store(&dir, &user);
    let cancel = CancelToken::new();
    let mut sink = |_: Progress| {};

    let written = write_document(
        &model,
        &mut store,
        &dest,
        CollisionPolicy::KeepBoth,
        &cancel,
        &mut sink,
        &Materialisation::default(),
    )
    .expect("save")
    .expect("KeepBoth always writes");

    // QA-03: the path reported is the path written, not the path asked for.
    assert_eq!(
        written.path,
        dir.join("out_2.pdf"),
        "the reported path is the requested one, not the one on disk"
    );
    assert!(written.created);
    assert!(written.path.exists());

    assert_eq!(
        fs::read(&dest).expect("read the seeded file").as_slice(),
        b"a file the user already had".as_slice(),
        "the file the user already had was overwritten"
    );

    // And what landed at the reported path is a real document.
    let saved = PdfCtx::from_path(&written.path, None).expect("the written file must parse");
    assert_eq!(saved.page_count(), 1);
    assert_eq!(token_of(&saved.doc, saved.pages[0]), "only");
}

// ---------------------------------------------------------------------------
// 9. Invalid plans
// ---------------------------------------------------------------------------

#[test]
fn an_invalid_plan_writes_nothing() {
    let dir = TempDir::new("invalid");
    let user = dir.join("input.pdf");
    fs::write(&user, token_fixture(&["a", "b"])).expect("write the fixture");

    let (mut store, _key, model) = open_through_store(&dir, &user);
    let cancel = CancelToken::new();
    let mut sink = |_: Progress| {};

    // --- an empty plan -----------------------------------------------------
    let empty = DocumentModel::default();
    let dest = dir.join("never.pdf");
    let error = write_document(
        &empty,
        &mut store,
        &dest,
        CollisionPolicy::Replace,
        &cancel,
        &mut sink,
        &Materialisation::default(),
    )
    .expect_err("an empty plan must be refused");
    assert_eq!(error.code, ErrorCode::EmptyPlan);
    assert!(!dest.exists(), "an empty plan created a file");

    // --- a page index the source does not have ----------------------------
    let mut out_of_range = model.clone();
    out_of_range.pages[0].source_index = 99;
    let error = write_document(
        &out_of_range,
        &mut store,
        &dest,
        CollisionPolicy::Replace,
        &cancel,
        &mut sink,
        &Materialisation::default(),
    )
    .expect_err("an out-of-range page must be refused");
    assert_eq!(error.code, ErrorCode::PageIndexOutOfRange);
    assert!(!dest.exists(), "an invalid plan created a file");

    // --- a cancelled token, before anything is written --------------------
    cancel.cancel();
    let error = write_document(
        &model,
        &mut store,
        &dest,
        CollisionPolicy::Replace,
        &cancel,
        &mut sink,
        &Materialisation::default(),
    )
    .expect_err("a cancelled save must write nothing");
    assert_eq!(error.code, ErrorCode::Cancelled);
    assert!(!dest.exists(), "a cancelled save created a file");
}

// ---------------------------------------------------------------------------
// 10. A changed source is refused
// ---------------------------------------------------------------------------

#[test]
fn a_source_that_changed_underneath_the_plan_is_refused() {
    let dir = TempDir::new("changed");
    let user = dir.join("input.pdf");
    fs::write(&user, token_fixture(&["a", "b"])).expect("write the fixture");

    let (mut store, _key, model) = open_through_store(&dir, &user);
    let cancel = CancelToken::new();
    let mut sink = |_: Progress| {};

    // An external edit after the pin was taken.
    fs::write(&user, token_fixture(&["x", "y", "z"])).expect("edit the file");

    let dest = dir.join("out.pdf");
    let error = write_document(
        &model,
        &mut store,
        &dest,
        CollisionPolicy::Replace,
        &cancel,
        &mut sink,
        &Materialisation::default(),
    )
    .expect_err("a changed source must be refused");
    assert_eq!(error.code, ErrorCode::SourceChanged);
    assert!(!dest.exists(), "a refused save created a file");
}

// ---------------------------------------------------------------------------
// 11. Annotations
// ---------------------------------------------------------------------------

#[test]
fn an_annotation_keeps_its_page_link_and_drops_a_parent_it_cannot_remap() {
    let mut fixture = Fixture::new();
    fixture.page("annotated");

    let page_id = fixture.page_ids[0];
    let appearance = objects::add_object(
        &mut fixture.doc,
        Object::Stream(objects::make_stream(
            Dictionary::new(),
            b"0 0 10 10 re f".to_vec(),
        )),
    );
    // A `/Parent` naming a dictionary that is **not** in this page's `/Annots`:
    // an annotation back-reference with no entry to remap it onto. Without this
    // object the assertion after the graft would pass because there was never a
    // `/Parent` to lose.
    let unlisted_parent = objects::add_object(
        &mut fixture.doc,
        objects::dict_object({
            let mut dict = Dictionary::new();
            objects::set_object(&mut dict, b"Subtype".as_slice(), objects::name_object("Text"));
            objects::set_object(&mut dict, b"Rect".as_slice(), objects::array_object(objects::array_from_rect(PdfRect::new(0.0, 0.0, 5.0, 5.0))));
            dict
        }),
    );
    let annotation = objects::add_object(
        &mut fixture.doc,
        objects::dict_object({
            let mut dict = Dictionary::new();
            objects::set_object(&mut dict, b"Subtype".as_slice(), objects::name_object("Square"));
            objects::set_object(&mut dict, b"Rect".as_slice(), objects::array_object(objects::array_from_rect(PdfRect::new(1.0, 2.0, 3.0, 4.0))));
            objects::set_ref(&mut dict, b"P".as_slice(), page_id);
            objects::set_ref(&mut dict, b"Parent".as_slice(), unlisted_parent);
            objects::set_object(&mut dict, b"AP".as_slice(), objects::dict_object({
                let mut ap = Dictionary::new();
                objects::set_ref(&mut ap, b"N".as_slice(), appearance);
                ap
            }));
            dict
        }),
    );
    if let Some(page) = objects::dictionary_mut(&mut fixture.doc, page_id) {
        objects::set_object(
            page,
            b"Annots".as_slice(),
            objects::array_object(vec![objects::ref_of(annotation)]),
        );
    }

    // The fixture must carry the key, or the assertion below proves nothing.
    assert!(
        objects::dict_get(&dict_at(&fixture.doc, annotation), b"Parent".as_slice()).is_some(),
        "the fixture annotation must carry a /Parent for this test to mean anything"
    );

    let bytes = fixture.finish();

    let (sources, refs) = sources_of(&[("annotated.pdf", &bytes)]);
    let model = identity(&refs);
    let output = graft::graft(&model, &sources).expect("graft");

    let dict = dict_at(&output.doc, output.pages[0]);
    let annots = objects::get_array(&dict, b"Annots".as_slice()).expect("/Annots");
    assert_eq!(annots.len(), 1);

    let annotation_id = objects::object_id(annots.first().expect("one annotation"))
        .expect("the annotation is an indirect object");
    assert_ne!(
        annotation_id, annotation,
        "the annotation kept the source's object id"
    );

    let copied = dict_at(&output.doc, annotation_id);
    let remapped_page = objects::object_id(
        objects::dict_get(&copied, b"P".as_slice()).expect("/P must survive the copy"),
    )
    .expect("/P must be a reference");
    assert_eq!(
        remapped_page, output.pages[0],
        "/P must be remapped onto the new page object, not stripped and not left pointing at the source"
    );
    assert!(
        objects::dict_get(&copied, b"Parent".as_slice()).is_none(),
        "/Parent names an annotation that is not on this page, so it must be dropped rather than left pointing into the source document"
    );

    // The appearance stream came along, and resolves in the output.
    let ap = objects::dict_of(&output.doc, objects::dict_get(&copied, b"AP".as_slice()).expect("/AP"))
        .expect("/AP dictionary");
    let normal = objects::dict_get(ap, b"N".as_slice()).expect("/N");
    let stream = objects::as_stream(&output.doc, normal).expect("an appearance stream");
    assert_eq!(
        stream.content.as_slice(),
        b"0 0 10 10 re f".as_slice(),
        "the appearance stream's bytes were not copied"
    );

    // The unlisted parent was not dragged into the output as a second object.
    assert_eq!(
        annotation_shaped_objects(&output.doc),
        1,
        "the dropped /Parent's target was deep-copied into the output"
    );
}

#[test]
fn a_popup_annotation_and_its_parent_keep_pointing_at_each_other() {
    let mut fixture = Fixture::new();
    fixture.page("commented");

    let page_id = fixture.page_ids[0];

    // A comment and its popup, each naming the other. The popup is listed *after*
    // the comment, so a depth-first copy would reach `/Popup` before the popup had
    // an output id to point at.
    let comment = objects::reserve_id(&mut fixture.doc);
    let popup = objects::reserve_id(&mut fixture.doc);

    let mut comment_dict = Dictionary::new();
    objects::set_object(
        &mut comment_dict,
        b"Subtype".as_slice(),
        objects::name_object("Text"),
    );
    objects::set_object(
        &mut comment_dict,
        b"Rect".as_slice(),
        objects::array_object(objects::array_from_rect(PdfRect::new(
            10.0, 20.0, 30.0, 40.0,
        ))),
    );
    objects::set_ref(&mut comment_dict, b"P".as_slice(), page_id);
    objects::set_ref(&mut comment_dict, b"Popup".as_slice(), popup);
    objects::set_object_at(&mut fixture.doc, comment, objects::dict_object(comment_dict));

    let mut popup_dict = Dictionary::new();
    objects::set_object(
        &mut popup_dict,
        b"Subtype".as_slice(),
        objects::name_object("Popup"),
    );
    objects::set_object(
        &mut popup_dict,
        b"Rect".as_slice(),
        objects::array_object(objects::array_from_rect(PdfRect::new(
            10.0, 20.0, 200.0, 220.0,
        ))),
    );
    objects::set_ref(&mut popup_dict, b"P".as_slice(), page_id);
    objects::set_ref(&mut popup_dict, b"Parent".as_slice(), comment);
    objects::set_object_at(&mut fixture.doc, popup, objects::dict_object(popup_dict));

    if let Some(page) = objects::dictionary_mut(&mut fixture.doc, page_id) {
        objects::set_object(
            page,
            b"Annots".as_slice(),
            objects::array_object(vec![objects::ref_of(comment), objects::ref_of(popup)]),
        );
    }
    let bytes = fixture.finish();

    let (sources, refs) = sources_of(&[("popup.pdf", &bytes)]);
    let model = identity(&refs);
    let output = graft::graft(&model, &sources).expect("graft");

    let annots = annot_ids(&output.doc, output.pages[0]);
    assert_eq!(annots.len(), 2, "the pair must arrive as two annotations");

    let copied_comment = dict_at(&output.doc, annots[0]);
    let copied_popup = dict_at(&output.doc, annots[1]);

    let popup_link = objects::dict_get(&copied_comment, b"Popup".as_slice())
        .and_then(objects::object_id)
        .expect("/Popup must survive: a comment and its popup point at each other");
    assert_eq!(
        popup_link, annots[1],
        "/Popup names the source's popup, not the copied one"
    );

    let parent_link = objects::dict_get(&copied_popup, b"Parent".as_slice())
        .and_then(objects::object_id)
        .expect("/Parent must survive for an annotation that is on this page");
    assert_eq!(
        parent_link, annots[0],
        "/Parent names the source's comment, not the copied one"
    );

    // Neither link was satisfied by copying its target: the output holds exactly
    // the two annotations the source had.
    assert_eq!(
        annotation_shaped_objects(&output.doc),
        2,
        "an annotation was copied a second time instead of linked"
    );
}

#[test]
fn a_reply_link_to_another_page_is_dropped_rather_than_deep_copied() {
    let mut fixture = Fixture::new();
    fixture.page("first");
    fixture.page("second");

    let first_page = fixture.page_ids[0];
    let second_page = fixture.page_ids[1];

    // The comment being answered lives on page 2. The reply on page 1 names it
    // through `/IRT`, and nothing in page 1's `/Annots` is that object.
    let answered = objects::add_object(
        &mut fixture.doc,
        objects::dict_object({
            let mut dict = Dictionary::new();
            objects::set_object(&mut dict, b"Subtype".as_slice(), objects::name_object("Text"));
            objects::set_object(&mut dict, b"Rect".as_slice(), objects::array_object(objects::array_from_rect(PdfRect::new(10.0, 20.0, 30.0, 40.0))));
            objects::set_ref(&mut dict, b"P".as_slice(), second_page);
            dict
        }),
    );
    let reply = objects::add_object(
        &mut fixture.doc,
        objects::dict_object({
            let mut dict = Dictionary::new();
            objects::set_object(&mut dict, b"Subtype".as_slice(), objects::name_object("Text"));
            objects::set_object(&mut dict, b"Rect".as_slice(), objects::array_object(objects::array_from_rect(PdfRect::new(50.0, 60.0, 70.0, 80.0))));
            objects::set_ref(&mut dict, b"P".as_slice(), first_page);
            objects::set_ref(&mut dict, b"IRT".as_slice(), answered);
            dict
        }),
    );
    if let Some(page) = objects::dictionary_mut(&mut fixture.doc, first_page) {
        objects::set_object(
            page,
            b"Annots".as_slice(),
            objects::array_object(vec![objects::ref_of(reply)]),
        );
    }
    if let Some(page) = objects::dictionary_mut(&mut fixture.doc, second_page) {
        objects::set_object(
            page,
            b"Annots".as_slice(),
            objects::array_object(vec![objects::ref_of(answered)]),
        );
    }
    let bytes = fixture.finish();

    let (sources, refs) = sources_of(&[("thread.pdf", &bytes)]);
    let model = identity(&refs);
    let output = graft::graft(&model, &sources).expect("graft");

    let first_annots = annot_ids(&output.doc, output.pages[0]);
    let second_annots = annot_ids(&output.doc, output.pages[1]);
    assert_eq!(first_annots.len(), 1);
    assert_eq!(second_annots.len(), 1);

    let copied_reply = dict_at(&output.doc, first_annots[0]);
    assert!(
        objects::dict_get(&copied_reply, b"IRT".as_slice()).is_none(),
        "/IRT names an annotation on another page, which this page does not copy"
    );
    assert_eq!(
        objects::object_id(
            objects::dict_get(&copied_reply, b"P".as_slice()).expect("/P must survive")
        )
        .expect("/P must be a reference"),
        output.pages[0],
        "the reply must still belong to the page it was on"
    );

    // The comment it answered is on page 2, copied once, by page 2.
    assert_ne!(
        second_annots[0], answered,
        "the comment kept the source's object id"
    );
    let copied_answered = dict_at(&output.doc, second_annots[0]);
    assert_eq!(
        objects::object_id(
            objects::dict_get(&copied_answered, b"P".as_slice()).expect("/P must survive")
        )
        .expect("/P must be a reference"),
        output.pages[1],
        "the comment must still belong to page 2"
    );

    // And no third copy: the reply did not drag page 2's annotation into page 1's
    // object graph.
    assert_eq!(
        annotation_shaped_objects(&output.doc),
        2,
        "the reply dragged a second copy of another page's annotation into the output"
    );
}

// ---------------------------------------------------------------------------
// Reading annotations out of a result
// ---------------------------------------------------------------------------

/// The annotation ids on a page, in `/Annots` order.
fn annot_ids(doc: &Document, page_id: ObjectId) -> Vec<ObjectId> {
    let dict = dict_at(doc, page_id);
    match objects::get_array(&dict, b"Annots".as_slice()) {
        Some(annots) => annots.iter().filter_map(objects::object_id).collect(),
        None => Vec::new(),
    }
}

/// How many objects in `doc` are shaped like an annotation.
///
/// A dictionary carrying both `/Subtype` and `/Rect`, which a page, a catalog, a
/// content stream and a font all lack. It exists to prove that a link was
/// *remapped* rather than satisfied by copying its target again: a deep copy leaves
/// one more of these in the document than the source had.
///
/// **This is the only place in this file that reads a `lopdf` field directly.**
/// `Document::objects` has no verified declaration behind it — its publicity is
/// inferred from `objects.rs`'s module note that `add_object` inserts into
/// `doc.objects` — so it is the one unverified shape here. If the field is
/// renamed, the fix is this function and nothing else.
fn annotation_shaped_objects(doc: &Document) -> usize {
    doc.objects
        .values()
        .filter(|object| match *object {
            Object::Dictionary(dict) => {
                objects::dict_get(dict, b"Subtype".as_slice()).is_some()
                    && objects::dict_get(dict, b"Rect".as_slice()).is_some()
            }
            _ => false,
        })
        .count()
}
