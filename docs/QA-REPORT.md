# Libellus — Static QA Report

| | |
|---|---|
| Audit date | Not read. No command was run to query the system clock; this report is dated only by the session in which it was written. |
| Scope | Full source tree of `F:/Web Project/Libellus` as it currently stands: `docs/*`, `README.md`, `src/**/*.ts|tsx|css`, `src-tauri/src/**/*.rs`, `Cargo.toml`, `tauri.conf.json`, `capabilities/default.json`, `package.json`, `tsconfig*.json`, `vite.config.ts`, `index.html`. |
| Method | Selective reading only. **No command was run. Nothing was compiled, type-checked, built, rendered, launched, or executed.** |
| Verification status | **Every claim below is a statement about source text that was read, not about observed behaviour.** No test in this report was executed and no test result is asserted. |
| Intended reader | Team lead and engineer, before the user's first `npm install && npm run icon && npm run tauri dev`. |

---

## 1. Verdict

**FAIL**

One sentence: the code cannot survive the first build as written — two icon components are imported by name but never exported (`Keyboard`, `ChevronUp`) — and a separate data-loss defect in split cancellation deletes a pre-existing user file while leaving the partial output behind.

This is a static verdict. It does not claim that any other part of the application works; it claims only that the two blocker defects are visible in source and are sufficient to stop a first run.

---

## 2. Findings

Severity is used conservatively. **Blocker** = the project will not compile/run, or a core flow destroys data. **Major** = a P0/P1 behaviour is broken or missing. **Minor** = a defect with a narrow or cosmetic impact. **Note** = recorded for honesty, no fix required before first run.

