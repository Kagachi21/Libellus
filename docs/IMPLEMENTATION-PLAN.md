# Libellus — Implementation Plan

| | |
|---|---|
| Version | 1.0 |
| Upstream | `docs/PRD.md`, `docs/ARCHITECTURE.md` |
| Shape | 18 tasks in 4 batches. Each batch ends in a state a person can look at and judge. |
| Precondition | **The shell is broken in this environment.** Nothing has been compiled. Every task below is written to be implementable without a working compiler in the planning session, and every uncertain API is flagged `[VERIFY]` with a fallback. |
| Rule for the engineer | If a `[VERIFY]` fails, take the documented fallback and record the deviation in `docs/DEVIATIONS.md`. Do not invent a third option mid-task. |

---

## 0. Batch map

| Batch | Theme | Tasks | Exit condition |
|---|---|---|---|
| **B1** | Scaffold + Rust engine. Every command works, no UI logic beyond a stub. | T-01 … T-06 | `cargo test` passes over the PDF fixture set; a throwaway dev screen can call every command and print its result; M1/M2/M3 are instrumented and produce numbers |
| **B2** | Design system + app shell + Home + state layer. | T-07 … T-10 | The app looks like Libellus, opens a real PDF from Home, and shows page count. No canvas yet. |
| **B3** | Viewer: virtualised column, thumbnails, zoom, text layer, search. | T-11 … T-14 | A 150-page PDF can be read comfortably at 60 fps, text can be selected and copied, search finds terms, page jump works |
| **B4** | Organize, tools, palette, shortcuts, save flow. | T-15 … T-18 | Every P0 story in PRD Groups A–G is completable keyboard-only, and a rotated/reordered/deleted document round-trips to disk correctly |

Dependency shape: B1 is a chain. B2 depends only on T-01. B3 depends on T-11's prerequisites inside B2. B4 depends on T-15's prerequisites inside B3. Within a batch, tasks are sequential; across batches, only the first task of each batch is blocked by the last of the previous one.

```mermaid
graph LR
  T01 --> T02 --> T03 --> T04 --> T05 --> T06
  T01 --> T07 --> T08 --> T09 --> T10
  T10 --> T11 --> T12 --> T13 --> T14
  T14 --> T15 --> T16 --> T17 --> T18
  T06 -.->|"commands available"| T10
  T04 -.->|"apply_plan"| T16
```

---

## 1. Task index

| ID | Title | Batch | Depends on | Priority |
|---|---|---|---|---|
| T-01 | Scaffold, error type, command stubs, typed IPC surface | B1 | — | P0 |
| T-02 | Source Store, fingerprints, atomic write, `libellus://` protocol | B1 | T-01 | P0 |
| T-03 | `probe_document`, `read_metadata`, `read_file_bytes`, `verify_sources`, prefs and recents | B1 | T-02 | P0 |
| T-04 | Graft engine and `apply_plan` | B1 | T-03 | P0 |
| T-05 | `compress_pdf`, `split_plan_to_dir`, job registry, cancellation | B1 | T-04 | P0 |
| T-06 | Instrumentation, PDF fixture set, limits, Rust integration tests | B1 | T-05 | P0 |
| T-07 | Design tokens, reset, primitives, layout CSS, icon set | B2 | T-01 | P0 |
| T-08 | State layer: types already exist, add plan ops, session store, ui/prefs/recent stores | B2 | T-07 | P0 |
| T-09 | App shell: layout grid, title bar, toolbar, status bar, rail, inspector | B2 | T-08 | P0 |
| T-10 | Home: top bar, drop block, recent list, open flow | B2 | T-09 | P0 |
| T-11 | Viewer core: pdf source, geometry, zoom, virtual column, page view | B3 | T-10 | P0 |
| T-12 | Navigation: thumbnail rail, current-page indicator, page jump, keyboard core | B3 | T-11 | P0 |
| T-13 | Text layer, selection and copy, in-document search | B3 | T-12 | P0/P1 |
| T-14 | Workspace states: inspector content, error panel, damaged and large-file states | B3 | T-13 | P0 |
| T-15 | Organize mode: grid, selection, drag reorder, batch bar, undo/redo | B4 | T-14 | P0 |
| T-16 | Save flow: save, save a copy, dirty model, close prompts, external change | B4 | T-15 | P0 |
| T-17 | Tools modal: merge, split, compress, metadata | B4 | T-16 | P0 |
| T-18 | Command palette, shortcut sheet, settings, accessibility pass | B4 | T-17 | P0 |

---

## 2. B1 — Scaffold and Rust engine

### T-01 — Scaffold, error type, command stubs, typed IPC surface

