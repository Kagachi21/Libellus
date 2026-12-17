/**
 * The drop target.
 *
 * It exists on the page rather than appearing as an overlay during a drag,
 * because the first thing a new user needs to know is that dropping is possible at
 * all — an affordance that only exists once you are already dragging teaches
 * nobody anything.
 *
 * Dragging is a border and a wash, not a scale: the box must not move under the
 * cursor that is aiming at it.
 */

import type { ReactElement } from 'react';

import { FileText } from '../../icons';
import { Button } from '../common/Button';

export interface DropZoneProps {
  dragging: boolean;
  onBrowse: () => void;
}

export function DropZone({ dragging, onBrowse }: DropZoneProps): ReactElement {
  return (
    <div className="dropzone" data-dragging={dragging}>
      <div className="dropzone__inner">
        <span className="dropzone__icon" aria-hidden="true">
          <FileText size={20} />
        </span>
        <p className="dropzone__label">Drop a PDF here, or</p>
        <Button variant="secondary" onClick={onBrowse}>
          Browse files
        </Button>
      </div>
    </div>
  );
}
