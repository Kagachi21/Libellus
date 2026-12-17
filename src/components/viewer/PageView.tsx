/**
 * One page: a canvas at device resolution, a text layer on top, and nothing else.
 *
 * The two sizes are deliberately different things. The wrapper is exactly the
 * layout box in CSS pixels; the canvas backing store is that box multiplied by
 * `devicePixelRatio`, with the element stretched back down by CSS. That is what
 * makes a page sharp at DPR 2 without changing the layout by a pixel.
 *
 * Render discipline:
 * - A render slot is taken from a global pool of four before rasterising, so a
 *   fast scroll cannot start forty tasks at once.
 * - The task is cancelled when the page leaves the window, and
 *   `RenderingCancelledException` is swallowed by name rather than treated as a
 *   failure — it is the normal way this component exits.
 * - The canvas is zeroed before release. A dropped canvas that keeps its backing
 *   store keeps its memory.
 */

import { useEffect, useRef, useState } from 'react';
import type { ReactElement } from 'react';

import { devicePixelRatioCapped } from '../../lib/geometry';
import {
  acquireRenderSlot,
  isRenderCancelled,
  releaseRenderSlot,
  renderPage,
} from '../../lib/pdfSource';
import type { RenderTask } from 'pdfjs-dist';
import { TextLayer } from './TextLayer';
import type { TextMatch } from './TextLayer';

export interface PageViewProps {
  sourceKey: string;
  sourceIndex: number;
  pageNumber: number;
  /** Effective rotation, from `geometry`. Never computed here. */
  rotation: number;
  /** The resolved zoom, in CSS pixels per PDF unit. */
  zoom: number;
  top: number;
  left: number;
  width: number;
  height: number;
  matches: readonly TextMatch[];
  activeMatch: TextMatch | null;
}

export function PageView({
  sourceKey,
  sourceIndex,
  pageNumber,
  rotation,
  zoom,
  top,
  left,
  width,
  height,
  matches,
  activeMatch,
}: PageViewProps): ReactElement {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [rendered, setRendered] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (canvas === null) {
      return;
    }

    let cancelled = false;
    let task: RenderTask | null = null;
    let holdsSlot = false;

    setRendered(false);
    setFailed(false);

    void (async () => {
      await acquireRenderSlot();
      holdsSlot = true;

      if (cancelled) {
        releaseRenderSlot();
        holdsSlot = false;
        return;
      }

      const dpr = devicePixelRatioCapped();
      const started = await renderPage(sourceKey, sourceIndex, canvas, zoom * dpr, rotation);
      if (started === null) {
        if (!cancelled) {
          setFailed(true);
        }
        return;
      }

      task = started;
      await task.promise;
      if (!cancelled) {
        setRendered(true);
      }
    })()
      .catch((error: unknown) => {
        if (!isRenderCancelled(error) && !cancelled) {
          setFailed(true);
        }
      })
      .finally(() => {
        if (holdsSlot) {
          releaseRenderSlot();
        }
      });

    return () => {
      cancelled = true;
      if (task !== null) {
        task.cancel();
      }
      // Zero the backing store before the element goes away.
      canvas.width = 0;
      canvas.height = 0;
    };
  }, [sourceKey, sourceIndex, rotation, zoom]);

  return (
    <div
      className="page"
      data-failed={failed}
      style={{ top: `${top}px`, left: `${left}px`, width: `${width}px`, height: `${height}px` }}
    >
      <canvas ref={canvasRef} className="page__canvas" />

      {rendered ? (
        <TextLayer
          sourceKey={sourceKey}
          sourceIndex={sourceIndex}
          rotation={rotation}
          zoom={zoom}
          matches={matches}
          activeMatch={activeMatch}
        />
      ) : (
        <div className="page__loading" aria-hidden="true" />
      )}

      {failed ? <p className="page__failed">Page {pageNumber} could not be drawn.</p> : null}
    </div>
  );
}
