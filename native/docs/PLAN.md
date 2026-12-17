# Libellus Native — Implementation Plan

| | |
|---|---|
| Document | Ordered task decomposition for the pure-Rust rewrite |
| Version | 2.0 |
| Upstream | `native/docs/ADR.md` (decisions), `native/docs/ARCHITECTURE.md` (structure, §2 file tree) |
| Shape | Batches and their exit conditions are in §0, which is the only place that counts tasks. T-01…T-31 are the v1.1 build; T-32…T-50 implement PRD v1.2; T-51…T-79 implement PRD v1.3. Each batch ends in a state a person can inspect and judge. |
| Precondition | **The shell is broken in this environment** (`-1073741819` for every command). Nothing has been compiled. Every task is written so its acceptance check can be performed by reading or by inspecting a produced file where possible, and every uncertain API is flagged `[VERIFY]` with a fallback. |
| No-build rule | The product owner has ruled that **nothing is built until the feature set is complete**. This plan is therefore a complete implementation plan, not an MVP slice. The consequence is that no acceptance check may say "if it compiles, ship it" — each one names the artefact or the reading that constitutes evidence. |
| Rule for the engineer | If a `[VERIFY]` fails, take the documented fallback and record it in `native/docs/DEVIATIONS.md`. Do not invent a third option mid-task. |

**Identifiers.** `N-xx` is **retired** and denotes nothing in this workspace. It is not a requirement id, not a task id, and not to be restored.

| Prefix | Means |
|---|---|
| `FR-xx` | PRD requirement: `FR-01`…`FR-34` from v1.1, `FR-35`…`FR-83` from v1.2, `FR-84`…`FR-115` from v1.3 |
| `R-xx` | PRD v1.0 requirement — cited only, never redefined |
| `T-xx` | plan task; §0 is the only place that counts them |
| `B1`…`B16` | batch |
| `N-xx` | **retired entirely — no document may use it for anything** |

---

## 0. Batch map

| Batch | Theme | Tasks | Exit condition |
|---|---|---|---|
| **B1** | Workspace, core document model, lopdf layer, CLI | T-01 … T-05 | `libellus-cli` can merge, split, rotate and reorder real PDFs, and `inspect` proves the page dictionaries are right. No window, no pdfium. |
| **B2** | pdfium, render crate, app shell, texture cache, viewer | T-06 … T-11 | A window opens, a real PDF renders, scrolling is smooth, thumbnails populate, and a missing pdfium produces a designed panel instead of a crash. |
| **B3** | Organize, crop, save, tools, text export | T-12 … T-16 | A page can be reordered, rotated, cropped, saved back to disk and proven correct by `inspect`; split/compress/metadata work; PDF→text/Markdown works. |
| **B4** | Annotations | T-17 … T-20 | A highlight, a sticky note, an ink stroke and a text comment can be drawn, saved, reopened, edited and deleted; third-party annotations survive a round trip. |
| **B5** | Watermark, page numbers, conversion | T-21 … T-25 | A watermark and page numbers land correctly on all four rotations; PDF→PNG/JPG, images→PDF and crop are complete with batch progress and cancel. |
| **B6** | OCR, tabs, polish, accessibility, packaging | T-26 … T-31 | OCR works behind a feature flag or is cleanly absent; tabs hold independent dirty state; every P0 story is completable keyboard-only; the installer builds inside 45 MB; the phase-1 network audit passes. |
| **B7** | Renderer, shell, viewer, organize, save | T-32, T-32a … T-36 | A window opens on a real PDF, pages render and scroll, a page can be replaced from another file, and a save written back over its own source verifies with `inspect`. |
| **B8** | Tools, sanitisation, markup, overlays, links, export | T-37 … T-42 | Split by range, size and bookmark writes verifiable outputs; a sanitised file has no scripts, attachments or off layers; all annotation subtypes carry `/AP`; exports round-trip through `inspect`. |
| **B9** | Import, OCR, security, comparison, automation | T-43 … T-47 | A clipboard image and a portfolio attachment become pages or files through existing entry points; encrypted opens and scoped repair verify with `probe`; batch and recorded actions produce per-file results. |
| **B10** | Network features | T-48 … T-50 | `libellus-net` is feature-gated out of the default build; connectors, the local-model assistant and service-backed features are inspectable without opening a socket. |
| **B11** | Text and structure | T-51 … T-55 | One paragraph model serves DOCX, table extraction and reflow; a block's text can be replaced and re-laid out at its own width, and a different face can be set on it. |
| **B12** | Objects, layers, redaction | T-56 … T-60 | An image on a page can be replaced, cropped, rotated and faded without moving anything else; layers list and toggle; a redacted region extracts as nothing, proved by a second run. |
| **B13** | Forms and signatures | T-61 … T-64 | A form can be created, detected, filled and calculated without executing any script; a file can be signed and verified against its certificate. |
| **B14** | Print, capture, import | T-65 … T-70 | An imposed print-ready PDF is written and handed to the OS; a screen region, a scan and an Office document each become pages through an entry point that already exists. |
| **B15** | Language, overlays, media | T-71 … T-76 | Spell check, page background, quick sign, multimedia inventory, RTL text and the two OCR extras each land on an entry point that already exists. |
| **B16** | Platform and service | T-77 … T-79 | Two more connectors, translation behind an imported pack, and a web build that touches no native dialog. |

Dependency shape: B1 is a chain. B2's first task depends on T-01 only. B3 onward each depend on the previous batch's engine work, not on its UI work, so the two tracks (engine, UI) can be interleaved if two people work in parallel. T-21 (content-stream builder) depends on T-19 (annotation write path), not on the watermark work — the builder is shared by annotations, overlays and the OCR text layer.

```mermaid
graph LR
  T01 --> T02 --> T03 --> T04 --> T05
  T01 --> T06 --> T07 --> T08 --> T09 --> T10 --> T11
  T11 --> T12 --> T13 --> T14 --> T15 --> T16
  T03 --> T17 --> T18 --> T19 --> T20
  T11 --> T20
  T19 --> T21 --> T22
  T16 --> T23 --> T24 --> T25
  T19 --> T26 --> T27
  T25 --> T28 --> T29 --> T30 --> T31
  T32 --> T32a --> T33
  T32 --> T34 --> T35 --> T36
  T36 --> T37
  T36 --> T38
  T36 --> T39
  T39 --> T40
  T39 --> T41
  T36 --> T42 --> T43
  T34 --> T44
  T36 --> T45
  T42 --> T46
  T40 --> T47
  T44 --> T47
  T47 --> T48 --> T49
  T48 --> T50
```

T-32 is a root of the v1.2 renderer track, as T-01 and T-06 are roots of their own tracks; it is not gated on T-31.

The v1.3 tasks, T-51…T-79, are graphed in §15.1 rather than here, so that neither diagram has to be redrawn when the other changes.

## 0a. Implementation status — source hand-off

This section records state, not a new promise. The task tables below remain the
acceptance authority; nothing here changes what a task means.

