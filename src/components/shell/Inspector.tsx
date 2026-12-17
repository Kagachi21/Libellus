/**
 * The 320px inspector: facts about the open file.
 *
 * Everything here is read-only. Metadata is edited in exactly one place — the
 * tools panel — and the inspector is the place you check what the file says. The
 * footer link opens that one editor.
 *
 * Rows are 28px with hairlines between them; labels are 11px uppercase, values
 * 12px mono. Numbers in mono because a page count and a byte size are read in a
 * column.
 */

import type { ReactElement } from 'react';

import { runCommand } from '../../lib/commands';
import { EM_DASH, basename, formatBytes } from '../../lib/format';
import { selectPageCount, useSessionStore } from '../../store/sessionStore';

interface RowProps {
  label: string;
  value: string;
}

function Row({ label, value }: RowProps): ReactElement {
  return (
    <div className="inspector__row">
      <dt className="inspector__key">{label}</dt>
      <dd className="inspector__value" title={value}>
        {value}
      </dd>
    </div>
  );
}

export function Inspector(): ReactElement {
  const session = useSessionStore((state) => state.session);
  const documentInfo = useSessionStore((state) => state.documentInfo);
  const pageCount = useSessionStore(selectPageCount);

  const file = session?.origin?.path;
  const size = session?.origin?.sizeBytes;

  return (
    <aside className="inspector" aria-label="Document inspector">
      <section className="inspector__section">
        <h2 className="inspector__key">Document</h2>

        <dl className="inspector__list">
          <Row label="File" value={file === undefined ? EM_DASH : basename(file)} />
          <Row label="Pages" value={String(pageCount)} />
          <Row label="Size" value={size === undefined ? EM_DASH : formatBytes(size)} />
          <Row label="PDF version" value={documentInfo?.pdfVersion ?? EM_DASH} />
          <Row
            label="Encryption"
            value={documentInfo === null ? EM_DASH : documentInfo.encrypted ? 'Password protected' : 'None'}
          />
        </dl>
      </section>

      <div className="inspector__footer">
        <button
          type="button"
          className="link-button"
          onClick={() => {
            runCommand('metadata');
          }}
        >
          Edit metadata
        </button>
      </div>
    </aside>
  );
}
