/**
 * The recent list.
 *
 * A list, not a grid of cards. Arrow keys move between rows, Home and End jump to
 * the ends, and every row is a real button so Tab order and screen-reader
 * semantics come for free rather than being reconstructed with `role` attributes.
 *
 * The list owns the clock: one timestamp is read per render and handed to every
 * row, so two documents opened a second apart never disagree about what "just now"
 * means.
 */

import { useRef } from 'react';
import type { KeyboardEvent, ReactElement } from 'react';

import type { RecentsEntry } from '../../lib/types';
import { RecentRow } from './RecentRow';

export interface RecentListProps {
  entries: readonly RecentsEntry[];
  nowMs: number;
  onOpen: (entry: RecentsEntry) => void;
  onReveal: (entry: RecentsEntry) => void;
  onRemove: (entry: RecentsEntry) => void;
  onLocate: (entry: RecentsEntry) => void;
}

export function RecentList({
  entries,
  nowMs,
  onOpen,
  onReveal,
  onRemove,
  onLocate,
}: RecentListProps): ReactElement {
  const listRef = useRef<HTMLUListElement>(null);

  const rowButtons = (): HTMLButtonElement[] => {
    const root = listRef.current;
    if (root === null) {
      return [];
    }
    return Array.from(root.querySelectorAll<HTMLButtonElement>('[data-row-open]'));
  };

  const focusRow = (index: number): void => {
    const buttons = rowButtons();
    if (buttons.length === 0) {
      return;
    }
    const bounded = Math.min(Math.max(index, 0), buttons.length - 1);
    buttons[bounded]?.focus();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLUListElement>): void => {
    const buttons = rowButtons();
    const index = buttons.findIndex((button) => button === document.activeElement);

    switch (event.key) {
      case 'ArrowDown': {
        event.preventDefault();
        focusRow(index + 1);
        break;
      }
      case 'ArrowUp': {
        event.preventDefault();
        focusRow(index - 1);
        break;
      }
      case 'Home': {
        event.preventDefault();
        focusRow(0);
        break;
      }
      case 'End': {
        event.preventDefault();
        focusRow(buttons.length - 1);
        break;
      }
      default: {
        break;
      }
    }
  };

  if (entries.length === 0) {
    return (
      <div className="recent__empty">
        <p className="recent__empty-title">No documents yet</p>
        <p className="recent__empty-hint">Open a PDF to get started.</p>
      </div>
    );
  }

  return (
    <ul className="recent__list" ref={listRef} onKeyDown={onKeyDown}>
      {entries.map((entry) => (
        <RecentRow
          key={entry.path}
          entry={entry}
          nowMs={nowMs}
          onOpen={onOpen}
          onReveal={onReveal}
          onRemove={onRemove}
          onLocate={onLocate}
        />
      ))}
    </ul>
  );
}
