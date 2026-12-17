/**
 * Persisted preferences.
 *
 * The store holds the whole `Prefs` object and writes it back whole: there are
 * four fields, one writer, and nothing to merge. A failed write is swallowed —
 * losing a theme choice is not worth a modal — but the in-memory value stays
 * correct for the session.
 *
 * The theme also reaches `localStorage`, written by `useTheme`, so the first
 * paint after a restart does not have to wait for an IPC round trip.
 */

import { create } from 'zustand';

import { load_prefs, store_prefs } from '../lib/ipc';
import type { Prefs, ThemeName, WindowGeometry } from '../lib/types';

const DEFAULT_PREFS: Prefs = {
  theme: 'system',
  lastOpenDir: null,
  lastSaveDir: null,
  window: null,
};

export interface PrefsState {
  prefs: Prefs;
  hydrated: boolean;
  hydrate: () => Promise<void>;
  setTheme: (theme: ThemeName) => void;
  setLastOpenDir: (directory: string | null) => void;
  setLastSaveDir: (directory: string | null) => void;
  setWindow: (geometry: WindowGeometry | null) => void;
}

function persist(prefs: Prefs): void {
  void store_prefs(prefs).catch(() => {
    // Preferences are not the user's work. A failure here is invisible on
    // purpose: the session keeps the value it already applied.
  });
}

export const usePrefsStore = create<PrefsState>()((set, get) => ({
  prefs: DEFAULT_PREFS,
  hydrated: false,

  hydrate: async () => {
    try {
      const prefs = await load_prefs();
      set({ prefs, hydrated: true });
    } catch {
      set({ prefs: DEFAULT_PREFS, hydrated: true });
    }
  },

  setTheme: (theme) => {
    const next: Prefs = { ...get().prefs, theme };
    set({ prefs: next });
    persist(next);
  },

  setLastOpenDir: (directory) => {
    const next: Prefs = { ...get().prefs, lastOpenDir: directory };
    set({ prefs: next });
    persist(next);
  },

  setLastSaveDir: (directory) => {
    const next: Prefs = { ...get().prefs, lastSaveDir: directory };
    set({ prefs: next });
    persist(next);
  },

  setWindow: (geometry) => {
    const next: Prefs = { ...get().prefs, window: geometry };
    set({ prefs: next });
    persist(next);
  },
}));
