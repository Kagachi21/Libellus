/**
 * Search across the plan.
 *
 * Matching is a case-insensitive `indexOf` over each page's concatenated text, not
 * a regular expression: a user typing `(` must find a parenthesis, not a syntax
 * error.
 *
 * Text is extracted lazily and cached in `pdfSource`, keyed by source page, so
 * searching a document whose pages have already been read costs nothing and
 * duplicate pages in the plan are read once.
 *
 * The match list is capped. A one-character query on a 1000-page document would
 * otherwise produce hundreds of thousands of entries to render in the rail, and a
 * count nobody can use is not a feature.
 */

import { create } from 'zustand';

import { flattenText, getText } from '../lib/pdfSource';
import type { PageEntry } from '../lib/types';
import { useSessionStore } from './sessionStore';

/** Enough to fill any rail and to say "500+" honestly. */
const MATCH_LIMIT = 500;

const SNIPPET_RADIUS = 32;

export interface SearchMatch {
  /** Index into `session.pages`. */
  pageIndex: number;
  /** 1-based, for display. */
  pageNumber: number;
  /** Offsets into the page's flattened text. */
  start: number;
  end: number;
  snippet: string;
}

export interface SearchState {
  open: boolean;
  query: string;
  matches: SearchMatch[];
  activeIndex: number;
  searching: boolean;
  truncated: boolean;

  openBar: () => void;
  closeBar: () => void;
  setQuery: (query: string) => void;
  run: () => Promise<void>;
  next: () => void;
  previous: () => void;
  /** Select a result by index, used by the rail list. */
  select: (index: number) => void;
  clear: () => void;
}

function snippetAround(text: string, start: number, end: number): string {
  const from = Math.max(0, start - SNIPPET_RADIUS);
  const to = Math.min(text.length, end + SNIPPET_RADIUS);
  const prefix = from > 0 ? '…' : '';
  const suffix = to < text.length ? '…' : '';
  return `${prefix}${text.slice(from, to).replace(/\s+/g, ' ').trim()}${suffix}`;
}

function collectMatches(
  text: string,
  needle: string,
  page: PageEntry,
  pageIndex: number,
  pageNumber: number,
  out: SearchMatch[],
): boolean {
  const haystack = text.toLowerCase();
  let from = 0;

  for (;;) {
    const found = haystack.indexOf(needle, from);
    if (found === -1) {
      return false;
    }

    out.push({
      pageIndex,
      pageNumber,
      start: found,
      end: found + needle.length,
      snippet: snippetAround(text, found, found + needle.length),
    });

    if (out.length >= MATCH_LIMIT) {
      return true;
    }

    from = found + Math.max(needle.length, 1);
  }
}

let searchToken = 0;

export const useSearchStore = create<SearchState>()((set, get) => ({
  open: false,
  query: '',
  matches: [],
  activeIndex: 0,
  searching: false,
  truncated: false,

  openBar: () => {
    set({ open: true });
  },

  closeBar: () => {
    searchToken += 1;
    set({ open: false, searching: false });
  },

  clear: () => {
    searchToken += 1;
    set({ query: '', matches: [], activeIndex: 0, searching: false, truncated: false });
  },

  setQuery: (query) => {
    set({ query });
    void get().run();
  },

  run: async () => {
    const query = get().query.trim();
    const session = useSessionStore.getState().session;

    if (query === '' || session === null) {
      set({ matches: [], activeIndex: 0, searching: false, truncated: false });
      return;
    }

    searchToken += 1;
    const token = searchToken;
    const needle = query.toLowerCase();

    set({ searching: true });

    const found: SearchMatch[] = [];
    let truncated = false;

    for (let index = 0; index < session.pages.length; index += 1) {
      const page = session.pages[index];
      if (page === undefined) {
        continue;
      }

      const text = await getText(page.sourceKey, page.sourceIndex);
      if (token !== searchToken) {
        return;
      }

      const { full } = flattenText(text);
      if (full === '') {
        continue;
      }

      truncated = collectMatches(full, needle, page, index, index + 1, found);
      if (truncated) {
        break;
      }
    }

    if (token !== searchToken) {
      return;
    }

    set({ matches: found, activeIndex: 0, searching: false, truncated });
  },

  next: () => {
    const { matches, activeIndex } = get();
    if (matches.length === 0) {
      return;
    }
    set({ activeIndex: (activeIndex + 1) % matches.length });
  },

  previous: () => {
    const { matches, activeIndex } = get();
    if (matches.length === 0) {
      return;
    }
    set({ activeIndex: (activeIndex - 1 + matches.length) % matches.length });
  },

  select: (index) => {
    const { matches } = get();
    if (index < 0 || index >= matches.length) {
      return;
    }
    set({ activeIndex: index });
  },
}));

/** The match the user is on, or null. */
export function selectActiveMatch(state: SearchState): SearchMatch | null {
  return state.matches[state.activeIndex] ?? null;
}

/** `3 of 17`, or an empty string when there is nothing to count. */
export function formatMatchCount(state: SearchState): string {
  if (state.query.trim() === '') {
    return '';
  }
  if (state.matches.length === 0) {
    return state.searching ? '' : 'No results';
  }
  const suffix = state.truncated ? '+' : '';
  return `${state.activeIndex + 1} of ${state.matches.length}${suffix}`;
}
