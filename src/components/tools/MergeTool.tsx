/**
 * Merge several PDFs into one unsaved session.
 *
 * Each member is probed individually. An encrypted member is rejected by name and
 * the rest proceed — one bad file must not block a merge that would otherwise be
 * valid. Order is the list order, and the list is reorderable with Up/Down because
 * that works with a keyboard as well as a mouse.
 *
 * The output is a new session with no origin. Nothing is written to disk here.
 *
 * Files can arrive two ways: the Add files… dialog, or a multi-file drop that the
 * Home screen or the workspace parked in `uiStore.mergePrefill`. Both go through
 * `accept`, so a dropped file and a chosen file are validated by the same code.
 */

import { useCallback, useEffect, useState } from 'react';
import type { ReactElement } from 'react';

import { open as openDialog } from '@tauri-apps/plugin-dialog';

import { ChevronDown, ChevronUp, Plus, X } from '../../icons';
import { normaliseError, probe_document } from '../../lib/ipc';
import * as planOps from '../../lib/plan';
import type { DocInfo, SourceRef } from '../../lib/types';
import { useSessionStore } from '../../store/sessionStore';
import { useUiStore } from '../../store/uiStore';
import { Button } from '../common/Button';
import { IconButton } from '../common/IconButton';
import { setToolHasWork } from './ToolsModal';

function sourceFrom(info: DocInfo): SourceRef {
  return {
    key: info.sourceKey,
    path: info.path,
    pageCount: info.pageCount,
    encrypted: info.encrypted,
    editable: !info.needsPassword && info.permissions.modify,
    stability: info.stability,
  };
}

export function MergeTool(): ReactElement {
  const [files, setFiles] = useState<DocInfo[]>([]);
  const [busy, setBusy] = useState(false);
  const closeTools = useUiStore((state) => state.closeTools);
  const pushToast = useUiStore((state) => state.pushToast);
  const createFromPlan = useSessionStore((state) => state.createFromPlan);

  useEffect(() => {
    setToolHasWork(files.length > 0);
    return () => {
      setToolHasWork(false);
    };
  }, [files]);

  /**
   * Probes each path and appends the ones that can be merged.
   *
   * A path that fails to open, is encrypted, or forbids modification is named in
   * one toast and skipped; the rest of the list still arrives. Failing the whole
   * batch because one member is locked would make a five-file merge impossible to
   * start.
   */
  const accept = useCallback(
    async (paths: string[]): Promise<void> => {
      if (paths.length === 0) {
        return;
      }

      setBusy(true);
      const rejected: string[] = [];
      const accepted: DocInfo[] = [];

      try {
        for (const path of paths) {
          try {
            const info = await probe_document(path);
            if (info.needsPassword || !info.permissions.modify) {
              rejected.push(path);
            } else {
              accepted.push(info);
            }
          } catch (error) {
            rejected.push(path);
            pushToast({ message: normaliseError(error).message, detail: path });
          }
        }

        setFiles((current) => [...current, ...accepted]);
        if (rejected.length > 0) {
          pushToast({
            message: 'Encrypted or unreadable files were skipped.',
            detail: rejected.map((path) => path.split(/[\\/]/).pop() ?? path).join(', '),
          });
        }
      } finally {
        setBusy(false);
      }
    },
    [pushToast],
  );

  // A drop of several files opened this modal. The list is read once and cleared
  // immediately, so a re-mount (React strict mode runs effects twice in
  // development) or a return to this tab cannot probe the same files again.
  useEffect(() => {
    const pending = useUiStore.getState().mergePrefill;
    if (pending.length === 0) {
      return;
    }
    useUiStore.getState().setMergePrefill([]);
    void accept(pending);
  }, [accept]);

  const addFiles = (): void => {
    void (async () => {
      try {
        const selected = await openDialog({
          multiple: true,
          directory: false,
          filters: [{ name: 'PDF', extensions: ['pdf'] }],
        });
        const paths = Array.isArray(selected) ? selected : typeof selected === 'string' ? [selected] : [];
        await accept(paths);
      } catch (error) {
        pushToast({ message: normaliseError(error).message });
      }
    })();
  };

  const move = (index: number, delta: number): void => {
    setFiles((current) => {
      const target = index + delta;
      if (target < 0 || target >= current.length) {
        return current;
      }
      const next = [...current];
      const item = next[index];
      const other = next[target];
      if (item !== undefined && other !== undefined) {
        next[index] = other;
        next[target] = item;
      }
      return next;
    });
  };

  const total = files.reduce((sum, info) => sum + info.pageCount, 0);

  const perform = (): void => {
    if (files.length < 2) {
      return;
    }

    const sources = files.map(sourceFrom);
    const pages = planOps.identityPlan(sources);
    createFromPlan(sources, pages, { title: null, author: null, subject: null, keywords: [], creator: null }, 'Merged document.pdf');
    setToolHasWork(false);
    closeTools();
  };

  return (
    <div className="tool">
      <h2 className="tool__title">Merge documents</h2>
      <p className="tool__factual">Combines whole documents in order. It does not edit the source files.</p>

      <div className="tool__config">
        <ul className="tool__file-list">
          {files.map((info, index) => (
            <li key={`${info.sourceKey}-${index}`} className="tool__file-row">
              <span className="tool__file-name">{info.path.split(/[\\/]/).pop() ?? info.path}</span>
              <span className="tool__file-pages">{`${info.pageCount} pages`}</span>
              <IconButton label={`Move ${info.path} up`} disabled={index === 0} onClick={() => move(index, -1)}>
                <ChevronUp />
              </IconButton>
              <IconButton
                label={`Move ${info.path} down`}
                disabled={index === files.length - 1}
                onClick={() => move(index, 1)}
              >
                <ChevronDown />
              </IconButton>
              <IconButton
                label={`Remove ${info.path}`}
                onClick={() => {
                  setFiles((current) => current.filter((_, at) => at !== index));
                }}
              >
                <X />
              </IconButton>
            </li>
          ))}
        </ul>

        <Button variant="secondary" onClick={addFiles} disabled={busy}>
          <Plus />
          Add files…
        </Button>

        {files.length < 2 ? <p className="tool__reason">Select at least two files.</p> : null}
      </div>

      <div className="tool__preview">
        <span>{`${files.length} files`}</span>
        <span className="text-faint">{`${total} pages total`}</span>
      </div>

      <footer className="tool__footer">
        <Button variant="ghost" onClick={closeTools}>Cancel</Button>
        <Button variant="primary" disabled={files.length < 2 || busy} onClick={perform}>
          {`Merge ${files.length} files into 1`}
        </Button>
      </footer>
    </div>
  );
}
