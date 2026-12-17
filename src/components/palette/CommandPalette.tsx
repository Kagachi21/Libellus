/**
 * The command palette.
 *
 * Every row comes from `lib/commands.ts`, including the `run` function. Typing a
 * shortcut here and pressing Enter does exactly what the toolbar button does,
 * because it is the same function object — there is no palette-only handler.
 *
 * Unavailable commands stay visible and disabled with their reason. Hiding them
 * would teach the user that the product has no such feature; a disabled row with a
 * cause is information.
 */

import { useEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent, ReactElement } from 'react';

import {
  Compress,
  Copy,
  FileText,
  Info,
  Keyboard,
  LayoutGrid,
  Minus,
  Plus,
  Search,
  Settings,
  Split,
  Trash,
} from '../../icons';
import { filterCommands, runCommand } from '../../lib/commands';
import { useUiStore } from '../../store/uiStore';

const VISIBLE_LIMIT = 8;

function Glyph({ name }: { name: string }): ReactElement {
  switch (name) {
    case 'plus': return <Plus />;
    case 'minus': return <Minus />;
    case 'save': return <FileText />;
    case 'copy': return <Copy />;
    case 'search': return <Search />;
    case 'file': return <FileText />;
    case 'layout': return <LayoutGrid />;
    case 'rotate': return <LayoutGrid />;
    case 'trash': return <Trash />;
    case 'split': return <Split />;
    case 'compress': return <Compress />;
    case 'info': return <Info />;
    case 'keyboard': return <Keyboard />;
    case 'settings': return <Settings />;
    default: return <FileText />;
  }
}

export function CommandPalette(): ReactElement | null {
  const open = useUiStore((state) => state.paletteOpen);
  const setOpen = useUiStore((state) => state.setPaletteOpen);
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const commands = useMemo(() => filterCommands(query).slice(0, VISIBLE_LIMIT), [query]);

  useEffect(() => {
    if (open) {
      setQuery('');
      setActive(0);
      inputRef.current?.focus();
    }
  }, [open]);

  useEffect(() => {
    setActive(0);
  }, [query]);

  if (!open) {
    return null;
  }

  const choose = (index: number): void => {
    const command = commands[index];
    if (command === undefined || !command.available) {
      return;
    }
    setOpen(false);
    runCommand(command.id);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>): void => {
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      setActive((current) => Math.min(current + 1, commands.length - 1));
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      setActive((current) => Math.max(current - 1, 0));
    } else if (event.key === 'Enter') {
      event.preventDefault();
      choose(active);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
    }
  };

  return (
    <div className="modal-backdrop modal-backdrop--top" onMouseDown={() => { setOpen(false); }}>
      <div
        className="modal palette"
        role="dialog"
        aria-modal="true"
        aria-label="Command palette"
        onMouseDown={(event) => {
          event.stopPropagation();
        }}
      >
        <input
          ref={inputRef}
          className="palette__input"
          placeholder="Type a command"
          aria-label="Type a command"
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
          }}
          onKeyDown={onKeyDown}
        />

        <ul className="palette__list" role="listbox">
          {commands.map((command, index) => (
            <li key={command.id}>
              <button
                type="button"
                role="option"
                aria-selected={index === active}
                className="palette__row"
                disabled={!command.available}
                title={command.reason}
                onMouseEnter={() => {
                  setActive(index);
                }}
                onClick={() => {
                  choose(index);
                }}
              >
                <span className="palette__glyph"><Glyph name={command.icon} /></span>
                <span className="palette__label">{command.label}</span>
                <span className="palette__category">{command.category}</span>
                <span className="palette__shortcut">{command.shortcut}</span>
              </button>
            </li>
          ))}
          {commands.length === 0 ? <li className="palette__empty">No matching command</li> : null}
        </ul>

        <footer className="palette__footer">
          <span>{`${commands.length} command${commands.length === 1 ? '' : 's'}`}</span>
          <span>↑↓ navigate · ↵ run · esc close</span>
        </footer>
      </div>
    </div>
  );
}