| Scope | Source state | Evidence state |
|---|---|---|
| T-01 … T-79 (B1 … B16) | Implemented in source, or refused with a named reason in `DEVIATIONS.md`. The fourteen hand-off tasks the owner ordered (#47 … #60) are source-complete; #60 is this documentation pass. | No compilation, test run, application launch, installer build or packet capture has happened in this workspace. |
| Acceptance criteria needing a compiler, a window, an installer or a network trace | Open. | They become checkable only when the owner builds on his machine. |
| Acceptance criteria stated as a source reading | Checked by reading during implementation. | Reading is the only evidence available here. |

Deferred by design, each with a named refusal rather than a silent stub: pixel
OCR recognition, macOS keychain storage, connector upload and sign-in without
a configured provider, OS print spooler control, the `wasm32` build, and the
`verify-ocr-pack.*` / `verify-ai-pack.*` scripts named in §2.1 but absent from
the tree.

Every `[VERIFY]` point in §8 — V1 … V33 and the eleven local points named
above that table — is **unconfirmed against a resolved lockfile**, because no
`Cargo.lock` exists here. Several rows in `DEVIATIONS.md` record a source
reading and a chosen fallback (V6, V7, V8, V9, V15, V17, V18, V19, V26, V29,
V32); those are decisions, not compiler evidence. At build time, start from
the full §8 register, resolve each against the generated lockfile, and append
the outcome to `DEVIATIONS.md`. A failure takes the documented fallback, never
a third option invented at the call site.

---

## 1. Task index

| ID | Title | Batch | Depends on | Priority |
|---|---|---|---|---|
| T-01 | Workspace skeleton, error taxonomy, geometry, limits, thread protocol | B1 | — | P0 |
| T-02 | Source store, plan model, plan operations, history | B1 | T-01 | P0 |
| T-03 | lopdf layer: load, inherit, graft, metadata, atomic write, the single write path | B1 | T-02 | P0 |
| T-04 | CLI: probe, pages, merge, split, rotate, inspect | B1 | T-03 | P0 |
| T-05 | Fixture generator and the structural test suite | B1 | T-04 | P0 |
| T-06 | pdfium fetch scripts, library loader, startup failure panel | B2 | T-01 | P0 |
| T-07 | Render crate: documents, raster, text, page geometry | B2 | T-06 | P0 |
| T-08 | App shell: main, theme, painter widgets, icons, layout | B2 | T-07 | P0 |
| T-09 | Render thread, job thread, texture cache, fast-scroll state machine | B2 | T-08 | P0 |
| T-10 | Viewer: continuous column, page painting, zoom, rotation, status bar | B2 | T-09 | P0 |
| T-11 | Thumbnail rail, outline state, inspector | B2 | T-10 | P0 |
| T-12 | Organize: grid, selection, drag reorder, batch bar, undo/redo | B3 | T-11 | P0 |
| T-13 | Crop: overlay, `/CropBox` write path, CLI crop | B3 | T-12 | P0 |
| T-14 | Save flow: write-back, copy, dirty trio, external change, close prompt | B3 | T-13 | P0 |
| T-15 | Tools: merge, split, compress, metadata, job slot with progress and cancel | B3 | T-14 | P0 |
| T-16 | PDF → text and PDF → Markdown, plus CLI text | B3 | T-15 | P0 |
| T-17 | Annotation model, page-space capture, `/Rect` and `/QuadPoints` | B4 | T-03 | P0 |
| T-18 | `/AP` appearance streams for all four subtypes | B4 | T-17 | P0 |
| T-19 | Annotation write path, import on open, third-party preservation | B4 | T-18 | P0 |
| T-20 | Annotation UI: tools, capture gestures, edit, delete, undo | B4 | T-19, T-11 | P0 |
| T-21 | Content-stream builder, image and form XObjects, base-14 font | B5 | T-19 | P0 |
| T-22 | Watermark and page numbers: spec, placement, dialog, CLI | B5 | T-21 | P0 |
| T-23 | PDF → PNG / JPG export with batch progress and cancel | B5 | T-16 | P0 |
| T-24 | Images → PDF with JPEG passthrough and alpha masks | B5 | T-23 | P0 |
| T-25 | Conversion UI: one export dialog, three modes | B5 | T-24 | P0 |
| T-26 | OCR engine trait, `ocrs` implementation, model packs, text-layer writer | B6 | T-19 | P0 |
| T-27 | OCR UI behind the feature flag, cancellation over 200 pages, CLI ocr | B6 | T-26 | P0 |
| T-28 | Command palette, shortcut sheet, settings, recents, drop, registry completeness | B6 | T-25 | P0 |
| T-29 | Multi-document tabs | B6 | T-28 | P1 |
| T-30 | Accessibility and keyboard pass, reduced motion, contrast record | B6 | T-29 | P0 |
| T-31 | Packaging, release profile, network audit, README, THIRD-PARTY | B6 | T-30 | P0 |
| T-32 | Render crate binding | B7 | — | P0 |
| T-32a | Texture cache, page transform and probe path | B7 | T-32 | P0 |
| T-33 | Shell: window, tabs, palette and keyboard access | B7 | T-32a | P0 |
| T-34 | Viewer: scroll, zoom, text layer and failure badges | B7 | T-32 | P0 |
| T-35 | Organize: thumbnails, page operations and replace page | B7 | T-34 | P0 |
| T-36 | Crop and save: collision policy and dirty state | B7 | T-35 | P0 |
| T-37 | Merge, split and compression | B8 | T-36 | P0 |
| T-38 | Metadata and sanitisation | B8 | T-36 | P0 |
| T-39 | Annotations, inspector and comment management | B8 | T-36 | P0 |
| T-40 | Stamps, overlays and Bates numbering | B8 | T-39 | P0 |
| T-41 | Bookmarks and links | B8 | T-39 | P0 |
| T-42 | Export: text, raster and image formats | B8 | T-36 | P0 |
| T-43 | Import: files, clipboard and portfolios | B9 | T-42 | P0 |
| T-44 | OCR and streaming search | B9 | T-34 | P0 |
| T-45 | Encryption, permissions and repair | B9 | T-36 | P0 |
| T-46 | Comparison and preflight | B9 | T-42 | P0 |
| T-47 | Batch queue, recorded actions and macOS packaging | B9 | T-40, T-44 | P1 |
| T-48 | Cloud connectors and `libellus-cloud` | B10 | T-47 | P1 |
| T-49 | Local-model assistant | B10 | T-48 | P1 |
| T-50 | Service-backed review and administration | B10 | T-48 | P2 |

---

## 2. B1 — Workspace, core model, lopdf layer, CLI

### T-01 — Workspace skeleton, error taxonomy, geometry, limits, thread protocol

**Files**
`native/Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `README.md` (stub), `THIRD-PARTY.md` (stub), `docs/DEVIATIONS.md` (empty register), `vendor/pdfium/.gitkeep`, `vendor/ocr/.gitkeep`
`crates/libellus-core/Cargo.toml`, `src/lib.rs`, `src/error.rs`, `src/limits.rs`, `src/geom.rs`, `src/job.rs`, `src/message.rs`, `src/format.rs`, `src/textcodec.rs`, `src/traits.rs`
`crates/libellus-render/Cargo.toml`, `src/lib.rs` (stub), `crates/libellus-app/Cargo.toml`, `src/main.rs` (stub), `crates/libellus-cli/Cargo.toml`, `src/main.rs` (stub)

**Acceptance**
1. `native/Cargo.toml` declares four members and a `[workspace.dependencies]` block; no member repeats a version string.
2. `crates/libellus-core/Cargo.toml` contains no `egui`, no `eframe`, no `pdfium`. A grep for those three strings under `crates/libellus-core/` returns nothing outside `docs`-style comments.
3. `error.rs` has one `ErrorCode` variant per row of `ARCHITECTURE.md` §10 (22 codes) and each carries `user_message()` and `next_action()`. No `Display` impl produces a string that blames the user.
4. `geom.rs` implements `PageTransform` with the two tables from `ARCHITECTURE.md` §5 and `Rotation` with exactly four constructible values.
5. `limits.rs` states every ceiling with its message, in one file, each a `pub const`.
6. `message.rs` defines `Command`, `Event`, `JobKind`, `Phase`, `Progress`, `JobId`, `CancelToken`; `Event::PageRendered` carries `Arc<[u8]>`.
7. `textcodec.rs` has a Helvetica WinAnsi transliteration table and `escape_literal`, both with unit tests in the same file.
8. `cargo test -p libellus-core` is the intended command; nothing in this task requires a display, a network, or pdfium.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `crossbeam-channel` version and `unbounded`/`bounded` shapes | Stable for years; low risk | `std::sync::mpsc` for events and `crossbeam` only for the select-free bounded command channel, or `std::sync::mpsc` throughout |
| `thiserror` 2.x derive attribute names | `#[error(...)]` changed slightly in 2.0 | Hand-write `Display` and `std::error::Error`; it is ~60 lines and removes the dependency |
| `Arc<[u8]>` as a channel payload | Needs `Send`; it is | Fall back to `Vec<u8>` and accept the move cost |
| `panic = "abort"` in release vs `catch_unwind` in the worker | `catch_unwind` is a no-op under `abort` | Keep `panic = "unwind"` in release and rely on `catch_unwind`; drop the size saving. Decide here, not later. |

---

### T-02 — Source store, plan model, plan operations, history

**Files**
`crates/libellus-core/src/source.rs`, `store.rs`, `plan.rs`, `ops.rs`, `history.rs`, `session.rs`
`crates/libellus-core/tests/plan_ops.rs`

**Acceptance**
1. `store.open` tries `hard_link`, then `copy` for files ≤ 512 MB, then records the path with `Stability::Unstable`. The chosen mode is returned.
2. Deleting a cache entry does not change the user file's bytes or mtime — asserted by comparing `size` and `mtime` before and after.
3. `store.verify` reports `changed: true` after an external touch, and `store.note_saved` re-baselines the fingerprint so a second consecutive save reports `changed: false`. This closes `docs/QA-REPORT.md` QA-04.
4. `plan::validate` returns the first violation with a code for all eight invariants in `ARCHITECTURE.md` §3.1.
5. Every `ops::*` function takes `&DocumentModel` and returns a new `DocumentModel`; a test asserts the input is byte-identical afterwards.
6. `ops::rotate` applied four times returns the original rotation; applied to a page at `R270` with `R180` yields `R90`.
7. `ops::duplicate` inserts after the last selected index and clones the annotation map entry under a fresh `uid`.
8. `ops::delete` on a model of one page returns `Err(EmptyPlan)`.
9. `history` holds 50 levels, `undo` past `save_point` reports `dirty = true`, `redo` back to it reports `dirty = false`.
10. `session.rs` round-trips a `DocumentModel` through JSON with `schema_version` and `#[serde(default)]` on every field; a JSON missing three fields loads with defaults instead of failing.

**Why this is a whole task and not part of T-01.** These are the invariants the entire product depends on and they are testable with no dependencies at all. Getting them wrong here means every later batch inherits the error.

---

### T-03 — lopdf layer and the single write path

**Files**
`crates/libellus-core/src/pdf/mod.rs`, `objects.rs`, `load.rs`, `inherit.rs`, `graft.rs`, `metadata.rs`, `atomic.rs`, `pdf/save.rs`
`crates/libellus-core/tests/graft.rs`

**Acceptance**
1. Identity plan over a 200-page generated file produces 200 pages with identical `/MediaBox` and `/Rotate` per page.
2. Reorder produces reordered content: each fixture page carries a unique text token, and output page *n* contains the token of the expected source index.
3. Rotating page 3 by 90 four times yields `/Rotate 0`. A source page already at `/Rotate 270` plus a plan rotation of 180 yields `/Rotate 90`.
4. Duplicating page 5 produces two page objects with **different** object ids, both `/Parent` pointing at the same `/Pages` node, and `Count` incremented by one.
5. A page that inherits `/Resources` from an intermediate `/Pages` node comes out carrying its own `/Resources`.
6. `/Outlines` and `/Names` from the source catalog appear in the output catalog. **This is the QA-10 regression test and it must exist.**
7. **Double-save rotation regression:** open, rotate page 3 by 90, save over the source path, rotate page 3 by 90 again, save again; the final file has page 3 at `/Rotate 180`, not 270. The pinned source is what makes this pass; the test must use the real `SourceStore`, not a path.
8. `atomic::write` returns the **actual** path written under `KeepBoth` (`stem_2.pdf`), and a cancelled batch deletes only paths this batch created. **QA-03 regression test.**
9. A plan with zero pages returns `EmptyPlan`; an out-of-range `source_index` returns `PageIndexOutOfRange`; an encrypted source returns `Permissions`. No `unwrap()` on any path that a user file can reach.
10. `metadata` from the model lands in the output Info dict and `/Producer` is preserved verbatim, not replaced with a Libellus string.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `lopdf::Document::load` and `load_mem` signatures, and whether `load` accepts a password | lopdf's decrypt surface is narrow | Load the pinned bytes with `load_mem`; if a password is required, return `NeedsPassword` and let pdfium own password handling for viewing. Editing an encrypted file becomes unsupported with a stated reason. |
| `doc.get_pages()` key convention (1-based) and return type | Changed across 0.3x | Read the map once in `load.rs`, assert the convention with a test, and expose `Vec<ObjectId>` indexed from 0 to everything else |
| `Document::add_object` return type | `ObjectId` in some versions, `()` in others | Ignore the return value; compute the id from `doc.max_id` before adding, or add then read `doc.objects.len()`. `objects.rs` isolates this. |
| `Document::compress` and any `prune_objects` | `compress` exists; `prune_objects` may not | Write our own prune: walk from the trailer, mark reachable, drop the rest. ~40 lines in `compress.rs`. |
| `Stream::new` / `Stream::with_compression` shapes | Differ across versions | Build the dictionary by hand in `objects.rs::make_stream` and set `/Length` ourselves |
| `catalog()` and `trailer` field names | Stable but unconfirmed | Read `trailer.get(b"Root")` and resolve manually |

**Complete means:** `libellus-core` can materialise a correct PDF from a plan, and eleven structural properties are asserted. Nothing renders; nothing has a window.

---

### T-04 — CLI: probe, pages, merge, split, rotate, inspect

**Files**
`crates/libellus-cli/Cargo.toml`, `src/main.rs`, `src/args.rs`, `src/output.rs`, `src/context.rs`, `src/cmd/mod.rs`, `src/cmd/probe.rs`, `src/cmd/pages.rs`, `src/cmd/merge.rs`, `src/cmd/split.rs`, `src/cmd/rotate.rs`, `src/cmd/inspect.rs`

**Acceptance**
1. `libellus-cli probe file.pdf --json` reports page count, version, encryption, permissions, per-page box and rotation.
2. `libellus-cli merge a.pdf b.pdf -o out.pdf` then `inspect out.pdf` shows the concatenated page count and the per-page `/MediaBox` inherited correctly.
3. `libellus-cli split in.pdf --ranges "1-10,11-24,25" -d out/` produces three files named `<stem>_1-10.pdf`, `<stem>_11-24.pdf`, `<stem>_25-25.pdf`, and an overlapping range exits 64 with the offending token named.
4. `libellus-cli rotate in.pdf --pages 3 --by 90 -o out.pdf` then `inspect` shows `/Rotate 90` on page 3 only.
5. `libellus-cli inspect out.pdf --json` reports, per page: `/Rotate`, `/CropBox`, the `/Annots` subtype list, whether each annotation has `/AP`, and a content-stream operator histogram. **This is the acceptance instrument for T-17 through T-25.**
6. Exit codes match `ADR-12`: 0 ok, 64 usage, 65 damaged, 66 missing input, 73 unwritable, 74 I/O, 76 unsupported, 78 pdfium or models missing.
7. No subcommand panics on a truncated input; each returns 65 with a message naming the page reached.

---

### T-05 — Fixture generator and the structural test suite

**Files**
`crates/libellus-core/tests/support/mod.rs`, `tests/support/fixtures.rs`, `tests/annot_quad.rs` (the `PageTransform` half), `crates/libellus-cli/tests/cli.rs`

**Acceptance**
1. `tests/support/fixtures.rs` builds every fixture **with lopdf at test time**, so no binary PDF is ever committed. Required classes: 1-page, 200-page token-stamped, 1000-page, object-stream, annotated-with-a-foreign-annotation, encrypted-owner-only, encrypted-user-password, truncated, zero-page, inherited-`/Resources`, pre-rotated-270, `/UserUnit 1`.
2. `PageTransform` is asserted for all four rotations at all four corners, and `to_pdf(to_display(p)) == p` for 10 000 pseudo-random points with tolerance 1e-9.
3. `crates/libellus-cli/tests/cli.rs` runs the CLI's logic in-process over the generated fixtures and asserts on `inspect` output.
4. The suite runs with no display, no network and no pdfium.

**Why generating fixtures matters.** This environment cannot author a binary PDF, and a committed fixture is an opaque blob nobody can regenerate. A lopdf-built fixture is a specification: the test says exactly what the input is.

**Gate.** Do not start B2 until T-05 is green. If the graft is wrong, every later batch inherits it.

**B1 complete means:** `libellus-cli` can merge, split, rotate and reorder real PDFs and `inspect` proves the page dictionaries are correct; eleven structural properties are asserted over generated fixtures; the double-save-rotation and lost-bookmark regressions are named tests; no window and no pdfium were needed.

---

## 3. B2 — pdfium, render crate, shell, texture cache, viewer

### T-06 — pdfium fetch scripts, library loader, startup failure panel

**Files**
`native/scripts/fetch-pdfium.ps1`, `native/scripts/fetch-pdfium.sh`
`crates/libellus-render/src/library.rs`, `src/error.rs`, `src/lib.rs`
`crates/libellus-app/src/ui/startup_error.rs`, `src/main.rs`

**Acceptance**
1. `scripts/fetch-pdfium.sh` downloads the pinned `bblanchon/pdfium-binaries` asset for the host platform and places the shared library at `vendor/pdfium/<platform>/`. `--url` and `LIBELLUS_PDFIUM_URL` override the URL without editing the script.
2. `library.rs` searches, in order: `$LIBELLUS_PDFIUM_DIR`, `vendor/pdfium/<platform>/` beside the executable, the executable's directory, the OS loader path.
3. Missing library returns `RenderUnavailableReason::LibraryMissing { searched, hint }` with all four paths listed and the ADR-14 guidance in `hint` — no script name, since the fetch scripts are not written. It never panics and never returns a generic error.
4. A library that loads but reports an unexpected version returns `LibraryIncompatible` naming both expected and loaded paths.
5. `main()` never touches pdfium. A launch with no library still opens a window and renders the full-window panel from `startup_error.rs` with the cause, the four paths, the canonical placement directory and an ADR-14 citation; a copyable command appears when T-47's scripts exist.
6. `libellus-cli probe <file> --render` with no library exits 78 with the same text. Plain `probe`, `pages` and `merge` still work without pdfium.
7. `THIRD-PARTY.md` records pdfium's BSD-3-Clause text reference, the pinned release, the four asset URLs, and the redistribution statement.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `pdfium-binaries` asset filenames and the pinned tag format | The naming has changed between releases | The scripts accept an explicit URL; `DEVIATIONS.md` records the working URL for each platform once found. The design does not depend on the naming. |
| `Pdfium::bind_to_library(path)`, `bind_to_system_library()`, `bind_to_statically_linked_library()` | The exact set of constructors and their return type | Try each in turn behind `library.rs`; if none matches, `libloading` a `DynamicLibrary` and `Pdfium::new(bindings)` is the documented third route |
| `Pdfium::version()` | Name and return shape | Read `/Producer` from a pdfium-rendered document as a proxy; not worth a fallback of its own |

---

### T-07 — Render crate: documents, raster, text, page geometry

**Files**
`crates/libellus-render/src/doc.rs`, `raster.rs`, `text.rs`, `geometry.rs`, `adapter.rs`
`crates/libellus-render/tests/library_probe.rs`

**Acceptance**
1. `DocumentCache::open` accepts caller-supplied bytes and an optional password; it reports a damaged file distinctly from a wrong password.
2. `doc.page_count()` and `doc.page_box(i)` return the crop box, the page's own `/Rotate` and `/UserUnit`. These are the authoritative values the plan is validated against.
3. `render_page(index, dpi, rotation)` returns `RasterImage { width, height, pixels: Vec<u8> }` in **RGBA8, y-down**, with BGRA→RGBA conversion done in one place.
4. Rendering page 1 of the 200-page fixture at 72 and at 150 DPI produces the expected pixel dimensions for A4 (595×842 and 1240×1754, ±1 for rounding).
5. `extract(key, index)` returns `Vec<TextLine>` with per-character boxes in page space and the text string.
6. `adapter.rs` implements `core::traits::PageRasterizer` and `core::traits::TextProvider`, so `libellus-core` can convert without naming pdfium.
7. The document LRU holds at most 3 open documents and closes the LRU victim when a fourth is opened.
8. `tests/library_probe.rs` is `#[ignore]`d so the suite passes on a machine with no pdfium, and reports the library version when run explicitly.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `PdfDocument::load_pages` / `pages().get(i)` and the `PdfPage` accessors | **Highest-risk item in the plan.** pdfium-render's page API has changed across 0.8.x. | Confirm against the resolved version before writing any other file in this task. If the API is unrecognisable, the seam is `doc.rs` + `raster.rs`: everything else in the crate and the workspace is unaffected. |
| `PdfRenderConfig` / `render_into_bitmap_with_config` vs `render_with_config` | The render entry point has been renamed | Fall back to `PdfBitmap::new` + `page.render_into_bitmap(&bitmap)` |
| `PdfBitmapFormat::BGRA` and row stride handling | Bitmaps may be padded to 4-byte rows | Read the stride from the bitmap API if exposed; otherwise convert with an assumed `width * 4` and assert against the buffer length |
| Text page iteration: `text().all()` vs `text().get(i)` and char box units | Units may be page points or device pixels depending on the text page flags | Derive the scale once from a known page and assert it in a test; keep the conversion in `text.rs` |
| `PdfDocument::load_mem` vs `load_from_bytes` | Naming | Try both; the seam is one call |

**Complete means:** a page can be turned into RGBA pixels and text lines with boxes, on a machine that has pdfium. This is the only batch whose acceptance cannot be performed at all in this environment.

---

### T-08 — App shell: main, theme, painter widgets, icons, layout

**Files**
`crates/libellus-app/src/main.rs`, `app.rs`, `theme.rs`, `format.rs`, `a11y.rs` (stub)
`src/ui/mod.rs`, `src/ui/paint/mod.rs`, `paint/icons.rs`, `paint/widgets.rs`, `paint/hairline.rs`
`src/ui/shell.rs`, `src/ui/home.rs`
`src/state/mod.rs`, `state/prefs.rs`, `state/recents.rs`, `state/ui.rs`

**Acceptance**
1. `theme.rs` contains the exact token values from `src/styles/tokens.css` for both themes, as `const Color32`, and the page surface is `#FFFFFF` in both. A grep for a hex literal outside `theme.rs` returns nothing except `#FFFFFF` in `page_paint.rs`.
2. `SPACE_1..SPACE_7` and `RADIUS_CONTROL`/`RADIUS_PANEL` are the only spacing and radius values exported; a raw pixel literal in a layout call is a review defect.
3. `paint/icons.rs` draws every glyph with `Shape::Path` / `line_segment` / `circle_stroke` on a 16 px grid at 1.5 px stroke, scaled by the rect. No image asset, no icon font. 40 glyphs.
4. The emoji font is removed from `egui::FontDefinitions`; a test or a review note confirms that a string containing U+26A0 renders as a missing-glyph box, not a coloured emoji.
5. Shell layout: title bar, 44 px toolbar, 24 px status bar, 240/56 px rail, 320 px inspector. At 1280×800 with the inspector collapsed the canvas measures ≥ 70 % of window area — measured, not judged.
6. At 900×600 the inspector collapses first, then the rail; nothing overlaps; the toolbar overflows into a menu.
7. Home renders the wordmark, Open, Merge, the drop block, the recent list and the footer strip; the empty state is "No documents yet" plus one imperative line plus an inline Open action, with no illustration.
8. `settings.json` loads and stores; a corrupt file is renamed `.bad` and startup continues with defaults.
9. Reduced motion disables every transition, read from the OS setting where available and from an explicit override otherwise.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `eframe::run_native` signature and `NativeOptions { viewport: ViewportBuilder }` | Changed in 0.27 and again in 0.29 | Pin the version; the seam is `main.rs` |
| `egui::FontDefinitions` and removing a family | `FontDefinitions::default()` includes emoji families | Clear `families` entries for `Emoji` and `emoji-icon-font`, or build `FontDefinitions` from scratch with one font |
| `egui::Context::set_visuals` / `Visuals::dark()` field names | Several renames per year | Set only the fields used: `panel_fill`, `window_fill`, `override_text_color`, `widgets.*`. Ignore the rest. |
| AccessKit integration point | `egui` feature `accesskit` + `eframe` enabling it | Ship without AccessKit and rely on our own keyboard model plus visible focus; PRD G-1 is met by keyboard reachability, not by the accessibility tree |

**Design-review gate.** Screenshot Home and the empty Workspace. A reviewer must be able to name the typographic and spacing decisions. If the answer is "it looks like a template", the batch is not done.

---

### T-09 — Render thread, job thread, texture cache, fast-scroll state machine

**Files**
`crates/libellus-app/src/render/mod.rs`, `render/render_thread.rs`, `render/job_thread.rs`, `render/texture_cache.rs`, `render/visible.rs`
`src/state/session.rs`, `state/jobs.rs`
`src/input/mod.rs`, `input/shortcuts.rs` (subset), `input/keyboard.rs` (subset)

**Acceptance**
1. Two threads are spawned once at startup; neither is a pool. Both exit on `Command::Shutdown`.
2. `texture_cache` keys on `(source_key, index, rotation, dpi_bucket)`, holds 5, and permits at most one entry above the 192 bucket.
3. A `PageRendered` whose generation is not the slot's current generation is dropped without upload. A test asserts that 20 rapid rotation changes produce at most one upload per settled state.
4. The render thread coalesces: 60 queued `RenderPage` requests for one uid leave exactly one pending request, the newest.
5. Fast scroll requests the 72 bucket; after 150 ms without a scroll the visible pages are re-requested at the target bucket, nearest the viewport centre first.
6. Eviction drops the `TextureHandle` and the slot becomes `Empty`; a subsequent visibility re-requests.
7. A panic inside either thread is caught per command and becomes `Event::JobDone { ok: false, code: Internal }`; the window stays responsive.
8. Progress events are throttled to at most 10 per second per job; a cancelled job still emits a terminal `JobDone`.
9. `state/session.rs` is the only module that mutates a `DocumentModel`; every mutation goes through one `commit()` that pushes history and derives dirty.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `egui::Context::load_texture(name, TextureOptions, ImageData)` and `TextureHandle` lifetime | `TextureOptions` field names have changed | `TextureOptions::NEAREST` / `LINEAR` constants are the stable subset; use those only |
| `ImageData::Color` vs `ImageData::Font` and the pixel container type | `ColorImage` internals changed in 0.28 | Build `ColorImage::from_rgba_unmultiplied(size, &bytes)`; if absent, `ColorImage { size, pixels }` with `Color32::from_rgba_unmultiplied` per pixel |
| `ctx.request_repaint_after(Duration)` | Stable | `ctx.request_repaint()` from the worker after each event, plus a 16 ms timer while any slot is not settled |
| `lru` crate `LruCache::new(NonZeroUsize)` | 0.12 changed from `new(usize)` | Wrap in a `NonZeroUsize::new(5).unwrap()` const, or hand-roll a 5-entry `Vec` LRU in ~30 lines |

---

### T-10 — Viewer: continuous column, page painting, zoom, rotation, status bar

**Files**
`crates/libellus-app/src/ui/viewer.rs`, `ui/page_paint.rs`, `ui/text_layer.rs`
`src/state/ui.rs` (zoom and view rotation), `src/state/search.rs`, `src/input/shortcuts.rs` (viewing subset)
`src/ui/shell.rs` (status bar wiring)
`crates/libellus-core/src/search.rs`

**Acceptance**
1. Pages render in a single continuous centred column with a consistent gap and no per-page border; light theme adds one 1 px hairline.
2. Page surface is `#FFFFFF` in both themes with no dimming, tint or opacity on the canvas.
3. Zoom: fit width, fit page, numeric field 25–400 %, ladder stepping (25/50/75/100/125/150/200/300/400), `Mod+0` fit width, `Mod+1` fit page, `Mod+2` 100 %. A zoom change preserves the viewport-centre anchor.
4. Fit width recomputes on window resize; explicit zoom levels do not.
5. View rotation is session-only, distinct from content rotation, shows a numeric badge on the rotate control, and never enters `DocumentModel` serialisation.
6. Text is selectable with a drag highlight; `Mod+C` copies; `Mod+A` selects the current page then all pages on a second press with a hint on the first.
7. A page's plan rotation composes with the page's own `/Rotate`: a source at 90 with a plan rotation of 90 displays at 180, and the text layer agrees with the pixels.
8. The current-page indicator appears bottom-centre during scroll and fades 1 s after stillness; the status bar always shows `page x of y`.
9. A 100-page document scrolls without a dropped frame on the reference machine, and never more than 5 textures are resident. (Measured on hardware; in this environment only the cap is verifiable by reading.)
10. `Ctrl+F` opens a find bar at the top-right of the canvas area; matches are counted ("3 of 17"); `Enter` and `Shift+Enter` cycle; the active match uses the accent, others a muted tint; a case-sensitivity toggle is off by default. No-results is an inline message, never a modal.
11. Search runs as `Command::Search` on the render thread and streams `Event::SearchHits` per page, so first hits appear before the scan ends. Cancellation is checked between pages and lands within 100 ms; typing another character supersedes an in-flight scan through the generation counter without a cancel token.
12. `core::search` is pure: it takes `&[TextLine]` and a query and returns hits with char ranges and a snippet. No pdfium, no persistence, no index. A 1000-page scan reuses the per-`(source_key, index)` text cache and never re-extracts a page twice.
13. `Mod+A` twice selects the page then the document, with a hint on the first press, and the copied text matches what the selection overlay showed.

---

### T-11 — Thumbnail rail, outline state, inspector

**Files**
`crates/libellus-app/src/ui/rail.rs`, `ui/inspector.rs`, `ui/paint/widgets.rs` (segmented control)
`src/render/texture_cache.rs` (thumbnail bucket), `src/state/ui.rs`

**Acceptance**
1. Thumbnails render lazily with at most 2 in flight; the rail is interactive before they finish.
2. Clicking a thumbnail scrolls that page into view and makes it current. Canvas scroll updates the active thumbnail; rail scroll does not move the canvas.
3. The current thumbnail carries a 1 px accent border plus an accent-tinted page number.
4. A thumbnail for a page with a source `/Rotate 90` is framed for the *effective* rotation, not double-applied. (`docs/QA-REPORT.md` QA-12 is the defect this closes.)
5. The Outline segment renders **disabled with the reason** "This document has no outline." when the document has none — not hidden.
6. The inspector is collapsed by default, 320 px when open, toggled by `Mod+I`; Document tab shows read-only metadata, path, page count, size, version, encryption; Page tab shows dimensions, effective rotation, per-page actions.
7. Metadata is edited in exactly one place (the Tools dialog). The inspector links to it and does not duplicate the form.

**B2 complete means:** a window opens, a real PDF renders at the right size, scrolling is smooth, thumbnails populate, zoom and rotation behave, and a missing pdfium produces a designed panel with the exact command to fix it. Nothing can be reordered or saved yet.

---

## 4. B3 — Organize, crop, save, tools, text export

### T-12 — Organize: grid, selection, drag reorder, batch bar, undo/redo

**Files**
`crates/libellus-app/src/ui/organize.rs`, `src/state/selection.rs`, `src/input/shortcuts.rs` (organize subset)
`src/ui/shell.rs` (toolbar centre group swap)

**Acceptance**
1. Mode switch toggles Pages / Organize; the toolbar centre group becomes page operations; `Esc` exits Organize without discarding changes and the save indicator stays active; a second `Esc` clears the selection first.
2. Selection: click selects one and clears others; `Mod+Click` toggles; `Shift+Click` extends from a visibly distinct anchor; `Mod+A` selects all; `Esc` clears. The toolbar shows "4 pages selected"; inapplicable actions are disabled **with a reason shown as text**, not a tooltip on a disabled control (`docs/QA-REPORT.md` QA-18).
3. Drag reorder shows a 2 px accent insertion rule, works at the very start and end, auto-scrolls near the edges, and cancels cleanly on a drop outside the window with no state change.
4. `Alt+Up`/`Alt+Down` move the selection one position; `Mod+Shift+Up`/`Down` move to start/end. (`docs/QA-REPORT.md` QA-09 records these were missing.)
5. Rotate CW/CCW applies to the selection, the tile renders rotated, the badge carries a rotation marker, and four rotations return to 0.
6. Delete: confirmation only above 10 selected pages; below that immediate and undoable; the status bar reports "3 pages deleted" with an inline Undo for 8 s; deleting every page is refused with an inline explanation.
7. Duplicate inserts copies after the last selected page as one undo step. Insert-from-file offers all pages or a range, inserts after the selection or at the end, one undo step.
8. Extract creates a new unsaved session with the selected pages in order, suggested name `<source-stem> - pages <first>-<last>.pdf`, source untouched.
9. Undo/redo traverses 50 levels; every operation is exactly one undo step; a 500-page reorder completes without a perceptible delay because the grid is virtualised and tiles are keyed by `uid`.

---

### T-13 — Crop: overlay, `/CropBox` write path, CLI crop

**Files**
`crates/libellus-core/src/crop.rs`
`crates/libellus-app/src/ui/dialogs/crop.rs`
`crates/libellus-cli/src/cmd/crop.rs`
`crates/libellus-core/tests/overlay_ops.rs` (crop half)

**Acceptance**
1. The crop overlay draws **eight** handles plus four edges over the current page, snaps to the text layer's bounding boxes within 2 pt, and shows the resulting size in points and millimetres. Numeric left/top/right/bottom fields accept pt or mm with a unit toggle and stay in sync with the drag.
2. `CropSpec.rect` is normalised against the **displayed** box, so cropping a page at `/Rotate 90` produces the same visual result as cropping the same page at 0.
3. `crop::apply` writes `/CropBox [llx lly urx ury]` in page space and **nothing else**: `/MediaBox` and the page content are untouched. `inspect` reports the new `/CropBox` and an unchanged `/MediaBox`.
4. **"Reset crop" restores the original view exactly**, by removing the spec and re-materialising the page from the pinned source. There is no "also set `/MediaBox`" option and no "drop annotations outside the crop" option; both were removed because the first defeats reset and the second deletes user data on a display operation. Annotations outside the new box stay in the file and are clipped by the viewer.
5. The dialog states **"Crop is not redaction"** in one line, plus the note that cropped-away content remains extractable. Both sentences are required, not optional copy.
6. Crop applies to the current page, the selection, or all pages, and is one undo step.
7. `libellus-cli crop in.pdf --fractions 0.05,0.05,0.95,0.95 -o out.pdf` then `inspect` shows the expected `/CropBox` for all four page rotations.
8. Cropping a page with a plan rotation and then rotating it further produces a `/CropBox` that still frames the same content.

---

### T-14 — Save flow

**Files**
`crates/libellus-app/src/state/session.rs` (save orchestration), `src/state/jobs.rs`, `src/ui/file_dialog.rs`
`src/ui/shell.rs` (dirty trio), `src/ui/dialogs/mod.rs` (the modal shell — the first dialog needs it), `src/ui/dialogs/confirm.rs`
`crates/libellus-core/src/pdf/save.rs` (extract mode)

**Acceptance**
1. Dirty state is three simultaneous signals: a title marker glyph, an accent-filled Save, and a tab dot. Never colour alone.
2. `Mod+S` on an on-disk document writes back atomically and confirms with a toast naming the file. `Mod+Shift+S` always opens the native save dialog with `<stem> - copy.pdf`, or `<stem>_edited.pdf` for a derived document.
3. Save on an origin-less document behaves as Save a copy and the menu entry reads "Save…" with an ellipsis.
4. `store.verify` runs before every destructive write. Externally changed → a confirmation naming the file and offering Save a copy. Source missing → "The original file no longer exists." with a Save-a-copy action, and the in-memory document is never discarded.
5. Save-a-copy targeting the source path is detected and requires explicit confirmation defaulting to "Choose another name".
6. A read-only or locked target names the cause, offers "Save a copy instead…", and the document stays dirty.
7. Closing a dirty document prompts Save / Don't save / Cancel and names the file. Cancelling the save dialog leaves the document dirty with no state change.
8. Undo past a save re-marks dirty; redo back to the save point clears it.
9. **The double-save regression from T-03 is re-run through the UI path**, not just the core path: open, rotate page 3, Save, rotate page 3, Save, `inspect` shows `/Rotate 180`.
10. Save, save-a-copy and extract all route through `core::pdf::save::write_document`. There is no second writer.

---

### T-15 — Tools: merge, split, compress, metadata, job slot

**Files**
`crates/libellus-app/src/ui/dialogs/tools.rs`, `dialogs/merge.rs`, `dialogs/split.rs`, `dialogs/compress.rs`, `dialogs/metadata.rs`
`crates/libellus-core/src/ops.rs` (`split_segments`), `src/pdf/compress.rs`
`crates/libellus-cli/src/cmd/split.rs` (already present, extended)

**Acceptance**
1. One shell for all four: title, one line stating what it does and does not do, configuration region, preview region, footer with Cancel plus one primary action whose label names the outcome ("Merge 3 files into 1", "Split into 7 files", "Compress", "Save metadata").
2. The primary action stays disabled until valid, with the reason next to the field at fault. `Esc` cancels with confirmation when work would be lost. Focus is trapped and returns to the invoking control. Not dismissible by backdrop click after producing output.
3. Merge: drag-reorderable list, per-row page count and remove, live total, "Add files…" at the foot. A single file is refused with "Select at least two files." An encrypted member is rejected individually with its filename named while the rest proceed.
4. Split: three modes, token-level range validation naming the offending token, live output list with filename and range and running total, destination picker, progress with Cancel, per-file result summary, Reveal in folder. Zero output files is blocked before running.
5. Compress: input size before, one explanatory line that lossless means stream recompression and object cleanup with no image downsampling, then before/after/percentage. There is no quality control in this task; T-37 adds `--image-quality` for PRD v1.2 FR-45. `NoReduction` reports "No reduction possible (12.4 MB). Nothing was changed." and writes no file. Compress never writes over the opened source.
6. Metadata: two-column form; Title/Author/Subject/Keywords/Creator editable; Producer and dates read-only; empty values show an em-dash; Keywords is a token input; "Clear all" is a footer-left secondary action; Save marks the document dirty and writes through the plan.
7. The status bar job slot shows phase, progress and Cancel during a job, and the file size when idle — never an empty reserved region.
8. Cancelling a split leaves zero output files and zero temp files, and the per-file results describe only what completed. `docs/QA-REPORT.md` QA-03's wrong-file-deleted defect must not reappear: the cancel path deletes only paths this batch created.
9. Progress events arrive at most 10 per second per job; `JobDone` always arrives, including on cancel.

---

### T-16 — PDF → text and PDF → Markdown

**Files**
`crates/libellus-core/src/convert/mod.rs`, `convert/to_text.rs`
`crates/libellus-cli/src/cmd/text.rs`
`crates/libellus-core/tests/convert.rs` (text half; T-23 and T-24 add their halves)

**Acceptance**
1. `to_text` takes `&dyn TextProvider`, groups characters into lines by baseline band, and emits pages separated by a form feed (`\x0C`) in plain-text mode.
2. Markdown mode emits `## Page n` followed by paragraphs separated by a blank line. **No heading inference**: font-size-based heading detection is deliberately not implemented, because a wrong heading is worse than no heading, and the document says so.
3. A two-column layout is detected (two clusters of x-ranges with no overlap) and emitted column by column, not interleaved.
4. Ligatures and soft hyphens are normalised; a word broken across a line end with a hyphen is joined.
5. `libellus-cli text in.pdf --format md -o out.md` produces the same bytes as the UI path for the same input.
6. A scanned page with no text layer produces an explicit `[no text layer on this page]` marker rather than silence, and points the user at OCR.

**B3 complete means:** a page can be reordered, rotated, cropped, saved back to disk and proven correct by `inspect`; split, compress and metadata work; merge and split report per file; PDF→text and PDF→Markdown work; the double-save regression passes through the real UI path.

---

## 5. B4 — Annotations

### T-17 — Annotation model, page-space capture, `/Rect` and `/QuadPoints`

**Files**
`crates/libellus-core/src/annot/mod.rs`, `annot/model.rs`, `annot/quad.rs`
`crates/libellus-core/tests/annot_quad.rs`

**Acceptance**
1. `Annotation`, `AnnotKind`, `InkStroke`, `Rgb`, `Quadding` match `ARCHITECTURE.md` §3.2 exactly. All geometry is in unrotated page space.
2. `quad::capture(display_rects, transform)` maps each display-space line rectangle's four corners through `PageTransform::to_pdf` and sorts them into `ul/ur/ll/lr` by page-space geometry, never by assumption.
3. `/Rect` is the normalised enclosing rectangle of all quads, expanded by 1 pt for `/Text` and `/FreeText`.
4. `quad::to_array` emits `8 × n` numbers in `ul ur ll lr` order. `[VERIFY]` the convention; the visual check is in T-18 and the fallback is to swap the lower pair, in this one function.
5. A highlight captured on a page at `/Rotate 90`, then saved and reopened, appears over the same text. A highlight captured, then the page rotated by 90, then saved, still covers the same text because both moved together.
6. `annot::import` recognises `libellus:`-prefixed `/NM` values and returns them with their page-space geometry intact.
7. Round-trip: `to_display(capture(p)) == p` for 10 000 random points across all four rotations.

---

### T-18 — `/AP` appearance streams for all four subtypes

**Files**
`crates/libellus-core/src/annot/ap.rs`
`crates/libellus-core/src/pdf/fonts.rs` (Helvetica width table), `src/pdf/xobject.rs` (form construction)
`crates/libellus-core/tests/annot_write.rs` (appearance half)

**Acceptance**
1. Every annotation we write carries `/AP << /N <form> >>`; the form has `/Type /XObject`, `/Subtype /Form`, `/FormType 1`, `/BBox [0 0 W H]` with `W`/`H` from `/Rect`.
2. Inside the stream the origin is the rect lower-left: every page-space point `p` becomes `(p.x − rect.llx, p.y − rect.lly)`.
3. `/Highlight` fills one path per quad; `/Text` draws a 20×20 filled square plus two 1 pt rules; `/Ink` strokes each path with `J 1` and `j 1`; `/FreeText` wraps text against the Helvetica width table and emits `Tj`/`T*` per line.
4. Opacity is expressed **only** as `/CA` on the annotation dict; the appearance draws fully opaque colour. A test asserts no `/ca` appears inside any `/Highlight` appearance stream (the double-alpha defect).
5. `/F 4` (print) is set on every annotation we create.
6. `/NM` is `libellus:<counter>`, unique within the document.
7. **Visual check, performed once by a human:** write one file containing all four subtypes, open it in any PDF reader, and confirm each appears at the expected place with the expected appearance. If a highlight is vertically inverted, apply the `quad::to_array` swap from T-17.
8. `inspect` reports `has_ap: true` for all four.

**`[VERIFY]`**

| Item | Risk | Fallback |
|---|---|---|
| `/QuadPoints` ordering | Producers disagree on the lower-pair position | Swap in `quad::to_array`; localised, tested by eye once |
| Whether every reader honours `/CA` | A reader that ignores it shows a solid highlight | Cosmetic variance, recorded in `DEVIATIONS.md`, not compensated |
| `/BM /Multiply` support for `/Highlight` | Universal in practice, but not universal in spec | Drop `/BM`; the highlight becomes a normal-alpha rectangle, still correct |
| `/FreeText` `/DA` string format | `"/Helv 10 Tf 0 0 0 rg"` is conventional | Omit `/DA` and rely on the `/AP` stream alone; some readers need `/DA` to allow editing, so keep both and accept the redundancy |

---

### T-19 — Annotation write path, import on open, third-party preservation

**Files**
`crates/libellus-core/src/annot/write.rs`, `annot/import.rs`
`crates/libellus-core/src/pdf/graft.rs` (the `/Annots` copy rules), `src/save.rs` (annotation and overlay hooks in `write_document`)
`crates/libellus-cli/src/cmd/annot.rs`
`crates/libellus-core/tests/annot_write.rs` (preservation half)

**Acceptance**
1. `annot::write` attaches the plan's annotations for a page: creates the objects, builds `/Annots`, sets `/P` to the new page, registers `/Font` and `/ExtGState` resources, and dedupes by `/NM`.
2. On open, `annot::import` adopts every `libellus:`-prefixed annotation into `model.annots` and marks its object id for exclusion from the graft copy.
3. **Idempotence test:** open a file with two of our highlights, save it, reopen, save again. The output contains exactly two `/Highlight` annotations, not four. This is the rule that makes the model consistent across save/reopen cycles.
4. **Third-party preservation test:** a fixture carries a foreign `/Highlight` with `/P` and a foreign `/Link` with an action. After a save, both are present, their `/P` is **remapped to the new page object** (not stripped), their `/AP` is intact, and the file opens with the correct page count.
5. If any object in a foreign `/Annots` array fails to remap, the **save is refused** with `Damaged` naming the page and the object, and the document stays dirty. The array is never partially written and never dropped — `ARCHITECTURE.md` §7.4 and ADR-08 both require refusal, because a silently deleted signature is undetectable until the moment the user needs it.
6. `libellus-cli annot in.pdf --pages 2 --highlight "10,700,300,700,10,690,300,690" -o out.pdf` then `inspect` shows `/Subtype /Highlight` with the expected `/Rect` and an 8-number `/QuadPoints`.
7. `libellus-cli annot in.pdf --list --json` dumps every annotation with subtype, `/NM`, `/Rect` and whether `/AP` exists.
8. **There is exactly one content-stream builder, and T-21 is where it becomes shared.** T-18 and T-19 write their appearance and write-path operators inline, because T-21 comes after them. T-21 then extracts that emission into `pdf/content.rs` and switches `annot/ap.rs` and `annot/write.rs` onto it, so annotations, overlays and the OCR text layer all emit through one builder. A second operator emitter anywhere in the crate is a review defect.

---

### T-20 — Annotation UI

**Files**
`crates/libellus-app/src/ui/dialogs/annotate.rs`
`crates/libellus-app/src/ui/viewer.rs` (capture gestures), `ui/page_paint.rs` (paint annotations), `ui/text_layer.rs` (selection rects)
`crates/libellus-app/src/state/session.rs` (annotation mutations), `state/selection.rs` (annotation selection)
`crates/libellus-app/src/input/shortcuts.rs` (annotation bindings)

**Acceptance**
1. A tool palette offers Highlight, Note, Ink, Text; a colour swatch row; an opacity control; an ink width control. The palette is one row, 44 px, and does not displace the page.
2. Highlight: drag across text produces one quad per selected line, visible immediately from the model (not from a re-parsed file), and the page does not re-render.
3. Note: click places a 20×20 icon at the pointer, opens a small editor for the contents, and stores on commit; `Esc` discards.
4. Ink: pointer drag produces a stroke sampled at no more than 3 pt spacing, smoothed, visible during the drag; the page does not re-render until save.
5. Text comment: drag defines a box, then typing wraps inside it against the Helvetica width table; the preview matches what the `/AP` stream will draw.
6. Select an annotation by clicking it, move it by dragging, delete with `Delete`, change colour and opacity from the palette. Every one of those is one undo step.
7. Every annotation action is reachable from the command palette with its shortcut, and the shortcut sheet lists it.
8. Undo of an annotation addition removes it from the model and the screen; redo restores it.
9. Annotations are drawn from the model, so the viewer never needs a re-render to show one — asserted by counting `RenderPage` requests across an annotate action (zero).

**B4 complete means:** a highlight, sticky note, ink stroke and text comment can be drawn, saved, reopened, edited and deleted; third-party annotations survive a round trip with `/P` stripped and `/AP` intact; save→reopen→save is idempotent; `/CA`-only opacity is asserted.

---

## 6. B5 — Watermark, page numbers, conversion

### T-21 — Content-stream builder, XObjects, base-14 font

**Files**
`crates/libellus-core/src/pdf/content.rs`, `pdf/xobject.rs` (image XObject half; T-18 owns form construction), `pdf/fonts.rs` (finalise), `src/pdf/objects.rs` (stream helpers)
`crates/libellus-core/tests/overlay_ops.rs` (operator half)

**Acceptance**
1. `content.rs` emits `q`, `Q`, `cm`, `rg`, `RG`, `gs`, `BT`, `ET`, `Tf`, `Tm`, `TL`, `Tj`, `T*`, `m`, `l`, `c`, `h`, `f`, `S`, `w`, `J`, `j`, `Do`, `Tr`, `re` — and nothing else. Every operator has a builder method; no raw string is concatenated anywhere else in the crate.
2. Appending to a page never rewrites an existing stream: a single `/Contents` ref becomes `[old, new]`; an existing array is pushed to. A test asserts the original stream's bytes are unchanged.
3. `xobject.rs` builds an image XObject with `/FlateDecode` from raw RGB, a `/DCTDecode` passthrough from JPEG bytes with no re-encode, and an `/SMask` from an alpha channel.
4. `fonts.rs` holds the Helvetica WinAnsi advance-width table (256 entries) and `string_width(bytes, size)`. A test asserts `string_width("Confidential", 48)` is within 1 pt of the value computed from the standard AFM.
5. `flate2` output decompresses to the exact input bytes (round-trip test).
6. The `/ExtGState` helper always sets both `/ca` and `/CA`.

---

### T-22 — Watermark and page numbers

**Files**
`crates/libellus-core/src/overlay/mod.rs`, `overlay/watermark.rs`, `overlay/pagenum.rs`
`crates/libellus-app/src/ui/dialogs/watermark.rs`
`crates/libellus-cli/src/cmd/watermark.rs`
`crates/libellus-core/tests/overlay_ops.rs` (watermark and page-number half; T-13 and T-21 own the other two)

**Acceptance**
1. All nine anchors resolve correctly for a text stamp: the rotated text bounding box is placed against the anchor (left edge, centre or right edge at the anchor x; same vertically), then the user's X/Y offset in millimetres is added (1 mm = 2.834645 pt), then the anchor is converted with `PageTransform::to_pdf(written_rot)`. `tests/overlay_ops.rs` asserts the resulting `Tm` against a table of nine anchors × four rotations.
2. Rotation is limited to −90…90 in 15° steps with a 45° one-click preset; font size to 6–96 pt (default 24); opacity 0–100 % (default 20 %). A value outside a range is clamped in the dialog, not silently accepted and clamped later.
3. Opacity appears as `/ExtGState` with both `/ca` and `/CA`; `inspect` reports both. A test asserts neither key is missing.
4. Page numbers land at the chosen anchor for **all four** rotations: a page at `/Rotate 90` asked for bottom-right gets a `Tm` on the page-space edge that is visually bottom-right. `tests/overlay_ops.rs` asserts the `Tm` values against a table of expected corners.
5. The page-number format is a token template. `{page}`, `{total}`, `{page:03}` and `{date}` all expand; prefix and suffix are applied; `start_at` shifts `{page}` but not `{total}`; `skip_first` consumes no number so `{page}` stays contiguous; an unknown token is an inline error naming the token. On a 12-page file with `start_at = 3` and format `Page {page} of {total}`, page 1 reads "Page 3 of 12".
6. The page range parser is the **same** one Split uses (PRD v1.1 FR-12 and FR-13), including the open-ended `20-` form, and an invalid token produces the same inline error in both places.
7. **Only the selected pages change content.** Stamping pages 1–10 of a 300-page file leaves the other 290 pages' **content-stream bytes** identical, asserted by hashing each page's stream with `libellus-cli inspect`. Whole-file byte identity is *not* claimed and cannot be, because save re-materialises every page from the pinned sources (ADR-06, ADR-09); the deviation is recorded in `native/docs/DEVIATIONS.md` at this task.
8. Non-WinAnsi characters are transliterated; the dialog shows a count of substituted characters before the user commits. `inspect` shows the substituted text.
9. The overlay dialog previews on the current page before applying, re-rendering within 150 ms of a parameter change and never opening a modal spinner. The preview uses the same code path as the write, so it cannot drift from the output.
10. The dialog states in one sentence, before the user applies anything, that the stamp is baked and **cannot be removed by Libellus after save**, and defaults the action to Save a copy. This is the accepted consequence in PRD v1.1 §3.2; the wording is not optional.
11. **After apply-and-save the panel keeps the live spec and shows exactly**: "Applied to the saved file; undo and save again to remove." The spec is never serialised, so the panel cannot be mistaken for a removal path, but it stays live because the whole stamp is one undo step and the preview must remain honest. Re-applying **replaces** the stamp rather than adding a second one.
12. **On reopen the overlay panel is empty**, with the note that a stamp applied in an earlier session cannot be detected or removed — we cannot identify our own baked content streams across sessions, and claiming otherwise would be a lie the user discovers by trying.
13. Over 200 pages, a status-bar progress line with a page counter; Cancel stops at a page boundary, applies nothing, and leaves the document unchanged. The whole stamp is one undo step, and undo restores the pre-stamp state exactly.
14. `libellus-cli watermark in.pdf --text "CONFIDENTIAL" --opacity 0.12 --pages 1-3 -o out.pdf` and `--page-numbers --anchor bottom-right --format "Page {page} of {total}"` both work, and `inspect` shows the appended content stream and the `/ExtGState` reference.
15. Applying a watermark twice in one session produces **one** watermark, because save re-materialises from the pinned source each time.
16. Image stamps (PNG/JPEG, P1) reuse the same anchor maths and the §8.4 XObject path; a JPEG is embedded without re-encoding.

---

### T-23 — PDF → PNG / JPG export

**Files**
`crates/libellus-core/src/convert/to_image.rs`, `convert/mod.rs`
`crates/libellus-cli/src/cmd/convert.rs` (image half)

**Acceptance**
1. Per page: `&dyn PageRasterizer` at the requested DPI, encoded with `image` as PNG or JPEG at a stated quality.
2. Output naming is `{stem}_p{nnn}.{ext}`, zero-padded to the page count's width.
3. DPI, page selection, colour (RGB) and JPEG quality are configurable; the dialog shows the expected pixel dimensions and an estimated size before running.
4. Batch runs on the job thread, emits progress at most 10/s, and cancels at a page boundary leaving no partial files.
5. Each raster is dropped before the next page, so a 40-page batch never holds more than one page's pixels plus the output buffer.
6. Files are written directly, not through temp+rename: the destination does not exist yet, and `write_document`'s atomic path exists to protect an existing file.
7. `libellus-cli convert in.pdf --to png --dpi 150 --pages 1-40 -d out/` produces 40 files with the expected dimensions.

---

### T-24 — Images → PDF

**Files**
`crates/libellus-core/src/convert/images_to_pdf.rs`
`crates/libellus-cli/src/cmd/convert.rs` (images half)

**Acceptance**
1. A JPEG input is embedded with its **own bytes** and `/Filter /DCTDecode`; a test asserts the output stream bytes equal the input file's bytes. No re-encode.
2. A PNG input is decoded to RGB, alpha flattened onto white, and the alpha channel written as a separate `/SMask`. A transparent PNG composites onto the page the same way an image viewer shows it.
3. Page sizing offers A4 / Letter / image size / custom, with fit modes contain and fill, and a configurable margin. A portrait image on an A4 page is centred with the margin preserved.
4. One image per page, in the order given; the CLI accepts a glob and sorts it deterministically.
5. The output is a valid PDF that `inspect` reports with the expected page count, `/MediaBox` and per-page image XObject presence.
6. The dialog shows the output page count and an estimated size before running, and the job emits progress and cancels at an image boundary.

---

### T-25 — Conversion UI

**Files**
`crates/libellus-app/src/ui/dialogs/convert.rs`
`crates/libellus-app/src/input/commands.rs` (export commands)
`crates/libellus-app/src/state/jobs.rs` (batch results)

**Acceptance**
1. One dialog with three modes: PDF→PNG/JPG, images→PDF, PDF→text/Markdown. Mode is a segmented control; the body swaps; the footer's primary label names the outcome.
2. PDF→image mode: format, DPI, page selection, destination folder, live expected filenames and dimensions, progress with Cancel, per-file result summary, Reveal in folder.
3. Images→PDF mode: ordered image list with thumbnails, per-row remove, reorder, page size and margin, output path, estimated size.
4. Text mode: format (txt/md), page selection, output path, and a preview of the first 200 characters.
5. Every mode routes through the same job slot and the same progress surface as the tools dialog; there is no second progress implementation.
6. A missing destination folder or an unwritable path fails with the cause named and the document untouched.

**B5 complete means:** watermark and page numbers land correctly on all four rotations with both alpha keys present; PDF→PNG/JPG, images→PDF, PDF→text/Markdown and crop are complete with batch progress and cancel; JPEG images are embedded without re-encoding; applying an overlay twice produces one overlay.

---

## 7. B6 — OCR, tabs, polish, accessibility, packaging

### T-26 — OCR engine trait, `ocrs` implementation, model packs, text-layer writer

**Files**
`crates/libellus-core/src/ocr/mod.rs`, `ocr/ocrs_engine.rs`
`native/scripts/verify-ocr-pack.ps1`, `verify-ocr-pack.sh`
`crates/libellus-cli/src/cmd/ocr.rs`
`crates/libellus-core/Cargo.toml` (the `ocr` feature)

**Acceptance**
1. Without `--features ocr`, `ocr/ocrs_engine.rs` is not compiled, `libellus-cli ocr` does not exist as a subcommand, and no OCR string appears in the app. The surface is **absent**, not disabled.
2. With the feature, `OcrEngine` has exactly three methods: `load(models_dir)`, `recognise(&RasterImage) -> Vec<OcrLine>`, `drop`. The `ocrs` implementation is the only file that names `ocrs`.
3. **The English pack is bundled into the installer**, copied by the packaging step from the developer-supplied `vendor/ocr/en/`. `scripts/verify-ocr-pack.*` fails the packaging step if that directory is absent, so a missing pack is a build-time error, not a shipping surprise. The pack is not in the repository — a binary weight file cannot be authored in this environment — and `README.md` says how to obtain it.
4. **There is no download path anywhere in the application.** A grep for `reqwest`, `ureq`, `hyper`, `TcpStream`, `UdpSocket` and `std::net` returns nothing under `crates/`. Additional languages are **imported by the user from a local file** and stored under the app data directory; the import flow reads a path the user selected and nothing else. This is PRD v1.1 §3.3 and open question 4.
5. Model resolution order: `settings.ocr_model_dir`, then the bundled `models/ocr/en/` beside the executable, then the app data directory for imported packs. A missing or corrupt pack returns `OcrModelMissing` naming the searched paths and the import action.
6. **Lazy load with zero baseline cost.** Nothing is read at startup and nothing is read until the first OCR action. The first use shows "Preparing recognition (one time)" with an indeterminate line; later uses start immediately. The engine is dropped after **5 minutes of no OCR activity**. PRD v1.1 §3.3 acceptance 1 (Home-screen baseline memory unchanged when the feature has never been used) is the check.
7. The output is an invisible text layer: `/Tr 3` text positioned per recognised word box, appended through the T-21 content builder, with a font resource added to the page. The scanned image is untouched. `inspect` shows `Tr 3` in the appended stream, and text extraction after the write returns the recognised words — which is what makes Acrobat's Find work too.
8. The default page range is **"pages with no text layer"**, computed from existing extraction rather than guessed, with an explicit override. An action on a page that already has text is disabled with the reason "This page already has text".
9. A stub `OcrEngine` (returns fixed lines) is enough to test the job, progress, cancellation and the text-layer writer — asserted by a test that runs the whole job against the stub with no models present.
10. `libellus-cli ocr in.pdf --pages 1-5 --langs en -o out.pdf` works with the feature and exits 78 with the same message when no pack is found.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `ocrs` engine construction (`OcrEngine::from_detection_model_file` / `from_recognition_model_file` / `OcrEngineParams`) | **Least stable API in the plan.** It has changed across 0.x. | The trait is unconditional and the implementation is one file. If `ocrs` cannot be bound, ship without the feature, keep the trait, and record the limitation. The job, UI, progress, cancellation and text-layer writer are all unaffected. |
| `ocrs` input image type (its own `Image` vs raw RGB) | Conversion may be needed | Convert from `RasterImage` inside `ocrs_engine.rs`; nothing outside knows |
| Model pack format and file names expected by `ocrs` | Its published release layout | `verify-ocr-pack.*` validates whatever layout the resolved `ocrs` version wants; `DEVIATIONS.md` records it once known |

---

### T-27 — OCR UI, cancellation over 200 pages

**Files**
`crates/libellus-app/src/ui/dialogs/ocr.rs`
`crates/libellus-app/src/input/commands.rs` (OCR commands, feature-gated)
`crates/libellus-app/src/state/jobs.rs` (OCR progress phases)

**Acceptance**
1. With the feature off, no OCR menu entry, no palette command, no dialog file is compiled in. A grep of the release binary's strings for "OCR" returns nothing.
2. With the feature on: page range defaulting to "pages with no text layer", one active language (multi-language deferred), model pack location with a Choose action and an "Import language pack…" action that reads a local file, DPI, and a choice between writing a text layer into the PDF and exporting a plain text file.
3. A 200-page run emits progress at page granularity, throttled to 10/s, showing `page i of n`, elapsed and the Recognising phase.
4. Cancel at any page boundary stops within one page and **keeps the finished pages searchable**: cancelling at page 4 of 20 leaves 3 pages searchable and 17 untouched, reports "Cancelled after 3 of 20 pages", and is one undo step that reverts the whole job. The UI thread never blocks during the run.
5. A page-level failure is reported per page and does not abort the batch; the summary names each failed page.
6. Cancelling a 200-page run releases the raster and the engine; memory returns to the pre-run level, and the model is not kept between runs.
7. The dialog states the expected time before running, derived from a one-page measurement taken when the dialog opens.
8. **The quality caveat appears verbatim in the dialog and in `README.md`**: accuracy is good on clean 300 DPI scans and degrades sharply on faxes, skewed photos, handwriting, stamps and tables; digits in codes and amounts are the most likely to be wrong; output is not corrected or verified and must not be trusted for figures without a visual check. This is PRD v1.1 §3.3, requirement FR-19, and it is required copy, not a suggestion.

---

### T-28 — Command palette, shortcut sheet, settings, recents, drop, registry completeness

**Files**
`crates/libellus-app/src/ui/palette.rs`, `ui/dialogs/shortcuts.rs`, `ui/dialogs/settings.rs`, `ui/dropzone.rs`, `ui/home.rs` (recents)
`crates/libellus-app/src/input/commands.rs`, `input/shortcuts.rs`, `input/keyboard.rs` (finalise)
`crates/libellus-app/src/state/recents.rs`, `state/prefs.rs`

**Acceptance**
1. `Mod+K` opens a 640 px palette anchored 18 % from the top, input autofocused with placeholder "Type a command", at most 8 visible rows, rows showing icon / label / muted category / right-aligned monospace shortcut, footer showing the result count and two hints.
2. Arrow keys move, Enter runs, `Esc` closes. Fuzzy matching over names and aliases. **Unavailable commands appear disabled with the reason as visible text**, never hidden.
3. The palette routes through the same handlers as the toolbar and menus. Destructive commands go through their normal confirmation. There is no separate code path.
4. `Mod+/` and `F1` open the shortcut sheet, grouped by category, generated from `input/shortcuts.rs`. There is no hardcoded duplicate list anywhere — `docs/QA-REPORT.md` QA-08 records that the previous build had one.
5. Settings covers theme (System / Light / Dark), reduced motion, default save directory, the OCR language-pack directory (only with the feature), and a link to the shortcut sheet. No account, sync or telemetry section.
6. Recents: up to 12, filename / middle-ellipsised path / page count / relative time, 44 px rows, keyboard navigable, hover reveals remove and reveal-in-folder. A missing file renders disabled with "File not found" and a "Locate…" action. Loading over 100 ms shows three skeleton rows at the exact final height. A store error shows "Recent files could not be loaded." with Clear list, and Open stays functional.
7. Drop: one PDF opens; N PDFs open Merge pre-populated in drop order; a non-PDF in a mixed drop is named and the rest proceed. Drop works on Home and in the Workspace, and is suppressed while a modal is open.
8. Every command in the product is in `input/commands.rs` with a category, an availability predicate and a reason. A test asserts that every `ShortcutId` resolves to a command and every command with a shortcut has a non-empty label.

---

### T-29 — Multi-document tabs

**Files**
`crates/libellus-app/src/ui/tabs.rs`, `src/ui/shell.rs` (tab strip region), `src/state/session.rs` (session registry keyed by id)
`src/input/shortcuts.rs` (`Mod+Tab`, `Mod+Shift+Tab`, `Mod+W`), `src/state/prefs.rs` (per-tab session files)
`crates/libellus-core/src/session.rs` (one file per tab)

**Acceptance**
1. The tab strip renders one tab per open `DocumentModel`, with the document title and a per-tab dirty dot. PRD v1.0 R-35 carries over unchanged per PRD v1.1 §1.
2. Opening a second document while the first is dirty keeps the first open and does not prompt; switching tabs preserves each tab's scroll position, zoom, view rotation, selection and undo history.
3. `Mod+Tab` and `Mod+Shift+Tab` cycle in strip order; `Mod+W` closes the active tab and prompts Save / Don't save / Cancel for that tab only, naming its file.
4. Each tab has its own `History` and its own save point: undoing in tab B does not touch tab A's dirty state.
5. Only the active tab holds a pdfium document in the render LRU on demand; switching tabs issues `Command::CloseSource` for tabs that fall out of the 3-document LRU, and the source store keeps their pinned bytes so returning to a tab costs no re-read.
6. Closing the last tab returns to Home; quitting with any dirty tab prompts once per dirty tab in strip order.
7. Tabs overflow into a menu at a stated width rather than shrinking below a legible minimum.

**Why this is P1 and last.** Tabs are a UI surface over machinery that already exists — `DocumentModel.id`, a session registry keyed by id, and per-tab history all exist from T-02 and T-09. Doing them earlier would mean maintaining two shapes of session state while the save flow was still moving.

---

### T-30 — Accessibility and keyboard pass

**Files**
`crates/libellus-app/src/a11y.rs`, `input/focus.rs`, `input/keyboard.rs`
`src/ui/paint/widgets.rs` (focus rings, contrast)
`native/docs/ACCESSIBILITY.md` (new — the record)

**Acceptance**
1. Every interactive element has a visible focus indicator: 2 px accent, 2 px offset, at least 3:1 against the adjacent surface, in both themes. Never removed.
2. Tab order follows visual order on every screen; the modal trap and focus return are correct; focus returns to the invoking control after a modal closes.
3. Keyboard-only completion of every P0 story in PRD Groups A–E succeeds. The checklist and its result are recorded in `native/docs/ACCESSIBILITY.md`, item by item.
4. The `Esc` precedence chain is search → overlay → selection → mode, and it is asserted by a test over the state machine rather than by hand.
5. Reduced motion disables every transition, including the page-indicator fade, the toast slide and the thumbnail fade.
6. Contrast is checked with a tool and recorded: 4.5:1 body text, 3:1 UI boundaries and focus rings, both themes. Any failure is fixed in `theme.rs`, not worked around per widget.
7. OS display scaling to 200 % does not clip or overlap chrome; canvas zoom is independent of UI scale.
8. A grep for emoji characters in `crates/` returns nothing. A grep for a raw hex colour outside `theme.rs` returns nothing except `#FFFFFF` in `page_paint.rs`.

---

### T-31 — Packaging, release profile, network audit, documentation

**Files**
`native/Cargo.toml` (`[profile.release]`), `native/README.md`, `native/THIRD-PARTY.md`, `native/docs/DEVIATIONS.md`
`native/scripts/fetch-pdfium.ps1`, `.sh`, `verify-ocr-pack.ps1`, `.sh` (finalise)
Installer manifests (NSIS, DMG, AppImage — whichever the toolchain supports) are **build output generated from configuration, not authored source**, so they carry no row in `ARCHITECTURE.md` §2. They are in the same category as `Cargo.lock`. If a manifest ever needs hand-authoring it moves to `native/scripts/` and earns a §2 row at that point.

**Acceptance**
1. `[profile.release]` sets `opt-level = "s"`, `lto = true`, `codegen-units = 1`, `strip = true`, and a panic strategy consistent with T-01's decision.
2. The installer bundles `vendor/pdfium/<platform>/` and, when built with `--features ocr`, the English model pack from `vendor/ocr/en/`. `verify-ocr-pack.*` runs first and fails the build if the pack is absent.
3. **Installer size is measured against the PRD v1.1 §5 budget of ≤45 MB compressed per platform** (pdfium 8–15 MB, OCR engine and English model 10–20 MB, UI, two bundled fonts, our code). The real number is recorded in `README.md`. The v1.0 ≤15 MB target is withdrawn and is not mentioned as a goal anywhere.
4. **Phase-1 network audit:** the phase-1 dependency tree contains no HTTP client. A full session behind a firewall dropping all egress behaves identically, and a packet capture shows zero outbound connections. This is PRD v1.1 PP1/R-37 and it is a release blocker for the default build. PRD v1.2 §5 supersedes the principle for phase 2 only: from T-48 onward, `libellus-net` is the sole crate permitted to open a socket, and the default build excludes it. The check also makes the bundled-and-imported model policy verifiable in phase 1: there is no code path that could fetch one.
5. No update check, no telemetry, no crash reporter, no font or asset fetch, no model fetch. A grep for `reqwest`, `hyper`, `ureq`, `curl`, `TcpStream`, `UdpSocket`, `std::net` in the phase-1 dependency tree and in `crates/` returns nothing. The audit is repeated on the phase-2 build with `libellus-net` excluded from the grep scope and named as the only exception; a socket call anywhere else fails the audit.
6. `README.md` states: how to fetch pdfium, how to supply the English OCR pack before packaging, how to build, how to run the CLI, the OCR quality caveat verbatim, and the known limits (stamp baked after save and not removable; crop is not redaction; undo not persisted across restarts; no outline editing; non-WinAnsi transliteration; no screen-reader parity claim beyond AccessKit; the wordmark's font limitation), plus the measured installer size.
7. `README.md` states plainly that **screen-reader parity with a WebView is not claimed** (PRD v1.1 §2): AccessKit gives partial output on Windows and macOS only, while PRD G-1 keyboard-only completion is P0 and is met.
8. `THIRD-PARTY.md` lists every dependency with its licence, the pdfium BSD-3-Clause attribution and pinned release, and the OCR model pack's licence.
9. `DEVIATIONS.md` contains an entry for every `[VERIFY]` in this plan, with the outcome and, where the fallback was taken, what was lost.

**B6 complete means:** OCR works behind a feature flag with the English pack bundled and other languages imported from a local file, or is cleanly absent; tabs hold independent dirty state and history; every P0 story is completable keyboard-only and recorded item by item; contrast is measured; the installer builds inside 45 MB and its real size is documented; the network audit passes; every `[VERIFY]` has a recorded outcome.

---

## 8. `[VERIFY]` register

Every API assumption the plan's shape depends on, ordered by how much of the plan depends on it. Each task's own `[VERIFY]` table lists the assumptions local to that task, including the ones too small to appear here. Resolve each against the version `Cargo.lock` actually resolves to, at the task named, and record the outcome in `DEVIATIONS.md`.

**Scope of this register.** **33 points are registered here** as V1–V33 because the plan's overall shape rests on them. This table is deliberately not exhaustive: every task's own `[VERIFY]` table names the local assumptions and their fallbacks, which is where the engineer resolves them. Do not read this table as the complete count.

**The 11 points outside this register**, so that "was this examined?" has an answer without re-reading 51 tasks. Each is examined and has a fallback; each lives in the task table named:

`Arc<[u8]>` payload (T-01) · `Stream::new` / `with_compression` (T-03) · `catalog()` and `trailer` field names (T-03) · `Pdfium::bind_to_library` constructors (T-06) · `Pdfium::version()` (T-06) · BGRA row stride (T-07) · `load_mem` vs `load_from_bytes` (T-07) · `set_visuals` / `Visuals` field names (T-08) · `request_repaint_after` (T-09) · `/BM /Multiply` (T-18) · `/FreeText` `/DA` format (T-18).

| # | Item | Task | Fallback | Cost if taken |
|---|---|---|---|---|
| V1 | `pdfium-render` page and render API (`load_pdf_from_bytes`, `PdfPage`, `PdfRenderConfig`, `render_with_config`) | T-32 | Confine to `library.rs`, `doc.rs`, `raster.rs` and `text.rs`, the four pdfium-facing files; `geometry.rs` and `adapter.rs` name no pdfium type and do not change. Alternative entry points `PdfBitmap` + `render_into_bitmap` | Localised, but the viewer cannot be built until it is resolved |
| V2 | `pdfium-binaries` asset names and pinned tag | T-06 | Explicit URL via script flag; record the working URL per platform | Scripts need a manual URL the first time |
| V3 | `eframe::run_native` and `NativeOptions { viewport }` | T-08 | Pin the version; seam is `main.rs` | Localised |
| V4 | `egui` font family removal for the emoji font | T-08 | Build `FontDefinitions` from scratch with one family | A coloured emoji can render, violating PRD PP2 |
| V5 | `egui::Context::load_texture` and `ImageData::Color` shape | T-09 | `ColorImage { size, pixels }` built manually | Localised to the upload site |
| V6 | `lopdf::Document::get_pages` key convention | T-03 | Read once, assert with a test, index from 0 elsewhere | A silent off-by-one on every page |
| V7 | `lopdf::Document::add_object` return type | T-03 | Ignore it; compute the id from `max_id` | Localised to `objects.rs` |
| V8 | `lopdf::Document::compress` and any `prune_objects` | T-15 | Write our own reachability prune (~40 lines) | Half a day |
| V9 | `lopdf::Document::load` with a password | T-03 | Return `NeedsPassword`; editing encrypted files becomes unsupported with a stated reason | PRD §8's owner-password row degrades |
| V10 | `/QuadPoints` ordering convention | T-17 | Swap the lower pair in `quad::to_array` | One visual re-check |
| V11 | Whether every reader honours annotation `/CA` | T-18 | Record the variance; do not compensate | A solid highlight in one reader |
| V12 | `ocrs` engine construction and image input type | T-26 | Ship without the feature; keep the trait | OCR unshipped |
| V13 | `rfd` sync dialog behaviour on macOS main thread and Linux portal | T-08 | Minimal in-app path field on Linux; `rfd` async API | One platform's picker is worse |
| V14 | `lru` crate constructor shape | T-09 | Hand-roll a 5-entry LRU in ~30 lines | Trivial |
| V15 | `image` crate encoder/decoder API for PNG and JPEG | T-23, T-24 | Use the `png` and `jpeg-encoder` crates directly | Two small dependencies instead of one |
| V16 | `flate2` backend selection (`rust_backend` vs zlib) | T-21 | `rust_backend` is pure Rust and sufficient; if it is not exposed, accept the C zlib | A C dependency |
| V17 | `crossbeam-channel` API | T-01 | `std::sync::mpsc` throughout | Loses `select`, which we do not use |
| V18 | `thiserror` 2.x attribute syntax | T-01 | Hand-write `Display` + `Error` | 60 lines |
| V19 | `panic = "abort"` compatibility with `catch_unwind` in the workers | T-01 | Keep `unwind`; lose the size saving | ~200 KB |
| V20 | pdfium text page char-box units | T-07 | Derive the scale once, assert with a test | Localised to `text.rs` |
| V21 | AccessKit wiring through `egui` + `eframe` | T-30 | Ship without the accessibility tree; rely on our keyboard model and visible focus | PRD G-1 still met; no screen-reader parity, which PRD v1.1 §2 does not claim anyway |
| V22 | Installer toolchain availability for three platforms | T-31 | Ship one platform, document the others as unbuilt | A platform gap stated honestly |
| V23 | `ocrs` model pack layout, so `verify-ocr-pack.*` validates the right filenames | T-26 | Validate a directory is non-empty instead of by filename | A corrupt pack is caught at first use, not at build |
| V24 | `clap` 4 subcommand, flag and generated-help surface for the expanded CLI | T-37 | Pin `clap` 3.x and keep `args.rs` only as a thin adapter to the existing command handlers — one parser either way, never two | A pinned older API and the loss of 4.x help formatting |
| V25 | Clipboard image API and its platform permissions | T-43 | Clipboard import stays disabled with a reason; file import uses the same `images_to_pdf` entry point | FR-62 is unavailable, stated in the UI rather than silently absent |
| V26 | TIFF encoder feature in `image` | T-42 | Drop TIFF export first if the measured installer exceeds 45 MB, per the phase-1 budget ruling | FR-60 unavailable on a size-constrained build |
| V27 | AES-256 encryption call inside `serialise` | T-45 | `pdf/encrypt.rs` taking the `Document`, not the bytes, called by `serialise`; one write path either way | One new file and a lopdf API assumption isolated to it |
| V28 | Encrypted-source load path after encryption ships | T-45 | Encrypted files remain view-only with `NeedsPassword` and the sentence saying they can still be viewed; editing stays unsupported | FR-64/65 write works but editing an encrypted source is unavailable |
| V29 | OAuth 2.0 + PKCE and OS keychain crates | T-48 | Connectors ship disabled with "requires a configured provider"; no token material is serialised into `settings.json` | FR-73…FR-76 unavailable in a build without those crates |
| V30 | PDF attachment dictionary and byte-exact extraction | T-43 | Attachments are listed with size, extraction is refused with a stated reason | FR-63 half-available, stated in the UI |
| V31 | RTF and HTML export formatting | T-42 | Emit the plain-text body under the requested extension with a stated limitation in the result | FR-58/FR-59 lose their format-specific markers |
| V32 | Rendered-pixel difference at a stated DPI | T-46 | Text-only diff, with the visual ratio reported as unavailable rather than guessed | FR-68's visual half unavailable |
| V33 | ICC/OutputIntent and font-embedding detection | T-46 | Report only the checks readable from the document dictionary and mark the rest unavailable | FR-69 findings are partial but never invented |

---

## 9. What "complete" means, per batch

The no-build rule only has teeth if each batch has an exit condition that does not require a compiler to judge. Each row below is the evidence that the batch is done.

| Batch | Complete means |
|---|---|
| **B1** | `libellus-cli` merges, splits, rotates and reorders real PDFs, and `inspect` output proves the page dictionaries, `/Rotate`, `/CropBox`, `/Outlines` and page count are correct. Eleven structural properties are asserted over fixtures that are *generated*, not committed. The double-save-rotation regression (QA-04 lineage) and the lost-bookmark regression (QA-10) are named tests. No window, no pdfium, no network. |
| **B2** | A window opens; a real 100-page PDF renders page 1 at the right size; the visible pages scroll smoothly; thumbnails populate and the rail is usable before they finish; zoom and view rotation behave; deleting the pdfium library and relaunching produces the designed panel with the exact fetch command, not a crash and not a blank window. |
| **B3** | A page can be reordered, rotated, cropped, saved back over its own file, and `inspect` proves the result. Save-a-copy leaves the source untouched. Split produces per-file results; compress refuses to write a larger file; metadata round-trips with `/Producer` preserved; PDF→text and PDF→Markdown produce the same bytes from the UI path and the CLI path. |
| **B4** | One PDF containing a highlight, a sticky note, an ink stroke and a text comment is written, opened in any reader, and each annotation appears where it was drawn. Save → reopen → save produces no duplicates. A file with 12 Acrobat comments in produces 12 comments out, unchanged, with `/P` remapped to the new page and `/AP` intact — and if any one of them cannot be remapped the save is **refused**, not written. Opacity appears only as `/CA`. Rotating a page 90° moves its highlights with the text, with no geometry transform applied. |
| **B5** | A watermark and page numbers are applied to pages at all four rotations and all nine anchors, and `inspect` shows the appended content stream, the `/ExtGState` with both `/ca` and `/CA`, and a `Tm` at the expected corner. Stamping pages 1–10 of 300 leaves the other 290 pages' content-stream bytes identical, asserted by hashing. Applying the overlay twice produces one overlay; the panel states before applying that the stamp cannot be removed after save, says after apply-and-save "Applied to the saved file; undo and save again to remove", and is empty with an honest note on reopen. A 40-page PDF→PNG batch produces 40 correctly sized files with progress and cancel. An images→PDF job embeds a JPEG without re-encoding, asserted byte-for-byte. Crop writes `/CropBox` only and Reset crop restores the original exactly. |
| **B6** | OCR is either working behind `--features ocr` with the English pack bundled, other languages imported from a local file, a 5-minute idle unload and cancellation that keeps finished pages, or cleanly absent with no OCR string in the binary. Tabs hold independent dirty state and history. Every P0 story in PRD Groups A–E is completed keyboard-only and recorded item by item in `ACCESSIBILITY.md`. Contrast is measured and recorded. The installer builds inside 45 MB, its real size is documented, and a phase-1 packet capture over a full session shows zero outbound connections. Every `[VERIFY]` in §8 has a recorded outcome. |
| **B7** | A window opens on a real PDF, pages render and scroll with failure badges local to the page, a page can be replaced from a donor file, and a save written back over its own source verifies with `inspect`; the same split run twice reports `replaced`, `skipped` and `kept-both` correctly. |
| **B8** | Split by range, size and bookmark produces `inspect`-verifiable outputs; a sanitised file has no scripts, attachments or off layers; all six annotation subtypes carry `/AP` and round-trip without duplicates; stamps, Bates numbers, bookmarks, links and RTF/HTML/TIFF exports are visible in the written file. |
| **B9** | A clipboard image and a portfolio attachment enter through existing paths; encrypted opens and permissions verify with `probe`; scoped repair reports what it rebuilt; compare and preflight emit findings with a stated DPI; batch and recorded actions produce one result per file and the CLI uses one parser. |
| **B10** | The default build still passes the phase-1 network audit; `libellus-net` is feature-gated, connectors hold no token material in serialised state, and the assistant opens no socket; service-backed commands are unavailable with a reason and make no validity claim. |

---

## 10. Explicitly out of scope, with the seam that keeps it cheap

| Item | Why not | Seam |
|---|---|---|
| Print | PRD §1.1 non-goal | None, deliberately |
| Digital signatures | PRD §1.1 non-goal; a signature that a rewrite invalidates is worse than none | None |
| Form filling | PRD §1.1 non-goal | `/AcroForm` is copied through the catalog by the same remap as `/Names` |
| Initial-view configuration (PRD D-5, P2) | Three more Info-dict keys and a small dialog | `pdf/metadata.rs` already writes the Info dict |
| PDF→DOCX/XLSX/PPTX | PRD §1.1 non-goal | None |
| A custom serif wordmark | Requires shipping a licensed TTF, which cannot be authored here | `theme.rs` exposes one font family constant; adding a font is a `FontDefinitions` entry plus one asset |

**Superseded out-of-scope decisions.** Two rows used to be here and moved into the plan: **outline editing** is T-41 (create, edit, delete and nest, written as `/Outlines`), and **cloud, sync and sharing** is T-48 (`libellus-cloud`, feature-gated). Client-side telemetry and update checks remain out of scope; PRD v1.2 §5 explicitly does not reverse them, and its analytics are derived server-side from events the service already holds.

---

## 11. B7 — Renderer, shell, viewer, organize and save

### T-32 — Render crate binding

**Implements:** FR-35's binding half and the render-crate half of FR-37.

**Goal.** Bind pdfium lazily on the render thread and expose one trait-based seam through which core asks for pixels and text.

**Files**
`crates/libellus-render/Cargo.toml`, `src/lib.rs`, `src/library.rs`, `src/doc.rs`, `src/raster.rs`, `src/text.rs`, `src/geometry.rs`, `src/adapter.rs`, `src/VERIFY.md`
`crates/libellus-core/src/message.rs` (the `dpi_bucket` field on the render command — QA-04)

**Depends on:** — (this is the v1.2 renderer track's root).

**Acceptance**
1. `Renderer::new` calls `library::bind` and nothing in `main.rs` calls it; a missing or incompatible library returns a `RenderUnavailableReason` as data, so the shell can show a panel instead of failing at startup.
2. `lib.rs` re-exports exactly `Renderer`, `RenderUnavailableReason`, `PageRasterizer` and `TextProvider`; `PdfiumLibrary` is a crate-private wrapper in `library.rs`.
3. `library.rs` is the only `unsafe` boundary and follows the ADR-14 search order without choosing a new one; `doc.rs`, `raster.rs` and `text.rs` are the only other modules that name a pdfium type.
4. `doc.rs` defines `DocumentCache`, bounded by `limits::DOCUMENT_LRU_SIZE` from core, parsing caller-supplied bytes under a `SourceKey` and never opening a file itself.
5. `geometry.rs` names no pdfium type, refuses a `/UserUnit` other than 1, and normalises a source's declared rotation through `Rotation::from_degrees`; `raster.rs` composes the caller's rotation with `Rotation::add`. There is one normaliser, not two.
6. `raster.rs` implements `PageRasterizer` for `Renderer` and performs the BGRA→RGBA conversion once in `to_rgba8`, with the row stride checked; the returned `RasterImage` is core's type, RGBA8, row-major and y-down. `text.rs` implements `TextProvider` for `Renderer` and fills core's `TextLine` and `TextChar` in unrotated page space.
7. `VERIFY.md` records each pdfium API assumption, its fallback and the four files a mismatch may change.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `Pdfium::bind_to_library` / `bind_to_system_library` constructors | The set and return types have changed | Add a `DynamicLibrary` + `Pdfium::new(bindings)` third route behind `library.rs` |
| `Pdfium::load_pdf_from_bytes`, `PdfPage` render and text accessors | Highest-risk surface in the crate | Confine the change to `library.rs`, `doc.rs`, `raster.rs` and `text.rs`; `geometry.rs` and `adapter.rs` name no pdfium type and do not change |
| `PdfRenderConfig` / bitmap format and row stride | Entry points renamed; rows may be padded | `PdfBitmap::new` + `render_into_bitmap`, stride read from the API if exposed |
| Text char boxes: units and iteration method | Points or device pixels depending on flags | Derive the scale once from a known page and assert it in `text.rs` |

---

### T-32a — Texture cache, page transform and probe path

**Implements:** FR-36, FR-37 and the CLI half of FR-35.

**Goal.** Put the app-side texture cache, the page-transform test and the opt-in CLI render probe on the same footing as the render crate written in T-32.

**Files**
`crates/libellus-app/src/render/texture_cache.rs`, `src/render/visible.rs`
`crates/libellus-core/tests/annot_quad.rs`
`crates/libellus-cli/src/cmd/probe.rs`
`crates/libellus-render/tests/library_probe.rs` (owed, `#[ignore]`d)

**Depends on:** T-32.

**Acceptance**
1. `texture_cache.rs` declares capacity `5`, the five bucket constants 72/96/144/192/288, a per-page generation counter and the rule that at most one resident texture exceeds the 192 bucket; the test asserts that a sixth page evicts the least-recently-used entry and that the cap holds.
2. `PageTransform` is the only display↔page-space mapping; `tests/annot_quad.rs` covers four rotations × four corners and a 10 000-point round trip, and no second matrix implementation appears under `ui/`.
3. Annotation capture and hit-testing use `display_rot`; overlay placement uses `written_rot`, per `ARCHITECTURE.md` §5 — cited, not restated here.
4. During scroll the visible set requests the 72 bucket; after 150 ms of stillness the same pages are re-requested at the target bucket, nearest the viewport centre first, and a result whose generation is stale is dropped without upload.
5. `libellus-cli probe <file> --render` exits 78 and prints the four searched paths in the ADR-14 order when the library is absent, and exits 0 with the page count when present. Plain `probe <file>` stays lopdf-only and **must not construct a `Renderer`**, so the headless harness still runs on a machine with no native library.
6. `tests/library_probe.rs` is `#[ignore]`d and reports whether a library was found and its version without failing the build on a machine with no pdfium.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `TextureHandle` / `ImageData::Color` construction | Field names changed across `egui` versions | `ColorImage::from_rgba_unmultiplied`, or the literal struct with `Color32::from_rgba_unmultiplied` |
| `Context::request_repaint_after` | Name and units changed | `request_repaint()` from the worker plus a 16 ms timer while a slot is unsettled |

---

### T-33 — Shell, tabs and command palette

**Implements:** FR-38; the carry-over of R-32, R-35, R-38, G-1 and FR-32 named in PRD v1.2 §2.1.

**Goal.** Give the application a window, an independent-tab shell and one command registry that is reachable entirely from the keyboard.

**Files**
`crates/libellus-app/src/main.rs`, `app.rs`, `theme.rs`, `a11y.rs`, `ui/shell.rs`, `ui/home.rs`, `ui/startup_error.rs`
`src/ui/palette.rs`, `ui/tabs.rs`, `ui/dialogs/shortcuts.rs`, `ui/dialogs/settings.rs`
`src/input/commands.rs`, `src/input/shortcuts.rs`, `src/input/keyboard.rs`
`src/state/prefs.rs`, `src/state/ui.rs`, `native/docs/ACCESSIBILITY.md`

**Depends on:** T-32a.

**Acceptance**
1. `main.rs` calls `eframe::run_native` with a `min_inner_size`; reading it shows no pdfium call and no model load.
2. `ui/startup_error.rs` is the only screen reachable when the error code is `PdfiumMissing` or `OcrModelMissing`; it names the cause, the four paths, the canonical directory and an ADR-14 citation. A copyable command appears there only after T-47 writes the fetch scripts.
3. Every command in the product appears in `input/commands.rs` with a category, an availability predicate and a reason string shown as visible text; a test asserts every `ShortcutId` resolves and every shortcut has a non-empty label.
4. `Mod+K` opens the palette with input focus, at most eight rows, a result count and unavailable commands shown disabled with their reason. `Mod+/` and `F1` open the shortcut sheet generated from `input/commands.rs`.
5. Every P0 story in PRD Groups A–E is completed keyboard-only and recorded item by item in `ACCESSIBILITY.md`; focus returns to the invoking control after every modal.
6. Design tokens are `const Color32` values in `theme.rs` with no raw hex elsewhere; the emoji font family is removed from `FontDefinitions`.
7. Each tab holds its own `DocumentModel`, `History`, save point, scroll position, zoom and view rotation; closing the last tab returns to Home.
8. The decision recorded in `ARCHITECTURE.md` §3.5 about `Settings.window` is made here: the field is either implemented from `settings.json` or removed in favour of `eframe`'s own persistence, and the choice is named in the task's completion note.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `eframe::run_native` and `NativeOptions { viewport }` | Signature changed across releases | Pin the version; the seam is `main.rs` |
| AccessKit wiring through `egui` | Feature and integration point vary | Ship without the accessibility tree; keyboard reachability still meets G-1, with no parity claim |
| `FontDefinitions` family removal | Default definitions include emoji families | Build `FontDefinitions` from scratch with one family |
| `rfd` sync dialog on macOS / Linux portal | Main-thread and portal behaviour differ | Minimal in-app path field on Linux, recorded as a platform limitation |

---

### T-34 — Viewer with per-page failure badges

**Implements:** FR-39; the carry-over of FR-34 and R-05, R-06, R-09, R-11 from PRD v1.2 §2.1.

**Goal.** Paint a continuous, zoomable, text-selectable column in which a page that fails to render degrades locally rather than taking down the document.

**Files**
`crates/libellus-app/src/ui/viewer.rs`, `ui/page_paint.rs`, `ui/text_layer.rs`, `src/state/search.rs`, `src/input/shortcuts.rs` (viewing subset)
`crates/libellus-core/src/search.rs`

**Depends on:** T-32.

**Acceptance**
1. Pages render in one continuous centred column; the page surface is `#FFFFFF` in both themes, as `ARCHITECTURE.md` §4 and the design tokens already require.
2. Zoom offers fit width, fit page, the stated ladder and a numeric field; a zoom change preserves the viewport-centre anchor, and view rotation is session-only and never serialised.
3. `ui/page_paint.rs` branches on `RenderUnavailableReason` and paints a badge naming the reason on the affected page; the rest of the document stays usable, and the failure is never a modal or a document-level error.
4. Text is selectable and copied with `Mod+C`; the text layer agrees with the pixels on a source page carrying `/Rotate 90` plus a plan rotation of 90.
5. `Ctrl+F` opens the find bar; `Command::Search` runs on the render thread and streams `Event::SearchHits` per page, with a generation counter superseding an in-flight scan when the query changes.
6. `core::search` is pure over `&[TextLine]`: no pdfium, no persistence, no index, and the per-`(source_key, index)` cache prevents a second extraction of the same page.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `egui::ScrollArea::show_viewport` | Signature changed | Manual visible-index computation from scroll offset and measured page height |
| `Context::request_repaint_after` | Name and units changed | `request_repaint()` from the worker plus a 16 ms timer while a slot is unsettled |
| Text layer hit-testing | Per-character boxes may be in device pixels | Derive scale once from a known page and assert it in a test |

---

### T-35 — Organize and replace page

**Implements:** FR-40; the carry-over of R-14…R-21 from PRD v1.2 §2.1.

**Goal.** Add replace-page to an Organize surface that already reorders, rotates, deletes, duplicates, extracts and inserts by pure plan operations.

**Files**
`crates/libellus-core/src/ops.rs`, `crates/libellus-core/tests/plan_ops.rs`
`crates/libellus-app/src/ui/organize.rs`, `src/ui/rail.rs`, `src/state/selection.rs`
`crates/libellus-cli/src/cmd/pages.rs`

**Depends on:** T-34.

**Acceptance**
1. `ops::replace_page` has the same shape as `ops::rotate`: it takes `&DocumentModel` and returns a new `DocumentModel`, and a test asserts the input is unchanged afterwards.
2. Replacing page 7 keeps the page count and the page's position; only that entry's `source_key` and `source_index` change, so its `uid` survives and existing annotations remain attached to it.
3. `libellus-cli pages --replace 7:donor.pdf#2 in.pdf -o out.pdf` writes a file whose `inspect` output reports page 7's `/MediaBox` equal to the donor page's and the same page count as the input.
4. Thumbnails render lazily, the rail is interactive before they finish, and clicking a thumbnail scrolls that page into view.
5. Drag reorder shows a 2 px insertion rule, works at both ends, and cancels without a state change; `Alt+Up`/`Alt+Down` move the selection one position.
6. Delete above ten selected pages confirms; below that it is immediate and undoable; deleting every page is refused; duplicate, extract and insert-from-file are each one undo step.
7. The fifty-level undo cap holds and every operation is exactly one undo step, asserted in `tests/plan_ops.rs`.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| Donor page lookup across a second `PdfCtx` | Object ids are per-document and may collide | Keep the donor in its own `SourceSet` keyed by `SourceKey`; never mix object ids |

---

### T-36 — Crop, save and collision policy

**Implements:** FR-41; the carry-over of FR-23, FR-24 and R-22, R-28, R-29 from PRD v1.2 §2.1.

**Goal.** Make crop reversible and every write that replaces an existing file obey one collision policy chosen per batch and reported per file.

**Files**
`crates/libellus-core/src/crop.rs`, `src/pdf/atomic.rs`, `src/pdf/save.rs` (policy threading)
`crates/libellus-app/src/state/session.rs`, `src/ui/dialogs/crop.rs`, `src/ui/dialogs/confirm.rs`, `src/ui/shell.rs`
`crates/libellus-cli/src/cmd/crop.rs`

**Depends on:** T-35.

**Acceptance**
1. Crop writes `/CropBox` and nothing else; `inspect` reports the new box and an unchanged `/MediaBox`, and Reset crop re-materialises from the pinned source so the original view returns exactly.
2. The dialog states "Crop is not redaction" and that cropped-away content remains extractable; there is no "also set `/MediaBox`" option and no "drop annotations outside the crop" option.
3. `CollisionPolicy` is chosen once per batch and applied to every destination that already exists; a PNG, JPG or TIFF export writes to a name that did not exist and has no collision decision. Running the same `split` twice into one directory reports each output as exactly one of `replaced`, `skipped`, `kept-both` in the JSON result.
4. Save, save-a-copy and extract all route through `pdf::save::write_document`; reading the code shows no second function that decides what reaches disk.
5. Dirty state is three simultaneous signals — title marker, accent Save, tab dot — and undo past a save re-marks dirty while redo back to it clears the marker.
6. `store.verify` runs before every destructive write; an externally changed source confirms with a Save-a-copy action, and the in-memory document is never discarded.
7. Cancel deletes only paths this batch created, so a cancel cannot remove a file the user already had.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `CollisionPolicy` across a batch of unrelated destinations | A per-file policy would drift from the batch choice | Build the policy once in the command and pass it by value to every `write_document` call |

---

## 12. B8 — Tools, sanitisation, markup, overlays, links and export

### T-37 — Merge, split and compression

**Implements:** FR-42, FR-43, FR-44, FR-45; the carry-over of R-24, R-25, R-26 from PRD v1.2 §2.1.

**Goal.** Produce verifiable merged, split and compressed files, with split by target size converging by measurement rather than being computed in advance.

**Files**
`crates/libellus-core/src/pdf/graft.rs`, `src/pdf/compress.rs`, `src/ops.rs` (`split_segments`), `src/pdf/outline.rs`
`crates/libellus-cli/src/cmd/merge.rs`, `cmd/split.rs`, `cmd/compress.rs`, `src/output.rs`
`crates/libellus-app/src/ui/dialogs/merge.rs`, `dialogs/split.rs`, `dialogs/compress.rs`

**Depends on:** T-36.

**Acceptance**
1. Merge writes one file from N inputs with per-page remap and a live total; an encrypted member is rejected individually with its filename while the rest proceed.
2. `libellus-cli split --by-size 5M` writes to a temporary, measures the output, adjusts the page range and repeats. Each attempt is cancellable at a page boundary and leaves no partial file; the JSON result reports the achieved size of every output.
3. A single page whose own output exceeds the target is written **alone and reported** as an exception, never refused — a page that cannot be made smaller must still be exportable.
4. `libellus-cli split --by-bookmark --level 2` writes one file per level-2 outline entry named from the entry title; `inspect --outline` on each output reports that title.
5. `compress --preset web` writes a smaller file and `inspect --images` reports every image at or below the preset's DPI cap; `--preset archive` re-encodes no image and leaves `/DCTDecode` streams byte-identical.
6. `compress --image-quality 60 --json` reports `images_reencoded > 0` and a smaller output; at `--image-quality 100` it reports zero re-encoded images.
7. If compression output is at least the input size, `NoReduction` is returned and no file is written.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `lopdf::Document::compress` and any `prune_objects` | May not exist at this version | Hand-written reachability prune in `pdf/compress.rs` |
| Outline title and destination accessors | Nested `/Outlines` shape varies | Read `/Title`, `/Dest` and `/First`/`/Next` through `pdf/objects.rs` only, so one file absorbs the difference |
| Image DPI from `/XObject` dimensions and page box | Resolution is implicit | Derive DPI from image width over placed width in points, and report it as derived rather than declared |

---

### T-38 — Metadata and sanitisation

**Implements:** FR-46; the carry-over of R-27 from PRD v1.2 §2.1.

**Goal.** Edit document metadata in one place and remove sharing hazards in one pass placed where the graft cannot undo it.

**Files**
`crates/libellus-core/src/pdf/metadata.rs`, `src/pdf/sanitise.rs`, `src/pdf/save.rs`
`crates/libellus-cli/src/cmd/sanitise.rs`, `src/output.rs`
`crates/libellus-app/src/ui/dialogs/metadata.rs`, `src/ui/dialogs/sanitise.rs`

**Depends on:** T-36.

**Acceptance**
1. `libellus-cli sanitise in.pdf -o out.pdf` then `inspect --json` reports no `/Info` key except `/Producer`, no `/Names /JavaScript`, no `/OpenAction` script, no `/EmbeddedFiles`, and no `/OCProperties` entry marked off.
2. Sanitise runs **after metadata and immediately before `serialise`** inside `write_document`. The reason is recorded here rather than repeated: the graft carries `/Names`, `/Outlines` and `/EmbeddedFiles`, so a pass placed before it would have its work undone. `ARCHITECTURE.md` §4's numbered steps are cited, not restated.
3. `/Producer` is preserved verbatim from the source and is never replaced with a Libellus string.
4. `MetadataDraft::keywords` keeps its three states — untouched, clear and write — and the CLI result reports which of the three was applied.
5. Metadata is edited in exactly one form; the inspector links to it rather than duplicating it.
6. A no-op sanitise writes no file and reports that nothing was removed.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `/OCProperties` default-state discovery | Nested dictionary shape varies | Treat a missing state as on and remove only entries explicitly marked off |
| `/OpenAction` script detection | May be a name, array or dictionary | Remove the key whenever it is present and not a destination, and report the removal |

---

### T-39 — Annotations, inspector and comment management

**Implements:** FR-47, FR-48, FR-49, FR-50; the carry-over of FR-01…FR-08 from PRD v1.2 §2.1.

**Goal.** Add strikeout and underline with the same quad-and-appearance machinery as highlight, and make every annotation listable, inspectable and exportable.

**Files**
`crates/libellus-core/src/annot/model.rs`, `quad.rs`, `ap.rs`, `write.rs`, `import.rs`, `src/annot/summary.rs`
`crates/libellus-cli/src/cmd/annot.rs`, `src/output.rs`
`crates/libellus-app/src/ui/annotation_inspector.rs`, `src/ui/comment_panel.rs`

**Depends on:** T-36.

**Acceptance**
1. `libellus-cli annot --strikeout --page 3 --quad …` then `inspect` reports `/Subtype /StrikeOut` with eight numbers per quad line and a `/AP` Form XObject; underline behaves identically with `/Subtype /Underline`.
2. All six subtypes carry a generated `/AP`, because pdfium draws nothing without one; opacity appears only as `/CA` on the annotation dictionary.
3. Geometry is captured in unrotated page space through `PageTransform` with `display_rot`, as `ARCHITECTURE.md` §5 already specifies.
4. `libellus-cli annot --list --page 3 --json` returns the same set `inspect` reports for that page, with third-party annotations flagged `editable: false`.
5. `annot --summary --json` emits one record per annotation with author, page, date, body and `resolved`; `--filter-author` reduces the set and the run reports both counts.
6. The comment panel sorts by page, author or date and filters by author and resolved state; changing a resolved state is one undo step and survives save and reopen.
7. Save → reopen → save produces no duplicates of our `/NM`-prefixed annotations, and a foreign annotation that cannot be remapped refuses the write rather than being dropped.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `/QuadPoints` order for the two new subtypes | Readers disagree about the lower pair | One conversion in `quad::to_array`, checked visually against a written file |
| `/AP` operator sequence for strikeout and underline | No stable reference | Reuse the highlight path with a stroked rule per quad and assert the operator set by reading the stream |

---

### T-40 — Stamps, overlays and Bates numbering

**Implements:** FR-51, FR-52, FR-53, FR-54; the carry-over of FR-09…FR-14 from PRD v1.2 §2.1.

**Goal.** Apply dynamic, custom and sequential stamps through the same nine-anchor placement and the same single write path as the existing watermark.

**Files**
`crates/libellus-core/src/overlay/mod.rs`, `watermark.rs`, `pagenum.rs`, `stamp.rs`, `bates.rs`, `src/pdf/fonts.rs`, `src/pdf/xobject.rs`
`crates/libellus-cli/src/cmd/watermark.rs`, `src/output.rs`
`crates/libellus-app/src/ui/dialogs/watermark.rs`, `src/ui/dialogs/stamp.rs`

**Depends on:** T-39.

**Acceptance**
1. `watermark --stamp approved` then `inspect --content page1` shows a `Tj` whose string contains today's date in the configured format; a custom text stamp uses the same placement path.
2. `inspect` reports a custom image stamp as an `/XObject /Subtype /Image` on the target page and an `/ExtGState` whose `/ca` equals the requested opacity.
3. A three-page file with header and footer blocks shows each block once per page in the expected corner; a page excluded by the range has no header operator. Header and footer slots are independent of the page-number spec.
4. `watermark --bates "ACME-" --width 6 --start 1` across two files yields `ACME-000001` continuing into the second file, and `inspect --content` finds each string.
5. Opacity writes both `/ca` and `/CA` into `/ExtGState`, as `ARCHITECTURE.md` §8 already requires.
6. An overlay spec is never serialised; once saved the stamp is page content and the dialog states that before the user applies anything, per ADR-09.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| Date formatting without a locale library | Platform locale APIs differ | Fixed ISO-shaped format from the system clock, stated in the CLI result |
| Bates state across files in one batch | Per-file reset is the obvious wrong answer | A single counter owned by the batch command and advanced once per stamped page |

---

### T-41 — Bookmarks and links

**Implements:** FR-55, FR-56, FR-57.

**Goal.** Author an outline tree and both kinds of link annotation while preserving them through every later save.

**Files**
`crates/libellus-core/src/pdf/outline.rs`, `src/pdf/link.rs`, `src/pdf/graft.rs`
`crates/libellus-cli/src/cmd/bookmarks.rs`, `cmd/links.rs`, `src/output.rs`
`crates/libellus-app/src/ui/outline_editor.rs`, `src/ui/link_editor.rs`

**Depends on:** T-39.

**Acceptance**
1. `bookmarks --add "Ch 1" --page 3` then `inspect --outline` reports the tree with title and destination page; a nested add reports depth 2 under its parent.
2. Editing or deleting an entry keeps sibling order and the `/First`/`/Next` chain consistent; an entry whose destination page was deleted is refused with the page named.
3. `links --add --page 1 --rect … --target-page 5` then `inspect` reports `/Subtype /Link` with `/Dest` naming page 5; an external link reports `/A << /S /URI /URI (https://…) >>`.
4. A page reorder remaps both bookmark destinations and internal link destinations to the same uid-based page identity, and `inspect` reports the correct targets after the write.
5. The graft continues to carry `/Outlines` and `/Names` with the three-case link rule recorded in `DEVIATIONS.md` T-03g; no link to a dropped page is left dangling.
6. A link whose target is on a different source that is not in the plan is dropped with a reported reason, while its host annotation is kept.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `/Dest` as array versus named destination | Shape varies across producers | Write the explicit `[page_ref /XYZ …]` form and read both forms on input |

---

### T-42 — Export formats

**Implements:** FR-58, FR-59, FR-60; the carry-over of FR-20, FR-21, FR-22 from PRD v1.2 §2.1.

**Goal.** Extend text and raster export with RTF, HTML and TIFF through one renderer and one text-extraction path.

**Files**
`crates/libellus-core/src/export/text.rs`, `rtf.rs`, `html.rs`, `src/export/image.rs`
`crates/libellus-cli/src/cmd/text.rs`, `cmd/convert.rs`, `src/output.rs`
`crates/libellus-app/src/ui/dialogs/convert.rs`

**Depends on:** T-36.

**Acceptance**
1. `text --format rtf` writes a file starting `{\rtf1` whose text equals the `--format txt` output, with page breaks as `\page`.
2. `text --format html` writes one `<section>` per page, invents no headings, and has text content equal to the txt output.
3. `convert --format tiff` at 150 DPI writes TIFF output with one image per page and reports the file count and IFD count; the encoder path is the same `PageRasterizer` used by PNG and JPG.
4. TIFF export is budget-conditional: if the measured installer exceeds 45 MB, **TIFF export is dropped first**, and the CLI reports it as unavailable with a reason. This is the same precedent as the OCR model pack.
5. PNG and JPG export keep writing one file per page directly to a destination that did not exist before, with progress and cancel.
6. Text export from the UI path and the CLI path produces byte-identical output for the same document and options.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| TIFF encoder feature in `image` | May be absent or pull extra crates | Drop TIFF export first on the size cap; do not substitute a second encoder |
| RTF escape rules for non-ASCII text | Control words and code pages vary | Emit ASCII-only text with WinAnsi transliteration and report substituted characters |

---

## 13. B9 — Import, OCR, security, comparison and automation

### T-43 — Import: files, clipboard and portfolios

**Implements:** FR-61, FR-62, FR-63.

**Goal.** Bring images, blank pages, clipboard content and portfolio attachments into the same plan and write path without a second encoder.

**Files**
`crates/libellus-core/src/import/blank.rs`, `src/import/portfolio.rs`, `src/convert/images_to_pdf.rs`
`crates/libellus-cli/src/cmd/new.rs`, `cmd/attach.rs`, `cmd/convert.rs`
`crates/libellus-app/src/ui/dialogs/import.rs`

**Depends on:** T-42.

**Acceptance**
1. `libellus-cli new --pages 3 --size a4 -o blank.pdf` then `probe` reports three pages and an A4 box; every standard size is a named constant, not a literal at a call site.
2. The clipboard path in `ui/dialogs/import.rs` calls the same `images_to_pdf` entry point as the file path; reading both shows one encoder and one set of placement rules.
3. Clipboard import is budget-conditional: if the measured installer exceeds 45 MB, TIFF export is dropped first, and clipboard import is disabled with a reason only if the cap still fails.
4. `attach add a.pdf --file notes.txt` then `inspect --attachments` reports `notes.txt` with its size; `attach extract` writes bytes equal to the original file, asserted by fingerprint comparison.
5. An attachment that cannot be parsed is listed with its name and size, and extraction is refused with a stated reason rather than producing a truncated file.
6. All four import paths produce a `DocumentModel` through the same `commit` discipline; none writes a PDF directly.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| Clipboard image API and platform permissions | Crate and permission model differ by platform | Disable clipboard import with a reason; file import keeps the same entry point |
| `/Names /EmbeddedFiles` tree shape | Single entry versus nested tree | Read both forms through `pdf/objects.rs`, so one file absorbs the difference |

---

### T-44 — OCR and streaming search

**Implements:** FR-15…FR-19, FR-30, FR-31 as cited in PRD v1.2 §2.1.

**Goal.** Recognise text from an imported local model pack into an invisible text layer, with streaming search over the result.

**Files**
`crates/libellus-core/src/ocr/mod.rs`, `ocr/ocrs_engine.rs`, `src/ocr/text_layer.rs`, `src/search.rs`
`crates/libellus-cli/src/cmd/ocr.rs`, `src/output.rs`
`crates/libellus-app/src/ui/dialogs/ocr.rs`, `src/state/jobs.rs`
`native/scripts/verify-ocr-pack.ps1`, `.sh`

**Depends on:** T-34.

**Acceptance**
1. With no model pack at the configured path, `libellus-cli ocr` exits with the stated error naming the searched paths and opens no socket; with a pack it writes a summary citing page numbers.
2. Only the English pack is bundled; every other language is imported from a local file. No download path exists in any crate, asserted by reading the scripts and by the phase-1 network audit.
3. The text layer is invisible render-mode-3 text positioned per recognised word box, appended to page content with a font resource; no line or paragraph structure is claimed.
4. Cancellation at page 4 of 20 leaves three pages searchable and seventeen untouched, reports "Cancelled after 3 of 20 pages", and is one undo step.
5. `Ctrl+F` results stream per page so first hits arrive before the scan ends, and a superseded query is discarded at the next page boundary by the generation counter.
6. The quality caveat from PRD v1.1 §3.3 appears verbatim in the dialog and in `README.md`.
7. The engine unloads after five minutes of no OCR activity, and Home-screen baseline memory is unchanged when the feature has never been used.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `ocrs` engine construction and image input | Least stable API in the plan | One file behind the `OcrEngine` trait; if unusable, a stub engine keeps the job, progress and cancellation testable |
| Model pack layout | Filename conventions vary | Validate a non-empty directory instead of named files, and report a corrupt pack at first use |

---

### T-45 — Encryption, permissions and repair

**Implements:** FR-64, FR-65, FR-66, FR-67.

**Goal.** Write AES-256 encrypted documents with an open password and enforced permissions, and repair a damaged cross-reference table or page tree without promising content recovery.

**Files**
`crates/libellus-core/src/pdf/save.rs`, `src/pdf/encrypt.rs`, `src/pdf/load.rs`, `src/pdf/repair.rs`, `src/error.rs`
`crates/libellus-cli/src/cmd/encrypt.rs`, `cmd/repair.rs`, `src/output.rs`
`crates/libellus-app/src/input/commands.rs`, `src/state/session.rs`

**Depends on:** T-36.

**Acceptance**
1. Encryption happens **inside `serialise`, before the document is written out**. AES adds a 16-byte IV to each string and stream, so object lengths and cross-reference offsets change; encrypting finished bytes would require re-parsing our own output. `ARCHITECTURE.md` §4's step 4 already says "serialise to memory" and gains one clause naming encryption inside that step — not a new numbered step.
2. If `lopdf` 0.34 has no usable encryption call, the fallback is `pdf/encrypt.rs` taking the **`Document`**, not the bytes, and returning bytes; `serialise` calls it in place of a bare `save_to`. `write_document` still decides and `atomic::write` still performs the only filesystem write, so there is no second writer.
3. `encrypt --aes256 --user-password …` then `probe` reports `encrypted: true` and the AES-256 security handler; a wrong password exits with the `WrongPassword` code.
4. `probe` without a password reports `needs_password: true` and no page count; with the password it reports both.
5. `encrypt --no-print --no-copy --no-edit` then `probe --permissions` reports all three false, and the command registry marks Print, text selection and export unavailable with a reason string. Permissions are honoured by the app, not merely written into the file.
6. `libellus-cli repair truncated.pdf -o fixed.pdf` exits 0, `probe` on the output reports the recovered page count, and the run prints the number of objects rebuilt. Repair rebuilds the cross-reference table and drops objects that cannot be parsed; it does **not** reconstruct content streams, and the CLI text says so.
7. Reading `pdf/load.rs` shows that an encrypted source can now be opened with a password for editing; the old refusal and the sentence "the file can still be viewed" are a documented behaviour that T-45 changes, recorded in `DEVIATIONS.md` in this task.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| AES-256 encryption call in `lopdf` | May not exist at this version | `pdf/encrypt.rs` taking `&Document`, called from `serialise`; one write path either way |
| Password callback on load | Shape and lifetime vary | Keep the password at the `PdfCtx` boundary; if unsupported, encrypted files stay view-only with `NeedsPassword` |
| Permission bits from a standard security handler | Decryption may be needed to read `/P` | Report only "needs a password" and disable the three commands from the explicit flags this build wrote |

---

### T-46 — Comparison and preflight

**Implements:** FR-68, FR-69.

**Goal.** Report per-page differences between two versions and find preflight hazards without inventing a perceptual judgement.

**Files**
`crates/libellus-core/src/compare/text.rs`, `src/compare/pixels.rs`, `src/preflight.rs`
`crates/libellus-cli/src/cmd/compare.rs`, `cmd/preflight.rs`, `src/output.rs`
`crates/libellus-app/src/ui/dialogs/compare.rs`, `src/ui/dialogs/preflight.rs`

**Depends on:** T-42.

**Acceptance**
1. `libellus-cli compare a.pdf b.pdf --json` emits a per-page `changed` flag, the text diff for changed pages, and a rendered-pixel difference ratio at **150 DPI**; two identical files report zero changed pages and a ratio of zero.
2. Visual comparison is rendered pixel difference at that stated DPI — not perceptual, not layout-aware — and the report names the DPI so the number is interpretable.
3. `preflight in.pdf --min-dpi 150 --json` emits one finding per issue with page, category and severity; a file with a non-embedded font produces that finding.
4. Preflight checks ICC/OutputIntent presence, font embedding and image resolution below the threshold; findings that cannot be read from the document dictionary are reported as unavailable, never guessed.
5. Both commands are read-only: neither writes a file nor mutates a session, and both use the same `PageRasterizer` as the viewer.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| Raw pixel buffer comparison across two renders | Colour space or stride differs | Normalise both to RGBA8 at 150 DPI in `raster.rs`, then compare byte-by-byte |
| Font-embedding detection from `/FontDescriptor` | Flags vary by producer | Report `/FontFile*` presence only and mark the finding as dictionary-derived |

---

### T-47 — Batch queue, recorded actions and macOS packaging

**Implements:** FR-70, FR-71, FR-72.

**Goal.** Run one operation across many files with per-file results, record and replay a sequence, and write down the macOS packaging steps.

**Files**
`crates/libellus-cli/src/args.rs`, `Cargo.toml`, `src/cmd/batch.rs`, `cmd/action.rs`, `src/output.rs`
`crates/libellus-app/src/state/jobs.rs`, `src/ui/dialogs/batch.rs`
`native/packaging/macos/README.md`, `native/THIRD-PARTY.md`
`native/scripts/fetch-pdfium.ps1`, `native/scripts/fetch-pdfium.sh`
`native/scripts/fetch-pdfium.ps1`, `native/scripts/fetch-pdfium.sh` — the fetch scripts owed since ADR-14; T-47 is their owner

**Depends on:** T-40, T-44.

**Acceptance**
1. The CLI switches to `clap` for the expanded surface: `args.rs` is deleted in the same task, one parser serves every subcommand, generated `--help` includes all of them, and `--output=x` and `-fj` now parse as expected. `DEVIATIONS.md` T-04b is superseded by an appended row in this task, and its original row is untouched.
2. `libellus-cli batch --job convert --files a.pdf b.pdf --out dir/` writes one result record per input and continues after a per-file failure.
3. `action run plan.json --files a.pdf b.pdf` replays a recorded sequence and reports per-file results; `action record` writes the same JSON shape from an interactive session, and a test asserts the two shapes are identical.
4. A recorded action names each operation and its parameters only; it contains no absolute path from the recording machine and no secret.
5. Cancel stops at a file boundary, deletes only files this batch created, and emits a terminal result for every file already processed.
6. `packaging/macos/README.md` states the bundle layout, where the pdfium dylib sits, and the exact signing and notarisation commands; no criterion here requires running them.
7. `fetch-pdfium.ps1` and `fetch-pdfium.sh` each place the library in the canonical ADR-14 `vendor/pdfium/<platform>/` directory beside the executable, fail loudly on a download error rather than leaving a partial file, and record the pinned release in `THIRD-PARTY.md`. Their URLs are `[VERIFY]` below: no network fetch can be exercised here. These scripts are what let the startup panel give the user a copyable command.
7. Each fetch script places the pinned pdfium release in `vendor/pdfium/<platform>/` beside the executable — the single canonical location in ADR-14 — accepts a URL override, and reports a failed download rather than leaving a partial library. The startup panel's copyable command becomes truthful in this task; before it, the panel names only the directory and ADR-14.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| `clap` 4 derive and generated-help surface | Version churn | Pin `clap` 3.x and keep one parser; never restore the hand parser beside it |
| macOS signing and notarisation toolchain | Cannot be exercised here | Document the commands and mark the platform as unbuilt if the toolchain is unavailable |
| `pdfium-binaries` asset URLs and pinned tag | No network access and no lockfile to resolve against | Each script accepts an explicit URL override; record the working URL and tag per platform in `THIRD-PARTY.md` once observed |
| `bblanchon/pdfium-binaries` asset names and pinned tag | No network here, so no URL can be confirmed | Record the assumed URL per platform in each script behind a `--url` flag; the script fails loudly rather than installing an unverified binary |

---

## 14. B10 — Network features

The three tasks below are phase 2. Their crate is feature-gated out of the default build; PRD v1.2 §5 names the reversals that authorise them, and this plan does not re-argue them.

### T-48 — Cloud connectors and `libellus-net`

**Implements:** FR-73, FR-74, FR-75, FR-76, FR-77.

**Goal.** Add a fifth crate behind a build feature in which the four connectors open sockets and no other crate does.

**Files**
`crates/libellus-net/Cargo.toml`, `src/lib.rs`, `src/providers/mod.rs`, `src/providers/google.rs`, `src/providers/onedrive.rs`, `src/providers/dropbox.rs`, `src/providers/box.rs`, `src/offline.rs`
`native/Cargo.toml` (feature), `crates/libellus-app/Cargo.toml` (feature forwarding), `src/state/session.rs` (local save boundary)
`native/docs/ACCESSIBILITY.md` (Home footer copy), `native/README.md`

**Depends on:** T-47.

**Acceptance**
1. `libellus-net` is a fifth workspace member present in `Cargo.toml` but absent from the default build's dependency graph; a grep for `std::net` in the default build still finds nothing.
2. Each connector uses client-side OAuth 2.0 with PKCE; reading its provider file shows token material passed to the OS keychain crate and never to `serde`, and `settings.json`'s shape has no token field.
3. Browse, open and save-back are separate from the local save: a connector write returns `CoreError { code: ConnectorFailure, .. }` before any local state is mutated, so a network failure leaves the local document and its dirty state exactly as they were.
4. The Home footer copy that says the document never leaves the machine is reworded in the phase-2 build, because it becomes false the first time a Drive file is opened.
5. Local use needs no account, shows no sign-in prompt and adds no cloud affordance on Home when the feature is off.
6. The installer cap binds the default build; connectors ship behind `--features net`, and the measured size of that build is recorded in `README.md`.
7. `ConnectorFailure` and T-49's `AiModelMissing` take `ErrorCode::ALL` from `[ErrorCode; 22]` to `[ErrorCode; 24]`. This task updates **every exhaustive match** in the same change: `ErrorCode::as_str`, `ErrorCode::user_message`, `ErrorCode::next_action`, the CLI's `exit_code_for`, and the `ALL` array itself. T-01's acceptance 3, which asserts 22 codes, is updated to 24 here, and `ARCHITECTURE.md` §2.2's `error.rs` row and §10's table gain the two codes in the same task. No `error.rs` edit is made before this task.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| OAuth 2.0 + PKCE and keychain crates | API and platform support vary | Connectors ship disabled with "requires a configured provider"; no token material is serialised |
| TLS and HTTP dependency tree | Adds significant binary size | Feature-gate the whole crate; the default build keeps the phase-1 network audit unchanged |
| Provider list and response shapes | Four different APIs | Implement one provider at a time behind one trait; an unimplemented provider is listed as unavailable with a reason |

---

### T-49 — Local-model assistant

**Implements:** FR-78, FR-79.

**Goal.** Summarise and answer questions over extracted text using a user-imported model pack, with no network capability in the crate.

**Files**
`crates/libellus-core/src/ai/mod.rs`, `src/ai/prompt.rs`, `src/ai/summary.rs`, `src/ai/qa.rs`
`crates/libellus-cli/src/cmd/ai.rs`, `src/output.rs`
`crates/libellus-app/src/ui/dialogs/assistant.rs`
`native/scripts/verify-ai-pack.sh`, `verify-ai-pack.ps1`

**Depends on:** T-48.

**Acceptance**
1. `libellus-cli ai summarize` with no model pack present exits with `CoreError { code: AiModelMissing, .. }` naming the searched paths and opens no socket; with a pack it writes a summary citing page numbers.
2. The prompt is assembled from extracted text only; reading `ai/prompt.rs` shows no HTTP client and no download call.
3. Every answer carries at least one page reference; an answer with no citable text is refused with a reason rather than emitted uncited.
4. The assistant runs behind the same `OcrEngine`-style model-pack discipline as OCR: imported from a local file, never fetched, and unloaded when idle.
5. The crate is included in the default build only when its model pack is present; the phase-1 pattern of feature-gated absence applies unchanged.
6. `AiModelMissing` is the second of the two variants allocated in T-48. Its `as_str`, `user_message`, `next_action`, `exit_code_for` and `ALL` entries are added there, not duplicated in this task.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| Local model runtime API | Young and version-unstable | One file behind one trait; without a pack the command is unavailable with a stated reason |
| Model pack layout | Filename conventions vary | Validate a non-empty directory and report a corrupt pack at first use |

---

### T-50 — Service-backed review and administration

**Implements:** FR-80, FR-81, FR-82, FR-83.

**Goal.** Express the client half of review, eSign, audit and administration without claiming any capability that only a service can provide.

**Files**
`crates/libellus-net/src/service/mod.rs`, `src/service/review.rs`, `src/service/esign.rs`, `src/service/audit.rs`, `src/service/admin.rs`
`crates/libellus-cli/src/cmd/review.rs`, `cmd/esign.rs`
`crates/libellus-app/src/ui/service_status.rs`

**Depends on:** T-48.

**Acceptance**
1. Without a configured review service, the client command is unavailable with the reason "requires a configured review service"; reading the module shows the upload and link-display code is the only client half.
2. The eSign client records the status the service returns and never asserts signature validity in any string it displays; the status enum has no `valid` variant.
3. Audit events are appended by the service; the client's only obligation is a stable document identifier, and reading the client shows no event queue.
4. Roles, seats and usage figures exist only in the service. No client telemetry is added, and the client emits no event the service does not already receive from the operation itself.
5. No client work in this task makes a service-backed feature shippable earlier; the task's completion note names the service as the blocker for each of the four requirements.

**`[VERIFY]`**

| API | Risk | Fallback |
|---|---|---|
| Service status response shapes | Server contract does not exist yet | Keep the status enum open with an `Unknown(String)` variant and display the raw status text without interpretation |

---

## 15. B11–B16 — PRD v1.3 tiers

PRD v1.3 issues `FR-84`…`FR-115` in three tiers. The rows below are each task's **contract**: what it produces, where it lives, what it depends on, and what proves it. The full body (numbered acceptance list and `[VERIFY]` table) is written by the batch that opens the task.

That split is deliberate. A `[VERIFY]` table records the API calls a task will make, and those calls are chosen when the task is specified, not four batches earlier. Writing them now would record guesses in the same shape as plans, which is the failure `DEVIATIONS.md` exists to catch. The contract rows are enough to order the work, size it, and refuse it; they are not enough to implement from, and they do not pretend to be.

Three rules bind every task in this section.

1. **Files join `ARCHITECTURE.md` §2 in the task that creates them**, per that section's own rule. The count in §2.7 moves in that task and nowhere else.
2. **A Tier B task ships only when its subsystem is complete.** No feature flag may hide a half-built reflow, redactor or signer (PRD v1.3 §8).
3. **The default build's dependency graph gains nothing unnamed.** Tier B's dependencies are feature-gated, and the 45 MB budget is still argued from `native/Cargo.toml`'s release profile, unchanged.

Batches are thematic, not tiered. B12 holds FR-89, which is Tier A, beside four Tier B tasks; B15 mixes both as well. **The tier, not the batch, decides what may ship**, and a batch opening does not by itself authorise a Tier B task inside it.

### 15.1 Task index

| Task | Batch | Implements | Files | Depends on | Contract |
|---|---|---|---|---|---|
| T-51 | B11 | FR-94, FR-106 | `crates/libellus-text/` (`Cargo.toml`, `src/lib.rs`, `shape.rs`, `bidi.rs`, `metrics.rs`, `subset.rs`) | T-01 | A leaf crate with no pdfium, no egui and no `libellus-core` dependency: shaping, bidi reordering, metrics from a font file, glyph subsetting. Proved by one unit test per module over a fixture font and by the manifest naming none of the three. |
| T-52 | B11 | FR-92 | `libellus-core/src/layout.rs`, `src/layout/line.rs`, `src/layout/block.rs`, CLI `src/cmd/layout.rs` | T-01 | `Block` and its `Line`s derived only from `TextChar` boxes. Proved by `layout --json` on a fixture with two columns and a caption, where blocks do not merge across the gutter. |
| T-53 | B11 | FR-93 | `src/edit/stream.rs`, `src/edit/paragraph.rs`, `src/edit/mod.rs`, CLI `src/cmd/edit.rs` | T-52, T-51 | Glyph removal in `stream.rs`, block replacement in `paragraph.rs`. Proved by editing one block of a two-block page and asserting the other block's operators are byte-identical, plus one refusal test per condition (rotated, Form XObject, clipped, unembedded font). |
| T-54 | B11 | FR-95 | `src/convert/docx.rs`, `src/convert/ooxml.rs` | T-52 | A zip of OOXML parts written without a dependency. Proved by paragraph count and concatenated text matching `layout --json` and `--format txt`. |
| T-55 | B11 | FR-96 | `src/convert/table.rs`, `src/convert/xlsx.rs`, CLI `src/cmd/extract.rs` | T-52 | Table detection from ruling lines and column edges, plus a minimal XLSX writer. Proved on a three-table fixture (worksheet count and dimensions) and on a merged-cell fixture reported as merged rather than split. |
| T-56 | B12 | FR-97 | `src/edit/image.rs`, CLI `src/cmd/image.rs` | T-53 | Locate an image's `Do` invocation, replace its XObject, compose `cm`, write `/ExtGState`. Proved by every other page's stream bytes unchanged and the placement matrix equal. |
| T-57 | B12 | FR-98 | `src/edit/handoff.rs`, sidecar shape in `src/session.rs` | T-56 | Export a rect at a stated DPI with a sidecar; place back at the same rect. Proved by a sidecar whose rect was edited being refused rather than scaled. |
| T-58 | B12 | FR-89 | `src/pdf/ocg.rs`, `src/ui/dialogs/layers.rs`, CLI `src/cmd/layers.rs` | T-36 | Read `/OCProperties`, toggle `/D /OFF` and per-page `/Properties`. Proved by a toggle that changes the list and leaves every content stream unchanged. |
| T-59 | B12 | FR-99, FR-100 | `src/redact/mod.rs`, `region.rs`, `verify.rs`, `image_pixels.rs`, CLI `src/cmd/redact.rs` | T-53 | Glyph removal plus rect, image re-encode, and a verifier. Proved by `text` returning nothing inside the region and `--verify` failing on a file with one glyph left. |
| T-60 | B12 | FR-101 | `src/redact/patterns.rs` | T-59 | NIK, email and Luhn candidates. Proved by a fixture holding one of each and one 16-digit string that Luhn rejects. |
| T-61 | B13 | FR-102 | `src/form/mod.rs`, `field.rs`, `write.rs`, `appearance.rs`, CLI `src/cmd/form.rs` | T-36, T-39 | `/AcroForm` and `/Widget` with `/FT`, `/T`, `/DA`, `/AP`; filling writes `/V` and regenerates the appearance. Proved by `inspect --fields` and by a filled `/AP` whose text matches the value. |
| T-62 | B13 | FR-103 | `src/form/detect.rs` | T-61 | Candidate proposals from a label plus a rule or blank rect. Proved by a fixture where each candidate names the label it used, and by a run that applies nothing without a selection. |
| T-63 | B13 | FR-104 | `src/form/calc.rs` | T-61 | An expression parser for simplified field notation and a named function whitelist. Proved by a computed `/V` and a refusal naming an unknown function. |
| T-64 | B13 | FR-105 | `crates/libellus-sign/` (`Cargo.toml`, `src/lib.rs`, `pkcs7.rs`, `verify.rs`), `src/pdf/sign.rs`, CLI `src/cmd/sign.rs` | T-36 | Detached PKCS#7 over a hole reserved at serialise time. Proved by a `/ByteRange` covering the file minus the hole and a verify that fails on one flipped byte. |
| T-65 | B14 | FR-87 | `src/print/impose.rs`, `booklet.rs`, `marks.rs`, CLI `src/cmd/print.rs`, `src/ui/dialogs/print.rs` | T-21, T-36 | Each page converted to a Form XObject once, then placed through `geom::ImpositionTransform`. Proved by `ceil(n/4)` A4 sheets with four XObjects each, and by there being no second placement matrix. |
| T-66 | B14 | FR-111 | `src/preflight/offset.rs`, CLI `src/cmd/preflight.rs` | T-46 | Bleed and trim, page-size mix, Separation colours, ink coverage where computable. Proved by three findings on a fixture and one check reported unavailable rather than guessed. |
| T-67 | B14 | FR-86 | `src/convert/pptx.rs` | T-23 | A minimal PPTX zip, one picture per slide. Proved by slide count and by the DPI appearing in the report. |
| T-68 | B14 | FR-90 | `src/ui/dialogs/capture.rs`, `src/capture/win.rs`, `mac.rs`, `linux.rs` | T-24 | A `RasterImage` into `images_to_pdf`. Proved by reading the one entry point and by an unavailable reason on an unwired platform. |
| T-69 | B14 | FR-110 | `src/scan/mod.rs`, `win_wia.rs`, `mac_imagekit.rs`, `sane.rs` | T-24 | One page per scan into `images_to_pdf`. Proved by the same entry point and by no driver being bundled. |
| T-70 | B14 | FR-109 | `src/import/office.rs`, `src/import/convert.rs`, settings key | T-36 | One binary spawned with an argument vector and no shell. Proved by an unavailable reason with no converter and by a refusal of a shell-shaped command. |
| T-71 | B15 | FR-84 | `src/spell/mod.rs`, `hunspell.rs`, `suggest.rs`, CLI `src/cmd/spell.rs` | T-36 | Hunspell `aff`/`dic` parsing and suggestions. Proved by the two-word fixture and by one checker called from both the annotation field and the text layer. |
| T-72 | B15 | FR-85 | `src/overlay/background.rs` | T-21 | A prepended stream, colour or image. Proved by the fill in the first stream and page 4's bytes untouched. |
| T-73 | B15 | FR-91 | `src/overlay/quick_sign.rs`, `src/ui/dialogs/sign_block.rs` | T-22 | Image, name and date as one overlay. Proved by the XObject, the `Tj` and one undo step. |
| T-74 | B15 | FR-88 | `src/pdf/media.rs`, `src/ui/media_badge.rs`, CLI `src/cmd/inspect.rs` | T-36 | Inventory plus preservation. Proved by `inspect --media` and a byte-identical dictionary after save. |
| T-75 | B15 | FR-106 | `src/edit/rtl.rs`, `src/annot/ap.rs` | T-51, T-39 | Visual order in `/AP`, logical order in extraction. Proved by the Arabic fixture in both directions and by the caret test. |
| T-76 | B15 | FR-107, FR-108 | `src/ocr/detect.rs`, `src/ocr/fontfit.rs` | T-26 | Language suggestion from recognised characters; a substitute face fitted to the recognised boxes. Proved by a detected language reported with its basis and word boxes within 1 pt. |
| T-77 | B16 | FR-112, FR-113 | `crates/libellus-net/src/providers/sharepoint.rs`, `adobe.rs` | T-48 | Two more providers behind the existing trait. Proved by FR-73's token rule and by a tenant-consent prerequisite named in settings. |
| T-78 | B16 | FR-114 | `src/ai/translate.rs`, `src/ai/pack.rs` | T-49 | Translation through an imported pack. Proved by `AiModelMissing` with no pack and by the pack's own language list appearing in the report. |
| T-79 | B16 | FR-115 | `native/packaging/web/README.md`, `crates/libellus-app/src/platform/web.rs` | T-36 | A separate target with picker-only file access. Proved by the README's commands and by reading the target for native dialog calls. |

```mermaid
graph LR
  T51 --> T53
  T52 --> T53
  T52 --> T54
  T52 --> T55
  T53 --> T56 --> T57
  T53 --> T59 --> T60
  T36 --> T58
  T36 --> T61
  T39 --> T61
  T61 --> T62
  T61 --> T63
  T36 --> T64
  T21 --> T65
  T36 --> T65
  T46 --> T66
  T23 --> T67
  T24 --> T68
  T24 --> T69
  T36 --> T70
  T36 --> T71
  T21 --> T72
  T22 --> T73
  T36 --> T74
  T51 --> T75
  T39 --> T75
  T26 --> T76
  T48 --> T77
  T49 --> T78
  T36 --> T79
```

### 15.2 What the tiers mean for the build gate

The owner's rule is that nothing is built until the feature set is complete. PRD v1.3 §9 question 1 is the one that decides what "complete" means now, and it is unanswered. Until it is answered, the gate covers Tier A plus `FR-01`…`FR-83`, and no Tier B task opens. That default is written here as well as in the PRD because a reader of this plan alone must not start B11 on the strength of a task row existing.

---
