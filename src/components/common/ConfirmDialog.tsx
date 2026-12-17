/**
 * The one confirmation dialog.
 *
 * A single slot in `uiStore`, not a stack: two confirmations at once is a caller
 * bug and a queue would hide it. Escape and a backdrop click both cancel, which is
 * the safe direction. Focus lands on the safe action for a destructive prompt and
 * on the confirming action for a neutral one, so Enter never destroys something by
 * accident.
 */

import { useEffect } from 'react';
import type { ReactElement } from 'react';

import { useUiStore } from '../../store/uiStore';
import { Button } from './Button';

export function ConfirmDialogHost(): ReactElement | null {
  const dialog = useUiStore((state) => state.dialog);
  const closeDialog = useUiStore((state) => state.closeDialog);
  const dismissDialog = useUiStore((state) => state.dismissDialog);

  useEffect(() => {
    if (dialog === null) {
      return;
    }

    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        closeDialog();
      }
    };

    document.addEventListener('keydown', onKeyDown, true);
    return () => {
      document.removeEventListener('keydown', onKeyDown, true);
    };
  }, [dialog, closeDialog]);

  if (dialog === null) {
    return null;
  }

  const destructive = dialog.tone === 'danger';

  return (
    <div
      className="dialog-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          closeDialog();
        }
      }}
    >
      <div
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${dialog.id}-title`}
        aria-describedby={`${dialog.id}-body`}
      >
        <h2 className="dialog__title" id={`${dialog.id}-title`}>
          {dialog.title}
        </h2>
        <p className="dialog__body" id={`${dialog.id}-body`}>
          {dialog.body}
        </p>
        <div className="dialog__actions">
          <Button variant="ghost" autoFocus={destructive} onClick={closeDialog}>
            {dialog.cancelLabel}
          </Button>
          {dialog.alternateLabel === undefined || dialog.onAlternate === undefined ? null : (
            // The third action is always the destructive branch: a neutral third
            // action would be Cancel under another name. It sits between Cancel
            // and the primary so the order runs safe → destructive → recommended.
            <Button
              variant="danger"
              onClick={() => {
                const alternate = dialog.onAlternate;
                dismissDialog();
                alternate?.();
              }}
            >
              {dialog.alternateLabel}
            </Button>
          )}
          <Button
            variant={destructive ? 'danger' : 'primary'}
            autoFocus={!destructive}
            onClick={() => {
              // Dismiss without running onCancel: the user confirmed, so the
              // alternative action must not also fire.
              dialog.onConfirm();
              dismissDialog();
            }}
          >
            {dialog.confirmLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}
