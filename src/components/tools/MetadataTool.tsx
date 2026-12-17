/**
 * Metadata editing. This is the only place in the product where metadata is
 * writable; the inspector shows what the file says, this tool shows what the user
 * is about to write.
 *
 * Saving marks the document dirty without writing anything: metadata travels as
 * part of `PlanPayload`, so the next save puts it in the output Info dictionary.
 * Producer and dates are read-only because they describe the file's origin, not
 * an intention the user can express.
 *
 * Keywords are chips rather than a free string so that a comma in a keyword is
 * impossible by construction; Rust still writes them as a comma-separated string,
 * which is the widest-compatible form.
 */

import { useEffect, useState } from 'react';
import type { ReactElement } from 'react';

import { X } from '../../icons';
import { EM_DASH } from '../../lib/format';
import type { MetadataDraft } from '../../lib/types';
import { useSessionStore } from '../../store/sessionStore';
import { useUiStore } from '../../store/uiStore';
import { Button } from '../common/Button';
import { Field } from '../common/Field';
import { IconButton } from '../common/IconButton';
import { setToolHasWork } from './ToolsModal';

const EMPTY: MetadataDraft = { title: null, author: null, subject: null, keywords: [], creator: null };

export function MetadataTool(): ReactElement {
  const session = useSessionStore((state) => state.session);
  const info = useSessionStore((state) => state.documentInfo);
  const setMetadata = useSessionStore((state) => state.setMetadata);
  const closeTools = useUiStore((state) => state.closeTools);
  const pushToast = useUiStore((state) => state.pushToast);

  const [draft, setDraft] = useState<MetadataDraft>(() => ({
    title: session?.metadata.title ?? null,
    author: session?.metadata.author ?? null,
    subject: session?.metadata.subject ?? null,
    keywords: [...(session?.metadata.keywords ?? [])],
    creator: session?.metadata.creator ?? null,
  }));
  const [token, setToken] = useState('');

  useEffect(() => {
    const changed = JSON.stringify(draft) !== JSON.stringify(session?.metadata ?? EMPTY);
    setToolHasWork(changed);
    return () => {
      setToolHasWork(false);
    };
  }, [draft, session?.metadata]);

  const set = (key: keyof Omit<MetadataDraft, 'keywords'>, value: string): void => {
    setDraft((current) => ({ ...current, [key]: value === '' ? null : value }));
  };

  const addToken = (): void => {
    const value = token.trim();
    if (value === '') {
      return;
    }
    setDraft((current) => ({
      ...current,
      keywords: current.keywords.includes(value) ? current.keywords : [...current.keywords, value],
    }));
    setToken('');
  };

  const save = (): void => {
    setMetadata(draft);
    pushToast({ message: 'Metadata updated. Save the document to write it.' });
    setToolHasWork(false);
    closeTools();
  };

  return (
    <div className="tool">
      <h2 className="tool__title">Metadata</h2>
      <p className="tool__factual">Edits the draft. Nothing is written to disk until the document is saved.</p>

      <div className="tool__config tool__two-column">
        <Field label="Title" htmlFor="meta-title">
          <input id="meta-title" className="input" value={draft.title ?? ''} onChange={(event) => set('title', event.target.value)} />
        </Field>
        <Field label="Author" htmlFor="meta-author">
          <input id="meta-author" className="input" value={draft.author ?? ''} onChange={(event) => set('author', event.target.value)} />
        </Field>
        <Field label="Subject" htmlFor="meta-subject">
          <input id="meta-subject" className="input" value={draft.subject ?? ''} onChange={(event) => set('subject', event.target.value)} />
        </Field>
        <Field label="Creator" htmlFor="meta-creator">
          <input id="meta-creator" className="input" value={draft.creator ?? ''} onChange={(event) => set('creator', event.target.value)} />
        </Field>

        <div className="tool__span-two">
          <Field label="Keywords" htmlFor="meta-keywords" hint="Press Enter or comma to add a keyword.">
            <div className="token-field">
              {draft.keywords.map((keyword) => (
                <span className="token-field__chip" key={keyword}>
                  {keyword}
                  <IconButton
                    label={`Remove keyword ${keyword}`}
                    onClick={() => {
                      setDraft((current) => ({
                        ...current,
                        keywords: current.keywords.filter((entry) => entry !== keyword),
                      }));
                    }}
                  >
                    <X />
                  </IconButton>
                </span>
              ))}
              <input
                id="meta-keywords"
                className="token-field__input"
                value={token}
                onChange={(event) => {
                  const value = event.target.value;
                  if (value.endsWith(',')) {
                    setToken(value.slice(0, -1));
                    setDraft((current) => ({
                      ...current,
                      keywords: [...current.keywords, ...value.slice(0, -1).split(',').map((entry) => entry.trim()).filter(Boolean)],
                    }));
                  } else {
                    setToken(value);
                  }
                }}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') {
                    event.preventDefault();
                    addToken();
                  }
                }}
                onBlur={addToken}
              />
            </div>
          </Field>
        </div>
      </div>

      <div className="tool__preview">
        <div className="tool__stat">
          <span className="tool__stat-label">Producer</span>
          <span className="tool__stat-value">{info?.metadata.producer ?? EM_DASH}</span>
        </div>
        <div className="tool__stat">
          <span className="tool__stat-label">Created</span>
          <span className="tool__stat-value">{info?.metadata.created ?? EM_DASH}</span>
        </div>
        <div className="tool__stat">
          <span className="tool__stat-label">Modified</span>
          <span className="tool__stat-value">{info?.metadata.modified ?? EM_DASH}</span>
        </div>
      </div>

      <footer className="tool__footer">
        <Button
          variant="ghost"
          onClick={() => {
            setDraft(EMPTY);
            setToken('');
          }}
        >
          Clear all
        </Button>
        <Button variant="primary" onClick={save}>Save metadata</Button>
      </footer>
    </div>
  );
}
