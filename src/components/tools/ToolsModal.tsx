/**
 * One shell for all four tools.
 *
 * The shell owns the frame, the tool tabs, the focus trap and the width. Each tool
 * owns its own configuration, preview and footer, because the primary action of a
 * merge has nothing in common with the primary action of a metadata edit.
 *
 * Backdrop clicks never dismiss this modal. A tool can hold staged files or a
 * parsed range list; losing that on a stray click is worse than requiring the
 * explicit Cancel button.
 */

import { useEffect, useRef } from 'react';
import type { ReactElement } from 'react';

import { X } from '../../icons';
import { useUiStore } from '../../store/uiStore';
import type { ToolId } from '../../store/uiStore';
import { IconButton } from '../common/IconButton';
import { MergeTool } from './MergeTool';
import { SplitTool } from './SplitTool';
import { CompressTool } from './CompressTool';
import { MetadataTool } from './MetadataTool';

const TOOLS: readonly { id: ToolId; label: string; width: number }[] = [
  { id: 'merge', label: 'Merge', width: 560 },
  { id: 'split', label: 'Split', width: 560 },
  { id: 'compress', label: 'Compress', width: 440 },
  { id: 'metadata', label: 'Metadata', width: 520 },
];

/** A tool tells the shell whether it holds work that Escape would lose. */
let toolHasWork = false;
export function setToolHasWork(dirty: boolean): void {
  toolHasWork = dirty;
}

export function ToolsModal(): ReactElement | null {
  const tool = useUiStore((state) => state.tools);
  const closeTools = useUiStore((state) => state.closeTools);
  const requestConfirm = useUiStore((state) => state.requestConfirm);
  const dialogRef = useRef<HTMLDivElement>(null);

  const close = (): void => {
    if (toolHasWork) {
      requestConfirm({
        title: 'Discard the tool settings?',
        body: 'The files and options you chose will be lost.',
        confirmLabel: 'Discard',
        cancelLabel: 'Keep editing',
        tone: 'danger',
        onConfirm: () => {
          setToolHasWork(false);
          closeTools();
        },
      });
      return;
    }
    closeTools();
  };

  useEffect(() => {
    if (tool === null) {
      return;
    }

    const dialog = dialogRef.current;
    dialog?.querySelector<HTMLElement>('button, input, select')?.focus();

    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        close();
        return;
      }

      if (event.key !== 'Tab' || dialog === null) {
        return;
      }

      const focusable = Array.from(
        dialog.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled)'),
      );
      if (focusable.length === 0) {
        return;
      }

      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last?.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first?.focus();
      }
    };

    document.addEventListener('keydown', onKeyDown, true);
    return () => {
      document.removeEventListener('keydown', onKeyDown, true);
    };
  }, [tool]);

  if (tool === null) {
    return null;
  }

  const active = TOOLS.find((entry) => entry.id === tool);
  const width = active?.width ?? 560;

  return (
    <div className="modal-backdrop">
      <div
        className="modal tool-modal"
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-label={`${active?.label ?? 'Tool'} tool`}
        style={{ width: `${width}px` }}
      >
        <header className="tool-modal__header">
          <div className="segmented" role="tablist" aria-label="Tools">
            {TOOLS.map((entry) => (
              <button
                key={entry.id}
                type="button"
                role="tab"
                className="segmented__item"
                aria-selected={entry.id === tool}
                onClick={() => {
                  setToolHasWork(false);
                  useUiStore.getState().openTools(entry.id);
                }}
              >
                {entry.label}
              </button>
            ))}
          </div>
          <IconButton label="Close tools" onClick={close}>
            <X />
          </IconButton>
        </header>

        <div className="tool-modal__body">
          {tool === 'merge' ? <MergeTool /> : null}
          {tool === 'split' ? <SplitTool /> : null}
          {tool === 'compress' ? <CompressTool /> : null}
          {tool === 'metadata' ? <MetadataTool /> : null}
        </div>
      </div>
    </div>
  );
}
