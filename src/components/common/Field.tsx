/**
 * A labelled control.
 *
 * The label is always present and always associated by `htmlFor`; there is no
 * placeholder-as-label variant, because a placeholder disappears exactly when the
 * user needs to check what the field was for.
 */

import type { ReactElement, ReactNode } from 'react';

export interface FieldProps {
  label: string;
  htmlFor: string;
  hint?: string;
  error?: string;
  children: ReactNode;
}

export function Field({ label, htmlFor, hint, error, children }: FieldProps): ReactElement {
  return (
    <div className="field">
      <label className="field__label" htmlFor={htmlFor}>
        {label}
      </label>
      {children}
      {error === undefined ? null : (
        <p className="field__error" role="alert">
          {error}
        </p>
      )}
      {error === undefined && hint !== undefined ? <p className="field__hint">{hint}</p> : null}
    </div>
  );
}
