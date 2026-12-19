//! FR-15…FR-19: turn recognised lines into word boxes for the text layer.
//!
//! This module owns the page loop, progress and cancellation. It never opens a
//! file and never touches a PDF: it asks [`PageRasterizer`] for pixels, gives
//! them to one [`OcrEngine`], and returns the words that
//! [`super::fontfit`] will fit into render-mode-3 text. A real recogniser and a
//! stub therefore share the same progress and cancel behaviour.
//!
//! No line or paragraph structure is written downstream. An [`OcrLine`] is the
//! engine's own grouping; the text layer consumes only its words.

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::job::{CancelToken, JobId, Phase, Progress};
use crate::source::SourceKey;
use crate::traits::PageRasterizer;
use crate::Rotation;

use super::engine::OcrEngine;
use super::RecognisedWord;

/// What the word-box pipeline does not claim.
pub const WORD_BOX_LIMITATION: &str = "Recognition produces word boxes only. No line, paragraph, column or reading-order structure is written into the PDF.";

/// Recognises one page and flattens its lines into word boxes.
pub fn recognise_page(
    engine: &dyn OcrEngine,
    raster: &dyn PageRasterizer,
    key: &SourceKey,
    index: u32,
    dpi: u16,
    rotation: Rotation,
) -> CoreResult<Vec<RecognisedWord>> {
    let image = raster.rasterize(key, index, dpi, rotation)?;
    if !image.is_consistent() {
        return Err(CoreError::new(ErrorCode::Internal).with_message(format!(
            "Page {} was rendered with a pixel buffer that does not match its dimensions, so it was not recognised.",
            index + 1
        )));
    }
    let mut words = Vec::new();
    for line in engine.recognise(&image, dpi)? {
        words.extend(line.words);
    }
    words.retain(|word| {
        let rect = &word.rect;
        [rect.llx, rect.lly, rect.urx, rect.ury]
            .iter()
            .all(|value| value.is_finite())
            && rect.llx < rect.urx
            && rect.lly < rect.ury
    });
    Ok(words)
}

/// Recognises a set of 0-based page indices in the order given.
///
/// Cancel is checked at each page boundary: a cancelled run returns only the
/// pages completed before it, so a caller can keep finished pages searchable
/// and report an honest count.
pub fn recognise_pages(
    job: JobId,
    engine: &dyn OcrEngine,
    raster: &dyn PageRasterizer,
    key: &SourceKey,
    indices: &[u32],
    dpi: u16,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> CoreResult<Vec<Vec<RecognisedWord>>> {
    let total = indices.len() as u32;
    progress(Progress::new(job, Phase::Recognising, 0, total));

    let mut pages = Vec::with_capacity(indices.len());
    for (done, index) in indices.iter().enumerate() {
        if cancel.should_stop() {
            return Ok(pages);
        }
        pages.push(recognise_page(
            engine,
            raster,
            key,
            *index,
            dpi,
            Rotation::R0,
        )?);
        progress(Progress::new(
            job,
            Phase::Recognising,
            done as u32 + 1,
            total,
        ));
    }
    Ok(pages)
}

/// The pages with no extracted text. This is the default range in the dialog
/// and in the CLI; an explicit range overrides it without a second guess.
pub fn pages_without_text(
    provider: &dyn crate::traits::TextProvider,
    key: &SourceKey,
    page_count: u32,
) -> CoreResult<Vec<u32>> {
    let mut indices = Vec::new();
    for index in 0..page_count {
        let lines = provider.extract(key, index)?;
        if lines.iter().all(|line| line.is_empty()) {
            indices.push(index);
        }
    }
    Ok(indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;
    use crate::geom::PdfRect;
    use crate::ocr::engine::{OcrLine, OcrEngine};
    use crate::ocr::pack::OcrPack;
    use crate::traits::{PageBox, RasterImage};
    use std::path::PathBuf;

    #[derive(Debug)]
    struct FixtureEngine;

    impl OcrEngine for FixtureEngine {
        fn load(_pack: &OcrPack) -> CoreResult<Self> {
            Ok(Self)
        }

        fn recognise(&self, image: &RasterImage, _dpi: u16) -> CoreResult<Vec<OcrLine>> {
            let word = RecognisedWord {
                text: "scan".to_string(),
                rect: PdfRect::new(10.0, 20.0, 60.0, 40.0),
            };
            Ok(vec![OcrLine::new(format!("{}x{}", image.width, image.height), vec![word])])
        }
    }

    #[derive(Debug)]
    struct TwoPageRaster;

    impl PageRasterizer for TwoPageRaster {
        fn page_box(&self, _key: &SourceKey, _index: u32) -> Result<PageBox, CoreError> {
            Ok(PageBox::new(200.0, 100.0, Rotation::R0, 1.0))
        }

        fn page_count(&self, _key: &SourceKey) -> Result<u32, CoreError> {
            Ok(2)
        }

        fn rasterize(
            &self,
            _key: &SourceKey,
            _index: u32,
            _dpi: u16,
            _rotation: Rotation,
        ) -> Result<RasterImage, CoreError> {
            Ok(RasterImage::new(2, 2, vec![0u8; 16]))
        }
    }

    #[test]
    fn a_fixture_engine_produces_one_word_box_per_page() {
        let cancel = CancelToken::new();
        let job = JobId::from_raw(9);
        let mut seen = Vec::new();
        let pages = recognise_pages(
            job,
            &FixtureEngine,
            &TwoPageRaster,
            &SourceKey::default(),
            &[0, 1],
            300,
            &cancel,
            &mut |progress| seen.push((progress.job, progress.done)),
        )
        .expect("recognised");
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0][0].text, "scan");
        assert_eq!(
            seen,
            vec![(job, 0), (job, 1), (job, 2)],
            "every progress event must carry the supplied job"
        );
    }

    #[test]
    fn cancellation_at_the_first_boundary_returns_no_pages() {
        let cancel = CancelToken::new();
        cancel.cancel();
        let pages = recognise_pages(
            JobId::from_raw(1),
            &FixtureEngine,
            &TwoPageRaster,
            &SourceKey::default(),
            &[0, 1],
            300,
            &cancel,
            &mut |_| {},
        )
        .expect("cancelled cleanly");
        assert!(pages.is_empty());
    }

    #[test]
    fn a_pack_path_is_only_a_hint_not_a_recognition_source() {
        let path = PathBuf::from("ocr-packs/en");
        assert!(crate::ocr::engine::pack_root_hint(&path).contains("ocr-packs/en"));
    }
}
