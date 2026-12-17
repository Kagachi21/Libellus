//! The app-side texture cache: the data structure behind the state machine in
//! `native/docs/ARCHITECTURE.md` §6.1–§6.2.
//!
//! Generic over the uploaded texture handle on purpose. The cache must be
//! exercisable on a machine with no egui context and no pdfium; naming a
//! concrete handle here would also pin a guessed `egui::TextureHandle` API into
//! this file. T-33 supplies the handle type when the render thread is wired.
//!
//! Cancellation is by generation, not by a shared flag: a reply whose generation
//! is no longer the slot's current one is dropped before any upload happens.
//! The closure passed to [`TextureCache::on_rendered`] is what keeps the upload
//! on the accepted path — it is called only when the reply is still wanted.
//!
//! The bucket in a [`CacheKey`] is the slot's **target** resolution, not
//! necessarily the resolution of the pixels currently resident: a fast scroll
//! uploads a 72 preview of a 288-target page. `Slot::texture_bucket` records what
//! is actually resident, and it is what the high-bucket cap counts.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use libellus_core::geom::Rotation;
use libellus_core::limits::{
    DPI_BUCKETS, PREVIEW_DPI, TEXTURE_CACHE_ABOVE_192_MAX, TEXTURE_CACHE_SIZE,
    TEXTURE_HIGH_BUCKET_THRESHOLD,
};
use libellus_core::message::Command;
use libellus_core::plan::Uid;
use libellus_core::source::SourceKey;

/// The content key from `native/docs/ARCHITECTURE.md` §6.1.
///
/// The rotation is a `u8` because `Rotation::degrees()` fits in one; the bucket
/// is the target bucket and is a `u16` because `DPI_BUCKETS` and
/// `TEXTURE_DPI_CAP` are `u16`.
pub type CacheKey = (SourceKey, u32, u8, u16);

/// The states named in `native/docs/ARCHITECTURE.md` §6.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Empty,
    Draft,
    Settled,
    Stale,
    Failed,
    Evicted,
}

/// A resident texture, in least-recently-used order, for painting and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resident {
    pub uid: Uid,
    /// The content key. Its bucket component is the **target**, which may be
    /// higher than the pixels actually uploaded; see [`Resident::texture_bucket`].
    pub key: CacheKey,
    /// The bucket of the resident pixels, so a 72 preview is not mistaken for a
    /// 288 texture.
    pub texture_bucket: Option<u16>,
}

struct Slot<H> {
    key: CacheKey,
    state: SlotState,
    texture: Option<H>,
    /// The bucket of `texture`, set from the reply. Separate from `key.3`, which
    /// is the target.
    texture_bucket: Option<u16>,
    in_flight: bool,
    requested_bucket: Option<u16>,
}

impl<H> Slot<H> {
    fn new(key: CacheKey) -> Self {
        Self {
            key,
            state: SlotState::Empty,
            texture: None,
            texture_bucket: None,
            in_flight: false,
            requested_bucket: None,
        }
    }
}

/// Per-page texture slots, generations and eviction.
///
/// Slots are keyed by `Uid` because that is the identity a render reply carries;
/// the content key is stored inside the slot so two duplicate page entries can
/// still be reasoned about as one content key. They do **not** share a texture
/// today: two entries with one key occupy two slots. The cap still bounds memory,
/// so the cost is capacity rather than correctness (`native/docs/ARCHITECTURE.md`
/// §6.1's "duplicates share one texture" is the intended optimisation, not a
/// property of this build).
pub struct TextureCache<H> {
    slots: HashMap<Uid, Slot<H>>,
    generations: HashMap<Uid, u64>,
    /// Least recently used first. An `Evicted` slot is removed from this list.
    lru: Vec<Uid>,
    intersecting: HashSet<Uid>,
    capacity: usize,
}

impl<H> std::fmt::Debug for TextureCache<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextureCache")
            .field("slots", &self.slots.len())
            .field("capacity", &self.capacity)
            .finish()
    }
}

