# Deviations from the plan — B1–B3

| | |
|---|---|
| Batch | B1 (T-01 … T-05, partial T-06), B2 (T-07 … T-10), B3 (T-11 … T-14) |
| Author | Engineer |
| Status | **Nothing in this batch has been compiled, type-checked, run or tested.** The shell in the working environment exits with an access violation (`-1073741819`) for every command, so `cargo`, `npm` and `git` are all unavailable. Every statement below about behaviour is a statement about code that has been read carefully, not about code that has run. |

This file records (1) what was deliberately not built and why, (2) every assumption flagged `[VERIFY]` in the source, and (3) the setup steps a person must run before the first build can succeed.

---

## 1. Not built, and why

### 1.1 T-06 skipped entirely

| Plan item | Status | Reason |
|---|---|---|
| `tests/fixtures/*.pdf` (11 files) | **Not created** | PDFs are binary. They cannot be authored by writing text, and there is no working shell to copy or generate them with. A fixture set authored by hand as bytes would be more likely to be wrong than the code it tests. |
| `src-tauri/tests/` integration harness | **Not created** | Every test in it needs a fixture. Writing a harness that cannot run and cannot find its inputs would be dead weight. |
| `docs/MEASUREMENTS.md` | **Not created** | There are no measurements. Writing the file with placeholders would be a lie about the state of the build. |
| `cargo test` green over eleven classes | **Not achieved, not attempted** | See above. |

**What was done instead.** Unit tests were written inline (`#[cfg(test)]` modules) in the modules whose logic is pure and whose inputs can be constructed in memory:

| Module | What the tests actually check |
|---|---|
| `error.rs` | Codes serialise as the snake_case identifiers the UI switches on; `detail` is omitted when absent; `PermissionDenied` maps to `read_only` |
| `pdf/fingerprint.rs` | FNV-1a is stable and distinguishing; keys are 16 hex characters; a size difference breaks a match |
| `pdf/atomic.rs` | Temp path keeps the directory; `keepBoth` counts up from `_2`; a missing parent is `io` |
| `pdf/plan.rs` | Empty plan, index past the end, a non-multiple-of-90 rotation (not clamped), duplicate uids, subset source filtering, overlapping segments |
| `pdf/graft.rs` | Rotation wraps and stays on the ladder (270 + 180 = 90); **a two-page in-memory document is grafted and the two duplicated entries get different object ids** — this is the §2.4 regression, built from `add_object` calls rather than a fixture |
| `pdf/compress.rs` | `is_identity` for identity, reorder, rotation and missing-page plans |
| `pdf/meta.rs` | ASCII and non-ASCII string round-trip; keyword splitting; a document with no Info dict reads as all nulls |
| `source_store.rs` | Opening a missing file errors rather than panics; an opened file is readable through its key; **releasing the cache does not touch the user's file** |
| `config.rs` | Defaults follow the OS; off-screen and too-small geometry rejected; the recent list prunes and sorts |
| `jobs.rs` | Job ids unique; cancelling an unknown id is not an error; register/cancel/retire round-trip |
| `commands/plan.rs` | A destination equal to a source path is detected |
| `commands/tools.rs` | `.pdf` extension appended when missing |
| `commands/document.rs` | The `/Encrypt` token search |
| `commands/system.rs` | Revealing a missing file is `not_found` |

### 1.2 V1 fallback taken: no custom URI scheme

`register_uri_scheme_protocol` and the `libellus://` scheme were **not implemented**. This is the plan's documented fallback for `[VERIFY] V1`, taken immediately rather than after a failed attempt, because it is the highest-risk item in the plan and it cannot be verified without a compiler.

Consequences, all of them recorded rather than hidden:

- `read_file_bytes` is the only way bytes reach the viewer.
- The openable ceiling is **256 MiB** (`pdf::MAX_OPEN_BYTES`, lowered in B3 when the byte transport was settled), and `probe_document` refuses above it with `too_large` naming the limit. The PRD §8 row for a 2 GB / 5000-page file is **not met** in this build.
- The CSP in `tauri.conf.json` lists `connect-src 'self' ipc: http://ipc.localhost asset: http://asset.localhost` instead of the architecture's `http://libellus.localhost libellus:`, because those origins no longer exist. `asset:` is retained for `convertFileSrc`.
- The seam for reinstating it is one function (`read_file_bytes` in `ipc.ts`) plus one builder call, exactly as ARCHITECTURE §6.3 says.

### 1.3 `read_file_bytes` returns base64 (B1 fallback replaced in B3)

