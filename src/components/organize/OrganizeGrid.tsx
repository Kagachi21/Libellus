/**
 * The Organize grid.
 *
 * One memoised `PageTile` per `PageEntry`. There is no virtualisation here: tiles
 * are 120px cards, not canvases at page resolution, and their renderers are capped
 * by the shared two-slot thumbnail semaphore.
 *
 * Selection follows the rules people expect from a file manager:
 *
 * - click selects one and moves the anchor;
 * - Mod/Ctrl+Click toggles one and moves the anchor;
 * - Shift+Click extends from the anchor, so the same gesture is repeatable;
 * - Mod+A selects everything, Escape clears.
 *
 * The anchor is visible as a 1px left rule even when it is part of a larger
 * selection, which is what makes the next Shift+Click predictable.
 */

import { useEffect, useMemo, useRef, useState } from 'react';
import type { MouseEvent, ReactElement } from 'react';

import { runCommand } from '../../lib/commands';
import type { PageEntry } from '../../lib/types';
import { useSessionStore } from '../../store/sessionStore';
import { BatchBar } from './BatchBar';
import { PageTile } from './PageTile';
import { useDragReorder } from './useDragReorder';

const NO_PAGES: readonly PageEntry[] = [];

function isTypingTarget(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))
  );
}

export function OrganizeGrid(): ReactElement {
  const containerRef = useRef<HTMLDivElement>(null);
  const [anchor, setAnchor] = useState<string | null>(null);

  const pages = useSessionStore((state) => state.session?.pages ?? NO_PAGES);
  const selection = useSessionStore((state) => state.selection);
  const setSelection = useSessionStore((state) => state.setSelection);
  const toggleSelection = useSessionStore((state) => state.toggleSelection);
  const commit = useSessionStore((state) => state.commit);

  const drag = useDragReorder(pages, selection, containerRef, commit);

  const selectedIndices = useMemo(() => {
    const indices = selection
      .map((uid) => pages.findIndex((page) => page.uid === uid))
      .filter((index) => index >= 0)
      .sort((left, right) => left - right);
    return indices;
  }, [selection, pages]);

  useEffect(() => {
    if (anchor !== null && !selection.includes(anchor)) {
      setAnchor(selection[0] ?? null);
    }
  }, [anchor, selection]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      if (isTypingTarget(event.target)) {
        return;
      }

      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'a') {
        event.preventDefault();
        runCommand('selectAll');
        return;
      }

      if (event.altKey && (event.key === 'ArrowUp' || event.key === 'ArrowDown')) {
        event.preventDefault();
        runCommand(event.key === 'ArrowUp' ? 'moveUp' : 'moveDown');
        return;
      }

      if (event.key === 'Escape') {
        event.preventDefault();
        const current = useSessionStore.getState();
        if (current.selection.length > 0) {
          runCommand('clearSelection');
        } else {
          // Second press leaves Organize without discarding any page change.
          runCommand('modePages');
        }
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, []);

  const onSelect = (event: MouseEvent<HTMLElement>, uid: string): void => {
    const index = pages.findIndex((page) => page.uid === uid);
    if (index < 0) {
      return;
    }

    if (event.shiftKey && anchor !== null) {
      const anchorIndex = pages.findIndex((page) => page.uid === anchor);
      if (anchorIndex >= 0) {
        const from = Math.min(anchorIndex, index);
        const to = Math.max(anchorIndex, index);
        setSelection(pages.slice(from, to + 1).map((page) => page.uid));
        return;
      }
    }

    if (event.metaKey || event.ctrlKey) {
      toggleSelection(uid);
      setAnchor(uid);
      return;
    }

    setSelection([uid]);
    setAnchor(uid);
  };

  const first = selectedIndices[0];
  const last = selectedIndices[selectedIndices.length - 1];

  return (
    <div className="organize">
      {selectedIndices.length > 0 && first !== undefined && last !== undefined ? (
        <BatchBar count={selectedIndices.length} first={first + 1} last={last + 1} />
      ) : null}

      <div className="organize__scroll" ref={containerRef} onDrop={drag.onDrop}>
        <ul className="organize__grid">
          {pages.map((page, index) => (
            <PageTile
              key={page.uid}
              page={page}
              pageNumber={index + 1}
              selected={selection.includes(page.uid)}
              anchor={anchor === page.uid}
              insertion={drag.insertionIndex === index}
              dragging={drag.draggedUids.includes(page.uid)}
              onSelect={onSelect}
              onDragStart={drag.onTileDragStart(page.uid)}
              onDragOver={drag.onTileDragOver(index)}
              onDrop={() => undefined}
              onDragEnd={drag.onDragEnd}
            />
          ))}
        </ul>
      </div>
    </div>
  );
}
