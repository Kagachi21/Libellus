/**
 * The open document. This is the only module that writes `pages`.
 *
 * Invariants it protects:
 *
 * 1. **One mutation entry point.** Every change to the page array goes through
 *    `commit`, which pushes the previous array onto the undo stack and clears the
 *    redo stack. Undo, redo, dirty state and (from B4) the whole history UI fall
 *    out of that one function instead of being reimplemented per operation.
 * 2. **`dirty` is derived, never stored.** A stored flag has to be updated in a
 *    dozen places and is wrong the moment one of them is forgotten; here it is
 *    the difference between the save point and the undo depth, plus whether the
 *    metadata differs from the baseline captured at open or save.
 * 3. **The plan is never mutated in place.** Every operation returns a new array;
 *    an operation that changed nothing returns the same array and is therefore
 *    not committed, so the undo stack contains only real steps.
 * 4. **`selection` and `currentPage` always refer to pages that exist.** Both are
 *    pruned after every commit, undo and redo.
 */

import { save as saveDialog } from '@tauri-apps/plugin-dialog';
import { create } from 'zustand';

import { basename, stemOf, suggestCopyName } from '../lib/format';
import { apply_plan, normaliseError, probe_document, reveal_in_folder, verify_sources } from '../lib/ipc';
import * as planOps from '../lib/plan';
import { releaseAll } from '../lib/pdfSource';
import type {
  AppError,
  DocInfo,
  DocumentSession,
  MetadataDraft,
  PageEntry,
  PlanPayload,
  PlanSnapshot,
  SourceRef,
} from '../lib/types';
import { useRecentStore } from './recentStore';
import { useUiStore } from './uiStore';

/** A one-line reason a write failed, keyed by error code. */
const WRITE_ERRORS: Record<string, string> = {
  read_only: 'This location cannot be written to.',
  disk_full: 'There is no space left on the destination.',
  io: 'The file could not be written.',
};

/** Fifty steps, per PRD Group F. */
export const UNDO_LIMIT = 50;

const ZOOM_MIN = 0.25;
const ZOOM_MAX = 4;
const ZOOM_LADDER: readonly number[] = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4];

export type WorkspaceMode = 'pages' | 'organize';
export type FitMode = 'width' | 'page' | null;

/**
 * What `openPath` decided.
 *
 * `needs-confirmation` is not a failure: the file is fine, the *current* document
 * is the problem. The store does not know how to ask a question, so it says what
 * it needs and the caller shows the dialog; the alternative — replacing a dirty
 * session silently — is the one outcome a document editor must never produce.
 */
export type OpenOutcome =
  | { status: 'opened' }
  | { status: 'cancelled' }
  | { status: 'needs-confirmation'; path: string; title: string };

export interface OpenOptions {
  /** Skips the unsaved-changes check. Only for a caller that has just asked. */
  force?: boolean;
}

/**
 * True while `save` or `saveAs` is running.
 *
 * A save and an open are two writes to the same session slot: if the save dialog
 * resolves after the open has replaced the session, it writes the *new* document's
 * plan to the *old* document's path. The window is small but the damage is silent,
 * so the two are kept apart.
 */
let saveInFlight = false;

export function isSaveInFlight(): boolean {
  return saveInFlight;
}

export interface SessionState {
  session: DocumentSession | null;
  /**
   * The probe result the session was built from.
   *
   * `DocumentSession` deliberately does not carry the PDF version or the
   * encryption flag — those describe the file, not the edit — so the inspector
   * reads them from here instead of the contract growing two fields it does not
   * need.
   */
  documentInfo: DocInfo | null;
  /** The metadata as it was at open or at the last save, for the dirty check. */
  metadataBaseline: MetadataDraft | null;
  selection: string[];
  mode: WorkspaceMode;
  /** 1-based, because it is shown to the user. */
  currentPage: number;
  zoom: number;
  fit: FitMode;
  opening: boolean;
  lastError: AppError | null;

  openPath: (path: string, options?: OpenOptions) => Promise<OpenOutcome>;
  createSession: (info: DocInfo) => void;
  clearSession: () => void;