B1 took the plan's V2 fallback and returned `Vec<u8>`, which Tauri serialises as a JSON number array. B3 **replaced** it: a 20 MB document was ~80 MB of JSON with twenty million elements to parse, which is unusable.

The implemented transport is:

- Rust: `base64 = "0.22"`, `base64::engine::general_purpose::STANDARD.encode(&bytes)`, command returns `Result<String, AppError>`.
- The bytes are read from the pinned source-store snapshot by key, falling back to the argument as a filesystem path only when no cache entry matches. `probe_document` already returns that key as `sourceKey`, so the viewer asks for bytes by key rather than by the user's path.
- TypeScript: `ReadFileBytesResult = string`; `ipc.ts` decodes once with `atob` into a `Uint8Array` and refuses a decoded length above 256 MB **before** allocating. Nothing above `ipc.ts` sees base64.

`tauri::ipc::Response` was not used because a wrong type name there is a compile error that kills the whole application. Base64 is the reason the open ceiling is 256 MiB rather than the parser's 2 GiB: the transport, not lopdf, is the constraint.

### 1.4 Files from ARCHITECTURE §4.1 that were not created

The batch file list was fixed by the lead. Four files the architecture names were folded into files that do exist:

| Architecture file | Where its content went | Why |
|---|---|---|
| `src-tauri/src/recent.rs` | `config.rs` | The recent list is one JSON file with one writer. A separate module for ~40 lines that share the config directory and the atomic-write helper would be a file boundary with nothing behind it. |
| `src-tauri/src/pdf/inherit.rs` | `pdf/graft.rs` | Inherited-attribute resolution is 20 lines used by exactly one caller and is meaningless without the copier. Keeping it separate would have meant exporting the copier's remap map, which is the one thing that must stay local. |
| `src-tauri/src/pdf/limits.rs` | `pdf/mod.rs` | Constants with no behaviour. `pdf/mod.rs` is the module root, so the ceilings are still one file away from every use. |
| `src-tauri/src/protocol.rs` | not created | Consequence of §1.2. |

### 1.5 Other deliberate omissions

| Omitted | Reason | Seam |
|---|---|---|
| Single-instance plugin | Not in the pinned dependency list. A second instance therefore does not raise the running one. | The `app:open-file` event name is defined in `types.ts`; wiring it needs the plugin plus one handler. `sweep_orphans` leaves cache entries younger than 60 s alone specifically so a second instance cannot delete a live session's sources. |
| OS "open with" / file association | Installer work, deferred in the plan itself (§7) | `app:open-file` event shape defined, unconsumed |
| Outline / bookmark preservation on save | The graft builds a fresh catalog with `/Pages` only. A source's `/Outlines`, `/Names` and `/PageLabels` trees are **not** carried into the output. | `graft_plan` returns before the catalog is built; copying a `/Outlines` tree is the same deep copy with a different root |
| `/Producer` on a merged document | Taken from the **first** source that has one. Merging three files cannot preserve three producers. | One line in `graft_plan` |
| Date fields on save | `apply_draft` writes Title/Author/Subject/Keywords/Creator and preserves Producer. It does not write `/CreationDate` or `/ModDate`, because inventing a creation date for a derived document would be a false statement about the file. | Three more `dictionary.set` calls |
| `prune_objects` in compress | Not part of the confirmed lopdf API surface for this build. Compression is `doc.compress()` plus a full re-serialisation, which is what the lead's rule 9 specifies. | One call in `pdf/compress.rs` |
| Zero-page output | `validate()` rejects an empty plan with `empty_plan`. A zero-page **source** opens (page count 0, PRD §8) but cannot be saved, because the output would be a PDF with no pages, which is not a valid document. | — |

---

## 2. `[VERIFY]` register — every guess in this batch

Each row is a place where the code depends on an API detail that could not be confirmed against the installed crate. The fix column is the exact change if the guess is wrong.

