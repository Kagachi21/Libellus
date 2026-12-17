/**
 * Opening a file, with the one question a document editor must ask.
 *
 * `sessionStore.openPath` refuses to replace a document that has unsaved changes
 * and returns `needs-confirmation` instead of guessing. That is the right decision
 * for a store — it has no way to ask — but it means every entry point would have
 * to repeat the same dialog. This module is that dialog, once.
 *
 * The three answers are the only three honest ones:
 *
 * - **Save and open** writes first, and only then opens. If the save does not
 *   actually happen — the user cancels the Save-a-copy dialog, the destination is
 *   read-only, the source vanished — the open is abandoned and the document stays
 *   exactly as it was. A "save" that quietly discards is worse than no prompt.
 * - **Discard and open** opens with `force`, deliberately dropping the changes the
 *   user just agreed to drop.
 * - **Cancel** touches nothing.
 *
 * Nothing here runs when the session is clean: the common case is one click with no
 * interruption, and the guard costs a single derived-boolean read.
 */

import { isSaveInFlight, selectDirty, useSessionStore } from '../store/sessionStore';
import { useUiStore } from '../store/uiStore';
import { normaliseError } from './ipc';

/**
 * Opens `path`, asking first if the current document would be lost.
 *
 * Returns when the decision has been made, not when the file has finished
 * opening: the confirmation dialog is asynchronous and there is nothing sensible
 * for a caller to await across it.
 */
export async function openDocumentGuarded(path: string): Promise<void> {
  const outcome = await useSessionStore.getState().openPath(path);

  if (outcome.status !== 'needs-confirmation') {
    return;
  }

  const target = outcome.path;
  const { title } = outcome;

  useUiStore.getState().requestConfirm({
    title: `Save changes to ${title}?`,
    body: `${title} has changes that have not been written to disk. Opening another document replaces it.`,
    confirmLabel: 'Save and open',
    alternateLabel: 'Discard and open',
    cancelLabel: 'Cancel',
    tone: 'default',
    onConfirm: () => {
      void saveThenOpen(target);
    },
    onAlternate: () => {
      void useSessionStore.getState().openPath(target, { force: true });
    },
  });
}

/** Saves, then opens — but only if the save genuinely happened. */
async function saveThenOpen(path: string): Promise<void> {
  // Two writes to the same session slot must never overlap: a save dialog that
  // resolves after the open has replaced the session would write the new
  // document's plan to the old document's path.
  if (isSaveInFlight()) {
    return;
  }

  try {
    await useSessionStore.getState().save();
  } catch (error) {
    const appError = normaliseError(error);
    useUiStore.getState().pushToast({ message: appError.message, detail: appError.detail });
    return;
  }

  // `save` resolves even when it wrote nothing: the Save-a-copy dialog can be
  // cancelled and the write itself can fail, and both leave the document dirty.
  // The dirty flag is the only trustworthy report of what reached the disk, so it
  // is what decides whether the open may proceed.
  if (selectDirty(useSessionStore.getState())) {
    return;
  }

  await useSessionStore.getState().openPath(path, { force: true });
}