  commit: (label: string, nextPages: PageEntry[]) => void;
  undo: () => void;
  redo: () => void;
  setMetadata: (draft: MetadataDraft) => void;
  markSaved: (origin: DocumentSession['origin']) => void;

  /** The single write path for save and save-a-copy. */
  save: () => Promise<void>;
  saveAs: () => Promise<void>;
  close: () => void;
  /** Starts a new unsaved session from a plan built by Merge or Extract. */
  createFromPlan: (
    sources: SourceRef[],
    pages: PageEntry[],
    metadata: MetadataDraft,
    title: string,
  ) => void;

  setSelection: (uids: string[]) => void;
  toggleSelection: (uid: string) => void;
  selectAll: () => void;
  clearSelection: () => void;

  setMode: (mode: WorkspaceMode) => void;
  setCurrentPage: (page: number) => void;
  setZoom: (zoom: number) => void;
  zoomIn: () => void;
  zoomOut: () => void;
  setFit: (fit: FitMode) => void;

  setOpening: (opening: boolean) => void;
  setError: (error: AppError | null) => void;
}

let sessionCounter = 0;

function newSessionId(): string {
  sessionCounter += 1;
  const uuid =
    typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
      ? crypto.randomUUID()
      : String(sessionCounter);
  return `session-${uuid}`;
}

function sameMetadata(left: MetadataDraft | null, right: MetadataDraft | null): boolean {
  if (left === null || right === null) {
    return left === right;
  }
  return (
    left.title === right.title &&
    left.author === right.author &&
    left.subject === right.subject &&
    left.creator === right.creator &&
    left.keywords.join('\u0000') === right.keywords.join('\u0000')
  );
}

function sourceRefFrom(info: DocInfo): SourceRef {
  return {
    key: info.sourceKey,
    path: info.path,
    pageCount: info.pageCount,
    encrypted: info.encrypted,
    // A password-protected file is viewable but not editable in this build:
    // Rust cannot decrypt it, so every page operation on it would fail.
    editable: !info.needsPassword && info.permissions.modify,
    stability: info.stability,
  };
}

function clampPage(page: number, total: number): number {
  if (total <= 0) {
    return 1;
  }
  return Math.min(Math.max(Math.round(page), 1), total);
}

function pruneSelection(selection: readonly string[], pages: readonly PageEntry[]): string[] {
  const present = new Set(pages.map((page) => page.uid));
  return selection.filter((uid) => present.has(uid));
}

function nextZoom(current: number, direction: 1 | -1): number {
  if (direction === 1) {
    const next = ZOOM_LADDER.find((step) => step > current + 0.001);
    return next ?? ZOOM_MAX;
  }
  const previous = [...ZOOM_LADDER].reverse().find((step) => step < current - 0.001);
  return previous ?? ZOOM_MIN;
}