| # | Assumption | Where | If wrong |
|---|---|---|---|
| 1 | `tauri::async_runtime::JoinHandle<T>` resolves to `T` **or** `Result<T, JoinError>` — the shape differs across tauri 2 releases | `commands/mod.rs::run_blocking` | Nothing. The awaited value is discarded (`let _ = handle.await;`) and the result travels over an `mpsc` channel, which compiles under both shapes. This is why the code is shaped that way. |
| 2 | `#[tauri::command(rename_all = "camelCase")]` exists and renames argument keys to camelCase | all 13 commands | Change the attribute to `rename_all = "snake_case"` and the keys in `ipc.ts` to `dest_path`, `max_bytes`, … — one attribute per command, one object per wrapper. `ipc.ts` documents the convention in its header. |
| 3 | `Document::save_to` accepts `&mut File` and `&mut Cursor<Vec<u8>>` (i.e. its bound is `Write`, or `Write + Seek`, or `&mut dyn Write`) | `atomic.rs`, `commands/plan.rs`, `commands/tools.rs`, `compress.rs` | `File` implements `Write + Seek` and `Cursor` does too, so all three bound shapes accept both call sites. If the parameter is `&mut dyn Write`, unsize coercion handles it. |
| 4 | `Document::add_object` returns `ObjectId` (or `(u32, u16)`, which is the same type) | `graft.rs`, `meta.rs` | The page-tree rebuild depends on the id it returns. If it returns nothing, ids must be taken from `doc.objects.keys().max()` — the one place `max_id` arithmetic would have to come back. |
| 5 | `Document::compress()` takes no arguments | `compress.rs` | If it takes a flag or an options struct, one call site changes. |
| 6 | `Dictionary::set` is `set<K: Into<Vec<u8>>, V: Into<Object>>`, `get`/`has`/`remove` take `&[u8]` | everywhere | Keys are always passed as `&str` or `Vec<u8>`; values are always `Object`. Both accepted forms are covered. `get`/`remove` are always given `b"..."` literals, which coerce to `&[u8]`. |
| 7 | `Stream.dict` is public and assignable, and `Stream: Clone` | `graft.rs::copy_value` | The stream branch clones the source stream and swaps its dictionary rather than constructing a `Stream` literal, which would need every field. If `dict` is not public, content streams cannot be remapped and the graft fails on any file with indirect stream objects. |
| 8 | `doc.get_pages()` is 1-based | `graft.rs::source_page_id` | The `+1` is in exactly one function. |
| 9 | lopdf has no usable decryption entry point in the allowed API surface | `commands/document.rs::probe` | An encrypted file is reported `needsPassword: true`, `editable: false`, and page operations on it return `encrypted`. `wrong_password` is defined in the taxonomy but is **never produced** in this build. When a decryption path is confirmed, `probe` gains a branch and `editable` becomes true for a correct password. |
| 10 | `tauri::LogicalSize` / `tauri::LogicalPosition` are re-exported at the crate root | `lib.rs::restore_window` | Move the import to `tauri::dpi::{LogicalSize, LogicalPosition}`. |
| 11 | `tauri::Manager::path().app_cache_dir()` / `app_config_dir()` return `Result<PathBuf>` | `lib.rs::install_state` | Both are `unwrap_or_else`-guarded to a temp directory, so a signature change is a compile error at one call site and nothing more. |
| 12 | `tsc -b` accepts a root `tsconfig.json` with `noEmit` and no `references` | `package.json` build script | Change the script to `tsc --noEmit && vite build`. This is the only known-risky line in the frontend config. |
| 13 | Vite's `build.target: "chrome110"` string form is accepted | `vite.config.ts` | Use `['chrome110']`. |

---

## 3. Setup steps required before the first build

These are not code defects; they are things that cannot be produced by writing text files.

1. **Generate the icon set.** `tauri.conf.json` lists `icons/32x32.png`, `icons/128x128.png`, `icons/128x128@2x.png`, `icons/icon.icns`, `icons/icon.ico`. None exist. Run `npm install && npm run icon` once; `tauri icon app-icon.svg` generates all five. Until then `tauri-build` will fail on Windows resource generation and `generate_context!` will fail on the missing files. `src-tauri/icons/` is in `.gitignore` because it is generated.
2. **`npm install`** before `cargo build` if `generate_context!` complains about `frontendDist`. The standard Tauri flow (`npm run tauri dev`) handles this; a bare `cargo build` does not.
3. **`npm run build` once** to produce `dist/`, which the CSP and `frontendDist` point at.

---

## 4. Known behavioural limits, stated plainly

1. **A hard link shares the inode.** If another application modifies the user's file *in place* (rather than replacing it via rename), the pinned cache entry changes too, and the double-rotation guarantee is void for that session. Every mainstream editor and every one of our own writes uses rename, so this is a narrow case — but it is a real one, and it is the price of not copying the file.
2. **Compress buffers the whole output in memory** to compare sizes before writing. At the current 256 MiB open ceiling that is a 256 MiB allocation on top of the parsed document.
3. **Split writes are sequential**, not parallelised across two threads as ARCHITECTURE §9 (M8) suggests. Sequential is simpler and cannot interleave two writes into one directory; if M8 misses, the parallel step is localised to the loop in `split_plan`.
4. **The source store is trusted for the plan's `encrypted` / `editable` flags.** `validate()` reads them from the plan rather than re-deriving them, so a plan that claims an encrypted source is editable reaches the graft engine — where lopdf fails with `damaged` rather than writing a corrupt file. There is no security boundary here (single-user local app, no network), but it is not defence in depth.
5. **A grafted document carries no outline, no page labels and no named destinations.** Saving a file with bookmarks loses them. This is the largest user-visible gap in B1 and it is not in the plan's deferred table; it should be either fixed in B3 or added to that table.

