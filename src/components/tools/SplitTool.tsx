/**
 * Split one document into many files.
 *
 * Ranges are built and validated by `lib/ranges.ts` before anything is sent to
 * Rust, so the offending token is named at the moment it is typed rather than
 * after a write. The three modes share one preview list and one segment shape.
 *
 * Progress arrives as Tauri events; the listener filters by job id so a stale
 * event from a cancelled batch cannot update this one. Cancellation leaves the
 * Rust side to delete its partial outputs and reports them as removed.
 */

import { useEffect, useMemo, useRef, useState } from 'react';
import type { ReactElement } from 'react';

import { listen } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';

import { FolderOpen } from '../../icons';
import { cancel_job, normaliseError, reveal_in_folder, split_plan_to_dir } from '../../lib/ipc';
import { buildSegments, describeSegments } from '../../lib/ranges';
import type { SplitMode } from '../../lib/ranges';
import { selectPlan, useSessionStore } from '../../store/sessionStore';
import { usePrefsStore } from '../../store/prefsStore';
import { useUiStore } from '../../store/uiStore';
import type { Collision, FileResult, JobDone, JobProgress } from '../../lib/types';
import { Button } from '../common/Button';
import { Field } from '../common/Field';
import { ProgressLine } from '../common/ProgressLine';
import { setToolHasWork } from './ToolsModal';

