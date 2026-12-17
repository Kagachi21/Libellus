/**
 * The selection bar. It appears only when something is selected, so the grid is
 * not permanently overheaded with controls that have nothing to act on.
 *
 * "pages 4–9" is a description of the selection, not a second selection model:
 * the range is derived from the current page order every render.
 */

import type { ReactElement } from 'react';

import { X } from '../../icons';
import { formatSelection } from '../../lib/format';
import { runCommand } from '../../lib/commands';
import { useSessionStore } from '../../store/sessionStore';
import { Button } from '../common/Button';
import { IconButton } from '../common/IconButton';

export interface BatchBarProps {
  count: number;
  first: number;
  last: number;
}

export function BatchBar({ count, first, last }: BatchBarProps): ReactElement {
  const clearSelection = useSessionStore((state) => state.clearSelection);

  return (
    <div className="batch-bar" role="status">
      <span className="batch-bar__count">{formatSelection(count)}</span>
      <span className="batch-bar__range">{`pages ${first}\u2013${last}`}</span>
      <Button variant="primary" size="compact" onClick={() => runCommand('extract')}>
        Extract selection…
      </Button>
      <IconButton label="Clear selection" onClick={clearSelection}>
        <X />
      </IconButton>
    </div>
  );
}
