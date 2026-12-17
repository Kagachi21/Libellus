/**
 * One tile in the Organize grid.
 *
 * Memoised on `uid` plus the four visual flags that can change, so reordering 500
 * tiles updates the two that moved instead of re-rendering all 500. The canvas is
 * rasterised with the same `renderPage` function and the same two-slot thumbnail
 * semaphore as the rail — there is no second renderer in this component.
 *
 * The selection border is 2px accent; the anchor gets a 1px left rule as well,
 * because "the page Shift+Click extends from" must be visible before the click.
 */

import { memo, useEffect, useRef } from 'react';
import type { DragEvent, MouseEvent, ReactElement } from 'react';

import { devicePixelRatioCapped, effectiveRotation, pageBox } from '../../lib/geometry';
import { acquireThumbSlot, dimOf, isRenderCancelled, releaseThumbSlot, renderPage } from '../../lib/pdfSource';
import type { RenderTask } from 'pdfjs-dist';
import type { PageEntry } from '../../lib/types';

export interface PageTileProps {
  page: PageEntry;
  pageNumber: number;
  selected: boolean;
  anchor: boolean;
  insertion: boolean;
  dragging: boolean;
  onSelect: (event: MouseEvent<HTMLElement>, uid: string) => void;
  onDragStart: (event: DragEvent<HTMLElement>) => void;
  onDragOver: (event: DragEvent<HTMLElement>) => void;
  onDrop: (event: DragEvent<HTMLElement>) => void;
  onDragEnd: () => void;
}

function PageTileView({
  page,
  pageNumber,
  selected,
  anchor,
  insertion,
  dragging,
  onSelect,
  onDragStart,
  onDragOver,
  onDrop,
  onDragEnd,
}: PageTileProps): ReactElement {
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const dim = dimOf(page.sourceKey, page.sourceIndex);
  const rotation = effectiveRotation(dim.baseRotate, page.rotation);
  // geometry owns the axis swap; this component only reads the result.
  const unit = pageBox(dim, rotation, 1);
  const frameHeight = Math.round((120 / Math.max(unit.width, 1)) * unit.height);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (canvas === null) {
      return;
    }

    let cancelled = false;
    let task: RenderTask | null = null;
    let holdsSlot = false;

    void (async () => {
      await acquireThumbSlot();
      holdsSlot = true;
      if (cancelled) {
        releaseThumbSlot();
        holdsSlot = false;
        return;
      }

      const dpr = devicePixelRatioCapped();
      const scale = (120 / Math.max(unit.width, 1)) * dpr;
      const started = await renderPage(page.sourceKey, page.sourceIndex, canvas, scale, rotation);
      if (started === null) {
        return;
      }
      task = started;
      await task.promise;
    })().catch((error: unknown) => {
      if (!isRenderCancelled(error)) {
        // An unrenderable tile still shows its number and can be selected.
      }
    });

    return () => {
      cancelled = true;
      if (task !== null) {
        task.cancel();
      }
      if (holdsSlot) {
        releaseThumbSlot();
      }
      canvas.width = 0;
      canvas.height = 0;
    };
  }, [page.sourceKey, page.sourceIndex, rotation, unit.width]);

  return (
    <li
      className="tile"
      data-selected={selected}
      data-anchor={anchor}
      data-insertion={insertion}
      data-dragging={dragging}
    >
      <button
        type="button"
        className="tile__surface"
        aria-pressed={selected}
        aria-label={`Page ${pageNumber}${selected ? ', selected' : ''}`}
        onClick={(event) => {
          onSelect(event, page.uid);
        }}
        draggable
        onDragStart={onDragStart}
        onDragOver={onDragOver}
        onDrop={onDrop}
        onDragEnd={onDragEnd}
      >
        <span className="tile__frame" style={{ height: `${frameHeight}px` }}>
          <canvas ref={canvasRef} className="tile__canvas" />
        </span>
        <span className="tile__number">{pageNumber}</span>
        {page.rotation === 0 ? null : (
          <span className="tile__rotation" aria-label={`Rotated ${page.rotation} degrees`}>
            {page.rotation}°
          </span>
        )}
      </button>
    </li>
  );
}

/** Re-render only when one of the five things the tile draws actually changes. */
export const PageTile = memo(
  PageTileView,
  (left, right) =>
    left.page.uid === right.page.uid &&
    left.pageNumber === right.pageNumber &&
    left.selected === right.selected &&
    left.anchor === right.anchor &&
    left.insertion === right.insertion &&
    left.dragging === right.dragging &&
    left.page.rotation === right.page.rotation,
);
