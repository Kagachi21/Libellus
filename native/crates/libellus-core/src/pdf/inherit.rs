//! What a page inherits from its ancestors, and how that becomes the page's own.
//!
//! The invariant this module protects: **`/Rotate` is carried raw.** `rotate` may
//! be negative, may not be a multiple of 90, and is never normalised here. That
//! is not laziness, it is the fix for the whole double-rotation class of bugs
//! (`docs/QA-REPORT.md` (Tauri build) QA-04 lineage): a rotation folded once in
//! the resolver and again in the writer produces `/Rotate 270` where `180` was
//! meant, and the file looks plausible in every reader. Exactly one place folds —
//! the graft, at write time — and it reads this module's raw value.
//!
//! The second rule: **`crop_box` does not fall back to `media_box` here.** The
//! PDF specification says an absent `/CropBox` means the media box, and that
//! resolution belongs to whoever builds a `PageBox`, not to the inheritor. Doing
//! it here would make "the page declares no crop box" unrepresentable, and the
//! crop tool needs to know the difference between "no crop" and "cropped to the
//! full page".
//!
//! The third rule: **this module resolves, it does not write.** There used to be a
//! `materialise` here that wrote the resolved values onto a page dictionary in
//! place. It was deleted rather than fixed (see `native/docs/DEVIATIONS.md`
//! T-03h): it mutated the page it was given, a source document is shared and
//! immutable, and nothing called it. A second writer for the same keys is how the
//! `/Rotate` rule acquired two answers the first time, so the graft writes the
//! resolved values onto the copy it owns and this module stays read-only.

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::geom::PdfRect;
use crate::pdf::objects;

/// The deepest `/Parent` chain the resolver will follow.
const MAX_PARENT_DEPTH: usize = 64;

const KEY_RESOURCES: &[u8] = b"Resources";
const KEY_MEDIA_BOX: &[u8] = b"MediaBox";
const KEY_CROP_BOX: &[u8] = b"CropBox";
const KEY_ROTATE: &[u8] = b"Rotate";
const KEY_USER_UNIT: &[u8] = b"UserUnit";
const KEY_PARENT: &[u8] = b"Parent";

/// The attributes a page takes from itself and its ancestors.
///
/// Every field is `Option`-shaped except the two with defined defaults, because
/// "the document does not say" and "the document says the default" are different
/// answers and only the first is legal for `/Rotate` and `/UserUnit`.
#[derive(Debug, Clone, PartialEq)]
pub struct Inherited {
    /// The raw `/Resources` value, which may itself be a reference.
    pub resources: Option<Object>,
    pub media_box: Option<PdfRect>,
    /// `None` when no node in the chain declares `/CropBox`. See the module note:
    /// this is deliberately not defaulted to `media_box`.
    pub crop_box: Option<PdfRect>,
    /// Raw and unnormalised: may be negative, may not be a multiple of 90.
    pub rotate: i32,
    /// `/UserUnit`, defaulting to 1.0 as the specification says.
    pub user_unit: f64,
    /// Whether `/Rotate` was found at all, on the page or an ancestor.
    ///
    /// The distinction it draws is real and is not the writer's: a page that
    /// declares `/Rotate 0` and a page that declares nothing render identically but
    /// are different documents, and `probe` reports which one this is
    /// (`rotate_declared` in `libellus-cli`). The graft writes the folded rotation
    /// either way — a grafted page has left its `/Pages` chain and must carry its
    /// own value — so this flag is not consulted on the write path. See
    /// `native/docs/DEVIATIONS.md` T-03h.
    pub rotate_found: bool,
}

impl Default for Inherited {
    fn default() -> Self {
        Self {
            resources: None,
            media_box: None,
            crop_box: None,
            rotate: 0,
            user_unit: 1.0,
            rotate_found: false,
        }
    }
}

impl Inherited {
    /// The media box, falling back to a US Letter default.
    ///
    /// Only for a caller that has no better answer — a page with no `/MediaBox`
    /// anywhere in its chain is malformed, and `PageBox` construction is where
    /// that becomes a decision rather than a silent 612×792.
    pub fn media_box_or_letter(&self) -> PdfRect {
        self.media_box
            .unwrap_or_else(|| PdfRect::new(0.0, 0.0, 612.0, 792.0))
    }
}

