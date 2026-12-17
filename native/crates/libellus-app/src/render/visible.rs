//! The visible set and the fast-scroll idle timer of
//! `native/docs/ARCHITECTURE.md` §6.3.
//!
//! Pure arithmetic: page rectangles arrive in display space, the scroll offset
//! and viewport height are in the same units, and no egui or pdfium type is
//! named. The viewer feeds [`VisibleSet::intersecting`] to the texture cache and
//! turns [`VisibleSet::settle`] into target-bucket render requests.

use std::collections::HashSet;

use libellus_core::limits::IDLE_DELAY_MS;
use libellus_core::plan::Uid;

/// One page's vertical extent in display space, in the same units as the scroll
/// offset and viewport height. Page order is the order of this slice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageExtent {
    pub uid: Uid,
    pub top: f64,
    pub height: f64,
}

impl PageExtent {
    pub fn new(uid: Uid, top: f64, height: f64) -> Self {
        Self { uid, top, height }
    }

    fn bottom(&self) -> f64 {
        self.top + self.height
    }

    fn centre(&self) -> f64 {
        self.top + self.height / 2.0
    }
}

/// A target-bucket re-render, ordered nearest the viewport centre first as
/// §6.3 requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettleRequest {
    pub uid: Uid,
    pub bucket: u16,
}

/// Scroll position, the current visible set with one viewport of lookahead, and
/// the idle timer that decides when to re-render at the target bucket.
#[derive(Debug)]
pub struct VisibleSet {
    pages: Vec<PageExtent>,
    offset: f64,
    viewport_height: f64,
    last_scroll_at: Option<u64>,
    settled_bucket: Option<u16>,
}

impl VisibleSet {
    /// Builds the set with the offset at the top of the document.
    ///
    /// `last_scroll_at` starts as `None`, so a freshly opened document never
    /// settles: the first paint must be requested at the target bucket directly.
    /// The preview→settle path begins only once a scroll actually moves the
    /// offset.
    pub fn new(pages: Vec<PageExtent>, viewport_height: f64) -> Self {
        Self {
            pages,
            offset: 0.0,
            viewport_height,
            last_scroll_at: None,
            settled_bucket: None,
        }
    }

    pub fn offset(&self) -> f64 {
        self.offset
    }

    pub fn viewport_height(&self) -> f64 {
        self.viewport_height
    }

    /// Records the offset the viewer reports and returns the pages to keep warm:
    /// those intersecting the viewport plus those within one viewport of it
    /// (§6.2's `Empty → Draft` trigger).
    ///
    /// Only a change of offset restarts the idle timer. egui yields the offset
    /// every frame, and treating each repeat as a scroll would push the timer
    /// forward forever, so no page would ever settle.
    pub fn on_scroll(&mut self, offset: f64, now: u64) -> Vec<PageExtent> {
        if offset != self.offset {
            self.offset = offset;
            self.last_scroll_at = Some(now);
            self.settled_bucket = None;
        }
        self.visible()
    }

    /// True once scrolling has stopped for `IDLE_DELAY_MS` (§6.3).
    pub fn should_settle(&self, now: u64) -> bool {
        match self.last_scroll_at {
            Some(last) => now.saturating_sub(last) >= IDLE_DELAY_MS,
            None => false,
        }
    }

