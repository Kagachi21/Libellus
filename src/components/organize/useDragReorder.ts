/**
 * Drag reordering with HTML5 drag events.
 *
 * Two invariants:
 *
 * 1. **A drop outside the grid commits nothing.** `onDragEnd` clears the pending
 *    state without calling `commit`, so releasing over the toolbar or the window
 *    edge leaves the plan exactly as it was.
 * 2. **An accepted drop commits exactly once.** The index is computed once on
 *    drop, adjusted for the dragged pages that sat before the insertion point, and
 *    passed to `movePagesTo`. No effect, no second commit.
 *
 * Auto-scroll starts within 48px of the container's top or bottom edge. It runs
 * on `dragover`, which fires continuously while the pointer is held still, so the
 * grid scrolls without needing a timer.
 */

import { useCallback, useRef, useState } from 'react';
import type { DragEvent, RefObject } from 'react';

import * as planOps from '../../lib/plan';
import type { PageEntry } from '../../lib/types';

const EDGE = 48;
const SCROLL_STEP = 16;

export interface DragReorder {
  draggedUids: string[];
  insertionIndex: number | null;
  onTileDragStart: (uid: string) => (event: DragEvent<HTMLElement>) => void;
  onTileDragOver: (index: number) => (event: DragEvent<HTMLElement>) => void;
  onDrop: (event: DragEvent<HTMLElement>) => void;
  onDragEnd: () => void;
}

export function useDragReorder(
  pages: readonly PageEntry[],
  selection: readonly string[],
  containerRef: RefObject<HTMLDivElement | null>,
  commit: (label: string, nextPages: PageEntry[]) => void,
): DragReorder {
  const [draggedUids, setDraggedUids] = useState<string[]>([]);
  const [insertionIndex, setInsertionIndex] = useState<number | null>(null);
  const pending = useRef<string[]>([]);

  const onTileDragStart = useCallback(
    (uid: string) => (event: DragEvent<HTMLElement>) => {
      const moving = selection.includes(uid) ? [...selection] : [uid];
      pending.current = moving;
      setDraggedUids(moving);
      event.dataTransfer.effectAllowed = 'move';
      event.dataTransfer.setData('text/plain', uid);
    },
    [selection],
  );

  const onTileDragOver = useCallback(
    (index: number) => (event: DragEvent<HTMLElement>) => {
      if (pending.current.length === 0) {
        return;
      }
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';

      const rect = event.currentTarget.getBoundingClientRect();
      const after = event.clientY > rect.top + rect.height / 2;
      setInsertionIndex(after ? index + 1 : index);

      const container = containerRef.current;
      if (container !== null) {
        const bounds = container.getBoundingClientRect();
        if (event.clientY < bounds.top + EDGE) {
          container.scrollTop -= SCROLL_STEP;
        } else if (event.clientY > bounds.bottom - EDGE) {
          container.scrollTop += SCROLL_STEP;
        }
      }
    },
    [containerRef],
  );

  const onDrop = useCallback(
    (event: DragEvent<HTMLElement>) => {
      event.preventDefault();
      const moving = pending.current;
      const index = insertionIndex;

      if (moving.length > 0 && index !== null) {
        const before = moving.filter((uid) => {
          const position = pages.findIndex((page) => page.uid === uid);
          return position >= 0 && position < index;
        }).length;

        const next = planOps.movePagesTo(pages, moving, index - before);
        if (next !== pages) {
          commit('Reorder pages', next);
        }
      }

      pending.current = [];
      setDraggedUids([]);
      setInsertionIndex(null);
    },
    [insertionIndex, pages, commit],
  );

  const onDragEnd = useCallback(() => {
    // No commit here: leaving the grid cancels the operation.
    pending.current = [];
    setDraggedUids([]);
    setInsertionIndex(null);
  }, []);

  return {
    draggedUids,
    insertionIndex,
    onTileDragStart,
    onTileDragOver,
    onDrop,
    onDragEnd,
  };
}