export function SplitTool(): ReactElement {
  const session = useSessionStore((state) => state.session);
  const [mode, setMode] = useState<SplitMode>('ranges');
  const [raw, setRaw] = useState('1-3, 4');
  const [every, setEvery] = useState('2');
  const [destination, setDestination] = useState('');
  const [collision, setCollision] = useState<Collision>('keepBoth');
  const [progress, setProgress] = useState<JobProgress | null>(null);
  const [results, setResults] = useState<FileResult[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  const activeJob = useRef<string | null>(null);
  const pushToast = useUiStore((state) => state.pushToast);
  const closeTools = useUiStore((state) => state.closeTools);
  const lastSaveDir = usePrefsStore((state) => state.prefs.lastSaveDir);

  useEffect(() => {
    if (destination === '' && lastSaveDir !== null) {
      setDestination(lastSaveDir);
    }
  }, [lastSaveDir, destination]);

  useEffect(() => {
    setToolHasWork(raw.trim() !== '' || destination !== '' || results.length > 0);
    return () => {
      setToolHasWork(false);
    };
  }, [raw, destination, results]);

  useEffect(() => {
    let stopProgress: (() => void) | null = null;
    let stopDone: (() => void) | null = null;

    void (async () => {
      stopProgress = await listen<JobProgress>('job:progress', (event) => {
        // `split_plan_to_dir` allocates its job id in Rust. The first progress
        // event is how the tool learns it, which is what makes Cancel addressable.
        if (activeJob.current === 'pending') {
          activeJob.current = event.payload.jobId;
        }
        if (event.payload.jobId === activeJob.current) {
          setProgress(event.payload);
        }
      });
      stopDone = await listen<JobDone>('job:done', (event) => {
        if (event.payload.jobId === activeJob.current) {
          setBusy(false);
          setProgress(null);
          activeJob.current = null;
        }
      });
    })();

    return () => {
      stopProgress?.();
      stopDone?.();
    };
  }, []);

  const stem = session === null ? 'document' : session.title.replace(/\.pdf$/i, '');
  const pageCount = session?.pages.length ?? 0;

  const parsed = useMemo(
    () => buildSegments(pageCount, { mode, raw, every: Number.parseInt(every, 10), stem }),
    [pageCount, mode, raw, every, stem],
  );

  const chooseFolder = (): void => {
    void (async () => {
      try {
        const selected = await openDialog({ directory: true, multiple: false });
        if (typeof selected === 'string') {
          setDestination(selected);
        }
      } catch (e) {
        pushToast({ message: normaliseError(e).message });
      }
    })();
  };

  const perform = (): void => {
    const plan = selectPlan(useSessionStore.getState());
    if (plan === null || parsed.error !== null || parsed.segments.length === 0 || destination === '') {
      return;
    }

    setBusy(true);
    setError('');
    setResults([]);
    activeJob.current = 'pending';

    void (async () => {
      try {
        const outcome = await split_plan_to_dir(plan, destination, parsed.segments, collision);
        setResults(outcome.results);
        if (outcome.cancelled) {
          pushToast({ message: 'Split cancelled. Partial files were removed.' });
        } else {
          pushToast({
            message: `Split into ${outcome.results.filter((result) => result.ok).length} files.`,
            detail: destination,
            action: {
              label: 'Reveal in folder',
              run: () => {
                void reveal_in_folder(destination).catch(() => undefined);
              },
            },
          });
        }
      } catch (e) {
        const appError = normaliseError(e);
        setError(appError.message);
        pushToast({ message: appError.message, detail: appError.detail });
      } finally {
        setBusy(false);
      }
    })();
  };

  return (
    <div className="tool">
      <h2 className="tool__title">Split document</h2>
      <p className="tool__factual">Writes whole pages to new files. It does not change the open document.</p>

      <div className="tool__config">
        <Field label="Mode" htmlFor="split-mode">
          <select
            id="split-mode"
            className="input"
            value={mode}
            onChange={(event) => {
              setMode(event.target.value as SplitMode);
            }}
          >
            <option value="ranges">Ranges</option>
            <option value="everyN">Every N pages</option>
            <option value="everyPage">Every page</option>
          </select>
        </Field>

        {mode === 'ranges' ? (
          <Field label="Pages" htmlFor="split-ranges" error={parsed.error?.reason}>
            <input
              id="split-ranges"
              className="input"
              value={raw}
              placeholder="1-5, 7, 9-12"
              onChange={(event) => {
                setRaw(event.target.value);
              }}
            />
          </Field>
        ) : null}

        {mode === 'everyN' ? (
          <Field label="Pages per file" htmlFor="split-every" error={parsed.error?.reason}>
            <input
              id="split-every"
              className="input"
              inputMode="numeric"
              value={every}
              onChange={(event) => {
                setEvery(event.target.value);
              }}
            />
          </Field>
        ) : null}

        {parsed.error !== null && mode === 'everyPage' ? (
          <p className="field__error">{parsed.error.reason}</p>
        ) : null}

        <Field label="Destination folder" htmlFor="split-destination">
          <div className="tool__inline">
            <input
              id="split-destination"
              className="input"
              value={destination}
              readOnly
              placeholder="Choose a folder"
            />
            <Button variant="secondary" onClick={chooseFolder}>
              <FolderOpen size={14} />
              Browse
            </Button>
          </div>
        </Field>

        <Field label="If a file exists" htmlFor="split-collision">
          <select
            id="split-collision"
            className="input"
            value={collision}
            onChange={(event) => {
              setCollision(event.target.value as Collision);
            }}
          >
            <option value="keepBoth">Keep both</option>
            <option value="replace">Replace</option>
            <option value="skip">Skip</option>
          </select>
        </Field>
      </div>

      <div className="tool__preview">
        <strong>{describeSegments(parsed.segments)}</strong>
        <ul className="tool__output-list">
          {parsed.segments.slice(0, 8).map((segment) => (
            <li key={`${segment.start}-${segment.end}`}>
              {segment.filename} <span className="text-faint">{`${segment.start + 1}-${segment.end + 1}`}</span>
            </li>
          ))}
        </ul>
        {parsed.segments.length > 8 ? (
          <span className="text-faint">{`…and ${parsed.segments.length - 8} more`}</span>
        ) : null}
        {progress !== null ? (
          <>
            <ProgressLine value={progress.done} total={progress.total} label="Splitting pages" />
            <span className="text-faint">{`${progress.done} of ${progress.total}`}</span>
          </>
        ) : null}
        {error === '' ? null : <p className="field__error">{error}</p>}
        {results.length > 0 ? (
          <span className="text-faint">{`${results.filter((result) => result.ok).length} written, ${results.filter((result) => !result.ok).length} failed`}</span>
        ) : null}
      </div>

      <footer className="tool__footer">
        <Button variant="ghost" onClick={closeTools}>Cancel</Button>
        {busy ? (
          <Button
            variant="secondary"
            onClick={() => {
              if (activeJob.current !== null && activeJob.current !== 'pending') {
                void cancel_job(activeJob.current);
              }
            }}
          >
            Cancel split
          </Button>
        ) : null}
        <Button
          variant="primary"
          disabled={busy || parsed.error !== null || parsed.segments.length === 0 || destination === ''}
          onClick={perform}
        >
          {`Split into ${parsed.segments.length} files`}
        </Button>
      </footer>
    </div>
  );
}