/// Resolves `page_id`'s inherited attributes by walking `/Parent` upwards.
///
/// First dictionary carrying a key wins, which is what "nearest ancestor" means.
/// The walk stops at a missing `/Parent`, at a `/Parent` that does not resolve to
/// a dictionary, and at [`MAX_PARENT_DEPTH`], so a malformed chain costs a bounded
/// amount of work instead of looping.
pub fn resolve(doc: &Document, page_id: ObjectId) -> Inherited {
    let mut out = Inherited::default();
    let mut user_unit: Option<f64> = None;
    let mut current = objects::dictionary_of(doc, page_id);
    let mut depth = 0usize;

    while let Some(dict) = current {
        if depth >= MAX_PARENT_DEPTH {
            break;
        }
        depth += 1;

        if out.resources.is_none() {
            if let Some(value) = objects::dict_get(dict, KEY_RESOURCES) {
                out.resources = Some(value.clone());
            }
        }

        if out.media_box.is_none() {
            if let Some(rect) = rect_field(dict, KEY_MEDIA_BOX) {
                out.media_box = Some(rect);
            }
        }

        if out.crop_box.is_none() {
            if let Some(rect) = rect_field(dict, KEY_CROP_BOX) {
                out.crop_box = Some(rect);
            }
        }

        if !out.rotate_found {
            if let Some(value) = raw_rotate(dict) {
                out.rotate = value;
                out.rotate_found = true;
            }
        }

        if user_unit.is_none() {
            if let Some(value) = objects::get_real(dict, KEY_USER_UNIT) {
                if value.is_finite() && value > 0.0 {
                    user_unit = Some(value);
                }
            }
        }

        current = match objects::dict_get(dict, KEY_PARENT) {
            Some(parent) => objects::dict_of(doc, parent),
            None => None,
        };
    }

    if let Some(value) = user_unit {
        out.user_unit = value;
    }

    out
}

// ---------------------------------------------------------------------------
// Field readers
// ---------------------------------------------------------------------------

fn rect_field(dict: &Dictionary, key: &[u8]) -> Option<PdfRect> {
    objects::get_array(dict, key).and_then(|array| objects::rect_from_array(array))
}