---

## 5. B2 and B3 — decisions and remaining gaps

### 5.1 Hand-positioned text layer

`pdfjsLib.TextLayer` / `renderTextLayer` were **not used**. Their export shape changed across pdf.js 4.x and cannot be verified here. `src/components/viewer/TextLayer.tsx` builds one absolutely positioned span per `getTextContent()` item using the documented transform chain and an offscreen canvas 2D `measureText` for the horizontal correction. DOM measurement is never used: reading a span's width forces layout once per span. If `getTextContent` throws, the layer is simply absent and the page remains usable — no dialog.

### 5.2 The worker

`GlobalWorkerOptions.workerSrc` is set from `import workerSrc from 'pdfjs-dist/build/pdf.worker.min.mjs?url'` in `pdfSource.ts`. No `new Worker(...)`, no blob URL, no CDN. `getDocument` is called with `{ data, isEvalSupported: false, useSystemFonts: true, disableFontFace: false, cMapUrl: undefined }`. The CSP in `tauri.conf.json` already contained `worker-src 'self' blob:` from B1 and needed no change.

### 5.3 Shell wiring

`ShellLayout` mounts exactly one scroll container: `VirtualColumn` owns the `.canvas` element, the page column, the error panel and the page indicator. `SearchBar` is an absolutely positioned sibling after the toolbar and before the column, positioned against `.shell__main` (`position: relative` in `layout.css`). `LeftRail` keeps the Pages/Outline segmented header and delegates its list to `ThumbnailRail`. The B2 placeholder rules (`.rail__thumb*`, `.canvas__column`, `.canvas__page*`) were deleted from `layout.css`.

### 5.4 Still unmet

- **A grafted document carries no outline, no page labels and no named destinations.** Saving a file with bookmarks loses them. B3 gives the viewer a disabled Outline segment with the reason, but does not change the writer. This is still the largest user-visible gap and is not in the plan's deferred table.
- Organize, the palette, settings, tools, saving and page operations remain disabled with named reasons. They are B4.
- No performance number has been measured, and none is claimed here.

### 5.5 B2/B3 `[VERIFY]` register

| # | Assumption | Where | If wrong |
|---|---|---|---|
| 14 | `pdfjs-dist/build/pdf.worker.min.mjs?url` resolves as a Vite asset module | `pdfSource.ts`, `vite-env.d.ts` | The narrow `declare module` in `vite-env.d.ts` is the first thing to check; the generic `vite/client` `*?url` declaration is the fallback. |
| 15 | `pdfjsLib.Util.transform(viewport.transform, item.transform)` accepts plain number arrays and returns a 6-element transform | `pdfSource.ts`, `TextLayer.tsx` | Both functions are re-exported through `applyTextTransform` in one place, so the fix is local. |
| 16 | `page.getViewport({ scale, rotation })` **replaces** `page.rotate` rather than adding to it | `pdfSource.ts` page measurement, `TextLayer`, `renderPage` | This is ARCHITECTURE V4. If it adds, the rotation passed to all three call sites must become the plan rotation only; `geometry.effectiveRotation` stays the single source of truth. |
| 17 | `getCurrentWebview().onDragDropEvent` exists on `@tauri-apps/api/webview` and yields a payload discriminated on `type` with `paths` on `drop` | `useDropFiles.ts` | The switch reads `paths` only inside the `drop` case, so a `leave` variant without that field still type-checks. The import path is the single point of failure. |
| 18 | `ResizeObserver` is available in WebView2/Chrome 110 | `VirtualColumn.tsx` | Fall back to a window `resize` listener updating viewport size. |
| 19 | `create<T>()(...)` is the zustand v5 create form | all four B2 stores plus `searchStore` | Change to `create<T>((set, get) => …)`; no state shape changes. |
| 20 | `crypto.randomUUID` exists in the Tauri WebView origin | `sessionStore.ts` | A module-level counter is already the fallback. |
| 21 | React 19 accepts `ref` as a plain function-component prop | `Button`, `IconButton` | No B3 component passes a ref; deleting the prop is harmless. |
