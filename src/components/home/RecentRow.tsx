/**
 * One recent document.
 *
 * A list row, not a card: 44px, one hairline, no radius, no background until it is
 * hovered. The actions live in a fixed-width slot that is always occupied, so
 * revealing them on hover moves nothing.
 *
 * A row whose file has gone is still focusable and still visible — the moment a
 * document disappears is the moment the user most needs to see that it did. Enter
 * does nothing on such a row; `Locate…` is the only action.
 */

import type { ReactElement } from 'react';

import { FileText, FolderOpen, X } from '../../icons';
import { basename, formatRelativeTime, middleEllipsis } from '../../lib/format';
import type { RecentsEntry } from '../../lib/types';
import { IconButton } from '../common/IconButton';

export interface RecentRowProps {
  entry: RecentsEntry;
  /** Passed in so every row in the list is rendered against the same instant. */
  nowMs: number;
  onOpen: (entry: RecentsEntry) => void;
  onReveal: (entry: RecentsEntry) => void;
  onRemove: (entry: RecentsEntry) => void;
  onLocate: (entry: RecentsEntry) => void;
}

export function RecentRow({
  entry,
  nowMs,
  onOpen,
  onReveal,
  onRemove,
  onLocate,
}: RecentRowProps): ReactElement {
  const name = basename(entry.path);
  const missing = entry.missing;

  return (
    <li className="recent-row" data-missing={missing} data-path={entry.path}>
      <button
        type="button"
        className="recent-row__open"
        data-row-open="true"
        aria-disabled={missing}
        title={entry.path}
        onClick={() => {
          if (!missing) {
            onOpen(entry);
          }
        }}
        onKeyDown={(event) => {
          if (event.key === 'Delete' && !missing) {
            event.preventDefault();
            onRemove(entry);
          }
        }}
      >
        <span className="recent-row__icon" aria-hidden="true">
          <FileText />
        </span>
        <span className="recent-row__text">
          <span className="recent-row__name">{name}</span>
          <span className="recent-row__path">
            {missing ? 'File not found' : middleEllipsis(entry.path, 72)}
          </span>
        </span>
      </button>

      <span className="recent-row__size">{entry.pageCount} pages</span>
      <span className="recent-row__time">{formatRelativeTime(entry.lastOpenedMs, nowMs)}</span>

      <span className="recent-row__actions">
        {missing ? (
          <button
            type="button"
            className="link-button"
            onClick={() => {
              onLocate(entry);
            }}
          >
            Locate…
          </button>
        ) : (
          <>
            <IconButton
              label={`Reveal ${name} in the file manager`}
              onClick={() => {
                onReveal(entry);
              }}
            >
              <FolderOpen />
            </IconButton>
            <IconButton
              label={`Remove ${name} from the list`}
              onClick={() => {
                onRemove(entry);
              }}
            >
              <X />
            </IconButton>
          </>
        )}
      </span>
    </li>
  );
}
