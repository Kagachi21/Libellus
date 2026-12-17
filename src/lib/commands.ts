/**
 * The command registry.
 *
 * One table, one `run` per command. The palette, the toolbar, the modal and the
 * keyboard all call `runCommand(id)`; there is no second destructive path hidden
 * in a component. A shortcut string in this file is a reference to `shortcuts.ts`,
 * never a literal repeated in a control.
 *
 * Commands are built at call time, not at module load: availability depends on
 * whether a document is open and whether pages are selected, and a stale table
 * would show a "Rotate" command as available when nothing is selected.
 */

import { open as openDialog } from '@tauri-apps/plugin-dialog';

import { basename, formatSelection, formatZoom, stemOf } from './format';
import { openDocumentGuarded } from './openDocument';
import * as planOps from './plan';
import { shortcutFor } from './shortcuts';
import type { PageEntry } from './types';
import { useSearchStore } from '../store/searchStore';
import { selectDirty, useSessionStore } from '../store/sessionStore';
import { useUiStore } from '../store/uiStore';

export interface CommandDef {
  id: string;
  label: string;
  category: 'File' | 'Edit' | 'View' | 'Tools' | 'Help';
  aliases: string[];
  /** Formatted for the platform. Empty when unbound. */
  shortcut: string;
  /** Key mapped to an icon by the palette; no component invents its own glyph. */
  icon: string;
  available: boolean;
  reason?: string;
  run: () => void | Promise<void>;
}

function openDocument(): void {
  void (async () => {
    try {
      const selected = await openDialog({
        multiple: false,
        directory: false,
        filters: [{ name: 'PDF', extensions: ['pdf'] }],
      });
      if (typeof selected === 'string') {
        // The guard, not `openPath`, so an unsaved document is never replaced
        // without the user choosing what happens to it.
        await openDocumentGuarded(selected);
      }
    } catch {
      // A cancelled or failed dialog changes nothing.
    }
  })();
}

/** Moves the selected pages one slot; Alt+Arrow uses this same function. */
export function moveSelected(delta: 1 | -1): void {
  const state = useSessionStore.getState();
  const session = state.session;
  if (session === null || state.selection.length === 0) {
    return;
  }
  const next = planOps.movePages(session.pages, state.selection, delta);
  if (next !== session.pages) {
    state.commit('Move pages', next);
  }
}

/** Delete follows a different rule above ten pages, and never empties the plan. */
function deleteSelected(): void {
  const state = useSessionStore.getState();
  const session = state.session;
  if (session === null || state.selection.length === 0) {
    return;
  }

  if (state.selection.length >= session.pages.length) {
    useUiStore.getState().pushToast({ message: 'A document must keep at least one page.' });
    return;
  }

  const perform = (): void => {
    const count = state.selection.length;
    state.commit('Delete pages', planOps.deletePages(session.pages, state.selection));
    useUiStore.getState().pushToast(
      {
        message: `${formatSelection(count)} deleted.`,
        action: {
          label: 'Undo',
          run: () => {
            useSessionStore.getState().undo();
          },
        },
      },
      8000,
    );
  };

  if (state.selection.length >= 10) {
    useUiStore.getState().requestConfirm({
      title: `Delete ${state.selection.length} pages?`,
      body: 'The pages will be removed from this document. The original file is not changed until you save.',
      confirmLabel: 'Delete pages',
      cancelLabel: 'Keep pages',
      tone: 'danger',
      onConfirm: perform,
    });
    return;
  }

  perform();
}