| ID | Severity | `path:line` | What is wrong | Exact suggested fix |
|---|---|---|---|---|
| QA-01 | **Blocker** | `src/components/shell/TitleBar.tsx:15`; `src/components/palette/CommandPalette.tsx:22`; `src/icons/index.tsx:1-329` | `Keyboard` is imported from `../../icons` in two files. The icon module exports 30 components and `Keyboard` is not among them. `tsc` reports "Module '"../../icons"' has no exported member 'Keyboard'"; Vite dev leaves the binding `undefined` and React throws on render of `<Keyboard />`. Both consumers are mounted at startup (TitleBar inside ShellLayout; CommandPalette in App), so the app is dead on first run. | Add an exported `Keyboard` glyph to `src/icons/index.tsx`: `export function Keyboard(props: IconProps): ReactElement { return <Glyph {...props}><path d="M2.5 4.5h11v7h-11z"/><path d="M4 7h.01M6 7h.01M8 7h.01M10 7h.01M12 7h.01M4 9.5h8"/></Glyph>; }`. Confirm both imports resolve. |
| QA-02 | **Blocker** | `src/components/tools/MergeTool.tsx:17`; `src/icons/index.tsx:56-70` | `ChevronUp` is imported but the module exports only `ChevronDown`, `ChevronLeft`, `ChevronRight`. Same compile error and the same undefined-component failure when the Merge tool opens. | Add `export function ChevronUp(props: IconProps): ReactElement` mirroring `ChevronDown` with an inverted path (`M4 9.5 8 5.5 12 9.5`), or replace the two Up/Down icons with existing glyphs and update the import. |
| QA-03 | **Blocker** | `src-tauri/src/commands/tools.rs:248`, `src-tauri/src/commands/tools.rs:271-274`; `src-tauri/src/pdf/atomic.rs:63,67-88`; `src/components/tools/SplitTool.tsx:38` | Cancellation cleanup records `destination` (the requested filename) but the write went to `target.path()`. With the default `keepBoth` policy, `atomic::resolve` returns `stem_2.pdf`, so on cancel Rust deletes the **pre-existing** `stem.pdf` (user data loss) and leaves the newly written `stem_2.pdf` (partial output). The UI then reports "Partial files were removed", which is false. | Make `write_segment` return the actual written `PathBuf` and push that into `written_paths` (and only when this batch created it — a `skip` or a `replace` over an existing file must not be deleted). Filter results by that same path. Add an in-memory test that asserts the original file survives cancel under `keepBoth`. |
| QA-04 | Major | `src-tauri/src/source_store.rs:222-227`; `src/store/sessionStore.ts:397`, `src/store/sessionStore.ts:627-631` | Every write-back save changes the user file's `mtime` and head/tail bytes via temp+rename, but the Rust entry keeps the open-time fingerprint. The **second consecutive Save** therefore always sees `changed: true` and shows the false modal "This file changed outside Libellus." This is the exact double-save scenario the source store exists to protect. | After a successful write, re-fingerprint the destination and update the matching `Entry.fingerprint` in `SourceStore` (either inside `apply_plan` or via a small `note_saved(path)` command called from `writePlanTo`). Do not rely on `Date.now()` in `markSaved`: `sessionStore.ts:629` writes a JS timestamp that no later check uses. |
| QA-05 | Major | `src-tauri/src/commands/plan.rs:76-78`; `src-tauri/src/commands/tools.rs:91-93,212-214`; `src/lib/ipc.ts:183-209`; `src/components/shell/StatusBar.tsx:22-45`; missing `src/hooks/useJobProgress.ts` | Each long command mints a job id and emits `job:progress`/`job:done`, but no command returns the id to the caller. `cancel_job` therefore cannot be addressed from `save`/`saveAs`, and StatusBar has no progress or Cancel slot. SplitTool discovers the id from the first event (`SplitTool.tsx:70-72`), which arrives only after the first file is written; that is the only working cancel path, and it misses the first file. PRD R-43 (P0) and the status-bar job slot are not implemented. | Add `jobId` to `SaveOutcome`, `CompressOutcome` and `SplitOutcome`; add a `useJobProgress()` hook that subscribes to both events; render `ProgressLine` + Cancel in `StatusBar.tsx` wired to `cancel_job`. Emit one `job:progress` before the first unit of work so the id is known immediately. |
| QA-06 | Major | `src/hooks/useVirtualColumn.ts:127-131`; `src/components/viewer/VirtualColumn.tsx:371-392` | The 12-mounted-canvas ceiling exists only in a comment. `start`/`end` are computed from an 800 px overscan, with no clamp. At 25% zoom or on short pages, `scrollTop + viewport + 1600 px` spans well over 12 pages, so every one of them is mounted as a `<PageView>` with a canvas. The 4 concurrent **render** slots are real (`pdfSource.ts:287`), but they do not bound mounted canvases (M3/M4). | In `useVirtualColumn`, clamp: `const end = Math.min(rawEnd, start + 11);` (and keep `start >= 0`). Add an assertion or a note in `VirtualColumn` that `slice(start, end + 1).length <= 12`. |
| QA-07 | Major | `src/components/home/HomeScreen.tsx:106-111`; `src/components/shell/ShellLayout.tsx:64-86` | A multi-file drop opens only the first PDF and toasts "Merging several files is not part of this build." The Merge tool is fully implemented and expects a prepopulated list. PRD A-2 (P0) requires multi-file drops to open Merge in drop order. `useDropFiles` is mounted only on Home, so dropping onto the Workspace does nothing at all, also contrary to A-2. | Add a `mergePrefill: string[]` field to `uiStore`; on multi-drop call `openTools('merge')` and have `MergeTool` probe those paths on mount. Mount `useDropFiles` in `ShellLayout` (disabled while a modal is open) and route its paths the same way. |
| QA-08 | Major | `src/lib/shortcuts.ts:15-60`; `src/lib/commands.ts:166,179,325,338,449-466`; `src/App.tsx:72-103`; `src/components/shell/TitleBar.tsx:24` | The single binding table still carries its B3 comment and stops at 17 entries. Save, Save a copy, palette, shortcut sheet, settings, undo/redo, quit, close, organize and rotate are bound in handlers but absent from `ShortcutId`/`SHORTCUTS`. Consequently the shortcut sheet (PRD F-3, P0) omits every B4 shortcut, and many palette rows show a blank shortcut. `PALETTE_HINT` is a hardcoded duplicate. | Extend `ShortcutId` and `SHORTCUTS` with the B4 bindings (`Mod+S`, `Mod+Shift+S`, `Mod+K`, `Mod+/`, `Mod+,`, `Mod+Z`, `Mod+Shift+Z`, `Mod+W`, `Mod+Q`, F1, `Mod+Shift+Up/Down`, `Alt+Up/Down`); replace `shortcut: ''` with `shortcutFor(...)` and `PALETTE_HINT` with `shortcutFor('palette')`. |
| QA-09 | Major | `src/components/organize/OrganizeGrid.tsx:64-86`; `src/lib/commands.ts:150-468` | Alt+Up/Down and Ctrl+Shift+Up/Down page movement are not implemented anywhere: the grid's key handler covers only Mod+A and Escape, and the command registry has no move command. `planOps.movePages` exists and is unused. PRD C-3/R-16 (P0) require the keyboard equivalent of drag reorder. | In `OrganizeGrid`, add an `Alt+ArrowUp/ArrowDown` branch calling `commit('Move pages', planOps.movePages(pages, selection, delta))`; expose it as a command so the palette and shortcut sheet list it. |
| QA-10 | Major | `src-tauri/src/pdf/graft.rs:169-173`; `docs/DEVIATIONS.md:83,129,149` | The graft builds a fresh catalog containing only `/Type` and `/Pages`. `/Outlines`, `/Names` and `/PageLabels` from every source are dropped on every save. Saving a bookmarked PDF silently loses its bookmarks, which is user-visible data loss outside the PRD's deferred table. | Deep-copy the source catalog's `/Outlines`, `/Names` and `/PageLabels` trees into the output catalog with the same per-page remap discipline used for `/Annots`, or add the gap explicitly to `docs/DEVIATIONS.md` and to the README limits so it is an accepted v1 limitation. |
| QA-11 | Major | `src/store/sessionStore.ts:193-203`; `src-tauri/src/commands/document.rs:171-176`; `src/lib/pdfSource.ts:100-107` | A password-protected PDF is rejected before a session is created (`needsPassword` → `lastError`), even though a password field is described in PRD §8. The Rust probe ignores the password argument entirely, `getDocument` is called without `password`, and no retry path exists. `wrong_password` is defined but never emitted. The README calls this a known limit, but PRD §8 makes the prompt a required behaviour. | Pass the entered password to `getDocument({ data, password })` and keep the session only after decryption succeeds; have `probe_document` use the password to derive `pageCount`/`editable` and emit `wrong_password` on failure. If the team chooses not to ship it, remove the PRD claim from the README and record the deviation explicitly. |
| QA-12 | Minor | `src/components/viewer/Thumbnail.tsx:54`; `src/components/viewer/ThumbnailRail.tsx:71` | `ThumbnailRail` passes an already-effective rotation to `Thumbnail`, which calls `effectiveRotation(dim.baseRotate, rotation)` again for its frame box. For a source page with `/Rotate 90` the frame is sized for 180° while the canvas is rendered at 90°; thumbnails appear cropped or letterboxed. | In `Thumbnail`, compute `pageBox(dim, rotation, 1)` with the rotation prop as-is. Do not apply `effectiveRotation` a second time. |
| QA-13 | Minor | `src/lib/geometry.ts:49-52`; `src-tauri/src/pdf/graft.rs:368-371` | `effectiveRotation` rounds malformed `/Rotate` values to the nearest 90 while Rust's `normalise_rotation` rounds down. A file carrying `/Rotate 45` displays at 90 but is saved at 0. The comment in `geometry.ts` acknowledges the divergence rather than removing it. | Use the same fold in both places: `Math.floor(total / 90) * 90` in `effectiveRotation`, or round up in Rust. One function, one rule. |
| QA-14 | Minor | `src/components/viewer/PageView.tsx:88`; `src/components/viewer/Thumbnail.tsx:84`; `src/components/organize/PageTile.tsx:75` | Device pixel ratio is uncapped. The architecture's M3 budget assumes DPR ≤ 2; at DPR 3 each canvas uses 2.25× the planned backing store. | `const dpr = Math.min(window.devicePixelRatio > 0 ? window.devicePixelRatio : 1, 2);` in all three call sites, ideally via one shared helper in `geometry.ts`. |
| QA-15 | Minor | `src-tauri/src/lib.rs:82-84`; `src-tauri/src/pdf/atomic.rs:165-183` | The startup sweep is called only on the source cache and config root, but every user-file write stages `<dest>.libellus-tmp` **beside the user's file**. A crash during Save leaves debris next to the document forever, contrary to the comment at `lib.rs:79-81`. | Also sweep `prefs.lastSaveDir` and `prefs.lastOpenDir` for `*.libellus-tmp`, age-gated so a live second instance is not disturbed (the source sweep already uses a 60 s grace period). |
| QA-16 | Minor | `src/components/common/ConfirmDialog.tsx:22-38` | The confirmation dialog has autofocus and Escape, but no Tab focus trap and no focus return to the invoking control. The architecture assigns it both. | Reuse the trap from `ToolsModal.tsx:77-97` and the `returnFocus` field in `uiStore` (set in `requestConfirm`, restored in `dismissDialog`/`closeDialog`). |
| QA-17 | Minor | `src/components/tools/MergeTool.tsx:176`; `src/components/tools/SplitTool.tsx:262`; `src/components/tools/CompressTool.tsx:119`; `src/components/tools/ToolsModal.tsx:131-134` | Each tool's Cancel button calls `closeTools()` directly, bypassing the shell's `close()` and its "discard staged work" confirmation. Switching tool tabs calls `openTools` again, overwriting `returnFocus` with a button inside the modal; closing later returns focus into unmounted DOM. | Route all four Cancel buttons through the shell's `close()` (export it or put the policy in `uiStore`). On tab switch, preserve the original `returnFocus` rather than calling `openTools`. |
| QA-18 | Minor | `src/components/common/Button.tsx:42`; `src/components/common/IconButton.tsx:50`; `src/components/palette/CommandPalette.tsx:138`; `src/components/shell/LeftRail.tsx:63` | Disabled reasons are attached as `title` on the disabled `<button>` itself. Browsers do not show native tooltips on disabled controls, so the reason is invisible — exactly the failure the `disabledReason` prop is meant to prevent. | Render the reason as visible text beside the control, or place the `title` on a non-disabled wrapper `<span>` with `aria-describedby` pointing at it. |
| QA-19 | Minor | `src/lib/ipc.ts:19-20` | The header still states that `read_file_bytes` returns a JSON number array (the B1 fallback). The implementation at `ipc.ts:134-169` decodes base64. The stale comment invites a future engineer to "fix" the working transport. | Update those two lines to describe base64, matching `types.ts:200-208` and `DEVIATIONS.md:54-64`. |
| QA-20 | Minor | `src/components/home/RecentList.tsx:86-93`; `src/store/recentStore.ts:48-55` | `loading` and hydrate failure exist in the store but no component renders skeletons or the "Recent files could not be loaded." / "Clear list" state. The empty state omits the inline Open action required by PRD §6.1. | Render three 44px skeleton rows while `loading`; add an `error` flag to the store and render `ErrorPanel`-style inline copy with Clear list; add an Open button to `.recent__empty`. |
| QA-21 | Minor | `src/store/prefsStore.ts:73-77`; `src-tauri/src/lib.rs:91` | Geometry is restored in Rust but `setWindow` has no caller: nothing ever persists window size or position. PRD F-5 is a reader with no writer. | Call `setWindow` on a debounced `resize`/`move` handler in `ShellLayout` (Tauri window APIs are needed for position; use `appWindow.position()`/`outerSize()`). |
| QA-22 | Minor | `src/components/home/HomeScreen.tsx:33,158` | The Home Settings button is disabled with "Settings are not part of this build." while `SettingsModal`, `prefsStore` and its command-palette entry are fully implemented (B4). A stale B3 placeholder in a shipped screen. | Remove `disabled`/`disabledReason` and call `useUiStore.getState().setSettingsOpen(true)`. |
| QA-23 | Minor | `src/styles/tokens.css:22`; `src/styles/layout.css:63`; `src/styles/organize.css:75` | Anti-slop scale violations: `--text-28: 28px` is outside the permitted type scale (11/12/13/14/16/20); `.home__content` uses `padding: 96px`; `.tile[data-selected]` uses `padding: 7px` (a border compensation, but still off the 4/8/12/16/24/32/48 set). | Use `--text-20` for the headline, `var(--space-7) 24px var(--space-7)` for Home padding, and a border-based compensation that keeps padding at `var(--space-2)` (e.g. `outline` for selection instead of changing border width). |
| QA-24 | Minor | `src/store/searchStore.ts:139`; `src/lib/pdfSource.ts:228-234` | No case-sensitivity toggle (PRD B-7), and `flattenText` concatenates text items with no separator, so a phrase spanning two spans can never match. Offsets stay internally consistent with the TextLayer, but search fidelity is reduced. | Add a `caseSensitive` flag to the store/UI; join items with a space in `flattenText` and derive match offsets from the same joined string (TextLayer uses that string already). |
| QA-25 | Minor | `src/components/organize/OrganizeGrid.tsx:76-79` | Escape in Organize clears selection but never exits Organize. PRD §6.3 and §7.3 call for a second press to exit, and C-1 explicitly requires Esc to exit without discarding changes. | Track whether a selection was just cleared and, on the next Escape, call `runCommand('modePages')`. |
| QA-26 | Note | `package.json:9`; `tsconfig.json:13,23`; `docs/DEVIATIONS.md:108` | `tsc -b` on a non-composite root with `noEmit: true` and no `references` is flagged `[VERIFY]`. Concrete failure mode if the installed TypeScript rejects it: `npm run build` aborts before `vite build`, so `dist/` is never created and `tauri dev`/`generate_context!` then fails against `frontendDist`. This could not be checked without executing `tsc`. | One-line fix from the engineer's own register: change `"build": "tsc -b && vite build"` to `"build": "tsc --noEmit && vite build"`. Safe to apply pre-emptively. |
| QA-27 | Note | `src/lib/pdfSource.ts:23-25`; `docs/DEVIATIONS.md:153-164` | Several pinned API shapes are still unverified: `Util` and `GlobalWorkerOptions` exports from `pdfjs-dist` 4.10, the `?url` worker import, `getViewport({rotation})` add-vs-replace semantics, `@tauri-apps/api/webview` drag-drop payload, and zustand v5 curried `create`. Each has a documented fallback. | Verify on the user's machine after `npm install`; do not change code preemptively. If the worker import fails, the fallback is already written in `DEVIATIONS.md:157`. |
| QA-28 | Note | `src-tauri/src/pdf/mod.rs:23`; `src-tauri/src/pdf/mod.rs:37` | `WARN_BYTES` (1 GiB) is defined but never reported to the UI, and the open ceiling is 256 MiB. The PRD "Large file" banner above 1 GB is therefore unreachable: those files are refused before the banner could appear. | Record as a known v1 limit alongside the 256 MB ceiling, or raise the ceiling with the range-reading protocol and then wire the banner. |

