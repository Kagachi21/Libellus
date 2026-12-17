/**
 * Presentation formatting. Every number, size, path and timestamp the interface
 * shows goes through this file, so the same value never appears in two different
 * shapes in two different places.
 *
 * Pure functions with no IPC, no React and no module-level clock. The only place
 * a clock is read is `formatRelativeTime`'s default parameter, which exists so a
 * test can pin the value.
 */

const MONTHS = [
  'Jan',
  'Feb',
  'Mar',
  'Apr',
  'May',
  'Jun',
  'Jul',
  'Aug',
  'Sep',
  'Oct',
  'Nov',
  'Dec',
] as const;

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;

/** An em dash for a value that does not exist. Never an empty string. */
export const EM_DASH = '\u2014';

/**
 * A byte count: `812 B`, `1.4 MB`, `12 MB`.
 *
 * One decimal below ten, none above it, because `12.4 MB` reads as precision the
 * filesystem does not have.
 */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) {
    return EM_DASH;
  }
  if (bytes < 1024) {
    return `${Math.round(bytes)} B`;
  }

  const units = ['KB', 'MB', 'GB', 'TB'] as const;
  let value = bytes / 1024;
  let unitIndex = 0;

  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex += 1;
  }

  const unit = units[unitIndex] ?? 'KB';
  const shown = value < 10 ? value.toFixed(1) : String(Math.round(value));
  return `${shown} ${unit}`;
}

/**
 * How long ago something happened: `just now`, `3 minutes ago`, `yesterday`,
 * `12 Mar 2026`.
 *
 * The thresholds are asymmetric on purpose: 90 seconds still reads as a minute,
 * and 90 minutes still reads as an hour, because that is how people say it.
 */
export function formatRelativeTime(timestampMs: number, nowMs: number = Date.now()): string {
  if (!Number.isFinite(timestampMs)) {
    return EM_DASH;
  }

  const elapsed = Math.max(0, nowMs - timestampMs);

  if (elapsed < 45_000) {
    return 'just now';
  }
  if (elapsed < 90_000) {
    return '1 minute ago';
  }
  if (elapsed < HOUR_MS) {
    return `${Math.floor(elapsed / MINUTE_MS)} minutes ago`;
  }
  if (elapsed < 90 * MINUTE_MS) {
    return '1 hour ago';
  }
  if (elapsed < DAY_MS) {
    return `${Math.floor(elapsed / HOUR_MS)} hours ago`;
  }
  if (elapsed < 2 * DAY_MS) {
    return 'yesterday';
  }
  if (elapsed < 7 * DAY_MS) {
    return `${Math.floor(elapsed / DAY_MS)} days ago`;
  }

  const date = new Date(timestampMs);
  const month = MONTHS[date.getMonth()] ?? '';
  return `${date.getDate()} ${month} ${date.getFullYear()}`;
}

/**
 * Shortens a path in the middle, keeping the root and the file name.
 *
 * The end of a path identifies the document and the start identifies where it
 * lives; the middle is the part a reader can reconstruct.
 */
export function middleEllipsis(value: string, max: number): string {
  if (max <= 1) {
    return '\u2026';
  }
  if (value.length <= max) {
    return value;
  }

  const head = Math.max(1, Math.ceil((max - 1) * 0.35));
  const tail = Math.max(1, max - 1 - head);
  return `${value.slice(0, head)}\u2026${value.slice(value.length - tail)}`;
}

/** The last segment of a path, for both separators. */
export function basename(path: string): string {
  const cut = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  return cut === -1 ? path : path.slice(cut + 1);
}

/**
 * The directory part of a path, for both separators.
 *
 * Returns an empty string rather than `null` when there is no separator: a bare
 * file name has no directory, and the callers use this for a dialog's start
 * folder where empty and absent mean the same thing.
 */
export function dirname(path: string): string {
  const cut = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  return cut <= 0 ? '' : path.slice(0, cut);
}

/** Everything before the final dot, or the whole name when there is no dot. */
export function stemOf(filename: string): string {
  const dot = filename.lastIndexOf('.');
  return dot <= 0 ? filename : filename.slice(0, dot);
}

/** The extension without its dot, lower-cased. Empty when there is none. */
export function extensionOf(filename: string): string {
  const dot = filename.lastIndexOf('.');
  return dot <= 0 ? '' : filename.slice(dot + 1).toLowerCase();
}

/**
 * The suggested name for a save-a-copy: `report.pdf` becomes `report - copy.pdf`.
 *
 * A name that is already a copy gains a counter, so copying a copy does not
 * overwrite the first one.
 */
export function suggestCopyName(filename: string): string {
  const stem = stemOf(filename);
  const extension = extensionOf(filename);
  const suffix = extension === '' ? '' : `.${extension}`;

  const alreadyCopy = / - copy( \d+)?$/.exec(stem);
  if (alreadyCopy === null) {
    return `${stem} - copy${suffix}`;
  }

  const counter = alreadyCopy[1];
  const nextIndex = counter === undefined ? 2 : Number.parseInt(counter.trim(), 10) + 1;
  const base = stem.slice(0, stem.length - alreadyCopy[0].length);
  return `${base} - copy ${nextIndex}${suffix}`;
}

/** `100%`, `125%`. Never a fraction. */
export function formatZoom(zoom: number): string {
  if (!Number.isFinite(zoom)) {
    return EM_DASH;
  }
  return `${Math.round(zoom * 100)}%`;
}

/** `page 1 of 24`. Lower case, no colon: it is a status, not a sentence. */
export function formatPageCounter(current: number, total: number): string {
  return `page ${current} of ${total}`;
}

/** `3 pages selected`, `1 page selected`. */
export function formatSelection(count: number): string {
  return count === 1 ? '1 page selected' : `${count} pages selected`;
}
