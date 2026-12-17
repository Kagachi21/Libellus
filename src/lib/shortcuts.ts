/**
 * The keyboard contract, as data.
 *
 * There is exactly one binding table. Tooltips, the shortcut sheet, the palette
 * and every key handler read it, so a shortcut printed in a tooltip and one
 * printed in the sheet are the same object and cannot drift apart.
 *
 * This is the final table: B3's viewer bindings and B4's file, command, history
 * and organize bindings live here together.
 */

export type ShortcutCategory = 'File' | 'Edit' | 'View' | 'Search' | 'Navigation' | 'Help';

export type ShortcutId =
  | 'open'
  | 'save'
  | 'saveAs'
  | 'close'
  | 'quit'
  | 'settings'
  | 'palette'
  | 'shortcuts'
  | 'find'
  | 'pageJump'
  | 'undo'
  | 'redo'
  | 'zoomIn'
  | 'zoomOut'
  | 'fitWidth'
  | 'fitPage'
  | 'actualSize'
  | 'toggleRail'
  | 'toggleInspector'
  | 'organize'
  | 'moveUp'
  | 'moveDown'
  | 'moveStart'
  | 'moveEnd'
  | 'nextPage'
  | 'previousPage'
  | 'firstPage'
  | 'lastPage'
  | 'scrollForward'
  | 'scrollBack'
  | 'escape';

export interface Shortcut {
  id: ShortcutId;
  /** `Mod` is Command on macOS and Control elsewhere. */
  keys: string;
  label: string;
  category: ShortcutCategory;
}

export const SHORTCUTS: readonly Shortcut[] = [
  { id: 'open', keys: 'Mod+O', label: 'Open a document', category: 'File' },
  { id: 'save', keys: 'Mod+S', label: 'Save', category: 'File' },
  { id: 'saveAs', keys: 'Mod+Shift+S', label: 'Save a copy', category: 'File' },
  { id: 'close', keys: 'Mod+W', label: 'Close the document', category: 'File' },
  { id: 'quit', keys: 'Mod+Q', label: 'Quit Libellus', category: 'File' },
  { id: 'settings', keys: 'Mod+,', label: 'Settings', category: 'Help' },
  { id: 'palette', keys: 'Mod+K', label: 'Command palette', category: 'Help' },
  { id: 'shortcuts', keys: 'Mod+/', label: 'Keyboard shortcuts', category: 'Help' },
  { id: 'find', keys: 'Mod+F', label: 'Find in document', category: 'Search' },
  { id: 'pageJump', keys: 'Mod+G', label: 'Go to page', category: 'Navigation' },
  { id: 'undo', keys: 'Mod+Z', label: 'Undo', category: 'Edit' },
  { id: 'redo', keys: 'Mod+Shift+Z', label: 'Redo', category: 'Edit' },
  { id: 'zoomIn', keys: 'Mod+=', label: 'Zoom in', category: 'View' },
  { id: 'zoomOut', keys: 'Mod+-', label: 'Zoom out', category: 'View' },
  { id: 'fitWidth', keys: 'Mod+0', label: 'Fit width', category: 'View' },
  { id: 'fitPage', keys: 'Mod+1', label: 'Fit page', category: 'View' },
  { id: 'actualSize', keys: 'Mod+2', label: 'Actual size', category: 'View' },
  { id: 'toggleRail', keys: 'Mod+B', label: 'Toggle the page rail', category: 'View' },
  { id: 'toggleInspector', keys: 'Mod+I', label: 'Toggle the inspector', category: 'View' },
  { id: 'organize', keys: 'Mod+Shift+O', label: 'Toggle Organize', category: 'View' },
  { id: 'moveUp', keys: 'Alt+Up', label: 'Move pages up', category: 'Edit' },
  { id: 'moveDown', keys: 'Alt+Down', label: 'Move pages down', category: 'Edit' },
  { id: 'moveStart', keys: 'Mod+Shift+Up', label: 'Move pages to the start', category: 'Edit' },
  { id: 'moveEnd', keys: 'Mod+Shift+Down', label: 'Move pages to the end', category: 'Edit' },
  { id: 'previousPage', keys: 'PageUp', label: 'Previous page', category: 'Navigation' },
  { id: 'nextPage', keys: 'PageDown', label: 'Next page', category: 'Navigation' },
  { id: 'scrollBack', keys: 'Shift+Space', label: 'Scroll back', category: 'Navigation' },
  { id: 'scrollForward', keys: 'Space', label: 'Scroll forward', category: 'Navigation' },
  { id: 'firstPage', keys: 'Home', label: 'First page', category: 'Navigation' },
  { id: 'lastPage', keys: 'End', label: 'Last page', category: 'Navigation' },
  { id: 'escape', keys: 'Escape', label: 'Close the current overlay', category: 'Navigation' },
];

/**
 * True on macOS, where `Mod` is Command.
 *
 * Read from the user agent rather than a Tauri API so this module stays pure and
 * usable outside a window.
 */
export function isMacPlatform(): boolean {
  if (typeof navigator === 'undefined') {
    return false;
  }
  return /Mac|iPhone|iPad/.test(navigator.userAgent);
}

/**
 * Renders a binding for display: `⌘O` on macOS, `Ctrl+O` elsewhere.
 *
 * macOS drops the separators because its modifier glyphs are read as one word;
 * Windows and Linux keep them because `Ctrl+Shift+P` is unreadable without them.
 */
export function formatKeys(keys: string): string {
  const mac = isMacPlatform();

  const parts = keys.split('+').map((part) => {
    switch (part) {
      case 'Mod':
        return mac ? '\u2318' : 'Ctrl';
      case 'Shift':
        return mac ? '\u21e7' : 'Shift';
      case 'Alt':
        return mac ? '\u2325' : 'Alt';
      case 'Up':
        return mac ? '\u2191' : 'Up';
      case 'Down':
        return mac ? '\u2193' : 'Down';
      case 'Escape':
        return 'Esc';
      default:
        return part;
    }
  });

  return mac ? parts.join('') : parts.join('+');
}

/** The formatted binding for an action, or an empty string when unbound. */
export function shortcutFor(id: ShortcutId): string {
  const shortcut = SHORTCUTS.find((entry) => entry.id === id);
  return shortcut === undefined ? '' : formatKeys(shortcut.keys);
}

/** The bindings of one category, in table order. */
export function shortcutsByCategory(category: ShortcutCategory): readonly Shortcut[] {
  return SHORTCUTS.filter((entry) => entry.category === category);
}
