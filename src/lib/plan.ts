/**
 * The page plan: a pure array of `PageEntry`, and the operations the interface
 * performs on it.
 *
 * Three rules hold this file together:
 *
 * 1. **Nothing here mutates.** Every function returns a new array, and an
 *    operation that changes nothing returns the array it was given, so a caller
 *    can compare by identity before pushing an undo step.
 * 2. **No React, no IPC, no clock, no randomness.** `uid` is derived from the
 *    page it belongs to, which makes every operation reproducible and testable
 *    without a DOM.
 * 3. **Rotation is always one of 0/90/180/270.** Accumulation is
 *    `((a + b) % 360 + 360) % 360`, and a source value that is not on the ladder
 *    is rounded down exactly as the Rust engine rounds it, so the file that is
 *    written agrees with the page that was shown.
 */

import type { ErrorCode, PageEntry, PlanPayload, Rotation, SourceRef } from './types';

/** The first thing wrong with a plan, with the code the UI branches on. */
export interface PlanViolation {
  code: ErrorCode;
  message: string;
  detail?: string;
}

/** The only rotations a page may carry. */
export const ROTATIONS: readonly Rotation[] = [0, 90, 180, 270];

/**
 * Folds any angle onto the 90-degree ladder.
 *
 * Rounds down rather than to nearest, matching `normalise_rotation` in
 * `src-tauri/src/pdf/graft.rs`. A 45-degree value in a malformed file is 0 on
 * both sides of the wire.
 */
export function normaliseRotation(value: number): Rotation {
  if (!Number.isFinite(value)) {
    return 0;
  }
  const stepped = Math.floor(value / 90) * 90;
  const wrapped = ((stepped % 360) + 360) % 360;
  return wrapped as Rotation;
}

/** The identity plan for a set of sources: every page, in order, unrotated. */
export function identityPlan(sources: readonly SourceRef[]): PageEntry[] {
  const pages: PageEntry[] = [];
  for (const source of sources) {
    for (let index = 0; index < source.pageCount; index += 1) {
      pages.push({
        uid: `${source.key}:${index}`,
        sourceKey: source.key,
        sourceIndex: index,
        rotation: 0,
      });
    }
  }
  return pages;
}

/**
 * A uid that no page in `used` already has.
 *
 * Derived rather than generated, so duplicating the same page twice in a row
 * produces `x~2` then `x~3` and not two different strings on two runs.
 */
function freshUid(used: Set<string>, base: string): string {
  let counter = 2;
  let candidate = `${base}~${counter}`;
  while (used.has(candidate)) {
    counter += 1;
    candidate = `${base}~${counter}`;
  }
  used.add(candidate);
  return candidate;
}

function indexOfFirst(pages: readonly PageEntry[], selected: Set<string>): number {
  return pages.findIndex((page) => selected.has(page.uid));
}

function indexOfLast(pages: readonly PageEntry[], selected: Set<string>): number {
  let found = -1;
  pages.forEach((page, index) => {
    if (selected.has(page.uid)) {
      found = index;
    }
  });
  return found;
}

/**
 * Moves the selected pages `delta` positions, keeping their relative order.
 *
 * Used by Alt+Up / Alt+Down. A non-contiguous selection moves as a block, which
 * is the only behaviour that keeps every selected page adjacent to the others
 * after the move.
 */
export function movePages(
  pages: readonly PageEntry[],
  uids: readonly string[],
  delta: number,
): PageEntry[] {
  if (uids.length === 0 || delta === 0) {
    return pages as PageEntry[];
  }

  const selected = new Set(uids);
  const first = indexOfFirst(pages, selected);
  if (first < 0) {
    return pages as PageEntry[];
  }

  const moving = pages.filter((page) => selected.has(page.uid));
  const rest = pages.filter((page) => !selected.has(page.uid));
  const target = Math.min(Math.max(first + delta, 0), rest.length);

  return [...rest.slice(0, target), ...moving, ...rest.slice(target)];
}

/** Moves the selected pages to an explicit position, for drag reordering. */
export function movePagesTo(
  pages: readonly PageEntry[],
  uids: readonly string[],
  targetIndex: number,
): PageEntry[] {
  if (uids.length === 0) {
    return pages as PageEntry[];
  }

  const selected = new Set(uids);
  const moving = pages.filter((page) => selected.has(page.uid));
  if (moving.length === 0) {
    return pages as PageEntry[];
  }

  const rest = pages.filter((page) => !selected.has(page.uid));
  const target = Math.min(Math.max(targetIndex, 0), rest.length);

  return [...rest.slice(0, target), ...moving, ...rest.slice(target)];
}

/** Rotates the selected pages. Four 90-degree turns return to 0. */
export function rotatePages(
  pages: readonly PageEntry[],
  uids: readonly string[],
  delta: number,
): PageEntry[] {
  if (uids.length === 0) {
    return pages as PageEntry[];
  }
  const selected = new Set(uids);
  return pages.map((page) =>
    selected.has(page.uid)
      ? { ...page, rotation: normaliseRotation(page.rotation + delta) }
      : page,
  );
}

