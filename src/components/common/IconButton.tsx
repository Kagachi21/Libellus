/**
 * A button whose face is an icon.
 *
 * The accessible name is a required prop, not an optional one, because an icon
 * alone carries no meaning to a screen reader and usually none to a new user
 * either. The tooltip composes that name with the shortcut, so a control can never
 * advertise a key that is not bound in `shortcuts.ts`.
 *
 * The reason slot works exactly as it does on `Button`: a disabled icon button
 * never shows its own `title`, so a disabled control with a reason is wrapped in
 * a `<span class="control-wrap">` that holds the hover and the tooltip, and the
 * reason is mirrored into a visually hidden node for `aria-describedby`.
 */

import { useId } from 'react';
import type { ButtonHTMLAttributes, ReactElement, ReactNode, Ref } from 'react';

export interface IconButtonProps
  extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'children' | 'aria-label'> {
  /** The accessible name. */
  label: string;
  /** A formatted shortcut, from `shortcutFor`. */
  shortcut?: string;
  size?: 'default' | 'large';
  /** Renders `aria-pressed` for toggle controls. */
  pressed?: boolean;
  disabledReason?: string;
  ref?: Ref<HTMLButtonElement>;
  children: ReactNode;
}

export function IconButton({
  label,
  shortcut,
  size = 'default',
  pressed,
  disabledReason,
  className,
  children,
  title,
  type = 'button',
  disabled = false,
  'aria-describedby': ariaDescribedBy,
  ...rest
}: IconButtonProps): ReactElement {
  const classes = className === undefined ? 'icon-button' : `icon-button ${className}`;
  const reasonId = useId();
  const explain = disabled && disabledReason !== undefined;

  const tooltip =
    disabledReason ?? title ?? (shortcut === undefined ? label : `${label} (${shortcut})`);

  const button = (
    <button
      {...rest}
      type={type}
      className={classes}
      data-size={size}
      disabled={disabled}
      aria-label={label}
      aria-pressed={pressed}
      title={tooltip}
      aria-describedby={explain ? reasonId : ariaDescribedBy}
    >
      {children}
    </button>
  );

  if (!explain) {
    return button;
  }

  return (
    <span className="control-wrap" title={tooltip}>
      {button}
      <span className="sr-only" id={reasonId}>
        {disabledReason}
      </span>
    </span>
  );
}
