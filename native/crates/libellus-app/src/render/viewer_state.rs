//! The viewer's app-side runtime: uploaded textures and the visible set.
//!
//! This is kept out of `AppState` because an `egui::TextureHandle` is a GPU
//! resource, not a document fact. Closing a tab must drop its textures without
//! asking the document model to know what a texture is, and `AppState` stays
//! printable and testable without a graphics context.
//!
//! The generation rule lives in `TextureCache`: a late render for an old
//! rotation never reaches `load_texture`, so a fast scroll cannot paint a page
//! from the frame before it.

use std::collections::{HashMap, HashSet};

use eframe::egui;
use libellus_core::geom::Rotation;
use libellus_core::limits::PREVIEW_DPI;
use libellus_core::message::Event;
use libellus_core::plan::Uid;
use libellus_core::source::SourceKey;

use crate::render::texture_cache::{SlotState, TextureCache};
use crate::render::visible::{PageExtent, VisibleSet};
use crate::state::AppState;

/// Organize thumbnails are small and numerous, so they get their own cache
/// rather than raising the viewer's high-resolution cap.
const THUMBNAIL_CACHE_SIZE: usize = 64;

/// What a page needs in order to be requested from the worker.
#[derive(Debug, Clone)]
pub struct ViewerPage {
    pub uid: Uid,
    pub key: SourceKey,
    pub index: u32,
    /// Plan rotation composed with the view rotation, without the source
    /// page's own `/Rotate`: `Renderer::rasterize` folds that in itself.
    pub rotation: Rotation,
}

#[derive(Debug)]
pub struct ViewerState {
    textures: TextureCache<egui::TextureHandle>,
    thumbnails: TextureCache<egui::TextureHandle>,
    visible: VisibleSet,
    pages: HashMap<Uid, ViewerPage>,
    failures: HashMap<Uid, (libellus_core::ErrorCode, String)>,
    signature: Option<String>,
    /// A freshly opened document asks for the target bucket immediately. The
    /// preview→settle path starts only after the first scroll.
    fresh: bool,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self {
            textures: TextureCache::new(),
            thumbnails: TextureCache::with_capacity(THUMBNAIL_CACHE_SIZE),
            visible: VisibleSet::new(Vec::new(), 0.0),
            pages: HashMap::new(),
            failures: HashMap::new(),
            signature: None,
            fresh: true,
        }
    }
}

impl ViewerState {
    /// Rebuilds the visible set when the document, layout or viewport changes.
    /// An unchanged signature keeps the idle timer and the resident textures.
    pub fn sync(
        &mut self,
        signature: String,
        pages: Vec<ViewerPage>,
        extents: Vec<PageExtent>,
        viewport_height: f32,
    ) {
        if self.signature.as_deref() == Some(signature.as_str()) {
            return;
        }
        self.signature = Some(signature);
        self.pages = pages.into_iter().map(|page| (page.uid, page)).collect();
        self.visible = VisibleSet::new(extents, viewport_height.max(0.0) as f64);
        self.thumbnails = TextureCache::with_capacity(THUMBNAIL_CACHE_SIZE);
        self.failures.clear();
        self.fresh = true;
    }

    /// Queues preview renders for the thumbnails currently in the grid's clip.
    ///
    /// Only those pages are protected from eviction. A document with more pages
    /// than the cache holds therefore renders its visible strip, not the whole
    /// file on every frame. A page already resident at the preview bucket is
    /// not asked for again.
    pub fn request_thumbnails(&mut self, state: &mut AppState, pages: &[ViewerPage]) {
        if pages.is_empty() {
            return;
        }
        let uids: HashSet<Uid> = pages.iter().map(|page| page.uid).collect();
        self.thumbnails.set_viewport_intersecting(&uids);
        for page in pages {
            let key = (
                page.key.clone(),
                page.index,
                page.rotation.degrees() as u8,
                PREVIEW_DPI,
            );
            if let Some(command) = self.thumbnails.request(page.uid, key, PREVIEW_DPI) {
                state.queue(command);
            }
        }
    }