export const useSessionStore = create<SessionState>()((set, get) => ({
  session: null,
  documentInfo: null,
  metadataBaseline: null,
  selection: [],
  mode: 'pages',
  currentPage: 1,
  zoom: 1,
  fit: null,
  opening: false,
  lastError: null,

  openPath: async (path, options) => {
    // The guard runs before the probe: asking the user to wait for a file to be
    // parsed and then throwing the answer away is worse than asking first.
    if (options?.force !== true && selectDirty(get())) {
      return {
        status: 'needs-confirmation',
        path,
        title: get().session?.title ?? basename(path),
      };
    }

    set({ opening: true, lastError: null });
    try {
      const info = await probe_document(path);

      if (info.needsPassword) {
        set({
          opening: false,
          lastError: {
            code: 'encrypted',
            message: 'This file is password protected and cannot be edited.',
            detail: info.path,
          },
        });
        return { status: 'cancelled' };
      }

      if (info.pageCount === 0) {
        set({
          opening: false,
          lastError: {
            code: 'damaged',
            message: 'This document has no pages that can be read.',
            detail: info.path,
          },
        });
        return { status: 'cancelled' };
      }

      get().createSession(info);
      await useRecentStore.getState().record(info);
      return { status: 'opened' };
    } catch (error) {
      const appError = normaliseError(error);
      set({ opening: false, lastError: appError });

      if (appError.code === 'not_found' || appError.code === 'source_missing') {
        await useRecentStore.getState().markMissing(path);
      }
      return { status: 'cancelled' };
    }
  },

  createSession: (info) => {
    const source = sourceRefFrom(info);
    const pages = planOps.identityPlan([source]);
    const metadata: MetadataDraft = {
      title: info.metadata.title,
      author: info.metadata.author,
      subject: info.metadata.subject,
      keywords: [...info.metadata.keywords],
      creator: info.metadata.creator,
    };

    const session: DocumentSession = {
      id: newSessionId(),
      title: basename(info.path),
      origin: { path: info.path, mtimeMs: info.mtimeMs, sizeBytes: info.fileSize },
      sources: [source],
      pages,
      metadata,
      viewRotation: 0,
      undo: [],
      redo: [],
      savePoint: 0,
      historyPolicy: source.stability === 'unstable' ? 'trim-on-save' : 'keep',
      damaged: false,
    };

    set({
      session,
      documentInfo: info,
      metadataBaseline: metadata,
      selection: [],
      mode: 'pages',
      currentPage: 1,
      zoom: 1,
      fit: null,
      opening: false,
      lastError: null,
    });
  },

  clearSession: () => {
    set({
      session: null,
      documentInfo: null,
      metadataBaseline: null,
      selection: [],
      mode: 'pages',
      currentPage: 1,
      zoom: 1,
      fit: null,
      lastError: null,
    });
  },

  commit: (label, nextPages) => {
    const { session, selection, currentPage } = get();
    if (session === null || nextPages === session.pages) {
      return;
    }

    const snapshot: PlanSnapshot = { pages: session.pages, label };
    const stacked = [...session.undo, snapshot];
    const overflow = Math.max(0, stacked.length - UNDO_LIMIT);
    const undo = overflow > 0 ? stacked.slice(overflow) : stacked;

    set({
      session: {
        ...session,
        pages: nextPages,
        undo,
        redo: [],
        // The save point is an index into the undo stack, so trimming the front
        // of the stack has to move it by the same amount.
        savePoint: Math.max(0, session.savePoint - overflow),
      },
      selection: pruneSelection(selection, nextPages),
      currentPage: clampPage(currentPage, nextPages.length),
    });
  },

  undo: () => {
    const { session, selection, currentPage } = get();
    if (session === null || session.undo.length === 0) {
      return;
    }

    const snapshot = session.undo[session.undo.length - 1];
    if (snapshot === undefined) {
      return;
    }

    const undo = session.undo.slice(0, -1);
    const redo = [...session.redo, { pages: session.pages, label: snapshot.label }];

    set({
      session: { ...session, pages: snapshot.pages, undo, redo },
      selection: pruneSelection(selection, snapshot.pages),
      currentPage: clampPage(currentPage, snapshot.pages.length),
    });
  },

  redo: () => {
    const { session, selection, currentPage } = get();
    if (session === null || session.redo.length === 0) {
      return;
    }

    const snapshot = session.redo[session.redo.length - 1];
    if (snapshot === undefined) {
      return;
    }

    const redo = session.redo.slice(0, -1);
    const undo = [...session.undo, { pages: session.pages, label: snapshot.label }];

    set({
      session: { ...session, pages: snapshot.pages, undo, redo },
      selection: pruneSelection(selection, snapshot.pages),
      currentPage: clampPage(currentPage, snapshot.pages.length),
    });
  },

  setMetadata: (draft) => {
    const { session } = get();
    if (session === null) {
      return;
    }
    set({ session: { ...session, metadata: draft } });
  },

  markSaved: (origin) => {
    const { session } = get();
    if (session === null) {
      return;
    }

    if (session.historyPolicy === 'trim-on-save') {
      // The source could not be pinned, so the bytes on disk no longer match the
      // ones the history refers to. Keeping the history would let an undo save a
      // document nobody has open.
      set({
        session: { ...session, origin, undo: [], redo: [], savePoint: 0 },
        metadataBaseline: session.metadata,
      });
      return;
    }

    set({
      session: { ...session, origin, savePoint: session.undo.length },
      metadataBaseline: session.metadata,
    });
  },

  save: async () => {
    const session = get().session;
    if (session === null) {
      return;
    }
    if (session.origin === null) {
      await get().saveAs();
      return;
    }

    const path = session.origin.path;

    saveInFlight = true;
    try {
      const statuses = await verify_sources(session.sources);

      const missing = statuses.find((status) => !status.exists);
      if (missing !== undefined) {
        useUiStore.getState().requestConfirm({
          title: 'The original file no longer exists.',
          body: `${path} was moved or removed. This document is still open here; choose where to save it.`,
          confirmLabel: 'Save a copy…',
          cancelLabel: 'Keep editing',
          tone: 'danger',
          onConfirm: () => {
            void get().saveAs();
          },
        });
        return;
      }

      const changed = statuses.find((status) => status.changed);
      if (changed !== undefined) {
        useUiStore.getState().requestConfirm({
          title: 'This file changed outside Libellus.',
          body: `${path} was modified since it was opened. Saving will replace those changes.`,
          confirmLabel: 'Save anyway',
          cancelLabel: 'Save a copy…',
          tone: 'danger',
          onConfirm: () => {
            void writePlanTo(path, true);
          },
          onCancel: () => {
            void get().saveAs();
          },
        });
        return;
      }

      await writePlanTo(path, true);
    } catch (error) {
      const appError = normaliseError(error);
      useUiStore.getState().pushToast({ message: appError.message, detail: appError.detail });
    } finally {
      saveInFlight = false;
    }
  },

  saveAs: async () => {
    const session = get().session;
    if (session === null) {
      return;
    }

    saveInFlight = true;
    try {
      const derived = session.origin === null;
      const defaultName = derived
        ? `${stemOf(session.title)}_edited.pdf`
        : suggestCopyName(session.title);

      let selected: string | null = null;
      try {
        selected = await saveDialog({
          defaultPath: defaultName,
          filters: [{ name: 'PDF', extensions: ['pdf'] }],
          directory: false,
        });
      } catch (error) {
        const appError = normaliseError(error);
        useUiStore.getState().pushToast({ message: appError.message, detail: appError.detail });
        return;
      }

      // Cancelling the dialog changes nothing, including the dirty state.
      if (typeof selected !== 'string') {
        return;
      }
      const chosen = selected;

      if (session.sources.some((source) => pathsEqual(chosen, source.path))) {
        useUiStore.getState().requestConfirm({
          title: 'Write over the opened file?',
          body: `${chosen} is one of this document's sources.`,
          confirmLabel: 'Overwrite',
          cancelLabel: 'Choose another name',
          tone: 'danger',
          onConfirm: () => {
            void writePlanTo(chosen, true);
          },
        });
        return;
      }

      await writePlanTo(chosen, false);
    } finally {
      saveInFlight = false;
    }
  },

  close: () => {
    releaseAll();
    get().clearSession();
  },

  createFromPlan: (sources, pages, metadata, title) => {
    const session: DocumentSession = {
      id: newSessionId(),
      title,
      origin: null,
      sources,
      pages,
      metadata,
      viewRotation: 0,
      undo: [],
      redo: [],
      savePoint: 0,
      historyPolicy: 'keep',
      damaged: false,
    };

    set({
      session,
      documentInfo: null,
      metadataBaseline: metadata,
      selection: [],
      mode: 'organize',
      currentPage: 1,
      zoom: 1,
      fit: null,
      lastError: null,
    });
  },

  setSelection: (uids) => {
    const { session } = get();
    if (session === null) {
      set({ selection: [] });
      return;
    }
    set({ selection: pruneSelection(uids, session.pages) });
  },

  toggleSelection: (uid) => {
    const { selection, session } = get();
    if (session === null) {
      return;
    }
    const next = selection.includes(uid)
      ? selection.filter((entry) => entry !== uid)
      : [...selection, uid];
    set({ selection: pruneSelection(next, session.pages) });
  },

  selectAll: () => {
    const { session } = get();
    if (session === null) {
      return;
    }
    set({ selection: session.pages.map((page) => page.uid) });
  },

  clearSelection: () => {
    set({ selection: [] });
  },

  setMode: (mode) => {
    set({ mode });
  },

  setCurrentPage: (page) => {
    const { session } = get();
    const total = session === null ? 0 : session.pages.length;
    set({ currentPage: clampPage(page, total) });
  },

  setZoom: (zoom) => {
    if (!Number.isFinite(zoom)) {
      return;
    }
    set({ zoom: Math.min(Math.max(zoom, ZOOM_MIN), ZOOM_MAX), fit: null });
  },

  zoomIn: () => {
    const { zoom } = get();
    set({ zoom: nextZoom(zoom, 1), fit: null });
  },

  zoomOut: () => {
    const { zoom } = get();
    set({ zoom: nextZoom(zoom, -1), fit: null });
  },

  setFit: (fit) => {
    set({ fit });
  },

  setOpening: (opening) => {
    set({ opening });
  },

  setError: (error) => {
    set({ lastError: error });
  },
}));

