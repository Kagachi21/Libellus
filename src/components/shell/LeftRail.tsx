/**
 * The 240px page rail, collapsible to 48px.
 *
 * The Outline segment is rendered **disabled with its reason**, not hidden. A
 * document with no outline is a fact about the document, and hiding the control
 * would leave the user wondering whether the product has outlines at all.
 *
 * The list is `ThumbnailRail`: real pdf.js thumbnails, rasterised only when they
 * come near the rail's viewport. The component itself has no page data — it only
 * decides how much room the rail takes and which segment is selected, so removing
 * or expanding the list never touches the shell grid.
 */

import type { ReactElement } from 'react';

import { LayoutGrid, PanelLeft } from '../../icons';
import { useUiStore } from '../../store/uiStore';
import { IconButton } from '../common/IconButton';
import { ThumbnailRail } from '../viewer/ThumbnailRail';

const NO_OUTLINE_REASON = 'This document has no outline.';

export function LeftRail(): ReactElement {
  const collapsed = useUiStore((state) => state.railCollapsed);
  const railTab = useUiStore((state) => state.railTab);
  const setRailTab = useUiStore((state) => state.setRailTab);
  const toggleRail = useUiStore((state) => state.toggleRail);

  if (collapsed) {
    return (
      <aside className="rail" aria-label="Page rail">
        <div className="rail__collapsed">
          <IconButton label="Show the page rail" onClick={toggleRail}>
            <PanelLeft />
          </IconButton>
          <IconButton label="Page thumbnails" pressed>
            <LayoutGrid />
          </IconButton>
        </div>
      </aside>
    );
  }

  return (
    <aside className="rail" aria-label="Page rail">
      <div className="rail__header">
        <div className="segmented" role="group" aria-label="Rail content">
          <button
            type="button"
            className="segmented__item"
            aria-pressed={railTab === 'pages'}
            onClick={() => {
              setRailTab('pages');
            }}
          >
            Pages
          </button>
          <button
            type="button"
            className="segmented__item"
            aria-pressed={railTab === 'outline'}
            disabled
            title={NO_OUTLINE_REASON}
          >
            Outline
          </button>
        </div>

        <IconButton
          className="rail__toggle"
          label="Hide the page rail"
          onClick={toggleRail}
        >
          <PanelLeft />
        </IconButton>
      </div>

      <ThumbnailRail />
    </aside>
  );
}