impl<H> Default for TextureCache<H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<H> TextureCache<H> {
    pub fn new() -> Self {
        Self::with_capacity(TEXTURE_CACHE_SIZE)
    }

    /// A cache with an explicit resident limit. The viewer uses the shipped
    /// cap; Organize uses a larger one for small preview textures, which is a
    /// different memory question and therefore a different cache.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            slots: HashMap::new(),
            generations: HashMap::new(),
            lru: Vec::new(),
            intersecting: HashSet::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// The slot's current generation, starting at zero.
    pub fn generation(&self, uid: Uid) -> u64 {
        self.generations.get(&uid).copied().unwrap_or(0)
    }

    /// Records an input change: the generation moves and a live slot becomes
    /// `Stale`. The increment belongs here rather than in `request`, because
    /// §6.2 says it happens on the change, not on the next visibility.
    pub fn invalidate(&mut self, uid: Uid) -> u64 {
        let generation = self.generation(uid).wrapping_add(1);
        self.generations.insert(uid, generation);
        if let Some(slot) = self.slots.get_mut(&uid) {
            if matches!(slot.state, SlotState::Draft | SlotState::Settled) {
                slot.state = SlotState::Stale;
                slot.in_flight = false;
            }
        }
        generation
    }

    /// The pages whose rectangles intersect the viewport right now. The viewer
    /// refreshes this each frame from [`crate::render::visible::VisibleSet`];
    /// eviction is only allowed to take a slot outside this set (§6.2).
    pub fn set_viewport_intersecting(&mut self, uids: &HashSet<Uid>) {
        self.intersecting = uids.clone();
    }

    pub fn state(&self, uid: Uid) -> SlotState {
        self.slots
            .get(&uid)
            .map_or(SlotState::Empty, |slot| slot.state)
    }

    /// The uploaded pixels, only while they are current enough to paint.
    ///
    /// A `Stale`, `Failed` or `Evicted` slot still holds the old handle, but a
    /// painter must not blit pixels from a previous rotation or zoom; gating here
    /// means the painter cannot forget the `state()` check.
    pub fn texture(&self, uid: Uid) -> Option<&H> {
        self.slots.get(&uid).and_then(|slot| {
            if matches!(slot.state, SlotState::Draft | SlotState::Settled) {
                slot.texture.as_ref()
            } else {
                None
            }
        })
    }

    pub fn resident_count(&self) -> usize {
        self.slots
            .values()
            .filter(|slot| slot.texture.is_some())
            .count()
    }

    /// Resident textures above the 192 bucket, counted by the bucket of the
    /// uploaded pixels rather than by the target.
    pub fn high_resident_count(&self) -> usize {
        self.slots
            .values()
            .filter(|slot| {
                slot.texture.is_some()
                    && slot
                        .texture_bucket
                        .is_some_and(|bucket| bucket > TEXTURE_HIGH_BUCKET_THRESHOLD)
            })
            .count()
    }

    /// Resident slots, least recently used first.
    pub fn residents(&self) -> Vec<Resident> {
        self.lru
            .iter()
            .copied()
            .filter(|uid| self.slots.get(uid).is_some_and(|slot| slot.texture.is_some()))
            .map(|uid| {
                let slot = &self.slots[&uid];
                Resident {
                    uid,
                    key: slot.key.clone(),
                    texture_bucket: slot.texture_bucket,
                }
            })
            .collect()
    }