**Count:** 3 Blocker · 8 Major · 14 Minor · 3 Note (28 findings total).

---

## 3. Checklist results

`OK` means the source was read and the claim is supported. `ISSUE` means a concrete defect was found. `CANNOT-VERIFY` means the item needs execution or external state.

| Item | Result | Evidence / note |
|---|---|---|
| A1 — 13 Rust commands vs 13 TS wrappers | **OK** | `lib.rs:33-47` lists 13; `ipc.ts:119,134,172,183,193,202,212,217,222,227,232,237,242` defines exactly 13. |
| A2 — argument key agreement | **OK** | All 13 Rust commands carry `#[tauri::command(rename_all = "camelCase")]`; JS keys are `destPath`, `maxBytes`, `onCollision`, `overwriteSource`, `jobId`, etc. `password: null` maps to `Option<String>`. |
| A3 — Serialize field parity | **OK** | Checked `DocInfo`/`DocPermissions` (document.rs:32-76), `DocMetadata` (meta.rs:23-36), `SourceRef`/`PageEntry`/`PlanDoc`/`Segment`/`MetadataDraft` (plan.rs:39-91), `SaveOutcome` (plan.rs:28-36), `CompressOutcome`/`FileResult`/`SplitOutcome` (tools.rs:25-55), `SourceStatus` (source_store.rs:57-65), `Prefs`/`RecentsEntry`/`WindowGeometry` (config.rs:24-67), `AppError` (error.rs:86-94), `JobProgress`/`JobDone` (jobs.rs:84-104). All camelCase fields match `types.ts`. |
| A4 — error codes produced vs handled | **ISSUE** | 17 codes match exactly between `error.rs:20-55`, `types.ts:48-65` and `ipc.ts:43-61`. But `page_index_out_of_range` and `source_changed` have no dedicated canvas presentation outside `save`, `wrong_password` is never produced (QA-11), and most codes fall through to a generic toast. |
| B5 — import graph / named exports | **ISSUE** | Two phantom named exports: `Keyboard` (QA-01) and `ChevronUp` (QA-02). All other imports checked against the target files and resolved, including every B2–B4 symbol named in the brief (`ThumbnailRail`, `SearchBar`, `VirtualColumn`, `OrganizeGrid`, `ToolsModal`, `CommandPalette`, `runCommand`, `filterCommands`, `parseRanges`/`buildSegments`, `useDragReorder`, `setToolHasWork`). |
| B6 — CSS imports | **OK** | `main.tsx:23-31` imports nine stylesheets; all nine exist in the full tree (`layout.css` was absent from an earlier truncated listing but exists at `src/styles/layout.css`). No stylesheet is imported twice. |
| B7 — pinned package APIs | **CANNOT-VERIFY** | Wiring is consistent on paper: `package.json:15-28` pins `@tauri-apps/api ^2.4`, `plugin-dialog ^2.2`, `pdfjs-dist ^4.10.38`, `zustand ^5.0.2`; Rust pins tauri 2 + dialog 2 (`Cargo.toml:14-25`). Actual export shapes and worker semantics need `npm install` (QA-27). |
| B8 — `tsc -b` config | **ISSUE** | Non-composite root, `noEmit: true`, no `references` (`tsconfig.json:13,23`); failure mode and one-line fix recorded at QA-26. Cannot confirm without running `tsc`. |
| B9 — CSP / URLs / icons | **OK** | `worker-src 'self' blob:` covers the `?url` worker; `connect-src` includes `ipc:` and `http://ipc.localhost`; `devUrl http://localhost:1420` matches `vite.config.ts:10-11`; `frontendDist ../dist` is relative to `src-tauri/`; the five `icons/` entries match `npm run icon` (`package.json:12`, `README.md:77`) and `src-tauri/icons/` is gitignored. |
| C10 — one scroll container | **OK** | `ShellLayout.tsx:75-79` mounts Toolbar, SearchBar and one of `VirtualColumn`/`OrganizeGrid`; the only `.canvas` is `VirtualColumn.tsx:358`, styled once at `layout.css:462-467` with `overflow:auto`. `.viewer` is `overflow:hidden` (`viewer.css:16-22`). No nested `.canvas`. |
| C11 — 4 render slots / 12 canvases | **ISSUE** | 4 render slots enforced (`pdfSource.ts:286-298`, used by `PageView.tsx:79,110`); 2 thumb slots enforced (`pdfSource.ts:290`, `Thumbnail.tsx:75`, `PageTile.tsx:67`). The 12-canvas cap is not enforced (QA-06). |
| C12 — rotation arithmetic in `geometry.ts` only | **ISSUE** | Components do not invent `+90` or axis swaps, but `Thumbnail.tsx:54` applies `effectiveRotation` to an already-effective value (QA-12), and the JS/Rust rounding rules disagree (QA-13). |
| C13 — `commit` as sole writer of `pages` | **OK** | `sessionStore.ts:285-309` is the only mutation entry point; `undo`/`redo` (311-351) restore snapshots inside the same store, and `createSession`/`createFromPlan` build new sessions. No `pages:` assignment or `.splice` found in any other frontend file that was read. `plan.ts` functions return new arrays. |
| C14 — dirty state / double save / undo past save | **ISSUE** | Rotation result is correct: `probe_document` pins bytes at open (`document.rs:165-169`), the cache inode is unchanged by temp+rename, and `graft.rs:142-144` reads the source `/Rotate` each time, so two 90° saves produce 180°, not 270°. `savePoint` arithmetic (`sessionStore.ts:293-305,311-351,361-382,662-671`) handles undo past save and redo back correctly. The flow is still broken by the false external-change prompt (QA-04). |
| C15 — `verify_sources` before destructive writes | **ISSUE** | `sessionStore.save` calls it (`sessionStore.ts:397`). `saveAs` does not call it before writing over a source path (`:469-483`), and the write path itself never calls `validatePlan` before `apply_plan`. Merge/Split/Compress write new files or refuse source paths (`tools.rs:80-88`), so they do not need a source check. The save check false-positives after every write (QA-04). |
| C16 — split cancellation leaves no partial files | **ISSUE** | Default `keepBoth` deletes the wrong file and leaves the real one (QA-03). The sequential loop and result rewriting (`tools.rs:271-285`) are otherwise present. |
| C17 — tools modal behaviour | **ISSUE** | Focus trap implemented (`ToolsModal.tsx:77-97`); focus return implemented (`uiStore.ts:166-177`) but broken on tab switch; Escape with confirmation implemented (`:44-60`); primary labels correct (`MergeTool.tsx:178`, `SplitTool.tsx:280`, `CompressTool.tsx:121`, `MetadataTool.tsx:170`); backdrop intentionally inert. Cancel buttons bypass the confirmation (QA-17). |
| D18 — anti-slop CSS | **ISSUE** | No emoji seen in `src/`; no `!important` outside `reset.css:84,92-98`; no `linear-gradient`; hex literals outside token files are only `#ffffff` for paper (`viewer.css:40,247`, `organize.css:106`); radii are 2/4/8 px. Off-scale type/spacing values found (QA-23). |
| D19 — disabled controls carry a reason | **ISSUE** | Toolbar page controls all supply `disabledReason` (`Toolbar.tsx:85-134`); Home Settings does (`HomeScreen.tsx:158`). But the reason is a native tooltip on a disabled button (QA-18), and the Compress primary action is disabled at `CompressTool.tsx:120` with no reason at all when `before === 0`. |
| D20 — empty/error/loading states | **ISSUE** | Home empty ✓ (heading + imperative line, missing inline Open), workspace source-load error ✓ (`VirtualColumn.tsx:332-353`), no-search-results ✓ (`SearchBar.tsx:82-86`, `formatMatchCount`), damaged-PDF partial recovery ✗, large-file banner ✗ (QA-28), recents loading/error ✗ (QA-20), per-page loading placeholder ✓ (`PageView.tsx:143`). |