/** Extract starts a new unsaved session; the original is never touched. */
function extractSelected(): void {
  const state = useSessionStore.getState();
  const session = state.session;
  if (session === null || state.selection.length === 0) {
    return;
  }

  const pages = planOps.extractSubset(session.pages, state.selection);
  if (pages.length === 0) {
    return;
  }

  const usedKeys = new Set(pages.map((page) => page.sourceKey));
  const sources = session.sources.filter((source) => usedKeys.has(source.key));
  const first = session.pages.findIndex((page) => page.uid === state.selection[0]) + 1;
  const last = session.pages.findIndex((page) => page.uid === state.selection[state.selection.length - 1]) + 1;
  const stem = stemOf(basename(session.title));

  state.createFromPlan(
    sources,
    pages,
    { ...session.metadata, keywords: [...session.metadata.keywords] },
    `${stem} - pages ${first}-${last}.pdf`,
  );
}

/** Builds the live table from current session and UI state. */
export function getCommands(): CommandDef[] {
  const sessionState = useSessionStore.getState();
  const ui = useUiStore.getState();
  const session = sessionState.session;
  const hasDocument = session !== null;
  const inOrganize = hasDocument && sessionState.mode === 'organize';
  const selected = sessionState.selection;
  const dirty = selectDirty(sessionState);
  const selectionReason = inOrganize
    ? 'Select at least one page in Organize.'
    : 'Switch to Organize to edit pages.';

  const choosePages = (
    transform: (pages: readonly PageEntry[]) => PageEntry[],
    label: string,
  ): void => {
    if (session === null || selected.length === 0) {
      return;
    }
    sessionState.commit(label, transform(session.pages));
  };

  return [
    {
      id: 'open',
      label: 'Open a document',
      category: 'File',
      aliases: ['open file', 'browse', 'import'],
      shortcut: shortcutFor('open'),
      icon: 'plus',
      available: true,
      run: openDocument,
    },
    {
      id: 'save',
      label: dirty ? 'Save changes' : 'Save',
      category: 'File',
      aliases: ['save document', 'write'],
      shortcut: shortcutFor('save'),
      icon: 'save',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        void sessionState.save();
      },
    },
    {
      id: 'saveAs',
      label: 'Save a copy…',
      category: 'File',
      aliases: ['save as', 'duplicate file'],
      shortcut: shortcutFor('saveAs'),
      icon: 'copy',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        void sessionState.saveAs();
      },
    },
    {
      id: 'find',
      label: 'Find in document',
      category: 'Edit',
      aliases: ['search', 'locate text'],
      shortcut: shortcutFor('find'),
      icon: 'search',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        useUiStore.getState().setPaletteOpen(false);
        useSearchStore.getState().openBar();
      },
    },
    {
      id: 'goToPage',
      label: 'Go to page',
      category: 'View',
      aliases: ['jump', 'page number'],
      shortcut: shortcutFor('pageJump'),
      icon: 'file',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        ui.setPaletteOpen(false);
        ui.requestScroll(Math.max(0, sessionState.currentPage - 1));
      },
    },
    {
      id: 'fitWidth',
      label: 'Fit width',
      category: 'View',
      aliases: ['zoom fit width'],
      shortcut: shortcutFor('fitWidth'),
      icon: 'fit',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => sessionState.setFit('width'),
    },
    {
      id: 'fitPage',
      label: 'Fit page',
      category: 'View',
      aliases: ['zoom fit page'],
      shortcut: shortcutFor('fitPage'),
      icon: 'fit',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => sessionState.setFit('page'),
    },
    {
      id: 'actualSize',
      label: `Actual size (${formatZoom(1)})`,
      category: 'View',
      aliases: ['100 percent', 'reset zoom'],
      shortcut: shortcutFor('actualSize'),
      icon: 'fit',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => sessionState.setZoom(1),
    },
    {
      id: 'zoomIn',
      label: 'Zoom in',
      category: 'View',
      aliases: ['larger', 'increase zoom'],
      shortcut: shortcutFor('zoomIn'),
      icon: 'plus',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => sessionState.zoomIn(),
    },
    {
      id: 'zoomOut',
      label: 'Zoom out',
      category: 'View',
      aliases: ['smaller', 'decrease zoom'],
      shortcut: shortcutFor('zoomOut'),
      icon: 'minus',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => sessionState.zoomOut(),
    },
    {
      id: 'modeOrganize',
      label: 'Organize pages',
      category: 'Edit',
      aliases: ['organize', 'edit pages', 'reorder'],
      shortcut: shortcutFor('organize'),
      icon: 'layout',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        sessionState.setMode('organize');
        sessionState.clearSelection();
      },
    },
    {
      id: 'modePages',
      label: 'Read pages',
      category: 'View',
      aliases: ['pages mode', 'viewer'],
      shortcut: '',
      icon: 'file',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        sessionState.clearSelection();
        sessionState.setMode('pages');
      },
    },
    {
      id: 'moveUp',
      label: 'Move pages up',
      category: 'Edit',
      aliases: ['reorder up', 'alt up'],
      shortcut: shortcutFor('moveUp'),
      icon: 'layout',
      available: inOrganize && selected.length > 0,
      reason: selectionReason,
      run: () => moveSelected(-1),
    },
    {
      id: 'moveDown',
      label: 'Move pages down',
      category: 'Edit',
      aliases: ['reorder down', 'alt down'],
      shortcut: shortcutFor('moveDown'),
      icon: 'layout',
      available: inOrganize && selected.length > 0,
      reason: selectionReason,
      run: () => moveSelected(1),
    },
    {
      id: 'selectAll',
      label: 'Select all pages',
      category: 'Edit',
      aliases: ['select every page', 'mod a'],
      shortcut: '',
      icon: 'layout',
      available: inOrganize,
      reason: 'Switch to Organize to select pages.',
      run: () => sessionState.selectAll(),
    },
    {
      id: 'clearSelection',
      label: 'Clear selection',
      category: 'Edit',
      aliases: ['deselect'],
      shortcut: '',
      icon: 'x',
      available: inOrganize && selected.length > 0,
      reason: 'Nothing is selected.',
      run: () => sessionState.clearSelection(),
    },
    {
      id: 'undo',
      label: 'Undo page change',
      category: 'Edit',
      aliases: ['revert'],
      shortcut: shortcutFor('undo'),
      icon: 'undo',
      available: hasDocument && sessionState.session !== null && sessionState.session.undo.length > 0,
      reason: 'Nothing to undo.',
      run: () => sessionState.undo(),
    },
    {
      id: 'redo',
      label: 'Redo page change',
      category: 'Edit',
      aliases: ['repeat'],
      shortcut: shortcutFor('redo'),
      icon: 'redo',
      available: hasDocument && sessionState.session !== null && sessionState.session.redo.length > 0,
      reason: 'Nothing to redo.',
      run: () => sessionState.redo(),
    },
    {
      id: 'rotateCW',
      label: 'Rotate clockwise',
      category: 'Edit',
      aliases: ['rotate right', 'cw'],
      shortcut: '',
      icon: 'rotate',
      available: selected.length > 0 && inOrganize,
      reason: selectionReason,
      run: () => choosePages((pages) => planOps.rotatePages(pages, selected, 90), 'Rotate clockwise'),
    },
    {
      id: 'rotateCCW',
      label: 'Rotate counter-clockwise',
      category: 'Edit',
      aliases: ['rotate left', 'ccw'],
      shortcut: '',
      icon: 'rotate',
      available: selected.length > 0 && inOrganize,
      reason: selectionReason,
      run: () => choosePages((pages) => planOps.rotatePages(pages, selected, -90), 'Rotate counter-clockwise'),
    },
    {
      id: 'duplicate',
      label: 'Duplicate pages',
      category: 'Edit',
      aliases: ['copy pages', 'clone'],
      shortcut: '',
      icon: 'copy',
      available: selected.length > 0 && inOrganize,
      reason: selectionReason,
      run: () => choosePages((pages) => planOps.duplicatePages(pages, selected), 'Duplicate pages'),
    },
    {
      id: 'deletePages',
      label: 'Delete pages',
      category: 'Edit',
      aliases: ['remove pages'],
      shortcut: '',
      icon: 'trash',
      available: selected.length > 0 && inOrganize,
      reason: selectionReason,
      run: deleteSelected,
    },
    {
      id: 'extract',
      label: 'Extract selection…',
      category: 'File',
      aliases: ['export pages', 'subset'],
      shortcut: '',
      icon: 'split',
      available: selected.length > 0 && inOrganize,
      reason: selectionReason,
      run: extractSelected,
    },
    {
      id: 'merge',
      label: 'Merge documents…',
      category: 'Tools',
      aliases: ['combine', 'join'],
      shortcut: '',
      icon: 'merge',
      available: true,
      run: () => {
        ui.openTools('merge');
      },
    },
    {
      id: 'split',
      label: 'Split document…',
      category: 'Tools',
      aliases: ['ranges', 'separate'],
      shortcut: '',
      icon: 'split',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        ui.openTools('split');
      },
    },
    {
      id: 'compress',
      label: 'Compress document…',
      category: 'Tools',
      aliases: ['optimise', 'smaller file'],
      shortcut: '',
      icon: 'compress',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        ui.openTools('compress');
      },
    },
    {
      id: 'metadata',
      label: 'Edit metadata…',
      category: 'Tools',
      aliases: ['properties', 'title author'],
      shortcut: '',
      icon: 'info',
      available: hasDocument,
      reason: 'Open a document first.',
      run: () => {
        ui.openTools('metadata');
      },
    },
    {
      id: 'shortcuts',
      label: 'Keyboard shortcuts',
      category: 'Help',
      aliases: ['keys', 'bindings', 'help'],
      shortcut: shortcutFor('shortcuts'),
      icon: 'keyboard',
      available: true,
      run: () => ui.setShortcutSheetOpen(true),
    },
    {
      id: 'settings',
      label: 'Settings',
      category: 'Help',
      aliases: ['preferences', 'theme'],
      shortcut: shortcutFor('settings'),
      icon: 'settings',
      available: true,
      run: () => ui.setSettingsOpen(true),
    },
  ];
}

