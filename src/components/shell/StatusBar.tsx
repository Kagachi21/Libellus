/**
 * The 24px status bar.
 *
 * Left to right: the page you are on, a separator, the zoom, then the file size at
 * the far right and the job slot beside it.
 *
 * The page counter and the zoom are live: the counter follows the scroll position
 * (written by the column) and the zoom readout names the fit when one is active,
 * because printing `100%` while the page is stretched to the window would be a
 * false statement about the document.
 *
 * The job slot renders **nothing** when no job is running. An empty reserved box
 * reads as a stalled operation and steals attention from a document that is
 * perfectly fine.
 */

import type { ReactElement } from 'react';

import { EM_DASH, formatBytes, formatPageCounter, formatZoom } from '../../lib/format';
import { selectPageCount, useSessionStore } from '../../store/sessionStore';

export function StatusBar(): ReactElement {
  const currentPage = useSessionStore((state) => state.currentPage);
  const pageCount = useSessionStore(selectPageCount);
  const zoom = useSessionStore((state) => state.zoom);
  const fit = useSessionStore((state) => state.fit);
  const sizeBytes = useSessionStore((state) => state.session?.origin?.sizeBytes ?? null);

  const zoomLabel =
    fit === null ? formatZoom(zoom) : fit === 'width' ? 'Fit width' : 'Fit page';

  return (
    <footer className="statusbar">
      <span>{formatPageCounter(currentPage, pageCount)}</span>
      <span className="statusbar__separator" aria-hidden="true">
        {EM_DASH}
      </span>
      <span>{zoomLabel}</span>

      <span className="statusbar__end">
        <span>{sizeBytes === null ? EM_DASH : formatBytes(sizeBytes)}</span>
      </span>
    </footer>
  );
}
