/**
 * Interface state that is not the document: which panes are open, which modal is
 * showing, the toast stack, and the one confirmation dialog.
 *
 * Nothing here is persisted. A rail that was collapsed when the app closed opens
 * expanded, because a collapsed pane is a decision about the document you were
 * reading, not a setting.
 *
 * The dialog is a single slot rather than a stack: two confirmations at once is a
 * bug in the caller, and a queue would hide it. `onCancel` exists because a save
 * confirmation's safe alternative is "Save a copy", not merely "go back".
 *
 * The four modal slots are also single: one modal at a time, always. `returnFocus`
 * remembers the control that opened a modal so closing it puts focus back rather
 * than dropping the user at the top of the document.
 */

import { create } from 'zustand';

export type RailTab = 'pages' | 'outline';
export type DialogTone = 'default' | 'danger';
export type ToolId = 'merge' | 'split' | 'compress' | 'metadata';

export interface ToastAction {
  label: string;
  run: () => void;
}

export interface ToastItem {
  id: string;
  message: string;
  detail?: string;
  action?: ToastAction;
}

export interface DialogRequest {
  id: string;
  title: string;
  body: string;
  confirmLabel: string;
  cancelLabel: string;
  /**
   * A third, middle action, for the one question in this product that has three
   * honest answers rather than two: "you have unsaved changes" can be met with
   * save, discard, or neither. Every other dialog leaves it undefined and keeps
   * its two buttons.
   */
  alternateLabel?: string;
  onAlternate?: () => void;
  tone: DialogTone;
  onConfirm: () => void;
  /** Invoked when the user cancels, dismisses or presses Escape. */
  onCancel?: () => void;
}

export interface ScrollRequest {
  pageIndex: number;
  nonce: number;
}

export interface UiState {
  railCollapsed: boolean;
  inspectorOpen: boolean;
  railTab: RailTab;
  toasts: ToastItem[];
  dialog: DialogRequest | null;
  scrollRequest: ScrollRequest | null;

  /** The open tools panel, identified by its active tool. */
  tools: ToolId | null;
  paletteOpen: boolean;
  shortcutSheetOpen: boolean;
  settingsOpen: boolean;
  /** The control a modal should return focus to on close. */
  returnFocus: HTMLElement | null;

  /**
   * Paths handed to the Merge tool by a drop of several files.
   *
   * A drop is not a dialog: it happens wherever the pointer is, and the only
   * sensible answer to "five PDFs at once" is to merge them. The list is parked
   * here because the store is the only channel between the screen that received
   * the drop and the modal that will probe the files; `MergeTool` reads it once on
   * mount and clears it, so switching tool tabs cannot add the same files twice.
   */
  mergePrefill: string[];
  setMergePrefill: (paths: string[]) => void;

  setRailCollapsed: (collapsed: boolean) => void;
  toggleRail: () => void;
  setInspectorOpen: (open: boolean) => void;
  toggleInspector: () => void;
  setRailTab: (tab: RailTab) => void;

  pushToast: (toast: Omit<ToastItem, 'id'>, ttlMs?: number) => void;
  dismissToast: (id: string) => void;

  requestConfirm: (request: Omit<DialogRequest, 'id'>) => void;
  /** Closes after a confirmed action, without invoking the cancel alternative. */
  dismissDialog: () => void;
  closeDialog: () => void;

  requestScroll: (pageIndex: number) => void;

  openTools: (tool: ToolId) => void;
  closeTools: () => void;
  setPaletteOpen: (open: boolean) => void;
  setShortcutSheetOpen: (open: boolean) => void;
  setSettingsOpen: (open: boolean) => void;
  closeAllModals: () => void;
}

const TOAST_LIMIT = 3;
const TOAST_TTL_MS = 4000;

let counter = 0;

export const useUiStore = create<UiState>()((set, get) => ({
  railCollapsed: false,
  inspectorOpen: false,
  railTab: 'pages',
  toasts: [],
  dialog: null,
  scrollRequest: null,
  tools: null,
  paletteOpen: false,
  shortcutSheetOpen: false,
  settingsOpen: false,
  returnFocus: null,
  mergePrefill: [],

  setRailCollapsed: (collapsed) => {
    set({ railCollapsed: collapsed });
  },

  toggleRail: () => {
    set({ railCollapsed: !get().railCollapsed });
  },

  setInspectorOpen: (open) => {
    set({ inspectorOpen: open });
  },

  toggleInspector: () => {
    set({ inspectorOpen: !get().inspectorOpen });
  },

  setRailTab: (tab) => {
    set({ railTab: tab });
  },

  pushToast: (toast, ttlMs = TOAST_TTL_MS) => {
    counter += 1;
    const id = `toast-${counter}`;
    const next = [...get().toasts, { ...toast, id }].slice(-TOAST_LIMIT);
    set({ toasts: next });

    window.setTimeout(() => {
      get().dismissToast(id);
    }, ttlMs);
  },

  dismissToast: (id) => {
    set({ toasts: get().toasts.filter((toast) => toast.id !== id) });
  },

  requestConfirm: (request) => {
    counter += 1;
    set({ dialog: { ...request, id: `dialog-${counter}` } });
  },

  dismissDialog: () => {
    set({ dialog: null });
  },

  closeDialog: () => {
    const request = get().dialog;
    set({ dialog: null });
    request?.onCancel?.();
  },

  requestScroll: (pageIndex) => {
    counter += 1;
    set({ scrollRequest: { pageIndex, nonce: counter } });
  },

  openTools: (tool) => {
    set({
      tools: tool,
      returnFocus: document.activeElement instanceof HTMLElement ? document.activeElement : null,
    });
  },

  closeTools: () => {
    const focus = get().returnFocus;
    set({ tools: null, returnFocus: null });
    focus?.focus();
  },

  setPaletteOpen: (open) => {
    set({
      paletteOpen: open,
      returnFocus:
        open && document.activeElement instanceof HTMLElement ? document.activeElement : null,
    });
  },

  setShortcutSheetOpen: (open) => {
    set({
      shortcutSheetOpen: open,
      returnFocus:
        open && document.activeElement instanceof HTMLElement ? document.activeElement : null,
    });
  },

  setSettingsOpen: (open) => {
    set({
      settingsOpen: open,
      returnFocus:
        open && document.activeElement instanceof HTMLElement ? document.activeElement : null,
    });
  },

  closeAllModals: () => {
    const focus = get().returnFocus;
    set({ tools: null, paletteOpen: false, shortcutSheetOpen: false, settingsOpen: false, returnFocus: null });
    focus?.focus();
  },

  setMergePrefill: (paths) => {
    set({ mergePrefill: paths });
  },
}));
