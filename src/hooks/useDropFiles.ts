/**
 * Native file drag-and-drop.
 *
 * HTML5 `drop` events give a `File` object with no path, and Tauri 2 does not
 * expose one, so a drop handled that way can never be opened. The only route to a
 * path is the webview's own drag-drop event, which is what this hook listens to.
 *
 * The hook reports three things the interface needs: that a drag is in progress
 * (so the drop affordance can appear only while it is real), which paths were
 * accepted, and which were refused so the caller can name the file that was not a
 * PDF instead of silently ignoring it.
 */

import { getCurrentWebview } from '@tauri-apps/api/webview';
import { useEffect, useRef, useState } from 'react';

export interface DropFilesOptions {
  /** Called with the accepted paths, in the order the drop listed them. */
  onDrop: (paths: string[]) => void;
  /** Called with the paths that were not PDFs, so the caller can name them. */
  onRejected?: (paths: string[]) => void;
  enabled?: boolean;
}

export interface DropFilesState {
  dragging: boolean;
}

function isPdf(path: string): boolean {
  return path.toLowerCase().endsWith('.pdf');
}

export function useDropFiles({ onDrop, onRejected, enabled = true }: DropFilesOptions): DropFilesState {
  const [dragging, setDragging] = useState(false);

  // The callbacks are read through refs so a caller that re-creates them on every
  // render does not tear down and re-register the native listener.
  const onDropRef = useRef(onDrop);
  const onRejectedRef = useRef(onRejected);

  useEffect(() => {
    onDropRef.current = onDrop;
    onRejectedRef.current = onRejected;
  }, [onDrop, onRejected]);

  useEffect(() => {
    if (!enabled) {
      setDragging(false);
      return;
    }

    let unlisten: (() => void) | null = null;
    let disposed = false;

    void getCurrentWebview()
      .onDragDropEvent((event) => {
        const payload = event.payload;

        switch (payload.type) {
          case 'enter':
          case 'over': {
            setDragging(true);
            break;
          }
          case 'leave': {
            setDragging(false);
            break;
          }
          case 'drop': {
            setDragging(false);

            const accepted: string[] = [];
            const rejected: string[] = [];
            for (const path of payload.paths) {
              if (isPdf(path)) {
                accepted.push(path);
              } else {
                rejected.push(path);
              }
            }

            if (rejected.length > 0) {
              onRejectedRef.current?.(rejected);
            }
            if (accepted.length > 0) {
              onDropRef.current(accepted);
            }
            break;
          }
          default: {
            break;
          }
        }
      })
      .then((stop) => {
        // The listener may resolve after the component is gone.
        if (disposed) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch(() => {
        // A webview without drag-drop support leaves the Browse button as the
        // only route in, which is a degraded path, not a broken one.
      });

    return () => {
      disposed = true;
      setDragging(false);
      if (unlisten !== null) {
        unlisten();
      }
    };
  }, [enabled]);

  return { dragging };
}
