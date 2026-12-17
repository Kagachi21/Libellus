/**
 * Zoom, with the viewport centre held still.
 *
 * The rule: when the zoom changes, the point of the document under the middle of
 * the viewport must still be under the middle of the viewport afterwards. Without
 * that, zooming out from page 40 lands the user on page 12 and they have to find
 * their place again — the most common complaint about every viewer that got this
 * wrong.
 *
 * The handoff: this module records the centre as a **document-space ratio**
 * (scroll offset divided by the resolved zoom) and the column consumes it in a
 * layout effect once the new geometry is committed. A ratio rather than a pixel
 * offset is what makes it work when fit-to-width changes the zoom as a side
 * effect of a resize.
 *
 * Any control may call `useZoom()`; none of them needs a ref to the scroll
 * container, because the anchor travels through the module rather than through the
 * component tree.
 */

import { useCallback } from 'react';

import { useSessionStore } from '../store/sessionStore';
import type { FitMode } from './useVirtualColumn';

/** The id the column's scroll container must carry. */
export const VIEWER_SCROLL_ID = 'viewer-scroll';

export interface PendingAnchor {
  /** The document-space offset under the viewport centre, divided by zoom. */
  ratio: number;
}

let pendingAnchor: PendingAnchor | null = null;

/** Takes the pending anchor, if any. The column calls this in a layout effect. */
export function takePendingAnchor(): PendingAnchor | null {
  const anchor = pendingAnchor;
  pendingAnchor = null;
  return anchor;
}

function captureCentre(): void {
  const element = document.getElementById(VIEWER_SCROLL_ID);
  if (element === null) {
    pendingAnchor = null;
    return;
  }

  // The zoom on screen, not the stored one: with fit active they differ, and the
  // ratio has to be in the units the pages are actually drawn at.
  const raw = element.dataset['zoom'];
  const parsed = raw === undefined ? Number.NaN : Number.parseFloat(raw);
  const resolvedZoom = Number.isFinite(parsed) && parsed > 0 ? parsed : 1;

  const centre = element.scrollTop + element.clientHeight / 2;
  pendingAnchor = { ratio: centre / resolvedZoom };
}

export interface ZoomController {
  zoom: number;
  fit: FitMode;
  setZoom: (zoom: number) => void;
  zoomIn: () => void;
  zoomOut: () => void;
  fitWidth: () => void;
  fitPage: () => void;
  actualSize: () => void;
}

/**
 * The controller. Callable from anywhere — the toolbar, the column, a keyboard
 * handler — because the anchor is captured from the DOM rather than passed in.
 */
export function useZoom(): ZoomController {
  const zoom = useSessionStore((state) => state.zoom);
  const fit = useSessionStore((state) => state.fit);
  const storeSetZoom = useSessionStore((state) => state.setZoom);
  const storeZoomIn = useSessionStore((state) => state.zoomIn);
  const storeZoomOut = useSessionStore((state) => state.zoomOut);
  const storeSetFit = useSessionStore((state) => state.setFit);

  const setZoom = useCallback(
    (next: number) => {
      captureCentre();
      storeSetZoom(next);
    },
    [storeSetZoom],
  );

  const zoomIn = useCallback(() => {
    captureCentre();
    storeZoomIn();
  }, [storeZoomIn]);

  const zoomOut = useCallback(() => {
    captureCentre();
    storeZoomOut();
  }, [storeZoomOut]);

  const fitWidth = useCallback(() => {
    captureCentre();
    storeSetFit('width');
  }, [storeSetFit]);

  const fitPage = useCallback(() => {
    captureCentre();
    storeSetFit('page');
  }, [storeSetFit]);

  const actualSize = useCallback(() => {
    captureCentre();
    storeSetZoom(1);
  }, [storeSetZoom]);

  return { zoom, fit, setZoom, zoomIn, zoomOut, fitWidth, fitPage, actualSize };
}
