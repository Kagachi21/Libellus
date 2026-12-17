/**
 * Toasts.
 *
 * Bottom right, three at most, four seconds unless told otherwise. No icon and no
 * close button: a toast that needs dismissing was a dialog in disguise, and the
 * optional inline action is the only reason one would ever need to be read twice.
 *
 * `aria-live="polite"` because a save confirmation must not interrupt what the
 * user is typing.
 */

import type { ReactElement } from 'react';

import { useUiStore } from '../../store/uiStore';

export function ToastStack(): ReactElement | null {
  const toasts = useUiStore((state) => state.toasts);
  const dismissToast = useUiStore((state) => state.dismissToast);

  if (toasts.length === 0) {
    return null;
  }

  return (
    <div className="toast-stack" role="status" aria-live="polite">
      {toasts.map((toast) => {
        const action = toast.action;

        return (
          <div className="toast" key={toast.id}>
            <p className="toast__message">{toast.message}</p>
            {toast.detail === undefined ? null : (
              <p className="toast__detail">{toast.detail}</p>
            )}
            {action === undefined ? null : (
              <button
                type="button"
                className="link-button toast__action"
                onClick={() => {
                  action.run();
                  dismissToast(toast.id);
                }}
              >
                {action.label}
              </button>
            )}
          </div>
        );
      })}
    </div>
  );
}