**Files**
- `package.json`, `tsconfig.json`, `tsconfig.node.json`, `vite.config.ts`, `index.html`, `src/vite-env.d.ts`
- `src/main.tsx`, `src/App.tsx` (dev stub: a list of buttons that call every command and print the result)
- `src/lib/types.ts` (the full type set from ARCHITECTURE §5.1 — write it once, completely)
- `src/lib/ipc.ts` (all 13 wrappers, complete, typed, error-normalising)
- `src-tauri/Cargo.toml`, `build.rs`, `tauri.conf.json`, `capabilities/default.json`
- `src-tauri/src/main.rs`, `src-tauri/src/lib.rs`
- `src-tauri/src/error.rs`, `src-tauri/src/state.rs`
- `src-tauri/src/commands/mod.rs`, and `document.rs`, `plan.rs`, `tools.rs`, `system.rs` — each command registered, each body `Err(AppError::internal("not implemented"))`

**Acceptance**
1. `npm run tauri dev` launches a window with the dev stub screen.
2. Clicking each of the 13 stub buttons produces `{code:"internal", message:"not implemented"}` in the UI, not an unhandled rejection.
3. `src/lib/ipc.ts` never throws a raw `string`; every failure is an `AppError`-shaped object.
4. `capabilities/default.json` grants only `core:default` and `dialog:default`. `Cargo.toml` contains no HTTP client, no `tauri-plugin-fs`, no `tauri-plugin-shell`.
5. `tsc --noEmit` is clean.

**Why all 13 stubs at once:** the IPC surface is the contract between two languages. Defining it in one task means `ipc.ts` and `types.ts` are written once and never churn; every later task fills in a body behind an interface that already exists.

**`[VERIFY]`**
| API | Risk | Fallback |
|---|---|---|
| `#[tauri::command(rename_all = "camelCase")]` | The attribute exists in Tauri 2 but the default may already be camelCase | Omit the attribute and name Rust params in camelCase-incompatible form, or send snake_case from JS — pick one and document it |
| `tauri::ipc::Response::new(Vec<u8>)` for `read_file_bytes` | Raw-bytes response type may differ | Return `Vec<u8>`; Tauri serialises it as a JSON array — slower but correct. Do not use base64 |

### T-02 — Source Store, fingerprints, atomic write, `libellus://` protocol

**Files**
- `src-tauri/src/source_store.rs`
- `src-tauri/src/pdf/fingerprint.rs`
- `src-tauri/src/pdf/atomic.rs`
- `src-tauri/src/protocol.rs`
- `src-tauri/src/state.rs` (wire the store in)
- `src-tauri/src/lib.rs` (register the protocol handler)
- `tauri.conf.json` (CSP from ARCHITECTURE §4.5)

**Acceptance**
1. Opening a file creates one entry under `app_cache_dir()/sources/`; `fs::hard_link` is attempted first, copy second, path-third fallback last. The chosen mode is returned as `stability`.
2. Deleting the cache entry does not delete or modify the user's file (verifiable by comparing the user file's bytes and mtime before and after).
3. `GET http://libellus.localhost/source/<key>` returns the full file with `Content-Length` and `Accept-Ranges: bytes`.
4. `Range: bytes=0-1023` returns 206 with a correct `Content-Range` and exactly 1024 bytes.
5. Writing a file to a destination whose parent does not exist returns `Io`, not a panic. Writing to a path in a read-only directory returns `ReadOnly`.
6. Killing the process mid-write leaves the original file intact and at most one `*.libellus-tmp` file behind, which the next startup sweep removes.

**`[VERIFY]`**
| API | Risk | Fallback |
|---|---|---|
| `Builder::register_uri_scheme_protocol("libellus", \|ctx, req\| …)` | **Highest-risk item in the plan.** Tauri 2 changed this closure from `(&AppHandle, &Request)` to `(UriSchemeContext<R>, http::Request<Vec<u8>>)`. Confirm the exact signature against the installed `tauri` 2.x before writing anything else in this task | Serve bytes over IPC only: `read_file_bytes` for all sizes, refuse files above 512 MB with `TooLarge`, and record the PRD §8 large-file row as unmet. The seam is `pdfSource.ts`, added in T-11 |
| Custom scheme hostname on Windows | Windows maps custom schemes to `http://<scheme>.localhost` | Build the URL in one function that branches on `navigator.userAgent` platform, called from exactly one place |
| `std::fs::hard_link` across volumes | Returns `EXDEV` | Catch, fall through to copy |

### T-03 — Probe, metadata read, byte read, source verification, prefs and recents

**Files**
- `src-tauri/src/commands/document.rs` (`probe_document`, `read_metadata`, `read_file_bytes`, `verify_sources`)
- `src-tauri/src/commands/system.rs` (`load_recents`, `store_recents`, `load_prefs`, `store_prefs`, `reveal_in_folder`)
- `src-tauri/src/pdf/metadata.rs` (read half only)
- `src-tauri/src/config.rs`, `src-tauri/src/recent.rs`
- `src-tauri/src/lib.rs` (`setup` restores window geometry from prefs before showing)

