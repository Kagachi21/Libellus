/**
 * Page-range parsing. Pure, DOM-free, and deliberately strict.
 *
 * Users type ranges the way they say them: `1-5, 7, 9-`. The parser accepts
 * 1-based inclusive input (because that is what is printed on a page) and
 * converts it to the 0-based inclusive segments the Rust `split_plan_to_dir`
 * command expects.
 *
 * Errors name the offending token. "Invalid input" is not actionable;
 * "token `9-` has no end page" is.
 */

export interface Segment {
  start: number;
  end: number;
  filename: string;
}

export interface RangeError {
  token: string;
  reason: string;
}

export type SplitMode = 'ranges' | 'everyN' | 'everyPage';

export interface SplitOptions {
  mode: SplitMode;
  /** Raw range input, for `ranges`. */
  raw?: string;
  /** Page count per file, for `everyN`. */
  every?: number;
  /** The source file's stem, used to name outputs. */
  stem: string;
}

export interface ParseResult {
  segments: Segment[];
  error: RangeError | null;
}

function nameFor(stem: string, start: number, end: number): string {
  return `${stem}_${start + 1}-${end + 1}.pdf`;
}

/** Splits a token into a 0-based inclusive range. */
function parseToken(token: string, pageCount: number): { start: number; end: number } | RangeError {
  const trimmed = token.trim();
  if (trimmed === '') {
    return { token: '(empty)', reason: 'An empty range was found.' };
  }

  if (trimmed.includes('-')) {
    const parts = trimmed.split('-');
    if (parts.length !== 2) {
      return { token: trimmed, reason: 'Use one dash, as in 3-7.' };
    }
    const from = Number.parseInt((parts[0] ?? '').trim(), 10);
    const to = Number.parseInt((parts[1] ?? '').trim(), 10);
    if (!Number.isInteger(from) || !Number.isInteger(to)) {
      return { token: trimmed, reason: 'Both ends of the range must be page numbers.' };
    }
    if (from < 1 || to < 1) {
      return { token: trimmed, reason: 'Page numbers start at 1.' };
    }
    if (from > to) {
      return { token: trimmed, reason: 'The range ends before it starts.' };
    }
    if (to > pageCount) {
      return { token: trimmed, reason: `The document has only ${pageCount} pages.` };
    }
    return { start: from - 1, end: to - 1 };
  }

  const page = Number.parseInt(trimmed, 10);
  if (!Number.isInteger(page) || String(page) !== trimmed) {
    return { token: trimmed, reason: 'A page number must be digits only.' };
  }
  if (page < 1 || page > pageCount) {
    return { token: trimmed, reason: `The document has only ${pageCount} pages.` };
  }
  return { start: page - 1, end: page - 1 };
}

/** Parses `1-5, 7, 9-12` into output segments. */
export function parseRanges(raw: string, pageCount: number, stem: string): ParseResult {
  const tokens = raw.split(',');
  const segments: Segment[] = [];

  for (const token of tokens) {
    const parsed = parseToken(token, pageCount);
    if ('reason' in parsed) {
      return { segments: [], error: parsed };
    }
    segments.push({
      start: parsed.start,
      end: parsed.end,
      filename: nameFor(stem, parsed.start, parsed.end),
    });
  }

  if (segments.length === 0) {
    return { segments: [], error: { token: '', reason: 'Add at least one range.' } };
  }

  segments.sort((left, right) => left.start - right.start);
  for (let index = 1; index < segments.length; index += 1) {
    const previous = segments[index - 1];
    const current = segments[index];
    if (previous !== undefined && current !== undefined && current.start <= previous.end) {
      return {
        segments: [],
        error: { token: String(current.start + 1), reason: 'This range overlaps the previous one.' },
      };
    }
  }

  return { segments, error: null };
}

/** Builds segments for any of the three split modes. */
export function buildSegments(pageCount: number, options: SplitOptions): ParseResult {
  if (pageCount < 1) {
    return { segments: [], error: { token: '', reason: 'The document has no pages.' } };
  }

  if (options.mode === 'ranges') {
    return parseRanges(options.raw ?? '', pageCount, options.stem);
  }

  const size =
    options.mode === 'everyPage' ? 1 : (options.every ?? 0);

  if (!Number.isInteger(size) || size < 1) {
    return {
      segments: [],
      error: { token: String(options.every ?? ''), reason: 'Use a whole number of pages, at least 1.' },
    };
  }

  const segments: Segment[] = [];
  for (let start = 0; start < pageCount; start += size) {
    const end = Math.min(start + size - 1, pageCount - 1);
    segments.push({ start, end, filename: nameFor(options.stem, start, end) });
  }

  return { segments, error: null };
}

/** A live count line for the preview region. */
export function describeSegments(segments: readonly Segment[]): string {
  if (segments.length === 0) {
    return 'No output files';
  }
  return segments.length === 1 ? '1 output file' : `${segments.length} output files`;
}
