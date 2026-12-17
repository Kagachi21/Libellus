/**
 * The page indicator, and the page jump.
 *
 * Two modes in one 24px slot. Idle it reads `page 7 / 24` in mono and is not
 * clickable through, so it never steals a click from the page underneath. Clicking
 * it — or `Mod+G` — turns it into a numeric field: Enter scrolls, Escape cancels
 * without moving, and an out-of-range number is clamped rather than refused.
 *
 * It fades 900ms after scrolling stops. A permanent overlay in the middle of the
 * canvas would be in the way of the document it describes.
 */

import { useEffect, useRef, useState } from 'react';
import type { ReactElement } from 'react';

export interface PageIndicatorProps {
  visible: boolean;
  pageNumber: number;
  total: number;
  jumpOpen: boolean;
  onSubmit: (pageNumber: number) => void;
  onCancel: () => void;
  onOpenJump: () => void;
}

export function PageIndicator({
  visible,
  pageNumber,
  total,
  jumpOpen,
  onSubmit,
  onCancel,
  onOpenJump,
}: PageIndicatorProps): ReactElement {
  const inputRef = useRef<HTMLInputElement>(null);
  const [draft, setDraft] = useState(String(pageNumber));

  useEffect(() => {
    if (jumpOpen) {
      setDraft(String(pageNumber));
      inputRef.current?.focus();
      inputRef.current?.select();
    }
  }, [jumpOpen, pageNumber]);

  const commit = (): void => {
    const parsed = Number.parseInt(draft, 10);
    if (Number.isFinite(parsed)) {
      onSubmit(Math.min(Math.max(parsed, 1), Math.max(total, 1)));
    } else {
      onCancel();
    }
  };

  return (
    <div className="page-indicator" data-visible={visible}>
      {jumpOpen ? (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            commit();
          }}
        >
          <input
            ref={inputRef}
            className="page-indicator__input"
            value={draft}
            inputMode="numeric"
            aria-label="Page number"
            onChange={(event) => {
              setDraft(event.target.value);
            }}
            onKeyDown={(event) => {
              if (event.key === 'Escape') {
                event.stopPropagation();
                onCancel();
              }
            }}
            onBlur={() => {
              onCancel();
            }}
          />
          <span className="page-indicator__total">/ {total}</span>
        </form>
      ) : (
        <button type="button" className="page-indicator__button" onClick={onOpenJump}>
          {`page ${pageNumber} / ${total}`}
        </button>
      )}
    </div>
  );
}
