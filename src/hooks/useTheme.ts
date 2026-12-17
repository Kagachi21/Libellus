/**
 * Theme application.
 *
 * Two things have to be true and they pull in opposite directions:
 *
 * - The correct theme must be on screen for the **first** paint, before React
 *   exists, or the window flashes. `applyInitialTheme` is called from `main.tsx`
 *   and reads a `localStorage` mirror synchronously.
 * - The stored preference lives in Rust. It arrives over IPC after React mounts.
 *   Until it does, the mirror is the best available answer, and once it arrives
 *   the store wins and re-writes the mirror.
 *
 * `system` follows the OS live. Choosing light or dark stops the subscription, so
 * a machine that switches to night mode at sunset does not override a decision
 * the user made deliberately.
 */

import { useCallback, useEffect, useState } from 'react';

import type { ThemeName } from '../lib/types';
import { usePrefsStore } from '../store/prefsStore';

export const THEME_STORAGE_KEY = 'libellus.theme';

const DARK_QUERY = '(prefers-color-scheme: dark)';

export type ResolvedTheme = 'light' | 'dark';

function prefersDark(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    // Dark is the default palette, so an environment with no media query gets the
    // theme the tokens file calls the default.
    return true;
  }
  return window.matchMedia(DARK_QUERY).matches;
}

/** The theme a preference resolves to right now. */
export function resolveTheme(preference: ThemeName): ResolvedTheme {
  if (preference === 'light') {
    return 'light';
  }
  if (preference === 'dark') {
    return 'dark';
  }
  return prefersDark() ? 'dark' : 'light';
}

function readMirroredTheme(): ThemeName {
  try {
    const stored = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (stored === 'light' || stored === 'dark' || stored === 'system') {
      return stored;
    }
  } catch {
    // Private-mode or a cleared store: fall through to the default.
  }
  return 'system';
}

function applyTheme(resolved: ResolvedTheme): void {
  document.documentElement.setAttribute('data-theme', resolved);
}

/**
 * Puts the theme on `<html>` before React renders. Called once from `main.tsx`.
 */
export function applyInitialTheme(): void {
  applyTheme(resolveTheme(readMirroredTheme()));
}

export interface ThemeController {
  preference: ThemeName;
  resolved: ResolvedTheme;
  setTheme: (theme: ThemeName) => void;
  cycle: () => void;
}

const CYCLE: readonly ThemeName[] = ['system', 'light', 'dark'];

export function useTheme(): ThemeController {
  const preference = usePrefsStore((state) => state.prefs.theme);
  const setTheme = usePrefsStore((state) => state.setTheme);
  const [resolved, setResolved] = useState<ResolvedTheme>(() => resolveTheme(preference));

  useEffect(() => {
    const next = resolveTheme(preference);
    setResolved(next);
    applyTheme(next);

    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, preference);
    } catch {
      // The mirror is an optimisation; losing it costs one frame of the wrong
      // theme on the next launch.
    }

    if (preference !== 'system') {
      return;
    }

    const media = window.matchMedia(DARK_QUERY);
    const onSystemChange = (): void => {
      const live = resolveTheme('system');
      setResolved(live);
      applyTheme(live);
    };

    media.addEventListener('change', onSystemChange);
    return () => {
      media.removeEventListener('change', onSystemChange);
    };
  }, [preference]);

  const cycle = useCallback(() => {
    const index = CYCLE.indexOf(preference);
    const next = CYCLE[(index + 1) % CYCLE.length];
    if (next !== undefined) {
      setTheme(next);
    }
  }, [preference, setTheme]);

  return { preference, resolved, setTheme, cycle };
}
