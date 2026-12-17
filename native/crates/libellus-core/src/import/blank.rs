//! A blank document at a standard size (FR-61).
//!
//! Every standard page size is a named constant here, not a literal at a call
//! site, so "A4" means one pair of numbers in the whole crate. The document is
//! built as an intermediate source and then written through
//! `pdf::save::write_document`, the same indirection `pdf::images` uses: there
//! is no second PDF writer and no direct serialise-to-destination path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{io_error, CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::job::CancelToken;
use crate::limits::MAX_PAGES;
use crate::pdf::atomic::{self, CollisionPolicy, Written};
use crate::pdf::objects;
use crate::pdf::save::{self, write_document, Materialisation};
use crate::plan::identity;
use crate::store::SourceStore;

static SOURCE_SERIAL: AtomicU64 = AtomicU64::new(0);

/// A named standard page size, in points (1/72 inch).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub name: &'static str,
    pub width_pt: f64,
    pub height_pt: f64,
}

/// ISO A4: 210 × 297 mm.
pub const A4: PageSize = PageSize {
    name: "a4",
    width_pt: 595.276,
    height_pt: 841.89,
};

/// ISO A3: 297 × 420 mm.
pub const A3: PageSize = PageSize {
    name: "a3",
    width_pt: 841.89,
    height_pt: 1190.55,
};

/// US Letter: 8.5 × 11 in.
pub const LETTER: PageSize = PageSize {
    name: "letter",
    width_pt: 612.0,
    height_pt: 792.0,
};

/// US Legal: 8.5 × 14 in.
pub const LEGAL: PageSize = PageSize {
    name: "legal",
    width_pt: 612.0,
    height_pt: 1008.0,
};

/// Every standard size, in the order the CLI help lists them.
pub const PAGE_SIZES: [PageSize; 4] = [A4, A3, LETTER, LEGAL];

impl PageSize {
    /// Parses a size name, case-insensitively.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "a4" => Some(A4),
            "a3" => Some(A3),
            "letter" => Some(LETTER),
            "legal" => Some(LEGAL),
            _ => None,
        }
    }

    /// The page's rectangle with its origin at zero.
    pub fn rect(self) -> PdfRect {
        PdfRect::new(0.0, 0.0, self.width_pt, self.height_pt)
    }
}

/// What a blank document is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlankSpec {
    pub pages: u32,
    pub size: PageSize,
}

/// Writes a blank document at `dest` through the single write path.
pub fn blank_pdf(
    spec: &BlankSpec,
    dest: &Path,
    policy: CollisionPolicy,
    cache_root: &Path,
) -> CoreResult<Option<Written>> {
    validate(spec)?;

    let (mut source_document, _) = build_document(spec)?;
    let source_bytes = save::serialise(&mut source_document)?;

    std::fs::create_dir_all(cache_root).map_err(|error| io_error(error, cache_root))?;
    let source_path = intermediate_path(cache_root);
    atomic::write(&source_path, &source_bytes, CollisionPolicy::Replace)?;

    let mut store = SourceStore::new(cache_root);
    let opened = store.open(&source_path)?;
    let source = store
        .source_ref(&opened.key, spec.pages, "1.7")
        .ok_or_else(|| {
            CoreError::new(ErrorCode::Internal)
                .with_message("The blank document was built but could not be described.")
                .with_detail(format!("key={}", opened.key.as_str()))
        })?;
    let model = identity(&[source]);

    let written = write_document(
        &model,
        &mut store,
        dest,
        policy,
        &CancelToken::default(),
        &mut |_| {},
        &Materialisation::default(),
    );

    let _ = std::fs::remove_file(&source_path);
    written
}

