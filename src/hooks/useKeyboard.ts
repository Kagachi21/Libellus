/**
 * The keyboard.
 *
 * Three rules:
 *
 * 1. **Never steal a keystroke from a text field.** If focus is in an input, a
 *    textarea or a contenteditable, the only binding that still applies is Escape.
 * 2. **Only prevent default for keys actually handled.** Calling
 *    `preventDefault()` on everything is how a viewer ends up breaking the
 *    browser's own scrolling and the platform's own shortcuts.
 * 3. **Escape resolves in a fixed order** — search, then any overlay, then
 *    Organize — so one press closes one thing and never two.
 */

import { useEffect, useRef } from 'react';

export interface KeyboardOptions {
  onFind: () => void;
  onPageJump: () => void;
  onToggleRail: () => void;
  onToggleInspector: () => void;
  onZoomIn: () => void;
  onZoomOut: () => void;
  onFitWidth: () => void;
  onFitPage: () => void;
  onActualSize: () => void;
  onStepPage: (delta: number) => void;
  onFirstPage: () => void;
  onLastPage: () => void;
  /** Scroll by a viewport. `direction` is -1 for back. */
  onScrollPage: (direction: 1 | -1) => void;
  /** Returns true when the key was consumed by an overlay. */
  onEscape: () => boolean;
}

function isEditable(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  if (target.isContentEditable) {
    return true;
  }
  const tag = target.tagName;
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
}

function isButtonLike(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.tagName === 'BUTTON' || target.tagName === 'A');
}

export function useKeyboard(options: KeyboardOptions): void {
  // The handler is re-registered only when the options object changes identity,
  // which the caller guarantees with useMemo.
  const optionsRef = useRef(options);
  useEffect(() => {
    optionsRef.current = options;
  }, [options]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      const current = optionsRef.current;
      const mod = event.metaKey || event.ctrlKey;
      const editing = isEditable(event.target);

      if (event.key === 'Escape') {
        if (current.onEscape()) {
          event.preventDefault();
        }
        return;
      }

      if (editing) {
        return;
      }

      if (mod && event.key === 'f') {
        event.preventDefault();
        current.onFind();
        return;
      }

      if (mod && event.key === 'g') {
        event.preventDefault();
        current.onPageJump();
        return;
      }

      if (mod && event.key === 'b') {
        event.preventDefault();
        current.onToggleRail();
        return;
      }

      if (mod && event.key === 'i') {
        event.preventDefault();
        current.onToggleInspector();
        return;
      }

      if (mod && event.key === '0') {
        event.preventDefault();
        current.onFitWidth();
        return;
      }

      if (mod && event.key === '1') {
        event.preventDefault();
        current.onFitPage();
        return;
      }

      if (mod && event.key === '2') {
        event.preventDefault();
        current.onActualSize();
        return;
      }

      if (mod && (event.key === '+' || event.key === '=')) {
        event.preventDefault();
        current.onZoomIn();
        return;
      }

      if (mod && (event.key === '-' || event.key === '_')) {
        event.preventDefault();
        current.onZoomOut();
        return;
      }

      if (event.key === 'PageDown') {
        event.preventDefault();
        current.onScrollPage(1);
        return;
      }

      if (event.key === 'PageUp') {
        event.preventDefault();
        current.onScrollPage(-1);
        return;
      }

      // Space scrolls the document, but it also activates a focused button, so a
      // focused control keeps its own behaviour.
      if (event.key === ' ' && !isButtonLike(event.target)) {
        event.preventDefault();
        current.onScrollPage(event.shiftKey ? -1 : 1);
        return;
      }

      if (event.key === 'Home') {
        event.preventDefault();
        current.onFirstPage();
        return;
      }

      if (event.key === 'End') {
        event.preventDefault();
        current.onLastPage();
        return;
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, []);
}