/**
 * Removes the selected pages.
 *
 * Deleting every page is allowed to produce an empty array: `validatePlan`
 * reports `empty_plan`, and the caller is expected to refuse the operation
 * before committing it rather than have this function quietly do nothing.
 */
export function deletePages(
  pages: readonly PageEntry[],
  uids: readonly string[],
): PageEntry[] {
  if (uids.length === 0) {
    return pages as PageEntry[];
  }
  const selected = new Set(uids);
  return pages.filter((page) => !selected.has(page.uid));
}

/** Inserts a copy of each selected page immediately after the last one. */
export function duplicatePages(
  pages: readonly PageEntry[],
  uids: readonly string[],
): PageEntry[] {
  if (uids.length === 0) {
    return pages as PageEntry[];
  }

  const selected = new Set(uids);
  const last = indexOfLast(pages, selected);
  if (last < 0) {
    return pages as PageEntry[];
  }

  const used = new Set(pages.map((page) => page.uid));
  const copies = pages
    .filter((page) => selected.has(page.uid))
    .map((page) => ({ ...page, uid: freshUid(used, page.uid) }));

  return [...pages.slice(0, last + 1), ...copies, ...pages.slice(last + 1)];
}

/**
 * Inserts pages from elsewhere at `atIndex`.
 *
 * Incoming entries keep their source identity but take fresh uids, because the
 * same source page may already be in the plan and two pages may never share an
 * identity.
 */
export function insertFrom(
  pages: readonly PageEntry[],
  incoming: readonly PageEntry[],
  atIndex: number,
): PageEntry[] {
  if (incoming.length === 0) {
    return pages as PageEntry[];
  }

  const used = new Set(pages.map((page) => page.uid));
  const inserted = incoming.map((page) => {
    if (used.has(page.uid)) {
      return { ...page, uid: freshUid(used, page.uid) };
    }
    used.add(page.uid);
    return { ...page };
  });

  const target = Math.min(Math.max(atIndex, 0), pages.length);
  return [...pages.slice(0, target), ...inserted, ...pages.slice(target)];
}

/** The selected pages, in their current order, as a new plan. */
export function extractSubset(
  pages: readonly PageEntry[],
  uids: readonly string[],
): PageEntry[] {
  if (uids.length === 0) {
    return [];
  }
  const selected = new Set(uids);
  return pages.filter((page) => selected.has(page.uid));
}

/** The plan as Rust receives it. */
export function toPlanPayload(
  sources: readonly SourceRef[],
  pages: readonly PageEntry[],
  metadata: PlanPayload['metadata'],
): PlanPayload {
  return {
    sources: [...sources],
    pages: [...pages],
    metadata,
  };
}

/**
 * The first invariant this plan violates, or `null`.
 *
 * Mirrors `PlanDoc::validate` in `src-tauri/src/pdf/plan.rs` line for line. The
 * duplication is deliberate: this side produces the message the user reads
 * before the work starts, and Rust re-checks because a plan is the only input
 * that can produce a corrupt file.
 */
export function validatePlan(plan: PlanPayload): PlanViolation | null {
  if (plan.pages.length === 0) {
    return {
      code: 'empty_plan',
      message: 'A PDF must keep at least one page.',
    };
  }

  if (plan.sources.length === 0) {
    return {
      code: 'invalid_plan',
      message: 'The plan has no sources to read pages from.',
    };
  }

  const sourcesByKey = new Map<string, SourceRef>();
  for (const source of plan.sources) {
    if (source.key === '') {
      return {
        code: 'invalid_plan',
        message: 'A source in the plan has no key.',
        detail: source.path,
      };
    }
    if (sourcesByKey.has(source.key)) {
      return {
        code: 'invalid_plan',
        message: 'The plan declares the same source twice.',
        detail: source.path,
      };
    }
    sourcesByKey.set(source.key, source);
  }

  const seenUids = new Set<string>();

  for (const [position, page] of plan.pages.entries()) {
    if (seenUids.has(page.uid)) {
      return {
        code: 'invalid_plan',
        message: 'Two pages in the plan share an identity.',
        detail: page.uid,
      };
    }
    seenUids.add(page.uid);

    if (!ROTATIONS.includes(page.rotation)) {
      return {
        code: 'invalid_plan',
        message: 'A page carries a rotation that is not a multiple of 90 degrees.',
        detail: `page ${position + 1}: ${page.rotation} degrees`,
      };
    }

    const source = sourcesByKey.get(page.sourceKey);
    if (source === undefined) {
      return {
        code: 'invalid_plan',
        message: 'A page refers to a source the plan does not include.',
        detail: `page ${position + 1}: ${page.sourceKey}`,
      };
    }

    if (source.encrypted || !source.editable) {
      return {
        code: 'encrypted',
        message: 'A page comes from a file that cannot be edited.',
        detail: source.path,
      };
    }

    if (page.sourceIndex < 0 || page.sourceIndex >= source.pageCount) {
      return {
        code: 'page_index_out_of_range',
        message: 'This file changed and can no longer be edited as opened.',
        detail: `page ${position + 1} of the plan asks for page ${
          page.sourceIndex + 1
        } of a ${source.pageCount} page file`,
      };
    }
  }

  return null;
}