    /// The idle re-render of §6.3. Returns `None` when the delay has not elapsed,
    /// when nothing is visible, or when this bucket has already been settled
    /// since the last scroll. Requests are ordered by distance to the viewport
    /// centre, with document order breaking ties.
    pub fn settle(&mut self, now: u64, target_bucket: u16) -> Option<Vec<SettleRequest>> {
        if !self.should_settle(now) || self.settled_bucket == Some(target_bucket) {
            return None;
        }
        let centre = self.offset + self.viewport_height / 2.0;
        let mut ranked: Vec<(f64, usize, Uid)> = self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, page)| self.within_lookahead(page))
            .map(|(index, page)| ((page.centre() - centre).abs(), index, page.uid))
            .collect();
        if ranked.is_empty() {
            return None;
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.settled_bucket = Some(target_bucket);
        Some(
            ranked
                .into_iter()
                .map(|(_, _, uid)| SettleRequest {
                    uid,
                    bucket: target_bucket,
                })
                .collect(),
        )
    }

    /// Visible pages plus one viewport of lookahead, in document order.
    pub fn visible(&self) -> Vec<PageExtent> {
        self.pages
            .iter()
            .copied()
            .filter(|page| self.within_lookahead(page))
            .collect()
    }

    /// The subset that actually intersects the viewport, for the cache's
    /// eviction guard. A page touching an edge only does not intersect it.
    pub fn intersecting(&self) -> HashSet<Uid> {
        self.pages
            .iter()
            .filter(|page| self.intersects_viewport(page))
            .map(|page| page.uid)
            .collect()
    }

    /// Strict overlap, so a page ending exactly at the offset (or starting
    /// exactly at the far edge) is not counted twice at the boundary. A
    /// zero-height viewport has no interior, so nothing intersects it.
    fn intersects_viewport(&self, page: &PageExtent) -> bool {
        if self.viewport_height <= 0.0 {
            return false;
        }
        let far = self.offset + self.viewport_height;
        page.top < far && page.bottom() > self.offset
    }

    /// One viewport above and below the viewport, matching §6.2's "within one
    /// viewport" trigger. A zero-height viewport has no band to look ahead into.
    fn within_lookahead(&self, page: &PageExtent) -> bool {
        if self.viewport_height <= 0.0 {
            return false;
        }
        let far = self.offset + self.viewport_height;
        page.top < far + self.viewport_height
            && page.bottom() > self.offset - self.viewport_height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uid(raw: u64) -> Uid {
        Uid::from_raw(raw)
    }

    #[test]
    fn a_page_at_the_viewport_edge_is_lookahead_but_not_intersecting() {
        let pages = vec![
            PageExtent::new(uid(1), 0.0, 100.0),
            PageExtent::new(uid(2), 100.0, 100.0),
        ];
        let mut set = VisibleSet::new(pages, 100.0);
        let warm = set.on_scroll(0.0, 1_000);

        assert_eq!(warm.len(), 2, "both pages are within one viewport");
        let intersecting = set.intersecting();
        assert!(intersecting.contains(&uid(1)));
        assert!(
            !intersecting.contains(&uid(2)),
            "touching the far edge is not intersection"
        );
    }

    #[test]
    fn a_zero_height_viewport_selects_nothing() {
        let pages = vec![
            PageExtent::new(uid(1), 0.0, 10.0),
            // Straddles the offset, which would otherwise count as an overlap.
            PageExtent::new(uid(2), 45.0, 10.0),
            PageExtent::new(uid(3), 50.0, 10.0),
        ];
        let mut set = VisibleSet::new(pages, 0.0);
        assert!(set.on_scroll(50.0, 10).is_empty());
        assert!(set.intersecting().is_empty());
        assert_eq!(set.settle(10 + IDLE_DELAY_MS, 144), None);
    }

    #[test]
    fn an_empty_document_never_settles() {
        let mut set = VisibleSet::new(Vec::new(), 100.0);
        // A real move starts the timer; the document still has nothing to ask for.
        assert!(set.on_scroll(1.0, 10).is_empty());
        assert!(set.should_settle(10 + IDLE_DELAY_MS));
        assert_eq!(set.settle(10 + IDLE_DELAY_MS, 144), None);
    }

    #[test]
    fn settle_waits_for_the_idle_delay() {
        let mut set = VisibleSet::new(vec![PageExtent::new(uid(1), 0.0, 100.0)], 100.0);
        set.on_scroll(1.0, 1_000);

        assert!(!set.should_settle(1_000 + IDLE_DELAY_MS - 1));
        assert_eq!(set.settle(1_000 + IDLE_DELAY_MS - 1, 144), None);
        assert!(set.should_settle(1_000 + IDLE_DELAY_MS));
        let requests = set.settle(1_000 + IDLE_DELAY_MS, 144).expect("idle elapsed");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].uid, uid(1));
        assert_eq!(requests[0].bucket, 144);
    }

    #[test]
    fn an_unchanged_offset_does_not_push_the_idle_timer() {
        let mut set = VisibleSet::new(vec![PageExtent::new(uid(1), 0.0, 100.0)], 100.0);
        set.on_scroll(10.0, 0); // a real scroll starts the timer
        set.on_scroll(10.0, 100); // egui repeats the same offset next frame

        assert!(
            set.should_settle(IDLE_DELAY_MS),
            "the timer still counts from the move, not the repeat"
        );
        assert!(set.settle(IDLE_DELAY_MS, 144).is_some());
    }

    #[test]
    fn settle_orders_pages_by_distance_to_the_viewport_centre() {
        // Centre is 50: the middle page sits on it, the outer two are equally
        // far away and keep document order.
        let pages = vec![
            PageExtent::new(uid(1), 0.0, 20.0),
            PageExtent::new(uid(2), 40.0, 20.0),
            PageExtent::new(uid(3), 80.0, 20.0),
        ];
        let mut set = VisibleSet::new(pages, 100.0);
        // Start the timer with a move, then restore the offset this test reasons
        // about, since `new` begins at 0 and an equal offset is not a scroll.
        set.on_scroll(1.0, 0);
        set.on_scroll(0.0, 0);

        let requests = set.settle(IDLE_DELAY_MS, 192).expect("idle elapsed");
        let order: Vec<Uid> = requests.iter().map(|request| request.uid).collect();
        assert_eq!(order, vec![uid(2), uid(1), uid(3)]);
        assert!(requests.iter().all(|request| request.bucket == 192));
    }

    #[test]
    fn a_fresh_scroll_reopens_the_settle() {
        let mut set = VisibleSet::new(vec![PageExtent::new(uid(1), 0.0, 100.0)], 100.0);
        set.on_scroll(1.0, 0);
        assert!(set.settle(IDLE_DELAY_MS, 144).is_some());
        assert_eq!(
            set.settle(IDLE_DELAY_MS + 1, 144),
            None,
            "settle once per idle period"
        );

        set.on_scroll(10.0, IDLE_DELAY_MS + 2);
        assert!(set.settle(2 * IDLE_DELAY_MS + 2, 144).is_some());
    }

    #[test]
    fn lookahead_does_not_extend_past_one_viewport() {
        let pages = vec![
            PageExtent::new(uid(1), 0.0, 100.0),
            PageExtent::new(uid(2), 150.0, 20.0),
            PageExtent::new(uid(3), 250.0, 20.0),
        ];
        let mut set = VisibleSet::new(pages, 100.0);
        let warm = set.on_scroll(0.0, 0);

        let ids: Vec<Uid> = warm.iter().map(|page| page.uid).collect();
        assert_eq!(ids, vec![uid(1), uid(2)]);
        assert!(!ids.contains(&uid(3)));
    }
}
