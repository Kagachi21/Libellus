/**
 * Settings.
 *
 * Three things and no more: theme, the default save directory, and a link to the
 * shortcut sheet. There is no account, no sync, no telemetry section, and no
 * setting that would phone home — the product makes no network requests.
 */

import { useEffect, useState } from 'react';
import type { ReactElement } from 'react';

import { open as openDialog } from '@tauri-apps/plugin-dialog';

import { FolderOpen, X } from '../../icons';
import type { ThemeName } from '../../lib/types';
import { usePrefsStore } from '../../store/prefsStore';
import { useUiStore } from '../../store/uiStore';
import { Button } from '../common/Button';
import { Field } from '../common/Field';
import { IconButton } from '../common/IconButton';

const THEMES: readonly { value: ThemeName; label: string }[] = [
  { value: 'system', label: 'System' },
  { value: 'light', label: 'Light' },
  { value: 'dark', label: 'Dark' },
];

export function SettingsModal(): ReactElement | null {
  const open = useUiStore((state) => state.settingsOpen);
  const setOpen = useUiStore((state) => state.setSettingsOpen);
  const setShortcuts = useUiStore((state) => state.setShortcutSheetOpen);

  const prefs = usePrefsStore((state) => state.prefs);
  const setTheme = usePrefsStore((state) => state.setTheme);
  const setLastSaveDir = usePrefsStore((state) => state.setLastSaveDir);

  const [directory, setDirectory] = useState(prefs.lastSaveDir ?? '');

  useEffect(() => {
    if (open) {
      setDirectory(prefs.lastSaveDir ?? '');
    }
  }, [open, prefs.lastSaveDir]);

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

  const chooseFolder = (): void => {
    void (async () => {
      try {
        const selected = await openDialog({ directory: true, multiple: false });
        if (typeof selected === 'string') {
          setDirectory(selected);
          setLastSaveDir(selected);
        }
      } catch {
        // A cancelled folder picker changes nothing.
      }
    })();
  };

  return (
    <div className="modal-backdrop" onMouseDown={() => { setOpen(false); }}>
      <div
        className="modal settings"
        role="dialog"
        aria-modal="true"
        aria-label="Settings"
        onMouseDown={(event) => {
          event.stopPropagation();
        }}
      >
        <header className="sheet__header">
          <h2 className="sheet__title">Settings</h2>
          <IconButton label="Close settings" onClick={() => { setOpen(false); }}>
            <X />
          </IconButton>
        </header>

        <div className="sheet__body">
          <section className="sheet__section">
            <h3 className="label-caps">Theme</h3>
            <div className="segmented" role="radiogroup" aria-label="Theme">
              {THEMES.map((theme) => (
                <button
                  key={theme.value}
                  type="button"
                  role="radio"
                  aria-checked={prefs.theme === theme.value}
                  className="segmented__item"
                  onClick={() => {
                    setTheme(theme.value);
                  }}
                >
                  {theme.label}
                </button>
              ))}
            </div>
          </section>

          <section className="sheet__section">
            <Field label="Default save folder" htmlFor="settings-save-dir">
              <div className="tool__inline">
                <input
                  id="settings-save-dir"
                  className="input"
                  value={directory}
                  readOnly
                  placeholder="Ask each time"
                />
                <Button variant="secondary" onClick={chooseFolder}>
                  <FolderOpen size={14} />
                  Browse
                </Button>
              </div>
            </Field>
          </section>

          <section className="sheet__section">
            <button
              type="button"
              className="link-button"
              onClick={() => {
                setOpen(false);
                setShortcuts(true);
              }}
            >
              Keyboard shortcuts
            </button>
          </section>
        </div>

        <footer className="sheet__footer">
          <Button variant="primary" onClick={() => { setOpen(false); }}>Done</Button>
        </footer>
      </div>
    </div>
  );
}
