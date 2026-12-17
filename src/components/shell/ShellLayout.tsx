/**
 * The workspace: three rows, one grid.
 *
 *   header   36px
 *   body     rail 240px | (toolbar 44px + viewer) | inspector 0 or 320px
 *   status   24px
 *
 * The rail and inspector widths are CSS custom properties on the body grid,
 * switched by two data attributes on the shell. That keeps the whole layout in
 * `layout.css` where it can be read in one place, instead of spreading inline
 * styles across three components.
 *
 * Below 1100px the inspector closes itself and below 900px the rail collapses,
 * because at those widths the document is the only thing worth the space.
 *
 * The viewer owns its own scroll container. This component deliberately does not
 * wrap it in another `.canvas` element: two nested scroll containers would make
 * the virtual column's offset arithmetic disagree with the element that actually
 * scrolls.
 *
 * The workspace is also a drop target, because a user who has one document open
 * and drags in another expects it to open, and a user who drags in five expects a
 * merge. The listener is switched off while a modal is open: a drop aimed at the
 * Merge tool's own file list must not open a second modal underneath it.
 */

import { useEffect } from 'react';
import type { ReactElement } from 'react';

import { useDropFiles } from '../../hooks/useDropFiles';
import { basename } from '../../lib/format';
import { openDocumentGuarded } from '../../lib/openDocument';
import { useSessionStore } from '../../store/sessionStore';
import { useUiStore } from '../../store/uiStore';
import { OrganizeGrid } from '../organize/OrganizeGrid';
import { Inspector } from './Inspector';
import { LeftRail } from './LeftRail';
import { StatusBar } from './StatusBar';
import { TitleBar } from './TitleBar';
import { Toolbar } from './Toolbar';
import { SearchBar } from '../viewer/SearchBar';
import { VirtualColumn } from '../viewer/VirtualColumn';

const INSPECTOR_COLLAPSE_BELOW = 1100;
const RAIL_COLLAPSE_BELOW = 900;

export function ShellLayout(): ReactElement {
  const railCollapsed = useUiStore((state) => state.railCollapsed);
  const inspectorOpen = useUiStore((state) => state.inspectorOpen);
  const setRailCollapsed = useUiStore((state) => state.setRailCollapsed);
  const setInspectorOpen = useUiStore((state) => state.setInspectorOpen);
  const mode = useSessionStore((state) => state.mode);

  const tools = useUiStore((state) => state.tools);
  const paletteOpen = useUiStore((state) => state.paletteOpen);
  const shortcutSheetOpen = useUiStore((state) => state.shortcutSheetOpen);
  const settingsOpen = useUiStore((state) => state.settingsOpen);
  const dialogOpen = useUiStore((state) => state.dialog !== null);
  const modalOpen = tools !== null || paletteOpen || shortcutSheetOpen || settingsOpen || dialogOpen;

  useDropFiles({
    enabled: !modalOpen,
    onDrop: (paths) => {
      const first = paths[0];
      if (first === undefined) {
        return;
      }

      if (paths.length > 1) {
        const ui = useUiStore.getState();
        ui.setMergePrefill(paths);
        ui.openTools('merge');
        return;
      }

      // Guarded: a drop onto a dirty document asks before it replaces it.
      void openDocumentGuarded(first);
    },
    onRejected: (paths) => {
      useUiStore.getState().pushToast({
        message: 'Only PDF files can be opened.',
        detail: paths.map((path) => basename(path)).join(', '),
      });
    },
  });

  useEffect(() => {
    const applyWidth = (): void => {
      const width = window.innerWidth;
      if (width < INSPECTOR_COLLAPSE_BELOW) {
        setInspectorOpen(false);
      }
      if (width < RAIL_COLLAPSE_BELOW) {
        setRailCollapsed(true);
      }
    };

    applyWidth();
    window.addEventListener('resize', applyWidth);
    return () => {
      window.removeEventListener('resize', applyWidth);
    };
  }, [setInspectorOpen, setRailCollapsed]);

  return (
    <div
      className="shell"
      data-rail={railCollapsed ? 'collapsed' : 'expanded'}
      data-inspector={inspectorOpen ? 'open' : 'closed'}
    >
      <TitleBar />

      <div className="shell__body">
        <LeftRail />

        <div className="shell__main">
          <Toolbar />
          {mode === 'organize' ? null : <SearchBar />}
          {mode === 'organize' ? <OrganizeGrid /> : <VirtualColumn />}
        </div>

        {inspectorOpen ? <Inspector /> : null}
      </div>

      <StatusBar />
    </div>
  );
}
