/**
 * The button. Four variants, two sizes, one reason slot.
 *
 * `disabledReason` is part of the contract rather than a convenience: a disabled
 * control that does not say why is indistinguishable from a broken one, and the
 * product's rule is that unavailability is always named.
 *
 * A disabled `<button>` swallows pointer events in most browsers, so a `title` on
 * the button itself never appears at the moment it is needed. When a reason is
 * given for a disabled button the control is therefore wrapped in a
 * non-interactive `<span>` that carries the tooltip and owns the hover, and the
 * same words are mirrored into a visually hidden node referenced by
 * `aria-describedby` so a screen reader hears the reason too. Nothing is
 * rendered when the button is enabled, so the wrapper costs no layout.
 */

import { useId } from 'react';
import type { ButtonHTMLAttributes, ReactElement, ReactNode, Ref } from 'react';

export type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger';
export type ButtonSize = 'default' | 'compact';

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  /** Shown as the tooltip, and as the explanation when the button is disabled. */
  disabledReason?: string;
  ref?: Ref<HTMLButtonElement>;
  children: ReactNode;
}

export function Button({
  variant = 'secondary',
  size = 'default',
  disabledReason,
  className,
  children,
  title,
  type = 'button',
  disabled = false,
  'aria-describedby': ariaDescribedBy,
  ...rest
}: ButtonProps): ReactElement {
  const classes = className === undefined ? 'button' : `button ${className}`;
  const reasonId = useId();
  const explain = disabled && disabledReason !== undefined;

  const button = (
    <button
      {...rest}
      type={type}
      className={classes}
      data-variant={variant}
      data-size={size}
      disabled={disabled}
      title={title ?? (disabled ? disabledReason : undefined)}
      aria-describedby={explain ? reasonId : ariaDescribedBy}
    >
      {children}
    </button>
  );

  if (!explain) {
    return button;
  }

  return (
    <span className="control-wrap" title={disabledReason}>
      {button}
      <span className="sr-only" id={reasonId}>
        {disabledReason}
      </span>
    </span>
  );
}
