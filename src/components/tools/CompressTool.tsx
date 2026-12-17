/**
 * Stream recompression.
 *
 * There is no quality slider because there is no quality trade: content streams
 * are re-encoded and images are left alone. When the result is not smaller Rust
 * writes nothing and returns `no_reduction`; this tool says so in the exact words
 * of the requirement and leaves the file on disk untouched.
 */

import { useEffect, useState } from 'react';
import type { ReactElement } from 'react';

import { save as saveDialog } from '@tauri-apps/plugin-dialog';

import { compress_pdf, normaliseError } from '../../lib/ipc';
import { formatBytes, suggestCopyName } from '../../lib/format';
import { selectPlan, useSessionStore } from '../../store/sessionStore';
import { useUiStore } from '../../store/uiStore';
import { Button } from '../common/Button';

interface Result {
  before: number;
  after: number;
  path: string;
}

export function CompressTool(): ReactElement {
  const session = useSessionStore((state) => state.session);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState('');
  const [result, setResult] = useState<Result | null>(null);
  const pushToast = useUiStore((state) => state.pushToast);
  const closeTools = useUiStore((state) => state.closeTools);

  useEffect(() => {
    return () => {
      setMessage('');
    };
  }, []);

  const before = session?.origin?.sizeBytes ?? 0;

  const perform = (): void => {
    const plan = selectPlan(useSessionStore.getState());
    if (plan === null || session === null) {
      return;
    }

    void (async () => {
      try {
        const destination = await saveDialog({
          defaultPath: suggestCopyName(session.title).replace(' - copy', ' - compressed'),
          filters: [{ name: 'PDF', extensions: ['pdf'] }],
          directory: false,
        });

        if (typeof destination !== 'string') {
          return;
        }

        setBusy(true);
        setMessage('');

        const outcome = await compress_pdf(plan, destination, 'keepBoth');
        setResult({ before: outcome.beforeBytes, after: outcome.afterBytes, path: outcome.path });
        pushToast({ message: 'Compression complete.', detail: outcome.path });
      } catch (error) {
        const appError = normaliseError(error);
        if (appError.code === 'no_reduction') {
          const original = appError.detail ?? formatBytes(before);
          setMessage(`No reduction possible (${original}). Nothing was changed.`);
        } else {
          setMessage(appError.message);
          pushToast({ message: appError.message, detail: appError.detail });
        }
      } finally {
        setBusy(false);
      }
    })();
  };

  const percentage =
    result !== null && result.before > 0
      ? Math.max(0, Math.round((1 - result.after / result.before) * 100))
      : null;

  return (
    <div className="tool">
      <h2 className="tool__title">Compress document</h2>
      <p className="tool__factual">Recompresses PDF streams. Images are not downsampled.</p>

      <div className="tool__config">
        <div className="tool__stat">
          <span className="tool__stat-label">Input size</span>
          <span className="tool__stat-value">{formatBytes(before)}</span>
        </div>
      </div>

      <div className="tool__preview">
        {result === null ? null : (
          <>
            <div className="tool__stat">
              <span className="tool__stat-label">Output size</span>
              <span className="tool__stat-value">{formatBytes(result.after)}</span>
            </div>
            {percentage === null ? null : (
              <div className="tool__stat">
                <span className="tool__stat-label">Reduction</span>
                <span className="tool__stat-value">{`${percentage}%`}</span>
              </div>
            )}
            <span className="text-faint">{result.path}</span>
          </>
        )}
        {message === '' ? null : <p className="field__error">{message}</p>}
      </div>

      <footer className="tool__footer">
        <Button variant="ghost" onClick={closeTools}>Cancel</Button>
        <Button
          variant="primary"
          disabled={busy || before === 0}
          disabledReason={
            before === 0
              ? 'Compression reports a saving against the original file size, so this document needs a saved source first.'
              : undefined
          }
          onClick={perform}
        >
          Compress
        </Button>
      </footer>
    </div>
  );
}