/**
 * Path equality for the "are we overwriting a source?" check.
 *
 * The destination may not exist yet, so canonicalisation is not always
 * possible. Case-insensitive comparison is correct on Windows and macOS's
 * common case-insensitive volumes, and harmless elsewhere.
 */
function pathsEqual(left: string, right: string): boolean {
  return left === right || left.toLowerCase() === right.toLowerCase();
}

/**
 * The single write path. Both `save` and `saveAs` end here, so the plan is built
 * in one place, the error mapping is in one place and the dirty flag is cleared
 * in one place.
 */
async function writePlanTo(destination: string, overwriteSource: boolean): Promise<void> {
  const session = useSessionStore.getState().session;
  if (session === null) {
    return;
  }

  const plan = planOps.toPlanPayload(session.sources, session.pages, session.metadata);

  try {
    const outcome = await apply_plan(plan, destination, 'replace', overwriteSource);

    if (outcome.skipped) {
      useUiStore.getState().pushToast({
        message: 'An existing file was kept.',
        detail: destination,
      });
      return;
    }

    useSessionStore.getState().markSaved({
      path: outcome.path,
      mtimeMs: Date.now(),
      sizeBytes: outcome.bytesWritten,
    });

    useUiStore.getState().pushToast({
      message: 'Saved.',
      detail: basename(outcome.path),
      action: {
        label: 'Reveal in folder',
        run: () => {
          void reveal_in_folder(outcome.path).catch(() => undefined);
        },
      },
    });
  } catch (error) {
    const appError = normaliseError(error);

    // The session is deliberately left dirty. A failed write must never look
    // like a successful one, and the recovery action is always a copy.
    useUiStore.getState().pushToast({
      message: WRITE_ERRORS[appError.code] ?? appError.message,
      detail: appError.detail ?? destination,
      action: {
        label: 'Save a copy…',
        run: () => {
          void useSessionStore.getState().saveAs();
        },
      },
    });
  }
}

/** True when the document has unsaved changes. Derived, never stored. */
export function selectDirty(state: SessionState): boolean {
  const { session, metadataBaseline } = state;
  if (session === null) {
    return false;
  }
  if (session.savePoint !== session.undo.length) {
    return true;
  }
  return !sameMetadata(session.metadata, metadataBaseline);
}

export function selectPageCount(state: SessionState): number {
  return state.session === null ? 0 : state.session.pages.length;
}

/** The plan as the Rust commands receive it. Null when nothing is open. */
export function selectPlan(state: SessionState): PlanPayload | null {
  const { session } = state;
  if (session === null) {
    return null;
  }
  return planOps.toPlanPayload(session.sources, session.pages, session.metadata);
}
