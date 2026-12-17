/**
 * The virtualised page column.
 *
 * Invariant this hook protects: **only the pages inside the window exist as
 * elements.** A 1000-page document has 1000 entries in an offset table (a few
 * kilobytes of numbers) and at most a dozen mounted page components. The offset
 * pass is arithmetic; the cost that matters is DOM nodes and canvases, and that
 * cost is bounded by the window.
 *
 * The offsets are computed from `geometry.pageBox`, so a rotated page occupies the
 * box it is actually drawn in and the scrollbar never lies about the document's
 * length.
 */

import { useMemo } from 'react';

import { PAGE_GAP, PAGE_GUTTER, effectiveRotation, fitZoom, pageBox } from '../lib/geometry';
import type { PageBox, PageDim } from '../lib/geometry';
import type { PageEntry } from '../lib/types';

export type FitMode = 'width' | 'page' | null;

export interface VirtualItem {
  page: PageEntry;
  index: number;
  top: number;
  box: PageBox;
  rotation: number;
}

export interface VirtualLayout {
  items: VirtualItem[];
  totalHeight: number;
  columnWidth: number;
  /** The zoom after fit is resolved, which is what the pages are drawn at. */
  resolvedZoom: number;
  /** First and last mounted indices, inclusive. Empty when there are no pages. */
  start: number;
  end: number;
}

export interface VirtualColumnParams {
  pages: readonly PageEntry[];
  /** Must be memoised by the caller; it is a dependency of every calculation. */
  dimOf: (page: PageEntry) => PageDim;
  zoom: number;
  fit: FitMode;
  viewportWidth: number;
  viewportHeight: number;
  scrollTop: number;
  /** How far outside the viewport a page is still mounted. */
  overscan?: number;
}

/** A page stays mounted within this many pixels of the viewport. */
const OVERSCAN = 800;

/** The first index whose box has not scrolled entirely above `y`. */
function firstAtOrAfter(items: readonly VirtualItem[], y: number): number {
  let low = 0;
  let high = items.length;

  while (low < high) {
    const middle = (low + high) >> 1;
    const item = items[middle];
    if (item === undefined) {
      break;
    }
    if (item.top + item.box.height < y) {
      low = middle + 1;
    } else {
      high = middle;
    }
  }

  return low;
}

export function useVirtualColumn(params: VirtualColumnParams): VirtualLayout {
  const { pages, dimOf, zoom, fit, viewportWidth, viewportHeight, scrollTop } = params;
  const overscan = params.overscan ?? OVERSCAN;

  // The largest page at zoom 1, so one zoom fits the whole document rather than
  // each page fitting itself.
  const extremes = useMemo(() => {
    let maxWidth = 0;
    let maxHeight = 0;

    for (const page of pages) {
      const dim = dimOf(page);
      const box = pageBox(dim, effectiveRotation(dim.baseRotate, page.rotation), 1);
      maxWidth = Math.max(maxWidth, box.width);
      maxHeight = Math.max(maxHeight, box.height);
    }

    return { maxWidth, maxHeight };
  }, [pages, dimOf]);

  const resolvedZoom =
    fit === null
      ? zoom
      : fitZoom(fit, extremes.maxWidth, extremes.maxHeight, viewportWidth, viewportHeight);

  const geometry = useMemo(() => {
    const items: VirtualItem[] = [];
    let top = 0;
    let widest = 0;

    for (let index = 0; index < pages.length; index += 1) {
      const page = pages[index];
      const dim = dimOf(page);
      const rotation = effectiveRotation(dim.baseRotate, page.rotation);
      const box = pageBox(dim, rotation, resolvedZoom);

      items.push({ page, index, top, box, rotation });
      widest = Math.max(widest, box.width);
      top += box.height + PAGE_GAP;
    }

    return {
      items,
      columnWidth: widest + PAGE_GUTTER * 2,
      totalHeight: Math.max(0, top - PAGE_GAP),
    };
  }, [pages, dimOf, resolvedZoom]);

  const start = Math.max(0, firstAtOrAfter(geometry.items, Math.max(0, scrollTop - overscan)));
  // Hard ceiling: at most twelve mounted pages, whatever the overscan computes.
  // The four render slots in pdfSource bound rasterisation; this bounds canvases.
  const rawEnd = Math.min(
    geometry.items.length - 1,
    firstAtOrAfter(geometry.items, scrollTop + viewportHeight + overscan),
  );
  const end = Math.min(rawEnd, start + 11);

  return {
    items: geometry.items,
    totalHeight: geometry.totalHeight,
    columnWidth: geometry.columnWidth,
    resolvedZoom,
    start: geometry.items.length === 0 ? 0 : start,
    end: geometry.items.length === 0 ? -1 : end,
  };
}
