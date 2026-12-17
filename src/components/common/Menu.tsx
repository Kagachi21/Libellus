/**
 * A popover menu anchored to its trigger.
 *
 * Three behaviours are non-negotiable and are the reason this is a component
 * rather than a `<select>`: items that are unavailable stay visible and say why,
 * Escape closes without acting, and a click anywhere else dismisses.
 *
 * The panel is absolutely positioned relative to its trigger. That is the only
 * absolutely positioned thing in the shell, and it has to be: a menu that pushes
 * the toolbar around is worse than a menu that overlaps the canvas.
 */

import { useEffect, useId, useRef, useState } from 'react';
import type { ReactElement, ReactNode } from 'react';

export interface MenuItem {
  id: string;
  label: string;
  /** A formatted shortcut, shown right-aligned. */
  hint?: string;
  /** When present the item is rendered disabled with this as its tooltip. */
  disabledReason?: string;
  onSelect: () => void;
}

export interface MenuProps {
  /** The accessible name of the trigger. */
  label: string;
  items: readonly MenuItem[];
  /** The trigger's face. */
  children: ReactNode;
}

export function Menu({ label, items, children }: MenuProps): ReactElement {
  const [open, setOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const panelId = useId();

  useEffect(() => {
    if (!open) {
      return;
    }

    const onPointerDown = (event: MouseEvent): void => {
      const container = containerRef.current;
      if (container !== null && event.target instanceof Node && !container.contains(event.target)) {
        setOpen(false);
      }
    };

    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        setOpen(false);
      }
    };

    document.addEventListener('mousedown', onPointerDown);
    document.addEventListener('keydown', onKeyDown, true);

    return () => {
      document.removeEventListener('mousedown', onPointerDown);
      document.removeEventListener('keydown', onKeyDown, true);
    };
  }, [open]);

  return (
    <div className="menu" ref={containerRef}>
      <button
        type="button"
        className="icon-button"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        title={label}
        onClick={() => {
          setOpen((current) => !current);
        }}
      >
        {children}
      </button>

      {open ? (
        <div className="menu__panel" id={panelId} role="menu">
          {items.map((item) => (
            <button
              key={item.id}
              type="button"
              role="menuitem"
              className="menu__item"
              disabled={item.disabledReason !== undefined}
              title={item.disabledReason}
              onClick={() => {
                setOpen(false);
                item.onSelect();
              }}
            >
              <span>{item.label}</span>
              {item.hint === undefined ? null : <span className="menu__hint">{item.hint}</span>}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}