**Acceptance**
1. `probe_document` on a 200-page file returns `pageCount: 200` and takes under 60 ms warm.
2. On an encrypted file it returns `needsPassword: true` and `editable: false` without throwing; with the correct password it returns `pageCount` and `editable: true`; with a wrong password it returns `WrongPassword`.
3. On a file whose header is not `%PDF-` it returns `NotAPdf` naming the detected type.
4. `read_metadata` returns em-dash-able nulls for absent fields rather than empty strings, and preserves `/Producer` verbatim.
5. `store_recents` then `load_recents` round-trips, prunes to 12 most recent, and marks a deleted path `missing: true` without throwing.
6. `store_prefs` then app restart restores window size and position; geometry that would be entirely off-screen falls back to centred.
7. `verify_sources` reports `changed: true` after the file is touched externally, without modifying anything.

### T-04 — Graft engine and `apply_plan`

**Files**
- `src-tauri/src/pdf/plan.rs`
- `src-tauri/src/pdf/graft.rs`
- `src-tauri/src/pdf/inherit.rs`
- `src-tauri/src/pdf/metadata.rs` (write half)
- `src-tauri/src/commands/plan.rs`
- `src-tauri/src/pdf/limits.rs`

**Acceptance**
1. Identity plan over a 200-page file produces a file whose page count is 200 and whose rendered pages are visually identical (fixture-level check: page count, each page's `/MediaBox`, `/Rotate`, and content-stream byte length).
2. Reordering pages produces the reordered content: fixture pages are stamped with a unique text token per source index, and the output's page *n* contains token *n* of the expected source index.
3. Rotating page 3 by 90 four times produces `/Rotate 0`. Rotating a source page that already carries `/Rotate 270` by 180 produces `/Rotate 90`, not 450.
4. Duplicating page 5 produces two page objects with **different** object ids, each with `/Parent` pointing at the same `/Pages` node, and `Count` incremented by one.
5. Grafting a page from a document that inherits `/Resources` from an intermediate `/Pages` node produces an output page that carries its own `/Resources` and renders correctly standalone.
6. `apply_plan` with `destPath` equal to an existing source path writes via temp+rename, and the source's inode is preserved in the cache (verify the second save of a rotated page does not double-rotate — this is the Defect 1 regression test and it must exist).
7. Plan with zero pages returns `EmptyPlan`. Plan with `sourceIndex` past the end returns `PageIndexOutOfRange`. Plan referencing an encrypted source returns `Encrypted`. Nothing panics; no `unwrap()` in the command path.
8. `metadata` on the plan is written to the output Info dict; `/Producer` is preserved, not overwritten with a Libellus string.

### T-05 — Compress, split, jobs, cancellation

**Files**
- `src-tauri/src/pdf/compress.rs`
- `src-tauri/src/commands/tools.rs` (`compress_pdf`, `split_plan_to_dir`, `cancel_job`)
- `src-tauri/src/jobs.rs`
- `src-tauri/src/lib.rs` (event emission plumbing)

**Acceptance**
1. Compress of a 40 MB fixture completes and reports exact before/after bytes. Output opens with correct page count and no visible change.
2. Compress whose output would be ≥ input writes **no file** and returns `NoReduction` with the original size.
3. Compress never writes to the opened source path — attempting to pass the source path as `destPath` returns `InvalidPlan`.
4. Split of a 200-page file into 20 ranges produces 20 files named `<stem>_<start>-<end>.pdf` and completes in under 3 s.
5. `job:progress` events arrive no more than 10 per second per job. `job:done` always arrives, including on cancel.
6. Cancelling a split mid-run leaves zero output files and zero temp files, and returns `cancelled: true` with per-file results for whatever completed before the cancel.
7. Split with a colliding filename honours `onCollision` (replace / skip / keepBoth) consistently across the batch.

### T-06 — Instrumentation, fixtures, limits, Rust integration tests

**Files**
- `src-tauri/src/pdf/limits.rs` (finalise ceilings)
- `src-tauri/tests/` — a small harness over `tests/fixtures/`
- `tests/fixtures/` — PDFs: 1-page, 200-page text, 1000-page, object-stream, linearised, annotated, encrypted-user-password, encrypted-owner-only, truncated, zero-page, 300 MB
- `docs/MEASUREMENTS.md` — the numbers, once they exist

**Acceptance**
1. `cargo test` passes over the full fixture set, including the eleven cases in T-04 and T-05.
2. M1, M2, M3, M7, M8, M9 each produce a number written to a local file under a debug flag. No number is written in release builds and nothing is transmitted.
3. `docs/MEASUREMENTS.md` records measured values against the PRD targets and explicitly lists which ones miss.
4. `limits.rs` states one ceiling and the message: warn above 1 GB, refuse graft above 2 GB or 20 000 pages with `TooLarge`.

**Gate.** Do not start B2 until T-06's numbers exist. PRD §9 says the first engineering task after scaffolding must be instrumentation, so that the targets become falsifiable early rather than at the end. This plan honours that literally: B1 ends with measurements, before any UI polish.

---

## 3. B2 — Design system, shell, Home, state layer

### T-07 — Design tokens, reset, primitives, layout, icons

**Files**
- `src/styles/tokens.css`, `reset.css`, `primitives.css`, `layout.css`
- `src/icons/index.tsx`
- `src/main.tsx` (import order, theme applied before first paint)

**Acceptance**
1. `tokens.css` contains exactly the token values from the brief, for both themes, with no colour literal appearing anywhere outside this file except `#FFFFFF` for the page surface.
2. Switching `data-theme` on `<html>` changes every surface with no flash and no per-component work.
3. Focus ring: 2px accent, 2px offset, present on every interactive element, visible via `:focus-visible`, never removed.
4. `primitives.css` is the only stylesheet that styles a button or an input. A grep for `button {` finds it in exactly one file.
5. Every icon is an inline SVG component with `stroke-width="1.5"`, `fill="none"`, `stroke="currentColor"`. No emoji, no icon font, no external set.
6. `prefers-reduced-motion: reduce` disables all transitions globally from `reset.css`, not per component.
7. Radii in the built CSS are only `4px` and `8px`. Spacing values in the built CSS are only `4/8/12/16/24/32/48`.

### T-08 — State layer

**Files**
- `src/lib/plan.ts`
- `src/store/sessionStore.ts`, `uiStore.ts`, `prefsStore.ts`, `recentStore.ts`
- `src/lib/format.ts`
- `src/hooks/useTheme.ts`

**Acceptance**
1. `plan.ts` is pure: no React, no IPC, no `Date.now()`. Every operation returns a new array. Unit-testable without a DOM.
2. All six plan invariants from ARCHITECTURE §2.6 are enforced, and `validatePlan` returns the first violation with a code, not a boolean.
3. `sessionStore` is the only module that writes `pages`. Undo/redo works over 50 levels; `savePoint` correctly derives `dirty` after undo past a save and after redo back to it.
4. `rotate` accumulates mod 360 and returns to 0 after four rotations.
5. `format.ts` produces middle-ellipsised paths, relative times ("2 hours ago"), and byte sizes with tabular figures. All numbers in the UI go through it.
6. `useTheme` follows the OS live via `matchMedia` change events, and stops following when an override is set.

### T-09 — App shell

**Files**
- `src/components/shell/ShellLayout.tsx`, `TitleBar.tsx`, `Toolbar.tsx`, `StatusBar.tsx`, `LeftRail.tsx`, `Inspector.tsx`
- `src/components/common/Button.tsx`, `Menu.tsx`
- `src/App.tsx` (route Home ↔ Workspace, mount overlay slots)
- `src/styles/layout.css` (fill in the grid)

**Acceptance**
1. At 1280x800 with the inspector collapsed, the canvas region measures ≥ 70% of window area (PRD PP3). Verified by measuring, not by eye.
2. No toolbar exceeds 48px; the status bar is exactly 24px.
3. At 900x600 the inspector auto-collapses, then the rail; nothing overlaps; the toolbar overflows into a menu.
4. Title bar renders a tab strip of one, with a dirty dot slot that is wired but always off.
5. Every icon-only control has an accessible name and a tooltip containing its shortcut string (sourced from `shortcuts.ts`, which arrives in T-18 — until then use a literal and leave a `TODO(T-18)` marker).
6. Toolbar groups are separated by 1px hairlines. There is no shadow anywhere in the shell.

### T-10 — Home

**Files**
- `src/components/home/HomeScreen.tsx`, `RecentList.tsx`, `RecentRow.tsx`, `DropZone.tsx`
- `src/hooks/useDropFiles.ts`
- `src/components/common/ErrorPanel.tsx` (first use, for the store-unreadable state)

**Acceptance**
1. Empty state: "No documents yet" plus one imperative line and an inline Open action. No illustration.
2. Rows are 44px, a list not cards, keyboard navigable with Up/Down/Enter. Hover reveals remove and reveal-in-folder.
3. A row whose file is gone renders disabled with "File not found" in the path column and a "Locate…" action.
4. If recents take over 100 ms, three skeleton rows at exactly the final row height appear; shimmer is suppressed under reduced motion.
5. Dropping one PDF opens it; dropping N opens the Merge tool pre-populated in drop order; a mixed drop names the rejected file and still opens the others. The drop affordance is visible only during a drag.
6. Opening a real PDF creates a session, and the Workspace shows its page count and title in the correct format (`<filename> — Libellus`).
7. Footer strip shows the version and one factual line. No adjectives.
8. Cancelling the open dialog changes nothing and shows no error.

**Gate.** End of B2 review: screenshot Home and the empty Workspace. The design-review test from PRD PP2 applies — a reviewer must be able to name the specific typographic and spacing decisions.

---

## 4. B3 — Viewer

### T-11 — Viewer core

**Files**
- `src/lib/pdfSource.ts`, `src/lib/geometry.ts`
- `src/hooks/useZoom.ts`, `src/hooks/useVirtualColumn.ts`
- `src/components/viewer/VirtualColumn.tsx`, `PageView.tsx`
- `src/components/common/ProgressLine.tsx`
- `src/components/shell/StatusBar.tsx` (page and zoom wiring)

**Acceptance**
1. A 100-page document renders page 1 and is scrollable; only the pages in the virtualisation window have canvases, confirmed by counting `<canvas>` elements while scrolling (never more than 12).
2. Scrolling a 100-page document holds 60 fps with no frame over 32 ms (M5), measured, not assumed.
3. Zoom: fit width, fit page, numeric field 25–400%, ladder stepping with Mod +/- (25/50/75/100/125/150/200/300/400), Mod+0 fit width, Mod+1 fit page, Mod+2 actual size. A zoom change preserves the viewport-centre anchor.
4. Fit width recomputes on window resize; explicit zoom levels do not.
5. HiDPI: at DPR 2 the canvas is sized at 2x and scaled down in CSS, with no blur. Changing DPR re-renders with no stale canvas left behind.
6. The page surface is `#FFFFFF` in both themes with no dimming or opacity. The canvas backdrop uses the theme's backdrop token.
7. A page's plan rotation is applied on top of pdf.js's own `page.rotate` — a source page already rotated 90 displays at 180 when the plan adds 90, and the text layer (T-13) agrees.
8. Render tasks for pages leaving the window are cancelled, and dropped canvases set `width = height = 0` before release.
9. Loading state: a page-shaped placeholder at the first page's aspect ratio, plus an indeterminate line at the canvas top edge. Pages appear progressively; the document is never held behind a full-screen spinner.

**`[VERIFY]`**
| API | Risk | Fallback |
|---|---|---|
| `new Worker(new URL('pdfjs-dist/build/pdf.worker.min.mjs', import.meta.url), { type: 'module' })` | ESM worker under a Tauri custom origin may be blocked by CSP or by the origin's scheme | Bundle the worker as a Vite `?url` asset and set `GlobalWorkerOptions.workerSrc` to it; add `worker-src 'self' blob:` if a blob URL is used. Last resort is `useWorkerFetch: false` with main-thread rendering, which will cost M2 |
| `page.getViewport({ scale, rotation })` rotation semantics | Whether `rotation` replaces or adds to `page.rotate` | Read the actual value once at runtime and derive the formula in `geometry.ts` — it must be one function, not scattered arithmetic |

### T-12 — Navigation

**Files**
- `src/components/viewer/ThumbnailRail.tsx`, `Thumbnail.tsx`, `PageIndicator.tsx`
- `src/hooks/useKeyboard.ts`
- `src/components/shell/LeftRail.tsx` (thumbnail mode + disabled Outline segment)
- `src/lib/shortcuts.ts` (view and navigation subset)

**Acceptance**
1. Thumbnails render lazily with a concurrency cap of 2, and the rail is interactive before they finish.
2. Clicking a thumbnail scrolls that page into view and makes it current. Canvas scroll updates the active thumbnail; rail scroll does not move the canvas.
3. Current thumbnail: 1px accent border plus accent-tinted page number.
4. Mod+G or clicking the page indicator focuses a numeric input; Enter scrolls; out-of-range clamps with a brief inline hint; Escape cancels without moving.
5. Current-page indicator appears bottom-centre during scroll and fades 1 s after stillness; the status bar always shows page x of y.
6. PageDown/PageUp, Home/End, Space/Shift+Space all work.
7. The Outline rail segment renders **disabled with the reason** "This document has no outline." — not hidden (PRD §6.2).
8. `useKeyboard` respects focus in inputs, and the Escape chain resolves search → overlay → Organize in that order.

### T-13 — Text layer, selection, search

**Files**
- `src/components/viewer/TextLayer.tsx`, `SearchBar.tsx`
- `src/store/searchStore.ts`
- `src/components/shell/LeftRail.tsx` (search-results mode)
- `src/lib/pdfSource.ts` (`getTextContent` cache)

**Acceptance**
1. Text is selectable and drag-selection shows a highlight; Mod+C copies the selected text.
2. Mod+A selects the current page's text; a second press selects all pages; the first press shows a hint saying so.
3. Mod+F opens the find bar top-right of the canvas area; matches are counted ("3 of 17"); Enter and Shift+Enter cycle; active match uses accent, others a muted tint; case toggle off by default.
4. No-results is an inline message, never a modal.
5. Search results appear in the rail with snippet and page number; clicking one scrolls to that page and highlights the match.
6. Text content is cached per `sourceKey:sourceIndex`, not per `PageEntry.uid`, so duplicate entries do not re-extract.
7. The text layer's scale factor follows zoom and plan rotation without drift.

**`[VERIFY]`**
| API | Risk | Fallback |
|---|---|---|
| `pdfjsLib.TextLayer` / `renderTextLayer` export name in 4.10 | The class was renamed and re-shaped across 4.x | If the class API is unavailable, use `page.getTextContent()` and position spans manually against the viewport — more code, but it is the same data |

### T-14 — Workspace states

**Files**
- `src/components/shell/Inspector.tsx` (content)
- `src/components/common/ErrorPanel.tsx` (finalise), `Toast.tsx`, `ConfirmDialog.tsx`
- `src/components/viewer/VirtualColumn.tsx` (banner slots)
- `src/hooks/useJobProgress.ts`
- `src/App.tsx` (overlay mounts)

**Acceptance**
1. Inspector Document tab: metadata values read-only, file path, page count, file size, PDF version, encryption status, "Edit metadata" link into the Tools modal. Page tab: dimensions, effective rotation, per-page actions.
2. Inspector is collapsed by default, 320px when open, toggled by Mod+I and the toolbar button.
3. Error panel: one-line cause, the file path, and exactly two actions ("Open another file", "Reveal in folder"). Rail and toolbar stay functional.
4. Damaged-file partial recovery: the banner states the page reached and the title bar labels the document as partial recovery.
5. Large-file banner appears above 1 GB with the PRD's exact sentence.
6. Read-only target: Save disabled with a tooltip naming the cause, Save a copy becomes the accent action.
7. Status bar job slot shows progress and Cancel during a job, and the file size when idle — never an empty reserved region.
8. Toasts carry an inline Undo for 8 s after a destructive page action.

---

## 5. B4 — Organize, save, tools, palette

### T-15 — Organize mode

**Files**
- `src/components/organize/OrganizeGrid.tsx`, `PageTile.tsx`, `BatchBar.tsx`, `useDragReorder.ts`
- `src/store/sessionStore.ts` (selection model, undo integration)
- `src/store/uiStore.ts` (mode switch)
- `src/components/shell/Toolbar.tsx` (centre group swap)

**Acceptance**
1. Mode switch toggles Pages/Organize; the toolbar centre group becomes page operations; Esc exits Organize without discarding changes and the save indicator stays active.
2. Selection: click selects one and clears others; Mod+Click toggles; Shift+Click extends from a visibly distinct anchor; Mod+A selects all; Esc clears. Toolbar shows "4 pages selected"; only applicable actions are enabled, others disabled **with a reason**.
3. Drag reorder shows a 2px accent insertion rule between tiles, works at the very start and end, auto-scrolls near the edges, and cancels cleanly when dropped outside the window with no state change.
4. Alt+Up/Down moves the selection one position; Mod+Shift+Up/Down moves to start/end.
5. Rotate CW/CCW applies to selected pages, the tile renders rotated, the badge carries a rotation marker, and four rotations return to 0.
6. Delete: confirmation only above 10 selected pages; below that it acts immediately and is undoable; status bar reports "3 pages deleted" with inline Undo for 8 s; deleting every page is blocked with an inline explanation.
7. Duplicate inserts copies after the last selected page as one undo step. Insert-from-file offers all pages or a range, inserts after the selection (or at the end), one undo step.
8. Extract creates a new unsaved session with the selected pages in current order, suggested name `<source-stem> - pages <first>-<last>.pdf`, source untouched.
9. Undo/redo traverses 50 levels; every operation is exactly one undo step; a 500-page document reorders with no perceptible delay (M7).
10. Tiles are memoised by `uid` so a reorder of 500 tiles does not re-render 500 tiles.

### T-16 — Save flow

**Files**
- `src/store/sessionStore.ts` (save orchestration, dirty model, save points)
- `src/lib/ipc.ts` (use `verify_sources`, `apply_plan`)
- `src/components/shell/TitleBar.tsx`, `Toolbar.tsx`, `StatusBar.tsx` (dirty trio)
- `src/components/common/ConfirmDialog.tsx` (close prompt, external-change prompt, same-path prompt)
- `src/lib/format.ts` (suggested filenames)

**Acceptance**
1. Dirty state is three simultaneous signals: title marker glyph, accent-filled Save, tab dot. Never colour alone.
2. Mod+S on an on-disk document writes back atomically and confirms with a toast naming the file. Mod+Shift+S always opens the native save dialog with `<stem> - copy.pdf`, or `<stem>_edited.pdf` for a derived document.
3. Save on an origin-less document behaves as Save a copy; the menu entry reads "Save…" with an ellipsis.
4. `verify_sources` runs before every destructive write. If the file changed externally, a confirmation names the file and offers Save a copy. If the source is missing, the message is "The original file no longer exists." with a Save-a-copy action, and the in-memory document is never discarded.
5. Save-a-copy targeting the source path is detected and requires explicit confirmation defaulting to "Choose another name".
6. Read-only or locked target: specific cause named, "Save a copy instead…" offered, document stays dirty.
7. Closing a dirty document prompts Save / Don't save / Cancel and names the file. Cancelling the save dialog leaves the document dirty with no state change.
8. Undo past a save re-marks dirty. Redo back to the save point clears it.
9. **Regression test, must be automated or scripted:** open, rotate page 3, Save, rotate page 3 again, Save. The output has page 3 at 180, not 270. This is the Defect 1 / Source Store test and it is the single most important behaviour in the save path.
10. Save, save-a-copy, extract-to-disk and split all route through `apply_plan`; no second writer exists.

### T-17 — Tools modal

**Files**
- `src/components/tools/ToolsModal.tsx`, `MergeTool.tsx`, `SplitTool.tsx`, `CompressTool.tsx`, `MetadataTool.tsx`
- `src/lib/ranges.ts`
- `src/components/common/Field.tsx`, `ProgressLine.tsx`

**Acceptance**
1. One shell for all four: title, one line stating what it does and does not do, config region, preview region, footer with Cancel plus one primary action whose label names the outcome ("Merge 3 files into 1", "Split into 7 files", "Compress", "Save metadata").
2. Primary action stays disabled until valid, with the reason next to the field at fault. Escape cancels with confirmation when work would be lost. Focus is trapped and returns to the invoking control. Not dismissible by backdrop click after producing output. Widths differ per tool.
3. Merge: drag-reorderable file list, per-row page count and remove, live total, "Add files…" at the foot. Single file → "Select at least two files." Encrypted members rejected individually with the filename named, the rest proceed. Output is a new unsaved session.
4. Split: three modes, range input with token-level validation naming the offending token, live output list with filename and range and running total, destination folder picker, progress with Cancel, per-file result summary, "Reveal in folder" on completion. Zero output files is blocked before running.
5. Compress: input size before, one explanatory line about stream recompression and no image downsampling, then a before/after/percentage comparison. No quality slider. `NoReduction` reports "No reduction possible (12.4 MB). Nothing was changed." and writes no file.
6. Metadata: two-column form, Title/Author/Subject/Keywords/Creator editable, Producer and dates read-only, empty values show an em-dash placeholder, Keywords is a token input, "Clear all" footer-left as a secondary action, Save marks the document dirty and writes via the plan.
7. Metadata appears in exactly one place in the product. The inspector shows it read-only.
8. Collision handling in split offers Replace / Skip / Keep both applied to the whole batch, with the chosen rule shown.

### T-18 — Command palette, shortcut sheet, settings, accessibility pass

**Files**
- `src/components/palette/CommandPalette.tsx`, `ShortcutSheet.tsx`, `SettingsModal.tsx`
- `src/lib/commands.ts`, `src/lib/shortcuts.ts` (finalise: every binding, every command)
- `src/hooks/useKeyboard.ts` (finalise)
- `src/styles/primitives.css`, `layout.css` (contrast and focus audit fixes)

**Acceptance**
1. Mod+K opens a 640px palette anchored 18% from the window top, input autofocused with placeholder "Type a command", max 8 visible rows, rows show icon / label / muted category / right-aligned monospace shortcut, footer shows result count and two hints.
2. Arrow keys move, Enter runs, Escape closes. Fuzzy matching over names and aliases. **Unavailable commands appear disabled with the reason as a tooltip, never hidden.**
3. Palette opens in under 50 ms and routes through the same handlers as the toolbar and menus — no separate code path, especially for destructive commands.
4. Mod+/ and F1 open the shortcut sheet, grouped by category, generated from the live binding table. There is no hardcoded duplicate list anywhere.
5. Settings covers theme (System / Light / Dark), default save directory, and a link to the shortcut sheet. No account, sync, or telemetry section.
6. Keyboard-only pass of every P0 story in PRD Groups A–E succeeds (M11). Record the checklist result in `docs/ACCESSIBILITY.md`.
7. Every interactive element has a visible focus indicator (M12). Contrast: 4.5:1 body text, 3:1 UI boundaries and focus rings, both themes, checked with a contrast tool and recorded.
8. Reduced motion disables every transition, including thumbnail fades and skeleton shimmer.
9. Tab order follows visual order on every screen. Toolbar groups and the modal trap are correct.
10. A grep for emoji in `src/` returns nothing. A grep for `!important` returns nothing outside `reset.css`.

---

## 6. `[VERIFY]` register

Every API the engineer must confirm against the installed versions before relying on it. Ordered by how much of the plan depends on the answer.

| # | Item | Task | Fallback | Cost if fallback taken |
|---|---|---|---|---|
| V1 | Tauri 2 `register_uri_scheme_protocol` closure signature | T-02 | IPC-only bytes, 512 MB ceiling | 2 GB / 5000-page support lost; PRD §8 row unmet |
| V2 | `tauri::ipc::Response` raw byte response | T-01 | Return `Vec<u8>` as a JSON array | Slower open for files under 64 MB |
| V3 | pdf.js ESM worker under a Tauri custom origin (CSP `worker-src`) | T-11 | Worker as a Vite `?url` asset; then `useWorkerFetch: false` | M2 at risk; main-thread rendering |
| V4 | `page.getViewport({ rotation })` add-vs-replace semantics | T-11 | Derive the formula once at runtime | Localised to `geometry.ts` |
| V5 | `pdfjsLib.TextLayer` / `renderTextLayer` export shape in 4.10 | T-13 | Manual span positioning from `getTextContent()` | ~80 extra lines, same result |
| V6 | `#[tauri::command(rename_all = "camelCase")]` and serde field renaming agreeing | T-01 | Send snake_case end to end | Cosmetic |
| V7 | lopdf 0.34 `add_object` return type; `get_pages()` key convention (1-based) | T-04 | Ignore the return value (the pseudocode already does); read `get_pages()` once and assert the convention | Localised to `graft.rs` |
| V8 | `Document::with_version` and catalog construction in 0.34 | T-04 | Build the catalog dictionary explicitly and `add_object` it | Localised to `graft.rs` |
| V9 | `std::fs::hard_link` behaviour on the target platforms and filesystems | T-02 | Copy, then path-with-fingerprint | Undo-after-save guarantee degrades to `trim-on-save` |
| V10 | Tauri 2 native drag-drop event shape (`onDragDropEvent` path list) | T-10 | HTML5 `drop` with `File` objects is unavailable for paths in Tauri 2 — must use the native event | Would block A-2, so treat this as a blocker to resolve in T-10, not a fallback |

---

## 7. Deferred — explicitly not in the v1 build

| Item | PRD | Why deferred | Seam that keeps it cheap |
|---|---|---|---|
| Multi-document tabs | F-4, P1 | Per-tab history and dirty state is a large surface; the shell is built for it instead | `TitleBar.tsx` renders a strip of one; `sessionStore` is keyed by session id from day one; `Ctrl+Tab` exists in `shortcuts.ts` and no-ops with one session |
| Outline rail | §6.2 | The tree UI plus the disabled-with-reason state is a real surface | The rail's three-segment control ships with Outline rendering its disabled state |
| Print | §1.1 non-goal | Out of scope | None, deliberately |
| Page-number stamping | D-6, P2 | Content-stream injection is a different skill from grafting | `graft.rs` returns the page dictionary before insertion, so a stamp step slots in there without touching the plan |
| Initial view configuration | D-5, P2 | A separate Info-dict feature with its own UI | `pdf/metadata.rs` already writes the Info dict; three more keys |
| OS file association / open-with installer work | A-5, P1 | Packaging task, not application code | `app:open-file` event and the single-instance handler are built in T-01/T-03 |
| OCR, conversion, signatures, forms, annotations, cloud | §1.1 | Non-goals | None, deliberately |

---

## 8. Definition of done, per batch

| Batch | Done means |
|---|---|
| B1 | `cargo test` green over eleven fixture classes; `docs/MEASUREMENTS.md` exists with real numbers against M1/M2/M3/M7/M8/M9 and states which miss; no `unwrap()` in any command path; the dependency tree contains no network client |
| B2 | Home looks authored, not templated; a real PDF opens and reports its page count; the design-review test from PRD PP2 passes; every colour literal lives in `tokens.css` |
| B3 | 100-page document scrolls at 60 fps; text selects and copies; search finds and counts; page jump clamps; a 1000-page document stays inside the M4 memory ceiling |
| B4 | Every P0 story in Groups A–G completable keyboard-only; the double-rotation regression test passes; split produces correct per-file output with cancellation leaving nothing behind; no emoji, no `!important`, no shadow outside overlays |
