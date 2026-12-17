/**
 * Find in document.
 *
 * A 240px bar at the top right of the canvas. It counts as you type (`3 of 17`),
 * Enter and Shift+Enter cycle, Escape closes and the global handler restores
 * nothing else — the scroll position is left where the last match was, because
 * yanking the document back after a search is disorienting.
 *
 * No results is a line of text in the bar. It is never a dialog: a search that
 * found nothing has not interrupted anything.
 */

import { useEffect, useRef } from 'react';
import type { ReactElement } from 'react';

import { ChevronLeft, ChevronRight, Search, X } from '../../icons';
import { formatMatchCount, useSearchStore } from '../../store/searchStore';
import { useUiStore } from '../../store/uiStore';
import { IconButton } from '../common/IconButton';

export function SearchBar(): ReactElement | null {
  const open = useSearchStore((state) => state.open);
  const query = useSearchStore((state) => state.query);
  const setQuery = useSearchStore((state) => state.setQuery);
  const close = useSearchStore((state) => state.closeBar);
  const next = useSearchStore((state) => state.next);
  const previous = useSearchStore((state) => state.previous);
  const count = useSearchStore(formatMatchCount);
  const matches = useSearchStore((state) => state.matches);
  const activeIndex = useSearchStore((state) => state.activeIndex);

  const requestScroll = useUiStore((state) => state.requestScroll);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (open) {
      inputRef.current?.focus();
      inputRef.current?.select();
    }
  }, [open]);

  // Follow the active match. This is also what makes typing jump to the first hit.
  useEffect(() => {
    const match = matches[activeIndex];
    if (match !== undefined) {
      requestScroll(match.pageIndex);
    }
  }, [matches, activeIndex, requestScroll]);

  if (!open) {
    return null;
  }

  return (
    <div className="searchbar" role="search">
      <span className="text-faint" aria-hidden="true">
        <Search size={14} />
      </span>

      <input
        ref={inputRef}
        className="searchbar__input"
        type="text"
        value={query}
        placeholder="Find in document"
        aria-label="Find in document"
        onChange={(event) => {
          setQuery(event.target.value);
        }}
        onKeyDown={(event) => {
          if (event.key === 'Enter') {
            event.preventDefault();
            if (event.shiftKey) {
              previous();
            } else {
              next();
            }
          }
        }}
      />

      {count === '' ? null : (
        <span className={matches.length === 0 ? 'searchbar__empty' : 'searchbar__count'}>
          {count}
        </span>
      )}

      <IconButton label="Previous match" onClick={previous}>
        <ChevronLeft />
      </IconButton>
      <IconButton label="Next match" onClick={next}>
        <ChevronRight />
      </IconButton>
      <IconButton label="Close search" onClick={close}>
        <X />
      </IconButton>
    </div>
  );
}
