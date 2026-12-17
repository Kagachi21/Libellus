/**
 * A two-pixel progress line.
 *
 * Determinate when a total is known, indeterminate when it is not. The status bar
 * shows this only while work is running: an idle job slot renders nothing at all
 * rather than an empty track, because a permanent grey bar reads as a stalled job.
 */

import type { ReactElement } from 'react';

export interface ProgressLineProps {
  /** Completed units. Ignored when `total` is undefined. */
  value?: number;
  total?: number;
  label?: string;
}

export function ProgressLine({ value, total, label }: ProgressLineProps): ReactElement {
  const determinate = total !== undefined && total > 0;
  const ratio = determinate ? Math.min(Math.max((value ?? 0) / total, 0), 1) : 0;

  return (
    <div
      className="progress-line"
      data-indeterminate={determinate ? 'false' : 'true'}
      role="progressbar"
      aria-label={label ?? 'Progress'}
      aria-valuemin={determinate ? 0 : undefined}
      aria-valuemax={determinate ? total : undefined}
      aria-valuenow={determinate ? (value ?? 0) : undefined}
    >
      <div
        className="progress-line__bar"
        style={determinate ? { transform: `scaleX(${ratio})` } : undefined}
      />
    </div>
  );
}