    /// Queues one render if the slot still needs work, and returns the command
    /// the caller sends to the render thread.
    ///
    /// `request_bucket` is the resolution asked for *now*; the target is
    /// `key.3`, the one that may promote the slot to `Settled`. Fast scroll asks
    /// for `PREVIEW_DPI` while keeping the target in the key, which is what lets
    /// a 72-bucket reply stay `Draft` (§6.2, §6.3).
    ///
    /// A bucket that is not one of [`DPI_BUCKETS`] is a caller bug and yields no
    /// request, rather than rendering at a resolution the cap does not describe.
    pub fn request(&mut self, uid: Uid, key: CacheKey, request_bucket: u16) -> Option<Command> {
        let target_bucket = key.3;
        if !DPI_BUCKETS.contains(&target_bucket) || !DPI_BUCKETS.contains(&request_bucket) {
            return None;
        }

        let mut generation = self.generation(uid);
        let mut touched = false;

        {
            let slot = match self.slots.entry(uid) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(Slot::new(key.clone())),
            };

            if slot.state == SlotState::Settled && slot.key == key && slot.texture.is_some() {
                return None;
            }

            let mut superseded = false;

            // §6.1: a rotation, source or bucket change produces a different
            // key, so the old pixels and any reply for them must be retired
            // before the coalescing test — otherwise a keyB request is swallowed
            // by a keyA render and the keyA reply settles the slot.
            if slot.key != key {
                slot.key = key.clone();
                slot.texture = None;
                slot.texture_bucket = None;
                slot.requested_bucket = None;
                slot.in_flight = false;
                slot.state = SlotState::Draft;
                superseded = true;
            }

            if slot.state == SlotState::Settled {
                // Same key, but not the identical settled request handled above.
                slot.state = SlotState::Draft;
                slot.texture = None;
                slot.texture_bucket = None;
            }

            if slot.state == SlotState::Failed {
                // §6.2: retry on next visibility, at the current generation.
                slot.state = SlotState::Draft;
                slot.requested_bucket = None;
            }

            if slot.state == SlotState::Stale {
                // §6.2: the input change has already bumped the generation.
                slot.state = SlotState::Draft;
                slot.texture = None;
                slot.texture_bucket = None;
                slot.requested_bucket = None;
            } else if !superseded
                && slot
                    .requested_bucket
                    .is_some_and(|bucket| bucket != request_bucket)
            {
                // §6.3: settling asks again with gen+1, so a preview reply that
                // arrives late cannot land on the settled slot.
                superseded = true;
            }

            if superseded {
                generation = generation.wrapping_add(1);
                self.generations.insert(uid, generation);
            }

            // At most one render in flight per page (§6.3); an identical request
            // is coalesced rather than queued again. The key is part of the
            // identity, not just the bucket.
            if slot.in_flight && slot.requested_bucket == Some(request_bucket) && slot.key == key {
                return None;
            }

            if matches!(slot.state, SlotState::Empty | SlotState::Evicted) {
                slot.state = SlotState::Draft;
                slot.texture = None;
                slot.texture_bucket = None;
            }

            slot.key = key.clone();
            slot.requested_bucket = Some(request_bucket);
            slot.in_flight = true;
            touched = true;
        }

        if touched {
            self.touch(uid);
        }