/// `/Rotate` as an integer, accepting a real for files that write one.
fn raw_rotate(dict: &Dictionary) -> Option<i32> {
    match objects::get_int(dict, KEY_ROTATE) {
        Some(value) => Some(value as i32),
        None => objects::get_real(dict, KEY_ROTATE).map(|value| value as i32),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn reserve_id(doc: &mut Document) -> ObjectId {
        doc.max_id = doc.max_id.saturating_add(1);
        (doc.max_id, 0)
    }

    /// A three-level chain: top `/Pages` carries `/Resources` and `/MediaBox`,
    /// the middle `/Pages` carries `/Rotate 270`, and the leaf page carries
    /// nothing but `/Parent`.
    ///
    /// Returns `(doc, top_id, middle_id, page_id, fonts_id)`.
    fn three_level_chain() -> (Document, ObjectId, ObjectId, ObjectId, ObjectId) {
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

        let top_id = reserve_id(&mut doc);
        let middle_id = reserve_id(&mut doc);
        let page_id = reserve_id(&mut doc);

        let mut page = Dictionary::new();
        objects::set_object(&mut page, b"Type".as_slice(), objects::name_object("Page"));
        objects::set_ref(&mut page, KEY_PARENT, middle_id);
        let _replaced = doc.objects.insert(page_id, Object::Dictionary(page));

        let mut middle = Dictionary::new();
        objects::set_object(
            &mut middle,
            b"Type".as_slice(),
            objects::name_object("Pages"),
        );
        objects::set_ref(&mut middle, KEY_PARENT, top_id);
        objects::set_object(&mut middle, KEY_ROTATE, objects::integer_object(270));
        objects::set_object(
            &mut middle,
            b"Kids".as_slice(),
            objects::array_object(vec![objects::ref_of(page_id)]),
        );
        let _replaced = doc.objects.insert(middle_id, Object::Dictionary(middle));

        let mut top = Dictionary::new();
        objects::set_object(&mut top, b"Type".as_slice(), objects::name_object("Pages"));
        objects::set_ref(&mut top, KEY_RESOURCES, fonts);
        objects::set_object(
            &mut top,
            KEY_MEDIA_BOX,
            objects::array_object(objects::array_from_rect(PdfRect::new(
                0.0, 0.0, 595.0, 842.0,
            ))),
        );
        objects::set_object(
            &mut top,
            b"Kids".as_slice(),
            objects::array_object(vec![objects::ref_of(middle_id)]),
        );
        let _replaced = doc.objects.insert(top_id, Object::Dictionary(top));

        (doc, top_id, middle_id, page_id, fonts)
    }

    #[test]
    fn every_attribute_is_resolved_from_the_nearest_ancestor_that_has_it() {
        let (doc, _top, _middle, page_id, fonts) = three_level_chain();
        let inherited = resolve(&doc, page_id);

        assert_eq!(
            inherited.resources,
            Some(Object::Reference(fonts)),
            "the raw reference is carried, not its target"
        );
        assert_eq!(inherited.media_box, Some(PdfRect::new(0.0, 0.0, 595.0, 842.0)));
        assert_eq!(inherited.rotate, 270);
        assert!(inherited.rotate_found);
        assert_eq!(inherited.user_unit, 1.0);
        assert_eq!(inherited.crop_box, None, "no /CropBox anywhere in the chain");
    }

    #[test]
    fn a_crop_box_is_not_invented_from_the_media_box() {
        let (doc, _top, _middle, page_id, _fonts) = three_level_chain();
        let inherited = resolve(&doc, page_id);
        assert!(inherited.media_box.is_some());
        assert!(inherited.crop_box.is_none());
    }

    #[test]
    fn a_raw_rotation_is_never_normalised() {
        let mut doc = Document::with_version("1.7");
        let page_id = reserve_id(&mut doc);

        for raw in [-90i64, 450, 37] {
            let mut page = Dictionary::new();
            objects::set_object(&mut page, b"Type".as_slice(), objects::name_object("Page"));
            objects::set_object(&mut page, KEY_ROTATE, objects::integer_object(raw));
            let _replaced = doc.objects.insert(page_id, Object::Dictionary(page));

            let inherited = resolve(&doc, page_id);
            assert_eq!(inherited.rotate, raw as i32, "/Rotate {raw} must stay raw");
            assert!(inherited.rotate_found);
        }
    }

    #[test]
    fn a_missing_rotation_is_reported_as_not_found() {
        let mut doc = Document::with_version("1.7");
        let page_id = reserve_id(&mut doc);
        let mut page = Dictionary::new();
        objects::set_object(&mut page, b"Type".as_slice(), objects::name_object("Page"));
        let _replaced = doc.objects.insert(page_id, Object::Dictionary(page));

        let inherited = resolve(&doc, page_id);
        assert_eq!(inherited.rotate, 0);
        assert!(!inherited.rotate_found);
    }

    #[test]
    fn a_user_unit_is_inherited_and_ignored_when_nonsense() {
        let mut doc = Document::with_version("1.7");
        let top_id = reserve_id(&mut doc);
        let page_id = reserve_id(&mut doc);

        let mut page = Dictionary::new();
        objects::set_ref(&mut page, KEY_PARENT, top_id);
        let _replaced = doc.objects.insert(page_id, Object::Dictionary(page));

        let mut top = Dictionary::new();
        objects::set_object(&mut top, KEY_USER_UNIT, objects::real_object(2.0));
        let _replaced = doc.objects.insert(top_id, Object::Dictionary(top));

        assert_eq!(resolve(&doc, page_id).user_unit, 2.0);

        // A zero or negative user unit is not a scale, it is a corrupt file.
        let mut top = Dictionary::new();
        objects::set_object(&mut top, KEY_USER_UNIT, objects::real_object(0.0));
        let _replaced = doc.objects.insert(top_id, Object::Dictionary(top));
        assert_eq!(resolve(&doc, page_id).user_unit, 1.0);
    }

    #[test]
    fn a_parent_chain_that_points_at_itself_terminates() {
        let mut doc = Document::with_version("1.7");
        let page_id = reserve_id(&mut doc);
        let mut page = Dictionary::new();
        objects::set_ref(&mut page, KEY_PARENT, page_id);
        let _replaced = doc.objects.insert(page_id, Object::Dictionary(page));

        let inherited = resolve(&doc, page_id);
        // The page is its own parent, so the first pass finds nothing and the
        // walk stops when the depth cap is reached rather than looping forever.
        assert!(!inherited.rotate_found);
        assert!(inherited.media_box.is_none());
    }
}
