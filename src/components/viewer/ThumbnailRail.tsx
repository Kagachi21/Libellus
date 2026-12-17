/**
 * The rail's content: thumbnails, or search results while a search is showing.
 *
 * There is no windowing. A thumbnail is a 160px box with a canvas that is only
 * rasterised when it comes near the rail's viewport, so a 1000-page document is
 * 1000 small DOM nodes and at most a few live canvases. Windowing the rail would
 * save those nodes and cost the browser's own scrollbar, which is a bad trade at
 * this size.
 *
 * Clicking either kind of row asks the column to scroll; it does not scroll the
 * rail itself. Results replace thumbnails rather than stacking above them — one
 * list at a time is easier to navigate than two lists with different meanings.
 */

import type { ReactElement } from 'react';

import { effectiveRotation } from '../../lib/geometry';
import { dimOf } from '../../lib/pdfSource';
import type { PageEntry } from '../../lib/types';
import { useSearchStore } from '../../store/searchStore';
import { useSessionStore } from '../../store/sessionStore';
import { useUiStore } from '../../store/uiStore';
import { Thumbnail } from './Thumbnail';

const NO_PAGES: readonly PageEntry[] = [];

export function ThumbnailRail(): ReactElement {
  const pages = useSessionStore((state) => state.session?.pages ?? NO_PAGES);
  const currentPage = useSessionStore((state) => state.currentPage);
  const requestScroll = useUiStore((state) => state.requestScroll);

  const searchOpen = useSearchStore((state) => state.open);
  const matches = useSearchStore((state) => state.matches);
  const activeIndex = useSearchStore((state) => state.activeIndex);
  const select = useSearchStore((state) => state.select);

  if (searchOpen && matches.length > 0) {
    return (
      <div className="rail__list search-results">
        {matches.map((match, index) => (
          <button
            key={`${match.pageIndex}-${match.start}`}
            type="button"
            className="search-results__row"
            aria-current={index === activeIndex ? 'true' : undefined}
            onClick={() => {
              select(index);
              requestScroll(match.pageIndex);
            }}
          >
            <span className="search-results__page">page {match.pageNumber}</span>
            <span className="search-results__snippet">{match.snippet}</span>
          </button>
        ))}
      </div>
    );
  }

  return (
    <div className="rail__list">
      {pages.map((page, index) => {
        const pageNumber = index + 1;
        const dim = dimOf(page.sourceKey, page.sourceIndex);

        return (
          <Thumbnail
            key={page.uid}
            sourceKey={page.sourceKey}
            sourceIndex={page.sourceIndex}
            pageNumber={pageNumber}
            rotation={effectiveRotation(dim.baseRotate, page.rotation)}
            current={pageNumber === currentPage}
            onSelect={(selected) => {
              requestScroll(selected - 1);
            }}
          />
        );
      })}
    </div>
  );
}