---

## 4. First-run command list for the user

Run from `F:/Web Project/Libellus`:

```sh
npm install
npm run icon
npm run tauri dev
```

`npm run icon` generates the five bundled icons listed in `src-tauri/tauri.conf.json:36-42`; without it `tauri-build` fails on Windows resource generation and `generate_context!` fails on the missing files. It only needs to run once (`README.md:77`).

Useful before debugging a build failure:

```sh
npm run build     # tsc -b && vite build; produces dist/ for frontendDist
npm run tauri     # Tauri CLI for packaging
```

**One known config fix, apply pre-emptively if the build stops at the type-check step:** change `package.json:9` from `"build": "tsc -b && vite build"` to `"build": "tsc --noEmit && vite build"` (QA-26). No other setup file needs editing for a first run.

**Do not expect the first run to succeed until QA-01 and QA-02 are fixed.** Those are source defects, not setup steps.

---

## 5. What I could not verify at all

The shell is broken in this session (every command exits with access violation `-1073741819`; ripgrep crashes identically). I did not attempt even one command. Consequently:

- **Compilation**: neither `cargo build` nor `cargo check` was run. No Rust type, trait bound, `lopdf` 0.34 API shape, `tauri` 2 signature, or macro expansion was validated. The `[VERIFY]` items in `DEVIATIONS.md:91-110` remain guesses.
- **Type-check**: no `tsc`, no `vite build`. Every TypeScript type claim above is inference from reading source. QA-01 and QA-02 are the only import defects proven by inspection; there may be others that only a compiler finds.
- **Rendering**: no browser, no WebView, no screenshot. Layout, theme switching, focus rings, canvas sizing, the single-scroll-container claim at runtime, and all CSS cascade interactions are unobserved.
- **Performance targets M1–M12**: none measured or measurable here. Cold start (<1000 ms), first-page paint (<400 ms), RSS ceilings, 60 fps scrolling, split <3 s, compress <10 s, zero outbound packets, keyboard-only completion and focus-ring coverage are all **unverified targets**, not results. `docs/MEASUREMENTS.md` does not exist.
- **Fixture-based graft correctness**: `tests/fixtures/*.pdf` and `src-tauri/tests/` were not created (`DEVIATIONS.md:15-22`). No identity/reorder/rotation/duplicate/annotation graft has ever been executed. The inline `#[cfg(test)]` modules were also not run.
- **Native dialogs**: `open`, `save` and folder picking, and `reveal_in_folder` on Windows/macOS/Linux, were not exercised. `@tauri-apps/plugin-dialog` API shapes are unverified.
- **Drag-and-drop**: the Tauri native `onDragDropEvent` payload shape and its behaviour in Tauri 2 (`DEVIATIONS.md:160`) were not exercised. Multi-file drop behaviour in QA-07 is a source-level finding only.
- **IPC at runtime**: command-name resolution, camelCase deserialization, base64 transfer, event delivery and the 256 MB ceiling were not observed end to end.
- **User's machine**: dependency resolution, icon generation, OS prerequisites and WebView2/WKWebView differences are outside this audit.

