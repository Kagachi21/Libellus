/**
 * The scroll container and the virtualised column.
 *
 * This component owns exactly four pieces of state the rest of the viewer needs:
 * the viewport size, the scroll offset, which pages are mounted, and which page is
 * current. Everything else is derived.
 *
 * Mounting rule: a page is mounted when its box intersects the viewport expanded
 * by 800px. With a 24px gap and typical page heights that is between six and
 * twelve pages for any document, which is the number the canvas count is checked
 * against.
 *
 * The column is also where a source load failure becomes visible: a document that
 * pdf.js cannot parse gets an error panel with two actions, not a blank grey
 * rectangle.
 */

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ReactElement } from 'react';

import { useKeyboard } from '../../hooks/useKeyboard';
import { useVirtualColumn } from '../../hooks/useVirtualColumn';
import { VIEWER_SCROLL_ID, takePendingAnchor, useZoom } from '../../hooks/useZoom';
import { normaliseError, reveal_in_folder } from '../../lib/ipc';
import { dimOf as dimOfSource, loadSource } from '../../lib/pdfSource';
import type { AppError, PageEntry } from '../../lib/types';
import { useSearchStore } from '../../store/searchStore';
import { useSessionStore } from '../../store/sessionStore';
import { useUiStore } from '../../store/uiStore';
import { ErrorPanel } from '../common/ErrorPanel';
import { PageIndicator } from './PageIndicator';
import { PageView } from './PageView';
import type { TextMatch } from './TextLayer';

const NO_PAGES: readonly PageEntry[] = [];

/** The page whose box crosses this fraction of the viewport is "current". */
const CURRENT_PAGE_SAMPLE = 0.35;

/** The indicator fades this long after the last scroll event. */
const INDICATOR_HIDE_MS = 900;

function pageAtOffset(items: readonly { top: number; box: { height: number } }[], probe: number): number {
  if (items.length === 0) {
    return 1;
  }

  let low = 0;
  let high = items.length - 1;
  let found = 0;

  while (low <= high) {
    const middle = (low + high) >> 1;
    const item = items[middle];
    if (item === undefined) {
      break;
    }
    if (item.top <= probe) {
      found = middle;
      low = middle + 1;
    } else {
      high = middle - 1;
    }
  }

  return found + 1;
}