fn validate(spec: &BlankSpec) -> CoreResult<()> {
    if spec.pages == 0 {
        return Err(CoreError::new(ErrorCode::EmptyPlan)
            .with_message("A new document needs at least one page."));
    }
    if spec.pages > MAX_PAGES {
        return Err(CoreError::new(ErrorCode::TooLarge).with_message(format!(
            "A new document may have at most {MAX_PAGES} pages, and {} were requested.",
            spec.pages
        )));
    }
    Ok(())
}

fn intermediate_path(root: &Path) -> PathBuf {
    let serial = SOURCE_SERIAL.fetch_add(1, Ordering::Relaxed);
    root.join(format!("blank-source-{}-{serial}.pdf", std::process::id()))
}

fn build_document(spec: &BlankSpec) -> CoreResult<(Document, Vec<ObjectId>)> {
    let mut doc = Document::with_version("1.7");
    let pages_id = objects::reserve_id(&mut doc);
    let mut page_ids = Vec::with_capacity(spec.pages as usize);

    for _ in 0..spec.pages {
        let content_id = objects::add_object(
            &mut doc,
            Object::Stream(objects::make_stream(Dictionary::new(), Vec::new())),
        );
        let page_id = objects::reserve_id(&mut doc);
        let mut page = Dictionary::new();
        objects::set_object(&mut page, b"Type", objects::name_object("Page"));
        objects::set_ref(&mut page, b"Parent", pages_id);
        objects::set_object(
            &mut page,
            b"MediaBox",
            objects::array_object(objects::array_from_rect(spec.size.rect())),
        );
        objects::set_ref(&mut page, b"Contents", content_id);
        objects::set_object_at(&mut doc, page_id, objects::dict_object(page));
        page_ids.push(page_id);
    }

    let mut pages = Dictionary::new();
    objects::set_object(&mut pages, b"Type", objects::name_object("Pages"));
    objects::set_object(
        &mut pages,
        b"Kids",
        objects::array_object(page_ids.iter().copied().map(objects::ref_of).collect()),
    );
    objects::set_object(
        &mut pages,
        b"Count",
        objects::integer_object(page_ids.len() as i64),
    );
    objects::set_object_at(&mut doc, pages_id, objects::dict_object(pages));

    let mut catalog = Dictionary::new();
    objects::set_object(&mut catalog, b"Type", objects::name_object("Catalog"));
    objects::set_ref(&mut catalog, b"Pages", pages_id);
    let catalog_id = objects::add_object(&mut doc, objects::dict_object(catalog));

    objects::trailer_set(&mut doc, b"Root", objects::ref_of(catalog_id));
    objects::trailer_set(
        &mut doc,
        b"Size",
        objects::integer_object(doc.max_id.saturating_add(1) as i64),
    );

    Ok((doc, page_ids))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_standard_size_has_a_name_and_parses_back() {
        for size in PAGE_SIZES {
            assert_eq!(PageSize::parse(size.name), Some(size));
        }
        assert_eq!(PageSize::parse("A4"), Some(A4));
        assert_eq!(PageSize::parse("Letter"), Some(LETTER));
        assert_eq!(PageSize::parse("tabloid"), None);
    }

    #[test]
    fn a_blank_document_has_the_requested_page_count_and_size() {
        let (doc, pages) = build_document(&BlankSpec { pages: 3, size: A4 }).expect("built");
        assert_eq!(pages.len(), 3);
        let page = objects::dictionary_of(&doc, pages[0]).expect("page");
        let rect = objects::rect_from_array(
            objects::get_array(page, b"MediaBox").expect("media box"),
        )
        .expect("four numbers");
        assert_eq!(rect, A4.rect());
    }

    #[test]
    fn zero_pages_and_an_oversized_request_are_refused() {
        assert_eq!(
            validate(&BlankSpec { pages: 0, size: A4 }).expect_err("refused").code,
            ErrorCode::EmptyPlan
        );
        assert_eq!(
            validate(&BlankSpec {
                pages: MAX_PAGES + 1,
                size: A4
            })
            .expect_err("refused")
            .code,
            ErrorCode::TooLarge
        );
    }
}