    /// Queues the pages the viewer should keep warm.
    ///
    /// A scroll asks for cheap previews. Once the offset has been still for
    /// `IDLE_DELAY_MS`, the nearest pages are asked at the target bucket, in
    /// that order. A fresh document skips previews entirely.
    pub fn request(&mut self, state: &mut AppState, bucket: u16, now: u64) {
        if self.pages.is_empty() {
            return;
        }
        let offset = state
            .active_tab()
            .map(|tab| tab.scroll_offset())
            .unwrap_or_default();
        let warm = self.visible.on_scroll(offset, now);
        let intersecting = self.visible.intersecting();
        self.textures.set_viewport_intersecting(&intersecting);

        if self.fresh {
            for page in warm {
                self.queue(state, page.uid, bucket);
            }
            self.fresh = false;
            return;
        }

        if let Some(settle) = self.visible.settle(now, bucket) {
            for request in settle {
                self.queue(state, request.uid, bucket);
            }
            return;
        }

        for page in warm {
            self.queue_preview(state, page.uid);
        }
    }

    fn queue(&mut self, state: &mut AppState, uid: Uid, bucket: u16) {
        let Some(page) = self.pages.get(&uid) else {
            return;
        };
        let key = (
            page.key.clone(),
            page.index,
            page.rotation.degrees() as u8,
            bucket,
        );
        if let Some(command) = self.textures.request(uid, key, bucket) {
            state.queue(command);
        }
    }

    fn queue_preview(&mut self, state: &mut AppState, uid: Uid) {
        let Some(page) = self.pages.get(&uid) else {
            return;
        };
        let key = (
            page.key.clone(),
            page.index,
            page.rotation.degrees() as u8,
            libellus_core::limits::PREVIEW_DPI,
        );
        if let Some(command) = self.textures.request_preview(uid, key) {
            state.queue(command);
        }
    }

    /// Applies one renderer event. Called before the state consumes the event,
    /// because an upload needs the `egui::Context` and `AppState` does not own
    /// one for the whole frame.
    pub fn apply_event(&mut self, ctx: &egui::Context, event: &Event) {
        match event {
            Event::PageRendered {
                uid,
                generation,
                dpi_bucket,
                width,
                height,
                pixels,
            } => {
                let width = *width as usize;
                let height = *height as usize;
                let valid = width > 0
                    && height > 0
                    && pixels.len() == width.saturating_mul(height).saturating_mul(4);
                if valid {
                    let page = self.textures.on_rendered(*uid, *generation, *dpi_bucket, || {
                        upload(ctx, "page", *uid, width, height, pixels.as_ref())
                    });
                    let thumb = self.thumbnails.on_rendered(*uid, *generation, *dpi_bucket, || {
                        upload(ctx, "thumb", *uid, width, height, pixels.as_ref())
                    });
                    if page || thumb {
                        self.failures.remove(uid);
                        ctx.request_repaint();
                    }
                }
            }
            Event::PageRenderFailed {
                uid,
                generation,
                code,
                message,
            } => {
                let page = self.textures.on_render_failed(*uid, *generation);
                let thumb = self.thumbnails.on_render_failed(*uid, *generation);
                if page || thumb {
                    self.failures.insert(*uid, (*code, message.clone()));
                    ctx.request_repaint();
                }
            }
            _ => {}
        }
    }

    pub fn texture(&self, uid: Uid) -> Option<&egui::TextureHandle> {
        self.textures.texture(uid)
    }

    pub fn thumbnail(&self, uid: Uid) -> Option<&egui::TextureHandle> {
        self.thumbnails.texture(uid)
    }

    pub fn state(&self, uid: Uid) -> SlotState {
        self.textures.state(uid)
    }

    pub fn thumbnail_state(&self, uid: Uid) -> SlotState {
        self.thumbnails.state(uid)
    }

    pub fn failure(&self, uid: Uid) -> Option<&(libellus_core::ErrorCode, String)> {
        self.failures.get(&uid)
    }
}

fn upload(
    ctx: &egui::Context,
    prefix: &str,
    uid: Uid,
    width: usize,
    height: usize,
    pixels: &[u8],
) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied([width, height], pixels);
    ctx.load_texture(
        format!("libellus-{prefix}-{}", uid.raw()),
        image,
        egui::TextureOptions::LINEAR,
    )
}
