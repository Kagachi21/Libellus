/**
 * The application root: one route, two screens, six overlays.
 *
 * Exactly one of `HomeScreen` or `ShellLayout` is mounted at a time, chosen by the
 * presence of a session. There is no "workspace with nothing open" state, because
 * a workspace with no document is just the front door with extra chrome.
 *
 * The global key handler owns only the bindings that work anywhere in the app —
 * open, save, save-a-copy, palette, shortcut sheet, undo and redo. Page navigation
 * and zoom belong to the viewer's handler, which knows the scroll container.
 *
 * All six overlays live above both screens, so a toast raised by an open failure
 * survives the transition back to Home.
 */

import { useEffect, useRef } from 'react';
import type { ReactElement } from 'react';

import { ConfirmDialogHost } from './components/common/ConfirmDialog';
import { ToastStack } from './components/common/Toast';
import { HomeScreen } from './components/home/HomeScreen';
import { ShellLayout } from './components/shell/ShellLayout';
import { CommandPalette } from './components/palette/CommandPalette';
import { SettingsModal } from './components/palette/SettingsModal';
import { ShortcutSheet } from './components/palette/ShortcutSheet';
import { ToolsModal } from './components/tools/ToolsModal';
import { runCommand } from './lib/commands';
import { useTheme } from './hooks/useTheme';
import { usePrefsStore } from './store/prefsStore';
import { useRecentStore } from './store/recentStore';
import { useSessionStore } from './store/sessionStore';
import { useUiStore } from './store/uiStore';

function isTyping(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))
  );
}

export default function App(): ReactElement {
  const hasSession = useSessionStore((state) => state.session !== null);
  const title = useSessionStore((state) => state.session?.title ?? null);

  const hydratePrefs = usePrefsStore((state) => state.hydrate);
  const hydrateRecents = useRecentStore((state) => state.hydrate);

  // Keeps `<html data-theme>` in step once the stored preference arrives, and
  // follows the operating system while the preference is `system`.
  useTheme();

  const hydrated = useRef(false);
  useEffect(() => {
    if (hydrated.current) {
      return;
    }
    hydrated.current = true;
    void hydratePrefs();
    void hydrateRecents();
  }, [hydratePrefs, hydrateRecents]);

  useEffect(() => {
    document.title = title === null ? 'Libellus' : `${title} — Libellus`;
  }, [title]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      const mod = event.metaKey || event.ctrlKey;
      const key = event.key.toLowerCase();
      const ui = useUiStore.getState();

      if (mod && key === 's') {
        event.preventDefault();
        runCommand(event.shiftKey ? 'saveAs' : 'save');
        return;
      }

      if (mod && key === 'o') {
        event.preventDefault();
        runCommand('open');
        return;
      }

      if (mod && key === 'k') {
        event.preventDefault();
        ui.setPaletteOpen(!ui.paletteOpen);
        return;
      }

      if ((mod && key === '/') || event.key === 'F1') {
        event.preventDefault();
        ui.setShortcutSheetOpen(true);
        return;
      }

      if (isTyping(event.target)) {
        return;
      }

      if (mod && key === 'z') {
        event.preventDefault();
        runCommand(event.shiftKey ? 'redo' : 'undo');
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, []);

  return (
    <>
      {hasSession ? <ShellLayout /> : <HomeScreen />}
      <ToastStack />
      <ConfirmDialogHost />
      <ToolsModal />
      <CommandPalette />
      <ShortcutSheet />
      <SettingsModal />
    </>
  );
}