export function VirtualColumn(): ReactElement {
  const scrollRef = useRef<HTMLDivElement>(null);

  const pages = useSessionStore((state) => state.session?.pages ?? NO_PAGES);
  const currentPage = useSessionStore((state) => state.currentPage);
  const setCurrentPage = useSessionStore((state) => state.setCurrentPage);
  const clearSession = useSessionStore((state) => state.clearSession);
  const originPath = useSessionStore((state) => state.session?.origin?.path ?? null);

  const scrollRequest = useUiStore((state) => state.scrollRequest);
  const pushToast = useUiStore((state) => state.pushToast);
  const toggleRail = useUiStore((state) => state.toggleRail);
  const toggleInspector = useUiStore((state) => state.toggleInspector);

  const searchOpen = useSearchStore((state) => state.open);
  const closeSearch = useSearchStore((state) => state.closeBar);
  const openSearch = useSearchStore((state) => state.openBar);
  const searchMatches = useSearchStore((state) => state.matches);
  const activeIndex = useSearchStore((state) => state.activeIndex);

  const [viewport, setViewport] = useState({ width: 0, height: 0 });
  const [scrollTop, setScrollTop] = useState(0);
  const [indicatorVisible, setIndicatorVisible] = useState(false);
  const [jumpOpen, setJumpOpen] = useState(false);
  const [loadError, setLoadError] = useState<AppError | null>(null);
  const [dimsVersion, setDimsVersion] = useState(0);

  const indicatorTimer = useRef<number | null>(null);

  // ---- source loading -----------------------------------------------------

  const sourceKeys = useMemo(() => {
    const keys: string[] = [];
    for (const page of pages) {
      if (!keys.includes(page.sourceKey)) {
        keys.push(page.sourceKey);
      }
    }
    return keys;
  }, [pages]);

  useEffect(() => {
    let cancelled = false;

    void (async () => {
      try {
        await Promise.all(sourceKeys.map((key) => loadSource(key)));
        if (!cancelled) {
          setDimsVersion((version) => version + 1);
          setLoadError(null);
        }
      } catch (error) {
        if (!cancelled) {
          setLoadError(normaliseError(error));
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [sourceKeys]);

  // `dimsVersion` is the invalidation key for the dimension cache: `dimOf` must be
  // a new function once the sources have been measured, or the layout memo keeps
  // its default 612x792 boxes. It is a dependency, not a value, which is why it
  // does not appear in the body.
  const dimOf = useMemo(
    () => (page: PageEntry) => dimOfSource(page.sourceKey, page.sourceIndex),
    [dimsVersion],
  );

  // ---- layout -------------------------------------------------------------

  const zoom = useSessionStore((state) => state.zoom);
  const fit = useSessionStore((state) => state.fit);

  const layout = useVirtualColumn({
    pages,
    dimOf,
    zoom,
    fit,
    viewportWidth: viewport.width,
    viewportHeight: viewport.height,
    scrollTop,
  });

  const zoomController = useZoom();

  // Restores the viewport centre after a zoom change, before the frame paints.
  useLayoutEffect(() => {
    const element = scrollRef.current;
    const anchor = takePendingAnchor();
    if (element === null || anchor === null) {
      return;
    }
    element.scrollTop = Math.max(
      0,
      anchor.ratio * layout.resolvedZoom - element.clientHeight / 2,
    );
  }, [layout.resolvedZoom]);

  // ---- viewport measurement ----------------------------------------------

  useEffect(() => {
    const element = scrollRef.current;
    if (element === null) {
      return;
    }

    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry === undefined) {
        return;
      }
      const { width, height } = entry.contentRect;
      setViewport({ width, height });
    });

    observer.observe(element);
    setViewport({ width: element.clientWidth, height: element.clientHeight });

    return () => {
      observer.disconnect();
    };
  }, []);

  // ---- scrolling ----------------------------------------------------------

  const handleScroll = useCallback(() => {
    const element = scrollRef.current;
    if (element === null) {
      return;
    }
    setScrollTop(element.scrollTop);
    setIndicatorVisible(true);

    if (indicatorTimer.current !== null) {
      window.clearTimeout(indicatorTimer.current);
    }
    indicatorTimer.current = window.setTimeout(() => {
      setIndicatorVisible(false);
    }, INDICATOR_HIDE_MS);
  }, []);

  useEffect(() => {
    return () => {
      if (indicatorTimer.current !== null) {
        window.clearTimeout(indicatorTimer.current);
      }
    };
  }, []);

  // Current page follows the scroll position, not the other way round.
  useEffect(() => {
    const next = pageAtOffset(layout.items, scrollTop + viewport.height * CURRENT_PAGE_SAMPLE);
    if (next !== currentPage) {
      setCurrentPage(next);
    }
  }, [scrollTop, viewport.height, layout.items, currentPage, setCurrentPage]);

  const scrollToPageIndex = useCallback(
    (pageIndex: number) => {
      const element = scrollRef.current;
      const item = layout.items[pageIndex];
      if (element === null || item === undefined) {
        return;
      }
      element.scrollTop = Math.max(0, item.top - 12);
    },
    [layout.items],
  );

  // A rail click, a search result and a page jump all arrive here.
  useEffect(() => {
    if (scrollRequest === null) {
      return;
    }
    scrollToPageIndex(scrollRequest.pageIndex);
  }, [scrollRequest, scrollToPageIndex]);

  const scrollByViewport = useCallback((direction: 1 | -1) => {
    const element = scrollRef.current;
    if (element === null) {
      return;
    }
    element.scrollBy({ top: direction * element.clientHeight * 0.9, behavior: 'auto' });
  }, []);

  // ---- search highlighting ------------------------------------------------

  const matchesByPage = useMemo(() => {
    const map = new Map<number, TextMatch[]>();
    for (const match of searchMatches) {
      const range: TextMatch = { start: match.start, end: match.end };
      const existing = map.get(match.pageIndex);
      if (existing === undefined) {
        map.set(match.pageIndex, [range]);
      } else {
        existing.push(range);
      }
    }
    return map;
  }, [searchMatches]);

  const activeMatch = searchMatches[activeIndex] ?? null;

  // ---- keyboard -----------------------------------------------------------

  const escape = useCallback((): boolean => {
    if (searchOpen) {
      closeSearch();
      return true;
    }
    if (jumpOpen) {
      setJumpOpen(false);
      return true;
    }
    return false;
  }, [searchOpen, closeSearch, jumpOpen]);

  const keyboard = useMemo(
    () => ({
      onFind: openSearch,
      onPageJump: () => {
        setJumpOpen(true);
      },
      onToggleRail: toggleRail,
      onToggleInspector: toggleInspector,
      onZoomIn: zoomController.zoomIn,
      onZoomOut: zoomController.zoomOut,
      onFitWidth: zoomController.fitWidth,
      onFitPage: zoomController.fitPage,
      onActualSize: zoomController.actualSize,
      onStepPage: (delta: number) => {
        scrollToPageIndex(Math.min(Math.max(currentPage - 1 + delta, 0), pages.length - 1));
      },
      onFirstPage: () => {
        scrollToPageIndex(0);
      },
      onLastPage: () => {
        scrollToPageIndex(pages.length - 1);
      },
      onScrollPage: scrollByViewport,
      onEscape: escape,
    }),
    [
      openSearch,
      toggleRail,
      toggleInspector,
      zoomController,
      scrollToPageIndex,
      currentPage,
      pages.length,
      scrollByViewport,
      escape,
    ],
  );

  useKeyboard(keyboard);

  // ---- render -------------------------------------------------------------

  if (loadError !== null) {
    return (
      <div className="viewer">
        <div className="viewer__error">
          <ErrorPanel
            error={loadError}
            primaryLabel="Open another file"
            onPrimary={clearSession}
            secondaryLabel="Reveal in folder"
            onSecondary={() => {
              if (originPath === null) {
                return;
              }
              void reveal_in_folder(originPath).catch((error: unknown) => {
                pushToast({ message: normaliseError(error).message, detail: originPath });
              });
            }}
          />
        </div>
      </div>
    );
  }

  return (
    <div className="viewer">
      <div
        className="canvas"
        id={VIEWER_SCROLL_ID}
        ref={scrollRef}
        onScroll={handleScroll}
        tabIndex={0}
        role="region"
        aria-label="Document pages"
        data-zoom={layout.resolvedZoom}
      >
        <div
          className="viewer__column"
          style={{ width: `${layout.columnWidth}px`, height: `${layout.totalHeight}px` }}
        >
          {/* Invariant: useVirtualColumn clamps `end` to `start + 11`, so this
              slice mounts at most twelve PageViews and therefore twelve canvases. */}
          {layout.end >= layout.start
            ? layout.items.slice(layout.start, layout.end + 1).map((item) => (
                <PageView
                  key={item.page.uid}
                  sourceKey={item.page.sourceKey}
                  sourceIndex={item.page.sourceIndex}
                  pageNumber={item.index + 1}
                  rotation={item.rotation}
                  zoom={layout.resolvedZoom}
                  top={item.top}
                  left={(layout.columnWidth - item.box.width) / 2}
                  width={item.box.width}
                  height={item.box.height}
                  matches={matchesByPage.get(item.index) ?? []}
                  activeMatch={
                    activeMatch !== null && activeMatch.pageIndex === item.index
                      ? { start: activeMatch.start, end: activeMatch.end }
                      : null
                  }
                />
              ))
            : null}
        </div>
      </div>

      <PageIndicator
        visible={indicatorVisible || jumpOpen}
        pageNumber={currentPage}
        total={pages.length}
        jumpOpen={jumpOpen}
        onSubmit={(pageNumber) => {
          setJumpOpen(false);
          scrollToPageIndex(pageNumber - 1);
        }}
        onCancel={() => {
          setJumpOpen(false);
        }}
        onOpenJump={() => {
          setJumpOpen(true);
        }}
      />
    </div>
  );
}
