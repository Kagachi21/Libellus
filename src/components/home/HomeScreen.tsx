/**
 * The front door.
 *
 * One headline, one line of reassurance, one drop target, then what you were
 * working on. No eyebrow text above the headline, no illustration, no feature
 * list: a person who opens this window has one intention and the screen should not
 * make them read before they can act on it.
 *
 * Opening a document is almost the only thing this screen does. The exception is
 * a drop of several files: that is a merge request, and refusing it with a toast
 * telling the user the feature "is not part of this build" would be a lie. One
 * file opens; more than one is handed to the Merge tool, already loaded.
 *
 * A cancelled dialog is silence, not an error — the user changed their mind, which
 * is not a failure.
 */

import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { useEffect, useState } from 'react';
import type { ReactElement } from 'react';

import { Monitor, Moon, Settings, Sun } from '../../icons';
import { useDropFiles } from '../../hooks/useDropFiles';
import { useTheme } from '../../hooks/useTheme';
import { basename, dirname } from '../../lib/format';
import { normaliseError, reveal_in_folder } from '../../lib/ipc';
import { openDocumentGuarded } from '../../lib/openDocument';
import type { RecentsEntry } from '../../lib/types';
import { usePrefsStore } from '../../store/prefsStore';
import { useRecentStore } from '../../store/recentStore';
import { useSessionStore } from '../../store/sessionStore';
import { useUiStore } from '../../store/uiStore';
import { ErrorPanel } from '../common/ErrorPanel';
import { IconButton } from '../common/IconButton';
import { DropZone } from './DropZone';
import { RecentList } from './RecentList';

const VERSION = '0.1.0';
const CLOCK_TICK_MS = 60_000;

export function HomeScreen(): ReactElement {
  const entries = useRecentStore((state) => state.entries);
  const removeRecent = useRecentStore((state) => state.remove);
  const opening = useSessionStore((state) => state.opening);
  const lastError = useSessionStore((state) => state.lastError);
  const setError = useSessionStore((state) => state.setError);
  const pushToast = useUiStore((state) => state.pushToast);
  const setMergePrefill = useUiStore((state) => state.setMergePrefill);
  const openTools = useUiStore((state) => state.openTools);
  const lastOpenDir = usePrefsStore((state) => state.prefs.lastOpenDir);
  const setLastOpenDir = usePrefsStore((state) => state.setLastOpenDir);
  const { preference, cycle } = useTheme();

  // One clock for the whole list, refreshed on a minute boundary rather than on
  // every render.
  const [nowMs, setNowMs] = useState<number>(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => {
      setNowMs(Date.now());
    }, CLOCK_TICK_MS);
    return () => {
      window.clearInterval(timer);
    };
  }, []);

  /** The open dialog, narrowed to "a path" or "the user changed their mind". */
  const pickPdf = async (): Promise<string | null> => {
    try {
      const selection = await openFileDialog({
        multiple: false,
        directory: false,
        filters: [{ name: 'PDF', extensions: ['pdf'] }],
        defaultPath: lastOpenDir ?? undefined,
      });

      // Cancel resolves to null; anything that is not a path is a cancel.
      return typeof selection === 'string' ? selection : null;
    } catch (error) {
      pushToast({ message: normaliseError(error).message });
      return null;
    }
  };

  const openDocument = async (path: string): Promise<boolean> => {
    // The outcome is read from the store rather than returned, because a guard
    // dialog may defer the open past this call. On this screen there is no
    // session to lose, so the guard never fires here — but the call site stays
    // identical to the two that can.
    const before = useSessionStore.getState().session?.id ?? null;
    await openDocumentGuarded(path);
    const after = useSessionStore.getState().session?.id ?? null;

    if (after === null || after === before) {
      return false;
    }

    const directory = dirname(path);
    if (directory !== '') {
      setLastOpenDir(directory);
    }
    return true;
  };

  const browse = async (): Promise<void> => {
    const path = await pickPdf();
    if (path === null) {
      return;
    }
    await openDocument(path);
  };

  const { dragging } = useDropFiles({
    onDrop: (paths) => {
      const first = paths[0];
      if (first === undefined) {
        return;
      }

      // Several files at once is a merge, not five competing open attempts. The
      // list goes to the store; the Merge tool probes each path on mount.
      if (paths.length > 1) {
        setMergePrefill(paths);
        openTools('merge');
        return;
      }

      void openDocument(first);
    },
    onRejected: (paths) => {
      pushToast({
        message: 'Only PDF files can be opened.',
        detail: paths.map((path) => basename(path)).join(', '),
      });
    },
  });

  const handleReveal = (entry: RecentsEntry): void => {
    void reveal_in_folder(entry.path).catch((error: unknown) => {
      pushToast({ message: normaliseError(error).message, detail: entry.path });
    });
  };

  const handleRemove = (entry: RecentsEntry): void => {
    void removeRecent(entry.path);
  };

  const handleLocate = async (entry: RecentsEntry): Promise<void> => {
    const path = await pickPdf();
    if (path === null) {
      return;
    }
    const opened = await openDocument(path);
    if (opened) {
      await removeRecent(entry.path);
    }
  };

  const themeLabel =
    preference === 'system' ? 'Theme: follow the system' : `Theme: ${preference}`;
  const themeIcon =
    preference === 'light' ? <Sun /> : preference === 'dark' ? <Moon /> : <Monitor />;

  return (
    <div className="home">
      <header className="home__header">
        <span className="home__brand">Libellus</span>
        <span className="home__divider" aria-hidden="true" />
        <span className="home__tagline">PDF workspace</span>

        <div className="home__header-actions">
          <IconButton label={themeLabel} onClick={cycle}>
            {themeIcon}
          </IconButton>
          <IconButton
            label="Settings"
            onClick={() => {
              useUiStore.getState().setSettingsOpen(true);
            }}
          >
            <Settings />
          </IconButton>
        </div>
      </header>

      <div className="home__main">
        <div className="home__content">
          <h1 className="home__headline">Open a document.</h1>
          <p className="home__subline">Everything stays on this machine.</p>

          <DropZone dragging={dragging} onBrowse={() => void browse()} />

          {opening ? (
            <p className="home__status" role="status">
              Opening…
            </p>
          ) : null}

          {lastError === null ? null : (
            <div className="home__error">
              <ErrorPanel
                error={lastError}
                primaryLabel="Open another file"
                onPrimary={() => void browse()}
                secondaryLabel="Dismiss"
                onSecondary={() => {
                  setError(null);
                }}
              />
            </div>
          )}

          <section className="recent" aria-label="Recent documents">
            <div className="recent__header">
              <h2 className="label-caps">Recent</h2>
            </div>

            <RecentList
              entries={entries}
              nowMs={nowMs}
              onOpen={(entry) => void openDocument(entry.path)}
              onReveal={handleReveal}
              onRemove={handleRemove}
              onLocate={(entry) => void handleLocate(entry)}
            />
          </section>
        </div>
      </div>

      <footer className="home__footer">
        <span className="home__version">Libellus {VERSION}</span>
        <span>Offline. No account, no telemetry.</span>
      </footer>
    </div>
  );
}
