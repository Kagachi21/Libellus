/**
 * The failure surface.
 *
 * One line of cause, the path it happened to, and exactly two actions. The
 * restriction to two is deliberate: an error panel with five options is a menu,
 * and the user has to read it before they can act. The surrounding chrome stays
 * usable — this panel sits in the canvas region, it does not take over the window.
 */

import type { ReactElement } from 'react';

import type { AppError } from '../../lib/types';
import { Button } from './Button';

export interface ErrorPanelProps {
  error: AppError;
  primaryLabel: string;
  onPrimary: () => void;
  secondaryLabel?: string;
  onSecondary?: () => void;
}

export function ErrorPanel({
  error,
  primaryLabel,
  onPrimary,
  secondaryLabel,
  onSecondary,
}: ErrorPanelProps): ReactElement {
  return (
    <div className="error-panel" role="alert">
      <p className="error-panel__cause">{error.message}</p>
      {error.detail === undefined ? null : <p className="error-panel__path">{error.detail}</p>}
      <div className="error-panel__actions">
        <Button variant="secondary" onClick={onPrimary}>
          {primaryLabel}
        </Button>
        {secondaryLabel !== undefined && onSecondary !== undefined ? (
          <Button variant="ghost" onClick={onSecondary}>
            {secondaryLabel}
          </Button>
        ) : null}
      </div>
    </div>
  );
}
