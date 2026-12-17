/**
 * The icon set. Hand-drawn on a 16px grid, one stroke width, one cap style.
 *
 * Every glyph is `fill="none"` with `stroke="currentColor"` so an icon inherits
 * the colour of the control it sits in and never needs a colour prop. Sizes are
 * the only thing a caller may change.
 *
 * Icons are decorative by default (`aria-hidden`); pass `title` only when the
 * glyph is the sole carrier of meaning, which is rare — an icon button should
 * carry its accessible name, not its icon.
 */

import type { ReactElement, ReactNode } from 'react';

export interface IconProps {
  size?: number;
  className?: string;
  title?: string;
}

function Glyph({
  size = 16,
  className,
  title,
  children,
}: IconProps & { children: ReactNode }): ReactElement {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      focusable="false"
      aria-hidden={title === undefined ? true : undefined}
      role={title === undefined ? undefined : 'img'}
    >
      {title === undefined ? null : <title>{title}</title>}
      {children}
    </svg>
  );
}

export function ChevronDown(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M4 6.5 8 10.5 12 6.5" />
    </Glyph>
  );
}

export function ChevronUp(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M4 9.5 8 5.5 12 9.5" />
    </Glyph>
  );
}

export function ChevronLeft(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M10 3.5 5.5 8 10 12.5" />
    </Glyph>
  );
}

export function ChevronRight(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M6 3.5 10.5 8 6 12.5" />
    </Glyph>
  );
}

export function Keyboard(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M2.5 4.5h11v7h-11z" />
      <path d="M4 6.5h.01M6 6.5h.01M8 6.5h.01M10 6.5h.01M12 6.5h.01M4 8.5h.01M6 8.5h.01M8 8.5h.01" />
      <path d="M4 10.5h8" />
    </Glyph>
  );
}

export function X(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M4.5 4.5 11.5 11.5M11.5 4.5 4.5 11.5" />
    </Glyph>
  );
}

export function Plus(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M8 3.5v9M3.5 8h9" />
    </Glyph>
  );
}

export function Minus(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M3.5 8h9" />
    </Glyph>
  );
}

export function FolderOpen(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M2.5 12.5V5.5a1 1 0 0 1 1-1h3.2l1.3 1.5h4.5a1 1 0 0 1 1 1v1.3" />
      <path d="M2.5 12.5 3.8 7.6a1 1 0 0 1 1-.7h9.1a1 1 0 0 1 1 1.2l-1 4.4z" />
    </Glyph>
  );
}

export function FileText(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M9 2.5H4.5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h7a1 1 0 0 0 1-1V6z" />
      <path d="M9 2.5V6h3.5" />
      <path d="M5.5 8.5h5M5.5 11h3.5" />
    </Glyph>
  );
}

export function Sun(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M8 10.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z" />
      <path d="M8 1.5v1.6M8 12.9v1.6M1.5 8h1.6M12.9 8h1.6" />
      <path d="M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M12.6 3.4l-1.1 1.1M4.5 11.5l-1.1 1.1" />
    </Glyph>
  );
}

export function Moon(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M12.5 9.6A5 5 0 0 1 6.4 3.5 5 5 0 1 0 12.5 9.6z" />
    </Glyph>
  );
}

export function Monitor(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M2.5 3.5h11v7h-11z" />
      <path d="M6 13h4M8 10.5V13" />
    </Glyph>
  );
}

export function Search(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M7 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8z" />
      <path d="M10 10 13.5 13.5" />
    </Glyph>
  );
}

export function Settings(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M2.5 5.5h11M2.5 10.5h11" />
      <path d="M6 4a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z" />
      <path d="M10 9a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z" />
    </Glyph>
  );
}

export function Command(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M6 6h4v4H6z" />
      <path d="M6 6V4.5A1.5 1.5 0 1 0 4.5 6H6" />
      <path d="M10 6h1.5A1.5 1.5 0 1 0 10 4.5V6" />
      <path d="M10 10v1.5A1.5 1.5 0 1 0 11.5 10H10" />
      <path d="M6 10H4.5A1.5 1.5 0 1 0 6 11.5V10" />
    </Glyph>
  );
}