/** Runs a command by id. Unavailable commands do nothing and explain why. */
export function runCommand(id: string): void {
  const command = getCommands().find((entry) => entry.id === id);
  if (command === undefined) {
    return;
  }
  if (!command.available) {
    useUiStore.getState().pushToast({ message: command.reason ?? 'Not available.' });
    return;
  }
  void command.run();
}

/**
 * Subsequence fuzzy match over the label and aliases.
 *
 * `spdoc` matches "Split document" because every letter appears in order.
 * The score is the length of the shortest span that contains the match, so a
 * tight match ranks above a scattered one.
 */
function fuzzyScore(haystack: string, needle: string): number | null {
  const target = haystack.toLowerCase();
  const query = needle.toLowerCase().trim();
  if (query === '') {
    return 0;
  }

  let cursor = 0;
  let first = -1;

  for (const character of query) {
    if (character === ' ') {
      continue;
    }
    const found = target.indexOf(character, cursor);
    if (found === -1) {
      return null;
    }
    if (first === -1) {
      first = found;
    }
    cursor = found + 1;
  }

  return cursor - first;
}

/** The visible rows for a palette query, best match first. */
export function filterCommands(query: string): CommandDef[] {
  return getCommands()
    .map((command) => ({
      command,
      score: Math.min(
        fuzzyScore(command.label, query) ?? Number.MAX_SAFE_INTEGER,
        ...command.aliases.map((alias) => fuzzyScore(alias, query) ?? Number.MAX_SAFE_INTEGER),
      ),
    }))
    .filter((entry) => entry.score !== Number.MAX_SAFE_INTEGER)
    .sort((left, right) => left.score - right.score)
    .map((entry) => entry.command);
}
