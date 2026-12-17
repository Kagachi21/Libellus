/**
 * The 44px toolbar: three groups, two hairlines, no shadow.
 *
 * Every control here calls `runCommand(id)`, the same function the palette calls.
 * The centre group becomes live in Organize mode and stays disabled in Pages mode
 * with the reason attached as a tooltip.
 *
 * The Save button carries the accent and is the third of three dirty signals, the
 * other two being the dot and the word "Unsaved" in the title bar.
 */

import type { ReactElement } from 'react';

import { useZoom } from '../../hooks/useZoom';
import { Copy, Minus, Plus, RotateCcw, RotateCw, Split, Trash } from '../../icons';
import { runCommand } from '../../lib/commands';
import { formatSelection, formatZoom } from '../../lib/format';
import { shortcutFor } from '../../lib/shortcuts';
import { selectDirty, useSessionStore } from '../../store/sessionStore';
import { Button } from '../common/Button';
import { IconButton } from '../common/IconButton';

const PAGES_REASON = 'Switch to Organize to edit pages.';

export function Toolbar(): ReactElement {
  const { zoom, fit, zoomIn, zoomOut } = useZoom();
  const storedZoom = useSessionStore((state) => state.zoom);
  const mode = useSessionStore((state) => state.mode);
  const selection = useSessionStore((state) => state.selection);
  const dirty = useSessionStore(selectDirty);

  const live = mode === 'organize';
  const reason = selection.length > 0 ? undefined : 'Select at least one page.';

  const readout =
    fit === null ? formatZoom(storedZoom) : fit === 'width' ? 'Fit width' : 'Fit page';

  return (
    <div className="toolbar" role="toolbar" aria-label="Document">
      <div className="toolbar__group">
        <IconButton label="Zoom out" shortcut={shortcutFor('zoomOut')} onClick={zoomOut}>
          <Minus />
        </IconButton>
        <span className="toolbar__zoom" aria-live="off" title={`Zoom ${formatZoom(zoom)}`}>
          {readout}
        </span>
        <IconButton label="Zoom in" shortcut={shortcutFor('zoomIn')} onClick={zoomIn}>
          <Plus />
        </IconButton>
      </div>

      <div className="toolbar__divider" role="separator" />

      <div className="toolbar__group">
        <Button
          variant="ghost"
          size="compact"
          aria-pressed={fit === 'width'}
          title={`Fit width (${shortcutFor('fitWidth')})`}
          onClick={() => {
            runCommand('fitWidth');
          }}
        >
          Fit width
        </Button>
        <Button
          variant="ghost"
          size="compact"
          aria-pressed={fit === 'page'}
          title={`Fit page (${shortcutFor('fitPage')})`}
          onClick={() => {
            runCommand('fitPage');
          }}
        >
          Fit page
        </Button>
      </div>

      <div className="toolbar__divider" role="separator" />

      <div className="toolbar__group">
        {selection.length > 0 && live ? (
          <span className="toolbar__selection">{formatSelection(selection.length)}</span>
        ) : null}
        <IconButton
          label="Rotate counter-clockwise"
          disabled={!live || reason !== undefined}
          disabledReason={live ? reason : PAGES_REASON}
          onClick={() => {
            runCommand('rotateCCW');
          }}
        >
          <RotateCcw />
        </IconButton>
        <IconButton
          label="Rotate clockwise"
          disabled={!live || reason !== undefined}
          disabledReason={live ? reason : PAGES_REASON}
          onClick={() => {
            runCommand('rotateCW');
          }}
        >
          <RotateCw />
        </IconButton>
        <IconButton
          label="Duplicate pages"
          disabled={!live || reason !== undefined}
          disabledReason={live ? reason : PAGES_REASON}
          onClick={() => {
            runCommand('duplicate');
          }}
        >
          <Copy />
        </IconButton>
        <IconButton
          label="Extract selection"
          disabled={!live || reason !== undefined}
          disabledReason={live ? reason : PAGES_REASON}
          onClick={() => {
            runCommand('extract');
          }}
        >
          <Split />
        </IconButton>
        <IconButton
          label="Delete pages"
          disabled={!live || reason !== undefined}
          disabledReason={live ? reason : PAGES_REASON}
          onClick={() => {
            runCommand('deletePages');
          }}
        >
          <Trash />
        </IconButton>
      </div>

      <div className="toolbar__group toolbar__group--end">
        <Button
          variant="ghost"
          onClick={() => {
            runCommand('merge');
          }}
        >
          Tools
        </Button>
        <Button
          variant="primary"
          data-dirty={dirty}
          title={dirty ? 'Unsaved changes' : 'No unsaved changes'}
          onClick={() => {
            runCommand('save');
          }}
        >
          Save
        </Button>
      </div>
    </div>
  );
}