Nothing in this report should be read as "tested and passing." The verdict is a source-reading judgment about first-run survivability, nothing more.

---

## 6. Second-pass verification

Performed by the delivery lead after the fix round, by reading only. The environment still has no working shell (`-1073741819`), so this section is a source-reading judgment like the first, not an execution result.

**Revised verdict: `PASS-WITH-FINDINGS`** — the three original blockers are resolved in source; the remaining items are behaviour gaps, not build stoppers.

### Resolution of the original findings

| ID | Status | Evidence |
|---|---|---|
| QA-01 | Resolved | `src/icons/index.tsx:357` exports `Keyboard`; both importers resolve. |
| QA-02 | Resolved | `src/icons/index.tsx:349` exports `ChevronUp`; `MergeTool.tsx` resolves. |
| QA-03 | Resolved | `write_segment` returns `Result<(FileResult, Option<PathBuf>)>`; the loop pushes only batch-created paths; `Skip`/`Replace` return `None`. |
| QA-04 | Resolved | `source_store.rs` `note_saved` re-baselines the user path; `write_plan` calls it after a successful write. The cached inode is untouched, so double-rotation stays correct. |
| QA-06 | Resolved | `useVirtualColumn.ts:134` clamps `end` to `start + 11`. |
| QA-07 | Resolved | `uiStore.mergePrefill` + `MergeTool` mount probe; drops route single → open, multiple → Merge, in both Home and Workspace. |
| QA-08 | Resolved | `ShortcutId`/`SHORTCUTS` extended to the B4 bindings. |
| QA-09 | Resolved | `OrganizeGrid` handles `Alt+ArrowUp/Down` through `runCommand('moveUp'/'moveDown')`. |
| QA-12 | Resolved | `Thumbnail.tsx:56` uses `pageBox(dim, rotation, 1)` with the already-effective rotation. |
| QA-13 | Resolved | Both sides floor to a multiple of 90 (`geometry.ts:51`, `graft.rs`). |
| QA-14 | Resolved | `devicePixelRatioCapped()` in `geometry.ts`; three call sites use it. |
| QA-18 | Resolved | `Button`/`IconButton` wrap a disabled control in `.control-wrap` with `aria-describedby`; `.sr-only` added. |
| QA-19 | Resolved | `ipc.ts` header now describes the base64 transport. |
| QA-22 | Resolved | Home Settings opens `SettingsModal`. |
| QA-25 | Resolved | Second Escape in Organize returns to Pages. |
| QA-26 | Resolved | `build` is `tsc --noEmit && vite build`. |
| Dirty guard | Added | `OpenOutcome` union in `sessionStore.ts:66`; `openPath` refuses to replace a dirty session; `lib/openDocument.ts` owns the Save/Discard/Cancel dialog; all three entry points route through it. |

### New observations (not fixed)

| ID | Severity | Location | Observation |
|---|---|---|---|
| QA2-01 | Minor | `lib/openDocument.ts:51-56` + `sessionStore.save` | "Save and open" can save without opening when `save()` needs a second confirmation (source changed / missing). The write is dispatched asynchronously and `saveThenOpen` has already returned. The document is saved and remains open — no data loss, but the requested open does not happen. |
| QA2-02 | Minor | `common/Button.tsx:67-74` | A disabled button with a reason returns a `<span>` wrapper. A caller that relies on the button being a direct flex child (tool footers, toolbar end group) may see the control stop stretching. Needs a visual check on first run. |
| QA2-03 | Note | `sessionStore.save` | `saveInFlight` is cleared when the confirmation dialog is raised, then `writePlanTo` runs after the user confirms without the flag set. The race it guards is narrow, but the flag does not cover the confirmed path. |

### Still CANNOT-VERIFY
Compilation, type-check, rendering, native dialogs, drag-and-drop, the pdf.js worker under the Tauri origin, IPC at runtime, and every performance target. See §5; that list is unchanged.