        Some(Command::RenderPage {
            uid,
            key: key.0,
            index: key.1,
            rotation: key_rotation(key.2),
            dpi_bucket: request_bucket,
            generation,
        })
    }

    /// The fast-scroll request of `native/docs/ARCHITECTURE.md` §6.3.
    pub fn request_preview(&mut self, uid: Uid, key: CacheKey) -> Option<Command> {
        self.request(uid, key, PREVIEW_DPI)
    }

    /// Accepts a reply only when its generation is current. `make_handle` is
    /// called on that path alone, so a dropped reply costs no upload.
    ///
    /// Returns whether the slot still holds a texture **after** capacity
    /// enforcement: the reply may have been the victim of its own insertion.
    pub fn on_rendered(
        &mut self,
        uid: Uid,
        generation: u64,
        dpi_bucket: u16,
        make_handle: impl FnOnce() -> H,
    ) -> bool {
        if generation != self.generation(uid) {
            return false;
        }
        {
            let slot = match self.slots.get_mut(&uid) {
                Some(slot) if slot.state == SlotState::Draft && slot.in_flight => slot,
                _ => return false,
            };

            let settled = dpi_bucket == slot.key.3;
            slot.texture = Some(make_handle());
            slot.texture_bucket = Some(dpi_bucket);
            slot.in_flight = false;
            if settled {
                slot.state = SlotState::Settled;
            }
        }
        self.touch(uid);
        self.enforce_capacity();
        self.slots
            .get(&uid)
            .is_some_and(|slot| slot.texture.is_some())
    }

    /// A failed reply marks a still-wanted `Draft` as `Failed`.
    pub fn on_render_failed(&mut self, uid: Uid, generation: u64) -> bool {
        if generation != self.generation(uid) {
            return false;
        }
        match self.slots.get_mut(&uid) {
            Some(slot) if slot.state == SlotState::Draft && slot.in_flight => {
                slot.state = SlotState::Failed;
                slot.in_flight = false;
                true
            }
            _ => false,
        }
    }

    fn touch(&mut self, uid: Uid) {
        self.lru.retain(|resident| *resident != uid);
        self.lru.push(uid);
    }

    fn evict(&mut self, uid: Uid) {
        if let Some(slot) = self.slots.get_mut(&uid) {
            slot.texture = None;
            slot.texture_bucket = None;
            slot.state = SlotState::Evicted;
            slot.in_flight = false;
        }
        self.lru.retain(|resident| *resident != uid);
    }

    fn oldest_evictable(&self, wants_high: bool) -> Option<Uid> {
        self.lru.iter().copied().find(|uid| {
            !self.intersecting.contains(uid)
                && self.slots.get(uid).is_some_and(|slot| {
                    slot.texture.is_some()
                        && (!wants_high
                            || slot
                                .texture_bucket
                                .is_some_and(|bucket| bucket > TEXTURE_HIGH_BUCKET_THRESHOLD))
                })
        })
    }

    fn enforce_capacity(&mut self) {
        // If every resident page intersects the viewport, no victim exists and
        // the capacity is exceeded rather than evicting a page the user can see.
        // The high-bucket loop below makes the same trade.
        while self.resident_count() > self.capacity {
            match self.oldest_evictable(false) {
                Some(uid) => self.evict(uid),
                None => break,
            }
        }
        // §6.1: the high-bucket rule is independent of the capacity rule.
        while self.high_resident_count() > TEXTURE_CACHE_ABOVE_192_MAX {
            match self.oldest_evictable(true) {
                Some(uid) => self.evict(uid),
                None => break,
            }
        }
    }
}

