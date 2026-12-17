/**
 * Page geometry. **The only place in the application where rotation arithmetic
 * exists.**
 *
 * The rule this file protects: a page's on-screen size and the rotation handed to
 * pdf.js are computed in exactly one function each, so the canvas, the text layer,
 * the thumbnails and the scroll offsets can never disagree about which way up a
 * page is or how wide it should be.
 *
 * A `PageDim` is the **unrotated** page box in PDF units, measured once at load
 * with `getViewport({ scale: 1, rotation: 0 })`. Measuring with the default
 * rotation would bake `page.rotate` into the numbers and then applying the
 * effective rotation on top would count it twice.
 */

/** A source page's unrotated box, in PDF units, plus its own rotation. */
export interface PageDim {
  width: number;
  height: number;
  /** `page.rotate` as pdf.js reports it. Not necessarily a multiple of 90. */
  baseRotate: number;
}

/** An on-screen box, in CSS pixels. */
export interface PageBox {
  width: number;
  height: number;
}

/** The gap between pages in the column, and the gutter either side. */
export const PAGE_GAP = 24;
export const PAGE_GUTTER = 24;

/** True for the two rotations that swap the page's axes. */
export function isQuarterTurn(rotation: number): boolean {
  const normalised = ((Math.round(rotation / 90) * 90) % 360 + 360) % 360;
  return normalised === 90 || normalised === 270;
}

/**
 * The rotation a page is actually displayed at: the file's own rotation plus the
 * plan's, wrapped onto 0/90/180/270.
 *
 * Malformed values are rounded **down** to a quarter turn, exactly as
 * `normalise_rotation` in the Rust graft does, so the page that was displayed and
 * the page that is written agree. A file carrying `/Rotate 45` shows as 0 on both
 * sides; inventing a different rule here would make a save change the view.
 */
export function effectiveRotation(baseRotate: number, planRotation: number): number {
  const total = baseRotate + planRotation;
  const stepped = Math.floor(total / 90) * 90;
  return ((stepped % 360) + 360) % 360;
}

/**
 * The page's on-screen box for a given effective rotation and zoom.
 *
 * Axes swap on a quarter turn; nothing else does anything.
 */
export function pageBox(dim: PageDim, rotation: number, zoom: number): PageBox {
  const width = dim.width * zoom;
  const height = dim.height * zoom;
  return isQuarterTurn(rotation) ? { width: height, height: width } : { width, height };
}

/**
 * The zoom that makes the widest page fill the viewport, or the tallest page fit
 * inside it.
 *
 * `maxUnitWidth` and `maxUnitHeight` are the extremes over every page at zoom 1,
 * so one zoom works for a document with mixed page sizes instead of each page
 * fitting itself.
 */
export function fitZoom(
  mode: 'width' | 'page',
  maxUnitWidth: number,
  maxUnitHeight: number,
  viewportWidth: number,
  viewportHeight: number,
): number {
  const availableWidth = Math.max(viewportWidth - PAGE_GUTTER * 2, 1);
  const availableHeight = Math.max(viewportHeight - PAGE_GUTTER * 2, 1);

  const widthScale = maxUnitWidth > 0 ? availableWidth / maxUnitWidth : 1;
  const heightScale = maxUnitHeight > 0 ? availableHeight / maxUnitHeight : 1;

  return mode === 'width' ? widthScale : Math.min(widthScale, heightScale);
}

/** Clamps a zoom to the ladder's bounds. */
export function clampZoom(zoom: number): number {
  return Math.min(Math.max(zoom, 0.25), 4);
}

/** The highest device pixel ratio the renderer will rasterise at. */
export const MAX_DEVICE_PIXEL_RATIO = 2;

/**
 * The backing-store scale for a canvas: the display's pixel ratio, capped.
 *
 * The memory budget assumes DPR ≤ 2. A 3x display would otherwise allocate
 * 2.25x the planned pixels for every page without making the document more
 * legible, so this is the single place the cap is applied — the page canvas, the
 * thumbnails and the Organize tiles all call it, and none of them reads
 * `window.devicePixelRatio` itself.
 *
 * A missing `window` (a test renderer, a prerender pass) or a non-positive ratio
 * yields 1, so the arithmetic downstream never divides by zero or by NaN.
 */
export function devicePixelRatioCapped(): number {
  const raw = typeof window === 'undefined' ? 1 : window.devicePixelRatio;
  return Math.min(raw > 0 ? raw : 1, MAX_DEVICE_PIXEL_RATIO);
}
