/**
 * Entry point.
 *
 * Import order is load order, and it matters here:
 *
 * 1. `tokens.css` — the custom properties everything else reads.
 * 2. `theme.css` — applies the palette to `html`, `body` and `#root`.
 * 3. `reset.css` — normalises the user agent, last of the three so its element
 *    rules win over the theme's.
 * 4. `primitives.css` — controls.
 * 5. `layout.css` — structure.
 * 6. `viewer.css`, `organize.css`, `tools.css`, `palette.css` — features.
 *
 * `applyInitialTheme` runs after the stylesheets exist and before React renders, so
 * the first painted frame is already the right theme. The stored preference lives
 * in Rust and arrives over IPC later; the `localStorage` mirror is what makes this
 * possible without a flash.
 */

import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import './styles/tokens.css';
import './styles/theme.css';
import './styles/reset.css';
import './styles/primitives.css';
import './styles/layout.css';
import './styles/viewer.css';
import './styles/organize.css';
import './styles/tools.css';
import './styles/palette.css';

import App from './App';
import { applyInitialTheme } from './hooks/useTheme';

applyInitialTheme();

const container = document.getElementById('root');

if (container === null) {
  throw new Error('index.html is missing the #root mount point');
}

createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
