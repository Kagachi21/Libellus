//! Pixels into a PDF through the same writer every other PDF uses.
//!
//! Screenshot capture, scanner import and a future paste-from-clipboard all end
//! with a `RasterImage`. This module is their single entry point: it builds one
//! source PDF from those pixels, pins it, and calls `write_document`. There is no
//! second PDF writer and no second RGBA encoder. The image stream comes from
//! `xobject::raster_objects`.
//!
//! The intermediate PDF is a source, not a deliverable. It lives in the caller's
//! cache root, is pinned by `SourceStore`, and is removed after the final write.
//! That indirection is what lets a raster become a normal page plan instead of
//! a special case in the save path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lopdf::{Dictionary, Document, Object, ObjectId};

use super::atomic::{self, CollisionPolicy, Written};
use super::objects;
use super::save::{self, write_document, Materialisation};
use super::xobject::{raster_objects, RasterObjects};
use crate::error::{io_error, CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::job::CancelToken;
use crate::limits::{EXPORT_DPI_MAX, EXPORT_DPI_MIN, MAX_PAGE_POINTS, MAX_PAGES};
use crate::plan::identity;
use crate::source::SourceRef;
use crate::store::SourceStore;
use crate::traits::RasterImage;

static SOURCE_SERIAL: AtomicU64 = AtomicU64::new(0);

/// Stated on every image-to-PDF report: what the pixel path does and does not do.
pub const IMAGE_PDF_LIMITATION: &str = "An image import writes one PDF page sized from the image's pixel dimensions at the chosen DPI. The page is one RGB image XObject with its alpha as a soft mask and carries no text layer. Only PNG is decoded into pixels; a JPEG is refused because this build carries no JPEG decoder.";

/// Writes `images` as one PDF at `dest`.
///
/// `dpi` sets each page's size from its pixel dimensions. A page keeps its own
/// raster's aspect ratio; a mixed set produces mixed page sizes, which is
/// reported by the caller rather than stretched here.
pub fn images_to_pdf(
    images: &[RasterImage],
    dpi: u16,
    dest: &Path,
    policy: CollisionPolicy,
    cache_root: &Path,
) -> CoreResult<Option<Written>> {
    validate(images, dpi)?;

    let (mut source_document, _) = build_document(images, dpi)?;
    let source_bytes = save::serialise(&mut source_document)?;

    std::fs::create_dir_all(cache_root).map_err(|error| io_error(error, cache_root))?;
    let source_path = intermediate_path(cache_root);
    atomic::write(&source_path, &source_bytes, CollisionPolicy::Replace)?;

    let mut store = SourceStore::new(cache_root);
    let opened = store.open(&source_path)?;
    let source = store
        .source_ref(&opened.key, images.len() as u32, "1.7")
        .ok_or_else(|| {
            CoreError::new(ErrorCode::Internal)
                .with_message("The image source was pinned but could not be described.")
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

    // The pinned cache keeps the bytes, so the intermediate user path can go.
    let _ = std::fs::remove_file(&source_path);
    written
}

fn validate(images: &[RasterImage], dpi: u16) -> CoreResult<()> {
    if images.is_empty() {
        return Err(CoreError::new(ErrorCode::EmptyPlan).with_message(
            "There are no captured pages to write, so no PDF was created.",
        ));
    }
    if images.len() > MAX_PAGES as usize {
        return Err(CoreError::new(ErrorCode::TooLarge).with_message(format!(
            "The captured pages number more than {MAX_PAGES}, so no PDF was created."
        )));
    }
    if !(EXPORT_DPI_MIN..=EXPORT_DPI_MAX).contains(&dpi) {
        return Err(CoreError::new(ErrorCode::Unsupported).with_message(format!(
            "The DPI must be between {EXPORT_DPI_MIN} and {EXPORT_DPI_MAX}, and {dpi} was given."
        )));
    }
    Ok(())
}

fn intermediate_path(root: &Path) -> PathBuf {
    let serial = SOURCE_SERIAL.fetch_add(1, Ordering::Relaxed);
    root.join(format!("image-source-{}-{serial}.pdf", std::process::id()))
}

fn points(pixels: u32, dpi: u16) -> f64 {
    f64::from(pixels) * 72.0 / f64::from(dpi)
}

fn build_document(images: &[RasterImage], dpi: u16) -> CoreResult<(Document, Vec<ObjectId>)> {
    let mut doc = Document::with_version("1.7");
    let pages_id = objects::reserve_id(&mut doc);
    let mut page_ids = Vec::with_capacity(images.len());

    for image in images {
        let RasterObjects { colour, .. } = raster_objects(&mut doc, image)?;
        let width_pt = points(image.width, dpi);
        let height_pt = points(image.height, dpi);
        if width_pt > MAX_PAGE_POINTS || height_pt > MAX_PAGE_POINTS {
            return Err(CoreError::new(ErrorCode::TooLarge).with_message(
                "A captured page is larger than 200 inches at the chosen DPI, so no PDF was created.",
            ));
        }

        let mut xobjects = Dictionary::new();
        objects::set_object(&mut xobjects, b"Im0", objects::ref_of(colour));
        let mut resources = Dictionary::new();
        objects::set_object(&mut resources, b"XObject", objects::dict_object(xobjects));

        let content = format!("q\n{width_pt} 0 0 {height_pt} 0 0 cm\n/Im0 Do\nQ\n").into_bytes();
        let content_id = objects::add_object(
            &mut doc,
            Object::Stream(objects::make_stream(Dictionary::new(), content)),
        );

        let page_id = objects::reserve_id(&mut doc);
        let mut page = Dictionary::new();
        objects::set_object(&mut page, b"Type", objects::name_object("Page"));
        objects::set_ref(&mut page, b"Parent", pages_id);
        objects::set_object(
            &mut page,
            b"MediaBox",
            objects::array_object(objects::array_from_rect(PdfRect::new(
                0.0, 0.0, width_pt, height_pt,
            ))),
        );
        objects::set_ref(&mut page, b"Contents", content_id);
        objects::set_object(&mut page, b"Resources", objects::dict_object(resources));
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

    fn raster() -> RasterImage {
        RasterImage::new(2, 1, vec![10, 20, 30, 255, 40, 50, 60, 128])
    }

    #[test]
    fn an_empty_capture_is_refused_before_any_source_is_built() {
        let error = validate(&[], 150).expect_err("refused");
        assert_eq!(error.code, ErrorCode::EmptyPlan);
    }

    #[test]
    fn a_dpi_outside_the_export_range_is_refused() {
        assert_eq!(
            validate(&[raster()], 71).expect_err("refused").code,
            ErrorCode::Unsupported
        );
        assert_eq!(
            validate(&[raster()], 601).expect_err("refused").code,
            ErrorCode::Unsupported
        );
    }

    #[test]
    fn one_page_is_built_per_raster_with_the_dpi_in_its_size() {
        let (doc, pages) = build_document(&[raster(), raster()], 144).expect("built");
        assert_eq!(pages.len(), 2);
        let page = objects::dictionary_of(&doc, pages[0]).expect("page dictionary");
        let box_array = objects::get_array(page, b"MediaBox").expect("media box");
        let rect = objects::rect_from_array(box_array).expect("four numbers");
        assert_eq!(rect.width(), 1.0);
        assert_eq!(rect.height(), 0.5);
        let catalog = objects::catalog_id(&doc).expect("catalog");
        assert!(objects::dictionary_of(&doc, catalog).is_some());
    }
}