fn key_rotation(degrees: u8) -> Rotation {
    // A key produced by our own caller carries `Rotation::degrees()`, so the
    // fallback is for a hand-built corrupt key, not for a normal frame.
    Rotation::try_from(degrees as u16).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn uid(raw: u64) -> Uid {
        Uid::from_raw(raw)
    }

    fn key(index: u32, bucket: u16) -> CacheKey {
        (SourceKey(format!("source-{index}")), index, 0, bucket)
    }

    fn generation(command: Command) -> u64 {
        match command {
            Command::RenderPage { generation, .. } => generation,
            _ => panic!("expected a render request"),
        }
    }

    fn settle(cache: &mut TextureCache<&'static str>, id: Uid, k: CacheKey, bucket: u16) {
        let current = cache
            .request(id, k, bucket)
            .expect("a new slot needs a render");
        let gen = generation(current);
        assert!(cache.on_rendered(id, gen, bucket, || "texture"));
    }

    #[test]
    fn capacity_and_high_bucket_rule_hold_across_many_settles() {
        let mut cache = TextureCache::new();
        assert_eq!(cache.capacity(), TEXTURE_CACHE_SIZE);

        for index in 0..7 {
            settle(&mut cache, uid(index as u64), key(index, 144), 144);
        }
        assert_eq!(cache.resident_count(), TEXTURE_CACHE_SIZE);
        assert_eq!(cache.high_resident_count(), 0);

        settle(&mut cache, uid(7), key(7, 288), 288);
        assert_eq!(cache.high_resident_count(), 1);
        settle(&mut cache, uid(8), key(8, 288), 288);
        assert_eq!(cache.high_resident_count(), 1);
        assert!(cache.texture(uid(7)).is_none(), "the older high texture was evicted");
        assert!(cache.texture(uid(8)).is_some(), "the newest high texture stays");
    }

    #[test]
    fn a_reply_with_a_superseded_generation_is_dropped() {
        let mut cache = TextureCache::new();
        let id = uid(1);
        let first = cache.request(id, key(1, 144), 144).expect("first request");
        let pre_invalidate = generation(first);

        cache.invalidate(id);
        // Re-request so the slot is Draft and in flight again: the Stale state
        // alone would reject the reply even without the generation check.
        let second = cache.request(id, key(1, 144), 144).expect("second request");
        assert_eq!(cache.state(id), SlotState::Draft);
        let second_generation = generation(second);
        assert_ne!(second_generation, pre_invalidate);

        let uploads = Cell::new(0);
        let accepted = cache.on_rendered(id, pre_invalidate, 144, || {
            uploads.set(uploads.get() + 1);
            "late pixels"
        });
        assert!(!accepted);
        assert_eq!(uploads.get(), 0, "a stale reply must not be uploaded");
        assert!(cache.texture(id).is_none());

        assert!(cache.on_rendered(id, second_generation, 144, || "current"));
        assert_eq!(cache.state(id), SlotState::Settled);
    }

    #[test]
    fn a_draft_settles_only_at_the_target_bucket() {
        let mut cache = TextureCache::new();
        let id = uid(2);
        let preview = cache
            .request_preview(id, key(2, 144))
            .expect("preview request");
        let preview_gen = generation(preview);

        assert!(cache.on_rendered(id, preview_gen, PREVIEW_DPI, || "preview"));
        assert_eq!(cache.state(id), SlotState::Draft);

        let target = cache
            .request(id, key(2, 144), 144)
            .expect("settle request");
        let target_gen = generation(target);
        assert_eq!(target_gen, preview_gen.wrapping_add(1));
        assert!(cache.on_rendered(id, target_gen, 144, || "target"));
        assert_eq!(cache.state(id), SlotState::Settled);
    }

    #[test]
    fn a_preview_reply_never_settles_a_high_target() {
        let mut cache = TextureCache::new();
        let id = uid(3);
        let preview = cache
            .request_preview(id, key(3, 288))
            .expect("preview request");
        let preview_gen = generation(preview);

        assert!(cache.on_rendered(id, preview_gen, PREVIEW_DPI, || "preview"));
        assert_eq!(cache.state(id), SlotState::Draft);

        let target = cache
            .request(id, key(3, 288), 288)
            .expect("settle request");
        let target_gen = generation(target);
        assert_ne!(target_gen, preview_gen, "settling must bump the generation");
        // The preview reply is now stale; if the bump were missing this would be
        // accepted and leave the slot Draft instead of failing the assertion.
        assert!(!cache.on_rendered(id, preview_gen, PREVIEW_DPI, || "late preview"));
        assert!(cache.on_rendered(id, target_gen, 288, || "target"));
        assert_eq!(cache.state(id), SlotState::Settled);
    }

    #[test]
    fn a_key_change_supersedes_an_in_flight_render() {
        let mut cache = TextureCache::new();
        let id = uid(4);
        let first = cache.request(id, key(4, 144), 144).expect("first key");
        let first_gen = generation(first);

        let mut rotated = key(4, 144);
        rotated.2 = 90;
        let second = cache
            .request(id, rotated, 144)
            .expect("a different key must not be coalesced");
        let second_gen = generation(second);
        assert_ne!(second_gen, first_gen);

        assert!(!cache.on_rendered(id, first_gen, 144, || "old rotation"));
        assert!(cache.texture(id).is_none());
        assert!(cache.on_rendered(id, second_gen, 144, || "new rotation"));
        assert_eq!(cache.state(id), SlotState::Settled);
    }

    #[test]
    fn a_preview_does_not_displace_a_resident_high_texture() {
        let mut cache = TextureCache::new();
        settle(&mut cache, uid(10), key(10, 288), 288);
        assert_eq!(cache.high_resident_count(), 1);

        // B targets 288 but its first pixels are a 72 preview. The key says 288;
        // the cap must count the resident bucket, or the preview would evict the
        // real 288 texture above.
        let preview = cache
            .request_preview(uid(11), key(11, 288))
            .expect("preview request");
        let preview_gen = generation(preview);
        assert!(cache.on_rendered(uid(11), preview_gen, PREVIEW_DPI, || "preview"));
        assert_eq!(cache.high_resident_count(), 1);
        assert!(cache.texture(uid(10)).is_some(), "the real high texture survives");

        // Settling B at 288 makes two high textures; the older off-screen one is
        // the victim.
        let target = cache
            .request(uid(11), key(11, 288), 288)
            .expect("settle request");
        let target_gen = generation(target);
        assert!(cache.on_rendered(uid(11), target_gen, 288, || "settled"));
        assert_eq!(cache.high_resident_count(), 1);
        assert!(cache.texture(uid(11)).is_some());
        assert!(cache.texture(uid(10)).is_none());
    }

    #[test]
    fn eviction_spares_the_least_recently_used_off_screen_page() {
        let mut cache = TextureCache::new();
        let intersecting: HashSet<Uid> = [uid(0)].into_iter().collect();
        cache.set_viewport_intersecting(&intersecting);

        for index in 0..6 {
            settle(&mut cache, uid(index as u64), key(index, 144), 144);
        }

        assert!(cache.texture(uid(0)).is_some(), "an on-screen page is not a victim");
        assert!(cache.texture(uid(1)).is_none(), "the oldest off-screen page is the victim");
        assert_eq!(cache.resident_count(), TEXTURE_CACHE_SIZE);
        assert!(cache.residents().iter().all(|resident| resident.uid != uid(1)));
    }

    #[test]
    fn capacity_is_exceeded_rather_than_evicting_a_visible_page() {
        let mut cache = TextureCache::new();
        let intersecting: HashSet<Uid> = (0..6).map(uid).collect();
        cache.set_viewport_intersecting(&intersecting);

        for index in 0..6 {
            settle(&mut cache, uid(index), key(index as u32, 144), 144);
        }

        assert_eq!(
            cache.resident_count(),
            6,
            "with no off-screen victim the cap yields to the visible set"
        );
        for index in 0..6 {
            assert!(cache.texture(uid(index)).is_some());
        }
    }

    #[test]
    fn a_request_carries_the_content_key_and_rotation() {
        let mut cache = TextureCache::<&'static str>::new();
        let mut k = key(4, 144);
        k.2 = 90;
        let id = uid(4);

        let gen = generation(cache.request(id, k.clone(), 144).expect("request"));
        match cache.request(id, k.clone(), 144) {
            None => {}
            Some(_) => panic!("an in-flight request must be coalesced"),
        }
        assert_eq!(gen, cache.generation(id));

        // Read the command itself before the slot exists, so the fields are
        // checked against the inputs rather than against the cache's state.
        let mut fresh = TextureCache::<&'static str>::new();
        match fresh.request(id, k, 144).expect("request") {
            Command::RenderPage {
                uid: carried_uid,
                key: carried_key,
                index,
                rotation,
                dpi_bucket,
                generation: carried_gen,
            } => {
                assert_eq!(carried_uid, id);
                assert_eq!(carried_key, SourceKey("source-4".to_string()));
                assert_eq!(index, 4);
                assert_eq!(rotation, Rotation::R90);
                assert_eq!(dpi_bucket, 144);
                assert_eq!(carried_gen, fresh.generation(id));
            }
            _ => panic!("expected a render request"),
        }
    }

    #[test]
    fn a_failed_slot_retries_on_the_next_visibility() {
        let mut cache = TextureCache::<&'static str>::new();
        let id = uid(5);
        let command = cache
            .request(id, key(5, 144), 144)
            .expect("first request");
        let gen = generation(command);

        assert!(cache.on_render_failed(id, gen));
        assert_eq!(cache.state(id), SlotState::Failed);
        let retry = cache
            .request(id, key(5, 144), 144)
            .expect("retry request");
        assert_eq!(generation(retry), gen, "a retry keeps the generation");
        assert_eq!(cache.state(id), SlotState::Draft);
    }
}
