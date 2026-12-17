/**
 * The recent list: twelve rows, newest first, one writer.
 *
 * Rust owns the file and re-derives `missing` every time it is read, so this
 * store never has to guess whether a path still exists. A row whose file has gone
 * stays in the list — deleting it would hide the fact that the user's document
 * moved, which is exactly the moment they need to see it.
 *
 * Every mutation writes the whole list back. There is nothing to merge: twelve
 * rows, one window, one writer.
 */

import { create } from 'zustand';

import { load_recents, store_recents } from '../lib/ipc';
import type { DocInfo, RecentsEntry } from '../lib/types';

export const RECENTS_LIMIT = 12;

export interface RecentState {
  entries: RecentsEntry[];
  hydrated: boolean;
  loading: boolean;
  hydrate: () => Promise<void>;
  record: (info: DocInfo) => Promise<void>;
  remove: (path: string) => Promise<void>;
  markMissing: (path: string) => Promise<void>;
}

function persist(entries: RecentsEntry[]): void {
  void store_recents(entries).catch(() => {
    // The list is a convenience. A failed write costs the next launch a shorter
    // list, which is not worth interrupting the user for.
  });
}

function sortAndTrim(entries: RecentsEntry[]): RecentsEntry[] {
  return [...entries]
    .sort((left, right) => right.lastOpenedMs - left.lastOpenedMs)
    .slice(0, RECENTS_LIMIT);
}

export const useRecentStore = create<RecentState>()((set, get) => ({
  entries: [],
  hydrated: false,
  loading: false,

  hydrate: async () => {
    set({ loading: true });
    try {
      const entries = await load_recents();
      set({ entries: sortAndTrim(entries), hydrated: true, loading: false });
    } catch {
      set({ entries: [], hydrated: true, loading: false });
    }
  },

  record: async (info) => {
    const entry: RecentsEntry = {
      path: info.path,
      pageCount: info.pageCount,
      lastOpenedMs: Date.now(),
      missing: false,
    };

    const next = sortAndTrim([
      entry,
      ...get().entries.filter((existing) => existing.path !== info.path),
    ]);

    set({ entries: next });
    persist(next);
  },

  remove: async (path) => {
    const next = get().entries.filter((entry) => entry.path !== path);
    set({ entries: next });
    persist(next);
  },

  markMissing: async (path) => {
    const next = get().entries.map((entry) =>
      entry.path === path ? { ...entry, missing: true } : entry,
    );
    set({ entries: next });
    persist(next);
  },
}));
