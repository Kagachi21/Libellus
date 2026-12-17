//! FR-15…FR-19: the recognition seam and the honest stub behind it.
//!
//! A language pack is a directory the user imported from a local file. The
//! engine never downloads one and never invents a language when the directory
//! is missing. This build has no pixel recogniser linked in, so the stub loads
//! and reports the pack, then refuses to recognise pixels with an actionable
//! reason. That is the fallback named in `native/docs/PLAN.md` T-26/T-44: the
//! job, cancellation, progress and text-layer writer stay real, and only the
//! step that needs a native model is honest about being absent.
//!
//! A real engine replaces [`StubOcrEngine`] in this file. Nothing outside this
//! module learns its name, its image format or its model layout.

use std::path::Path;

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::traits::{PageRasterizer, RasterImage};

use super::pack::{self, OcrPack};
use super::RecognisedWord;

/// What this build does not claim.
pub const OCR_ENGINE_LIMITATION: &str = "This build reads locally imported language packs and writes invisible text layers, but it has no pixel recogniser. No words are inferred from a page image.";

/// The refusal shown when a pack was found but no recogniser is linked.
pub const RECOGNITION_UNAVAILABLE: &str = "A language pack was found, but this build has no pixel recognition engine, so no words were invented. Use a build with recognition support, or work from the page's existing text layer.";

/// One line an engine produced.
///
/// The text layer flattens these to word boxes; it does not write line or
/// paragraph structure. Keeping the line here gives a real engine a place to
/// return its own grouping without promising that Libellus understands it.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub words: Vec<RecognisedWord>,
}

impl OcrLine {
    pub fn new(text: impl Into<String>, words: Vec<RecognisedWord>) -> Self {
        Self {
            text: text.into(),
            words,
        }
    }
}

/// The one seam between OCR work and a recognition implementation.
///
/// `load` is an associated function because an engine owns its loaded model.
/// `recognise` takes only a core raster: the engine's own pixel type, if it has
/// one, is built inside the implementation. Dropping an engine releases the
/// model; a real implementation owns that lifetime here rather than in a
/// global.
pub trait OcrEngine {
    /// Reads a validated local pack. Nothing is fetched.
    fn load(pack: &OcrPack) -> CoreResult<Self>
    where
        Self: Sized;

    /// Recognises one page raster into lines and their word boxes.
    fn recognise(&self, image: &RasterImage) -> CoreResult<Vec<OcrLine>>;
}

/// The engine this build ships.
///
/// It deliberately refuses recognition after loading a pack. A stub that
/// returned fixed words would make a scan look searchable while containing no
/// evidence from the pixels; the cost of that dishonesty is much higher than
/// the cost of an engine that says it is absent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StubOcrEngine {
    pub pack: OcrPack,
}

impl OcrEngine for StubOcrEngine {
    fn load(pack: &OcrPack) -> CoreResult<Self> {
        if !pack::is_pack_dir(&pack.path) {
            return Err(CoreError::new(ErrorCode::OcrModelMissing)
                .with_message(format!(
                    "The OCR pack at {} is empty or unreadable, so no recognition was attempted.",
                    pack.path.display()
                ))
                .with_detail(format!("pack={}", pack.path.display())));
        }
        Ok(Self {
            pack: pack.clone(),
        })
    }

    fn recognise(&self, image: &RasterImage) -> CoreResult<Vec<OcrLine>> {
        if !image.is_consistent() {
            return Err(CoreError::new(ErrorCode::Internal).with_message(
                "The page raster did not match its dimensions, so recognition was not attempted.",
            ));
        }
        Err(CoreError::new(ErrorCode::OcrUnavailable)
            .with_message(RECOGNITION_UNAVAILABLE)
            .with_detail(format!(
                "pack={} width={} height={}",
                self.pack.path.display(),
                image.width,
                image.height
            )))
    }
}

impl Drop for StubOcrEngine {
    fn drop(&mut self) {
        // The stub holds a path, not a native handle. The impl is here so a
        // real model's unload point has one documented home.
    }
}

/// Resolves and loads the one active language pack for a run.
///
/// Model resolution is explicit and ordered: the caller's root when given,
/// then the default roots. A missing pack names every path it searched through
/// `pack::require_pack`, so the user can import one without guessing.
pub fn load_for_language(
    roots: &[std::path::PathBuf],
    language: &str,
) -> CoreResult<StubOcrEngine> {
    let pack = pack::require_pack(roots, language)?;
    StubOcrEngine::load(&pack)
}

/// The directory an imported pack lives under, named for callers that show it.
pub fn pack_root_hint(root: &Path) -> String {
    format!("Import a language pack into {}.", root.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn scratch_root() -> std::path::PathBuf {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "libellus-ocr-engine-{}-{serial}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("scratch root");
        root
    }

    #[test]
    fn the_stub_loads_a_non_empty_pack_and_refuses_to_invent_words() {
        let root = scratch_root();
        let pack_dir = root.join("en");
        std::fs::create_dir_all(&pack_dir).expect("pack dir");
        std::fs::write(pack_dir.join("model.bin"), b"data").expect("model file");

        let pack = OcrPack {
            language: "en".to_string(),
            path: pack_dir.clone(),
        };
        let engine = StubOcrEngine::load(&pack).expect("load");
        assert_eq!(engine.pack.path, pack_dir);

        let image = RasterImage::new(2, 2, vec![0u8; 16]);
        let error = engine.recognise(&image).expect_err("no recogniser");
        assert_eq!(error.code, ErrorCode::OcrUnavailable);
        assert!(error.message.contains("no words were invented"));
        assert!(!error.detail.expect("detail").contains("model.bin"));

        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_missing_pack_is_reported_before_any_pixels_are_read() {
        let root = scratch_root();
        let roots = vec![root.clone()];
        let error = load_for_language(&roots, "id").expect_err("missing pack");
        assert_eq!(error.code, ErrorCode::OcrModelMissing);
        assert!(error.detail.expect("detail").contains("id"));

        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn an_inconsistent_raster_is_refused_even_before_the_engine_speaks() {
        let engine = StubOcrEngine {
            pack: OcrPack {
                language: "en".to_string(),
                path: std::path::PathBuf::from("pack"),
            },
        };
        let image = RasterImage::new(2, 2, vec![0u8; 8]);
        assert_eq!(
            engine.recognise(&image).expect_err("refused").code,
            ErrorCode::Internal
        );
    }
}
