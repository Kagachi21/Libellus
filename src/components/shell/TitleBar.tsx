/**
 * The 36px title bar.
 *
 * Left: the way back, the file name, and three simultaneous dirty signals — a
 * dot, the word "Unsaved" and the accent Save button in the toolbar. None of them
 * relies on colour alone, because a colour signal disappears for a user who
 * cannot see it.
 *
 * Centre: the mode switch. Both segments are live now; Organize is no longer a
 * placeholder. Right: the command palette, the shortcut sheet and the theme.
 */

import type { ReactElement } from 'react';

import { ChevronLeft, Command, Keyboard, Monitor, Moon, Sun } from '../../icons';
import { useTheme } from '../../hooks/useTheme';
import { runCommand } from '../../lib/commands';
import { shortcutFor } from '../../lib/shortcuts';
import { selectDirty, useSessionStore } from '../../store/sessionStore';
import { useUiStore } from '../../store/uiStore';
import { IconButton } from '../common/IconButton';

/** The palette binding comes from the one shortcut table. */
const PALETTE_HINT = shortcutFor('palette');

export function TitleBar(): ReactElement {
  const session = useSessionStore((state) => state.session);
  const dirty = useSessionStore(selectDirty);
  const mode = useSessionStore((state) => state.mode);
  const close = useSessionStore((state) => state.close);
  const requestConfirm = useUiStore((state) => state.requestConfirm);

  const { preference, cycle } = useTheme();

  const themeLabel =
    preference === 'system' ? 'Theme: follow the system' : `Theme: ${preference}`;
  const themeIcon =
    preference === 'light' ? <Sun /> : preference === 'dark' ? <Moon /> : <Monitor />;

  const goHome = (): void => {
    if (!dirty) {
      close();
      return;
    }

    requestConfirm({
      title: 'Discard unsaved changes?',
      body: `${session === null ? 'This document' : session.title} has changes that have not been saved.`,
      confirmLabel: 'Discard',
      cancelLabel: 'Keep editing',
      tone: 'danger',
      onConfirm: () => {
        close();
      },
    });
  };

  return (
    <header className="titlebar">
      <div className="titlebar__left">
        <IconButton label="Back to documents" onClick={goHome}>
          <ChevronLeft />
        </IconButton>

        <h1 className="titlebar__title">
          {session === null ? 'Libellus' : session.title}
          {dirty ? (
            <span className="titlebar__dirty" role="img" aria-label="Unsaved changes" />
          ) : null}
          <span className="titlebar__suffix"> — Libellus</span>
        </h1>

        {dirty ? <span className="titlebar__unsaved">Unsaved</span> : null}
      </div>

      <div className="titlebar__center">
        <div className="segmented" role="group" aria-label="Workspace mode">
          <button
            type="button"
            className="segmented__item"
            aria-pressed={mode === 'pages'}
            onClick={() => {
              runCommand('modePages');
            }}
          >
            Pages
          </button>
          <button
            type="button"
            className="segmented__item"
            aria-pressed={mode === 'organize'}
            onClick={() => {
              runCommand('modeOrganize');
            }}
          >
            Organize
          </button>
        </div>
      </div>

      <div className="titlebar__right">
        <span className="titlebar__hint">{PALETTE_HINT}</span>
        <IconButton
          label="Command palette"
          shortcut={PALETTE_HINT}
          onClick={() => {
            useUiStore.getState().setPaletteOpen(true);
          }}
        >
          <Command />
        </IconButton>
        <IconButton
          label="Keyboard shortcuts"
          onClick={() => {
            useUiStore.getState().setShortcutSheetOpen(true);
          }}
        >
          <Keyboard />
        </IconButton>
        <IconButton label={themeLabel} onClick={cycle}>
          {themeIcon}
        </IconButton>
      </div>
    </header>
  );
}