export function RotateCw(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M12.5 8A4.5 4.5 0 1 1 9.4 3.7" />
      <path d="M12.5 3.2v2.6h-2.6" />
    </Glyph>
  );
}

export function RotateCcw(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M3.5 8A4.5 4.5 0 1 0 6.6 3.7" />
      <path d="M3.5 3.2v2.6h2.6" />
    </Glyph>
  );
}

export function Trash(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M3.5 5.5h9" />
      <path d="M6.5 5.5V3.5h3v2" />
      <path d="M5 5.5l.6 7.5h4.8l.6-7.5" />
      <path d="M7 8v3M9 8v3" />
    </Glyph>
  );
}

export function Copy(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M6 6h6.5v7.5H6z" />
      <path d="M10 6V3.5H3.5V11H6" />
    </Glyph>
  );
}

export function Download(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M8 3v7" />
      <path d="M5 7.5 8 10.5 11 7.5" />
      <path d="M3.5 12.5h9" />
    </Glyph>
  );
}

export function Upload(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M8 10.5v-7" />
      <path d="M5 6 8 3 11 6" />
      <path d="M3.5 12.5h9" />
    </Glyph>
  );
}

export function Merge(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M2.5 4.5h3l3 3.5" />
      <path d="M2.5 11.5h3l3-3.5" />
      <path d="M8.5 8h5" />
      <path d="M11 5.5 13.5 8 11 10.5" />
    </Glyph>
  );
}

export function Split(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M8 2.5v4" />
      <path d="M8 6.5 4.5 9.5M8 6.5l3.5 3" />
      <path d="M3 9.5h3M10 9.5h3" />
    </Glyph>
  );
}

export function Compress(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M3.5 8h9" />
      <path d="M8 2.5v3" />
      <path d="M6.5 4 8 5.5 9.5 4" />
      <path d="M8 13.5v-3" />
      <path d="M6.5 12 8 10.5 9.5 12" />
    </Glyph>
  );
}

export function Info(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12z" />
      <path d="M8 7.5v3.5" />
      <circle cx="8" cy="5.5" r="0.6" fill="currentColor" stroke="none" />
    </Glyph>
  );
}

export function Alert(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M8 2.5 14 13H2z" />
      <path d="M8 6.5v3.5" />
      <circle cx="8" cy="11.4" r="0.6" fill="currentColor" stroke="none" />
    </Glyph>
  );
}

export function Check(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M3.5 8.5 6.5 11.5 12.5 4.5" />
    </Glyph>
  );
}

export function PanelRight(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M2.5 3.5h11v9h-11z" />
      <path d="M10 3.5v9" />
    </Glyph>
  );
}

export function PanelLeft(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M2.5 3.5h11v9h-11z" />
      <path d="M6 3.5v9" />
    </Glyph>
  );
}

export function LayoutGrid(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M2.5 2.5h4.5v4.5H2.5z" />
      <path d="M9 2.5h4.5v4.5H9z" />
      <path d="M2.5 9h4.5v4.5H2.5z" />
      <path d="M9 9h4.5v4.5H9z" />
    </Glyph>
  );
}

export function MoreHorizontal(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <circle cx="3.5" cy="8" r="0.75" fill="currentColor" stroke="none" />
      <circle cx="8" cy="8" r="0.75" fill="currentColor" stroke="none" />
      <circle cx="12.5" cy="8" r="0.75" fill="currentColor" stroke="none" />
    </Glyph>
  );
}

export function ChevronUp(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M4 9.5 8 5.5 12 9.5" />
    </Glyph>
  );
}

export function Keyboard(props: IconProps): ReactElement {
  return (
    <Glyph {...props}>
      <path d="M1.5 4.5h13v7h-13z" />
      <path d="M3.5 6.5h.01M5.5 6.5h.01M7.5 6.5h.01M9.5 6.5h.01M11.5 6.5h.01M3.5 8.5h.01M5.5 8.5h.01M7.5 8.5h.01" />
      <path d="M3.5 10.5h9" />
    </Glyph>
  );
}
