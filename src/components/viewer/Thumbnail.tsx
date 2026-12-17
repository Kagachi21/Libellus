/**
 * One thumbnail.
 *
 * 160px wide, rasterised at `160 / pageWidth * devicePixelRatio` so it is sharp on
 * a retina display, and only when an `IntersectionObserver` says it is near the
 * viewport. Two may render at once, globally: the rail is a way to navigate, not a
 * second viewer, and letting it compete with the canvas for the render pool makes
 * the page the user is reading slower.
 *
 * The frame keeps the page's aspect ratio before the canvas resolves, so the rail
 * never reflows as thumbnails arrive.
 */

import { useEffect, useRef } from 'react';
import type { ReactElement } from 'react';

import { devicePixelRatioCapped, pageBox } from '../../lib/geometry';
import {
  acquireThumbSlot,
  dimOf,
  isRenderCancelled,
  releaseThumbSlot,
  renderPage,
} from '../../lib/pdfSource';
import type { RenderTask } from 'pdfjs-dist';

/** The rail's thumbnail width, in CSS pixels. */
export const THUMB_WIDTH = 160;

/** How far outside the rail a thumbnail is still considered near. */
const PRELOAD_MARGIN = '400px';

export interface ThumbnailProps {
  sourceKey: string;
  sourceIndex: number;
  pageNumber: number;
  rotation: number;
  current: boolean;
  onSelect: (pageNumber: number) => void;
}

export function Thumbnail({
  sourceKey,
  sourceIndex,
  pageNumber,
  rotation,
  current,
  onSelect,
}: ThumbnailProps): ReactElement {
  const frameRef = useRef<HTMLSpanElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const dim = dimOf(sourceKey, sourceIndex);
  // `rotation` is already the effective rotation from ThumbnailRail. Applying
  // effectiveRotation again would count the source page's own rotation twice.
  const unit = pageBox(dim, rotation, 1);
  const frameHeight = Math.round((THUMB_WIDTH / Math.max(unit.width, 1)) * unit.height);

  useEffect(() => {
    const frame = frameRef.current;
    const canvas = canvasRef.current;
    if (frame === null || canvas === null) {
      return;
    }

    let cancelled = false;
    let task: RenderTask | null = null;
    let holdsSlot = false;
    let started = false;

    const render = async (): Promise<void> => {
      if (started) {
        return;
      }
      started = true;

      await acquireThumbSlot();
      holdsSlot = true;

      if (cancelled) {
        releaseThumbSlot();
        holdsSlot = false;
        return;
      }

      const dpr = devicePixelRatioCapped();
      const scale = (THUMB_WIDTH / Math.max(unit.width, 1)) * dpr;
      const task_ = await renderPage(sourceKey, sourceIndex, canvas, scale, rotation);
      if (task_ === null) {
        return;
      }

      task = task_;
      await task.promise;
    };

    const observer = new IntersectionObserver(
      (entries) => {
        const entry = entries[0];
        if (entry === undefined || !entry.isIntersecting) {
          return;
        }
        observer.disconnect();
        void render().catch((error: unknown) => {
          if (!isRenderCancelled(error)) {
            // A thumbnail that cannot be drawn leaves an empty frame. The page
            // itself still renders, which is where the user will look.
          }
        });
      },
      { rootMargin: PRELOAD_MARGIN },
    );

    observer.observe(frame);

    return () => {
      cancelled = true;
      observer.disconnect();
      if (task !== null) {
        task.cancel();
      }
      if (holdsSlot) {
        releaseThumbSlot();
      }
      canvas.width = 0;
      canvas.height = 0;
    };
  }, [sourceKey, sourceIndex, rotation, unit.width]);

  return (
    <button
      type="button"
      className="thumb"
      data-current={current}
      aria-current={current ? 'true' : undefined}
      aria-label={`Page ${pageNumber}`}
      onClick={() => {
        onSelect(pageNumber);
      }}
    >
      <span className="thumb__frame" ref={frameRef} style={{ height: `${frameHeight}px` }}>
        <canvas ref={canvasRef} className="thumb__canvas" />
      </span>
      <span className="thumb__number">{pageNumber}</span>
    </button>
  );
}
