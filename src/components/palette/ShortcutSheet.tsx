/**
 * The shortcut sheet.
 *
 * Generated entirely from `SHORTCUTS` in `lib/shortcuts.ts`. There is no second
 * list here: a shortcut printed in a tooltip and one printed in this sheet are the
 * same object, so they cannot drift apart.
 */

import { useEffect } from 'react';
import type { ReactElement } from 'react';

import { X } from '../../icons';
import { formatKeys, shortcutsByCategory } from '../../lib/shortcuts';
import type { ShortcutCategory } from '../../lib/shortcuts';
import { useUiStore } from '../../store/uiStore';
import { Button } from '../common/Button';
import { IconButton } from '../common/IconButton';

const CATEGORIES: readonly ShortcutCategory[] = ['File', 'Edit', 'View', 'Search', 'Navigation'];

export function ShortcutSheet(): ReactElement | null {
  const open = useUiStore((state) => state.shortcutSheetOpen);
  const setOpen = useUiStore((state) => state.setShortcutSheetOpen);
  const setSettings = useUiStore((state) => state.setSettingsOpen);

  useEffect(() => {
    if (!open) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener('keydown', onKeyDown, true);
    return () => {
      document.removeEventListener('keydown', onKeyDown, true);
    };
  }, [open, setOpen]);

  if (!open) {
    return null;
  }

  return (
    <div className="modal-backdrop" onMouseDown={() => { setOpen(false); }}>
      <div
        className="modal sheet"
        role="dialog"
        aria-modal="true"
        aria-label="Keyboard shortcuts"
        onMouseDown={(event) => {
          event.stopPropagation();
        }}
      >
        <header className="sheet__header">
          <h2 className="sheet__title">Keyboard shortcuts</h2>
          <IconButton label="Close shortcuts" onClick={() => { setOpen(false); }}>
            <X />
          </IconButton>
        </header>

        <div className="sheet__body">
          {CATEGORIES.map((category) => {
            const bindings = shortcutsByCategory(category);
            if (bindings.length === 0) {
              return null;
            }
            return (
              <section key={category} className="sheet__section">
                <h3 className="label-caps">{category}</h3>
                <dl>
                  {bindings.map((binding) => (
                    <div className="sheet__row" key={binding.id}>
                      <dt>{binding.label}</dt>
                      <dd className="mono">{formatKeys(binding.keys)}</dd>
                    </div>
                  ))}
                </dl>
              </section>
            );
          })}
        </div>

        <footer className="sheet__footer">
          <Button variant="ghost" onClick={() => { setOpen(false); setSettings(true); }}>
            Settings
          </Button>
          <Button variant="secondary" onClick={() => { setOpen(false); }}>Close</Button>
        </footer>
      </div>
    </div>
  );
}
