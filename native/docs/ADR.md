# Libellus Native — Architecture Decision Records

| | |
|---|---|
| Document | ADR set for the pure-Rust desktop rewrite |
| Version | 2.0 — supersedes `docs/ARCHITECTURE.md` §11 (the Tauri ADR set) |
| Upstream | `docs/PRD.md` v1.0 (product contract), `docs/QA-REPORT.md` (defects worth not repeating) |
| Scope | The four-crate workspace under `native/`. Every decision below is binding on `native/docs/PLAN.md`. |
| Status | **Nothing in this workspace has been compiled.** No command was run in this session: the shell exits `-1073741819` for every invocation. Every crate API named here is either stable and widely documented or marked `[VERIFY]` with a fallback. |
| Superseded constraints | `docs/PRD.md` §0 locks Tauri 2 + React 19 + pdf.js. The product owner has replaced that constraint: full Rust UI, pdfium for rendering, lopdf for mutation. Where the PRD's *behaviour* depends on the old stack, this document names the replacement. Where the PRD's *behaviour* is stack-independent, it stands unchanged. |

**Identifiers.** `N-xx` is **retired** and denotes nothing in this workspace.

| Prefix | Means |
|---|---|
| `FR-xx` | PRD v1.1 requirement (34) |
| `R-xx` | PRD v1.0 requirement — cited only, never redefined |
| `T-xx` | plan task (31) |
| `B1`…`B6` | batch |
| `N-xx` | **retired entirely — no document may use it for anything** |

ADR numbering is stable. "Rejected" always names the concrete reason, not a preference.

---

## ADR-01 — egui/eframe as the UI toolkit

**Decision.** The user interface is `egui` driven by `eframe`, immediate mode, one `App` impl. No WebView, no JS, no retained widget tree of our own.

OS-native file pickers via `rfd` are the one surface not drawn by egui. This is deliberate: a native picker is what users expect, and a hand-drawn one would be both worse and more work.

**Alternatives rejected.**

| Alternative | Concrete reason for rejection |
|---|---|
| **Iced 0.13** | Iced's `canvas::Program` is capable of the custom painting annotations need, but every interaction that involves a live gesture — a highlight drag over text, an ink stroke with pressure-free smoothing, a crop handle drag, a drag-reorder insertion index — has to be modelled as a message per pointer event into a retained state machine, with `State` transitions written by hand. In immediate mode the gesture *is* the frame: `response.dragged()` plus the current pointer position, no state machine, no message plumbing. For this product that difference is roughly 1,200 lines of interaction code and the class of bug where the widget's state and the pointer disagree. |
| **Slint** | Declarative markup plus a `.slint` compiler step. Custom painting exists (`Path`, `TouchArea`) but text layout, per-glyph hit-testing for a text layer, and pixel-accurate scroll offsets are all weaker than egui's. Adds a build-time code generator to a project whose only build risk budget is crate APIs. |
| **`winit` + `wgpu` + hand-rolled UI** | Total control, and roughly 8,000 lines of widget, layout, text, and accessibility code before the first PDF is drawn. Not a rewrite of the product; a rewrite of a UI toolkit. |
| **Keep Tauri, swap pdf.js for pdfium** | Keeps a 40 MB WebView2 dependency, a two-language build, and the IPC boundary that produced QA-01/QA-02 (phantom exports), QA-05 (job ids that never reach the UI) and QA-27 (five unverified JS APIs). The owner has already decided against it. |

**Why egui wins specifically.**

1. `egui::Painter` exposes `line_segment`, `rect_stroke`, `circle_stroke`, `add(Shape::Path)` and `image(texture_id, rect, uv, tint)` with no abstraction in between. Annotation handles, crop corners, the ink stroke in progress, the 2 px drag insertion rule and the 1.5 px icon glyphs are all direct calls. The directive's design language (1 px hairlines, no gradients, painter-drawn 16 px icons) is expressible without fighting a style engine.
2. `egui::Context::request_repaint_after(Duration)` is exactly the primitive the 150 ms idle-render timer needs (ADR-07), and `Context` is `Send + Sync`, so the render thread can wake the UI after an upload without a second channel of wake-ups.
3. `egui::ScrollArea::show_viewport` hands the app the visible rectangle in content coordinates, which is the input to page virtualisation. No layout pass, no measurement, no DOM.
4. AccessKit is wired into egui behind the `accesskit` feature: every `Response` carries a role, label and focus state, which is the cheapest credible route to PRD G-1 (keyboard-only) and G-3.
5. One dependency tree, one build, one language. The `[VERIFY]` surface collapses from five JS APIs to a handful of Rust ones.

**Consequences.**

- Immediate mode re-runs layout every frame. On a 500-page Organize grid this is a real cost; mitigated by never constructing more than ~40 tiles per frame (`ScrollArea::show_rows` and a manual visible-index computation), which is the same virtualisation the PRD requires for memory anyway.
- Text editing is weaker than a retained widget: the FreeText annotation editor and the metadata form use `egui::TextEdit`, which has no rich text, no undo beyond a single step, and no IME composition guarantee. Acceptable for short single-line fields; the annotation comment is a plain multi-line `TextEdit` and its own undo is the session undo stack, not egui's.
- egui's default visuals are a slate-blue theme with rounded corners and shadows. Every one of those defaults is overridden in `theme.rs`; a raw egui widget appearing in a screenshot is a defect.
- egui ships its own fonts (Ubuntu-Light, Hack, NotoEmoji, emoji-icon-font). The emoji font must be *removed* from the font definitions, because PRD PP2 forbids emoji and a fallback font that can render one is an accident waiting to happen. See ADR-13.
- Accessibility reaches the platform through AccessKit, which on Linux is AT-SPI, on Windows UIA, on macOS NSAccessibility. Coverage is real but thinner than a native toolkit's; PRD G-1 is met by our own keyboard model, not by the toolkit.

---

## ADR-02 — pdfium via `pdfium-render` for rendering and text extraction

**Decision.** `pdfium-render` binds the pinned pdfium binary. It owns rasterisation, page geometry, and text extraction with per-character boxes.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| **hayro** (pure-Rust PDF renderer) | Attractive because it removes the C dependency entirely and would make the installer ~4 MB. Rejected on two counts: its text-extraction surface is young enough that per-character bounding boxes — which the selection layer and the highlight annotation both require — are not a documented guarantee; and its font handling for non-embedded fonts is not yet at the fidelity where a legal or clinical document renders identically to Acrobat. A PDF tool that renders a contract with the wrong glyph metrics is worse than a 12 MB installer. Revisit when its text API is stable. |
| **MuPDF via `mupdf-rs`** | AGPL. The product's evaluator persona (`docs/PRD.md` §2, P3) is a law-firm IT manager who reads the licence. AGPL on a desktop binary is a distribution problem the project does not need. |
| **pdf.js in a WebView** | The thing being replaced. Requires a WebView, an IPC boundary and a JS toolchain. |
| **`pdfium-render` static linking** | Would remove the runtime library lookup, but the prebuilt static archives are large and platform-specific, and the `[VERIFY]` risk moves from "does the DLL load" to "does the linker accept the archive". Dynamic loading keeps the failure mode legible (ADR-14). |

**Why pdfium specifically.** It is the renderer inside Chrome, so it is the most exercised PDF rasteriser in existence; it handles damaged files by rendering the pages it can; it extracts text with per-character `left/bottom/right/top` boxes in page space, which is exactly what a selection layer and a highlight `/QuadPoints` computation need; and `pdfium-render` is the maintained Rust binding with a permissive licence (MIT/Apache-2.0 for the binding, BSD-3 for the binary).

**Consequences.**

- The installer carries an 8–15 MB native library per platform. `docs/PRD-v1.1-native.md` §5 withdraws the v1.0 ≤15 MB target and sets a **≤45 MB compressed** budget per platform (pdfium 8–15 MB + OCR engine and English model 10–20 MB + UI, font and our code). That budget is achievable; the v1.0 one was not. `PLAN.md` T-31 measures and records the real number.
- pdfium is not reentrant and its handle is not `Send`. All pdfium calls happen on one dedicated thread (ADR-05).
- The library is not in the repository. The fetch scripts owed by T-47 will download it into the canonical `vendor/pdfium/<platform>/` directory; until they exist the app degrades with a clear message naming that directory and this decision (ADR-14).
- pdfium cannot *write* PDFs. Every mutation is lopdf's job (ADR-03), and the two engines never share an object model — only bytes, via the source store (ADR-06).
- pdfium's text extraction gives boxes in *unrotated* page space plus the page's rotation separately; every consumer must apply the same transform (ADR-08, `ARCHITECTURE.md` §5).

---

## ADR-03 — `lopdf` for every structural edit

**Decision.** All PDF mutation goes through `lopdf`. There is no other writer.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| **qpdf bindings (`qpdf` crate)** | qpdf is a C++ library with an autotools/CMake build; the Rust bindings wrap it and inherit the build. Cross-compiling for three platforms in a project that cannot currently compile anything is a risk multiplier, and qpdf's high-level API is oriented at whole-file transforms, not at "copy this one page dictionary into a new tree with a per-page object remap" — which is the operation the page plan needs. |
| **`pdf` crate (pdf-rs)** | Its write path is materially less complete than lopdf's; object-stream and xref-stream output are the parts that matter for real-world files and are the parts least exercised. |
| **`printpdf` / `krilla` for output** | See ADR-04. They are PDF *generators*: they can author a document from scratch but cannot graft an existing page dictionary, so they cannot be the writer for this product at all. Using them for overlays would mean two writers on one file. |
| **Shelling out to `pdftk`/`qpdf`/Ghostscript** | External binaries. PRD PP1 forbids network access, not subprocesses, but a tool whose core operation depends on a binary the user must install is not a desktop app; it is a wrapper. Also unsupportable on locked-down machines (P3). |

**Consequences.**

- lopdf loads whole documents into memory. A 2 GB source means a 2 GB `Document` plus the output tree. `limits.rs` therefore refuses graft above a stated ceiling rather than relying on available RAM (see `ARCHITECTURE.md` §9).
- lopdf's decrypt support is weaker than pdfium's. A file pdfium can open may fail in lopdf. That is handled as a first-class error (`Permissions`/`Damaged`), never as a silent partial write.
- lopdf's API has churned across 0.3x. Every call site goes through `core/src/pdf/objects.rs`, a thin typed wrapper (get dict entry, get number, set name, make stream, add object). If a lopdf signature differs from expectation, exactly one file changes.
- Object-stream inputs (`/ObjStm`) are decompressed on load and written back uncompressed unless compress runs; a "lossless compress" that *increases* size is handled by the no-reduction guard, not by silently keeping the bigger file.

---

## ADR-04 — Overlay and appearance-stream construction

**Decision.** Watermarks, page numbers, image XObjects and annotation appearance streams are written as raw PDF operators into a new content stream appended to the page's `/Contents` array, with the supporting objects (Form XObject, Image XObject, `/ExtGState`, base-14 font) added by hand. No PDF-generation crate is linked.

**What is built by hand, exactly.**

| Overlay | Objects created | Operators |
|---|---|---|
| Text watermark | `/ExtGState` with `/ca`, `/CA`; `/Font` `/Type1` `/BaseFont /Helvetica` `/Encoding /WinAnsiEncoding`; one content stream | `q`, `/<gs> gs`, `BT`, `/F1 <size> Tf`, `<r> <g> <b> rg`, `a b c d e f Tm`, `(<escaped>) Tj`, `ET`, `Q` |
| Page number | same as above, no `/ExtGState` needed | same, with `Tm` placing the baseline at the visually-correct corner for the page's effective rotation |
| Image XObject | `/XObject` `/Subtype /Image`, `/Width`, `/Height`, `/ColorSpace /DeviceRGB`, `/BitsPerComponent 8`, `/Filter /FlateDecode` (or `/DCTDecode` passthrough for a JPEG input), optional `/SMask` | `q`, `<w> 0 0 <h> <x> <y> cm`, `/Im0 Do`, `Q` |
| Annotation `/AP` | `/XObject` `/Subtype /Form` `/FormType 1`, `/BBox`, `/Resources`, stream | fill/stroke paths, or `BT … Tj ET` for `/FreeText` |

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| **`printpdf`** | It is a document *authoring* library. Using it for an overlay means it must produce a page that already exists in a document lopdf built — so either printpdf owns the whole output (and then it must graft foreign page dictionaries, which it does not do) or the output has two writers, which is exactly the divergence the single-write-path rule exists to prevent. It also has no `Text` API for arbitrary placement with a raw `Tm`; it has high-level helpers whose coordinates assume a page it created. |
| **`krilla`** | Same structural objection, plus it targets PDF 1.7/2.0 with a modern object model and pulls a sizeable dependency tree (`fontdb`, `rustybuzz`, `subsetter`). Its text shaping is its selling point and is irrelevant here: the overlay text is a base-14 font and a few dozen Latin glyphs. |
| **`pdf-writer`** | Low-level and well-maintained, and it is the closest thing to a legitimate alternative. Rejected because it is a *serialiser*, so its value is writing a whole file — which lopdf already does. Linking two serialisers to write one file is worse than writing 20 operators by hand. |

**Consequences.**

- We own the correctness of ~20 operator sequences. That is a small, inspectable, testable surface, and it produces files a human can open in a text editor and read. Compare with a generator crate: the output is opaque and a wrong result is diagnosed by bisecting a library.
- Two fewer fast-moving crates in the dependency tree. `printpdf` and `krilla` both had breaking releases within the last year; lopdf and `flate2` have not.
- We must handle the awkward parts ourselves: PDF string escaping (`(`, `)`, `\`), WinAnsi encoding of non-ASCII text (transliterated, with a warning — see ADR-09's limitation), the image unit-square coordinate convention (origin bottom-left, y up, drawn with `cm`), and Flate compression of raw RGB.
- Appending rather than rewriting `/Contents` means the original content stream bytes are never touched. That is what makes the overlay cheap on a 300 MB file and safe on a file with unusual stream filters.
- If `/Contents` is a single reference it becomes `[old_ref, new_ref]`; if it is already an array we push. Both are legal and both are exercised by real files.

---

## ADR-05 — Thread model and engine ownership

**Decision.** Two long-lived threads, each owning exactly one engine:

| Thread | Owns | Handles |
|---|---|---|
| `render` | `Pdfium` handle, the open `PdfDocument` LRU, the extracted-text cache | rasterise a page at a DPI, extract a page's text, probe a page's box, run a search pass over a page range |
| `job` | nothing persistent; opens and drops a `lopdf::Document` per job | save, save-a-copy, split, merge-to-disk, compress, crop, overlay, annotate-write, convert, OCR |

Both are `std::thread::spawn`ed once at startup, communicate over `crossbeam-channel`, and exit on a sentinel command. Neither is a pool, neither is `rayon`, neither is `tokio`.

**This overrides the "one worker thread owns pdfium and lopdf" directive, on a concrete defect.** With one thread, a save of a 500-page document (a full re-materialisation: graft 500 pages, write ~40 MB, optionally recompress) occupies the same thread that rasterises pages. During those seconds the viewer cannot render the next page while the user scrolls, so the canvas goes blank on any page not already in the 5-entry texture cache. That is a visible regression against PRD B-1 (continuous scrolling) and M5 (60 fps during a 10-page scroll), and the QA report already records a variant of this failure (QA-05: no progress surface for long jobs). Two threads fix it at the cost of one more `std::thread::spawn` and the rule that no state is shared between them — which is already true, because a job reads the pinned source bytes and writes a new file, while render reads the same pinned bytes and writes a bitmap. They never need the same object.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| **One worker (the directive's shape)** | Starves rendering for the duration of any save/convert/OCR job. See above. |
| **A pool (`rayon`, `threadpool`, N threads)** | pdfium is not reentrant: two threads calling into one pdfium handle is undefined behaviour. A pool would need a mutex around the handle, which serialises back to one thread with extra failure modes. Multiple pdfium instances would mean multiple copies of the loaded library and its font cache — hundreds of MB. |
| **`tokio` / async** | Every operation is CPU-bound and blocking. Async adds a runtime, `spawn_blocking` semantics, and cancellation that has to be plumbed through `select!`. Channels plus a generation counter are simpler and cancellable at exactly the granularity we need. |
| **Rendering on the UI thread for the visible page** | pdfium rasterisation of an A4 page at 150 DPI is 5–40 ms. At 60 fps the frame budget is 16 ms. One page per frame is a stutter; a 40 ms page is a dropped frame the user sees. Never on the UI thread. |

**Consequences.**

- Two channels per thread pair (`Command` in, `Event` out) or one shared `Event` channel with a discriminant. Chosen: one `Event` channel with an enum, because the UI already has one event pump.
- `Command` to `job` is bounded (`crossbeam_channel::bounded(8)`) so a stuck job applies backpressure instead of growing memory. `Command` to `render` is bounded too, but the render command *coalesces*: a new `RenderPage` for the same `(uid)` replaces the queued one, because rendering an obsolete page is wasted work. Implementation: the render thread keeps a `HashMap<Uid, PendingRequest>` and drains the channel before starting work.
- Cancellation is not a shared flag per job. Render cancellation is a **generation counter per page** (ADR-07). Job cancellation is a `CancelToken` (`Arc<AtomicBool>`) plus a check at every page boundary, because a job is a linear loop and there is no ambiguity about which page it is on.
- The UI thread never blocks on a channel: `try_recv` in a drain loop at the top of `update`. If an event arrives mid-frame it is handled next frame, and the worker calls `ctx.request_repaint()` after sending, so "next frame" is 0–16 ms away.
- A panic in either thread must not take down the process silently. Both threads run inside `std::panic::catch_unwind` at the per-command level and convert a panic into `Event::JobDone { ok: false, code: Internal }` plus an `ErrorCode::Internal` log line to `stderr`. A panicking worker is a bug, but it must not be a hang with a frozen window.
- **Search lives on the render thread, not on the job thread, and it is not an index.** Text extraction is a pdfium call, and pdfium may only be touched by the thread that owns it. A search over a 1000-page document is therefore a `Command::Search { query, case_sensitive, pages }` that walks pages in order, checks the cancel token between pages, and streams `Event::SearchHits { page, hits }` as it goes, so first hits appear before the scan finishes — PRD v1.1 §5 requires first hits within 300 ms and cancellation within 100 ms, and a per-page granularity satisfies both because one page's extraction is single-digit milliseconds. The per-`(source_key, index)` text cache that already exists for the text layer is the only "index" there is; a persistent inverted index would need invalidation on every save and would be a second source of truth about document content.

---

## ADR-06 — Page plan plus a pinned source store

**Decision.** Keep the model `docs/ARCHITECTURE.md` §2 validated, because it is correct and it is the only reason the double-rotation defect is fixed. Restated for a native app:

```
DocumentModel {
  sources: Vec<SourceRef>,          // append-only for the session's life
  pages:   Vec<PageEntry>,          // { uid, source_key, source_index, rotation }
  annots:  AnnotMap,                // Uid → Vec<AnnotFootprint>; the payload lives outside
  overlays: OverlaySpec,            // watermark, page numbers, crop
  metadata: MetadataDraft,
  view_rotation: Rotation,          // display only, never written
}
```

That is a restatement of the fields this decision turns on, not the whole struct — `ARCHITECTURE.md` §3.1 is the shape, and it also carries `schema_version`, `id`, `title`, `origin`, `save_point`, `damaged` and `history_policy`. `AnnotMap` holds `AnnotFootprint` rather than `Annotation` for a reason that does not weaken when the annotation model lands: a snapshot clones the whole `DocumentModel`, so a payload in this map is a payload cloned fifty times. §3.1's paragraph states it in full.

The `SourceStore` pins each opened file's bytes into `app_cache_dir()/sources/<key>.pdf` by `hard_link`, falling back to `copy` for files ≤ 512 MB, falling back to the user path with `stability = Unstable` beyond that. `key` is the 16-hex-character `SourceKey`: **FNV-1a over the path, not a cryptographic digest** — the value detects accidental change rather than adversarial collision, which is the threat model of a local editor with no network, and it takes no hashing dependency to compute. Every write goes through one function (`core::save::write_document`) which grafts `pages` from the *pinned* sources, applies `annots` and `overlays`, and writes atomically.

**Why this is not negotiable.** `docs/QA-REPORT.md` QA-04 records that the second consecutive Save falsely reported "This file changed outside Libellus." The source store's *pinning* was correct; the *fingerprint* was stale. In the native app the pinning is preserved verbatim and the fingerprint is refreshed after a successful write to the destination path (`SourceStore::note_saved`). Both halves are in the design, and the regression test — open, rotate page 3, save, rotate page 3, save, assert `/Rotate 180` — is a named acceptance check in `PLAN.md` T-03.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| Re-read the user path at save time | The Defect-1 double-rotation bug. Proven in the Tauri build. |
| Hold source bytes in RAM | A 2 GB source becomes 2 GB of resident memory before pdfium's own parse. Violates PRD M3/M4. |
| Copy every source into the cache | 300 MB print proofs (persona P2) cost 300 MB of disk and a full read at open, on every open. Hard links cost a directory entry. |
| Rebase the plan after a save | Breaks undo-past-save (PRD C-10) and the "undo after save marks dirty" rule. `docs/ARCHITECTURE.md` §2.3 already rejected it; still rejected. |
| Keep a live `lopdf::Document` open per session | Memory doubles and the handle silently disagrees with the plan after every edit. Stateless-per-job is the reason the job thread can own nothing. |

**Consequences.**

- Undo remains valid across saves without a rebase: the session's cache entries are never mutated.
- The cache must be swept. Orphan sweep at startup, entry removal on session close, 60 s grace period so a second instance is not disturbed. Debris from a crash is a directory entry, not data.
- `stability = Copied` beyond 512 MB is refused rather than silently costing disk; the session records `history_policy = TrimOnSave` and says so once.
- Annotations live in a side map keyed by `uid`, not inside `PageEntry`. Reason: `PageEntry` is cloned into every undo snapshot (50 levels × 500 pages), so it must stay a fixed 40-ish bytes; and page splices must not have to reason about annotation payloads. `Duplicate` clones the map entry, `Extract` subsets it by uid, `Delete` drops it.
- Because save is a full re-materialisation from pinned sources, overlays are recomputed from the spec on every save. That is what makes a watermark removable in-session and what makes annotations editable after save-and-reopen (ADR-08, ADR-09).

---

## ADR-07 — Texture cache: keying, DPI buckets, generation counters, cache ownership

**Decision.**

- Key: `(SourceKey, u32 source_index, u8 rotation, u16 dpi_bucket)`. `dpi_bucket ∈ {72, 96, 144, 192, 288}`; a target DPI is quantised **up** to the nearest bucket so a bucket is never under-sampled.
- Capacity: **5** `TextureHandle`s, LRU. Eviction drops the handle, which releases the GPU allocation. (`docs/PRD-v1.1-native.md` FR-28/29 sets the range at 3–5; 5 is the top of that range and the number the memory budget in `ARCHITECTURE.md` §9 is built on.)
- Fast-scroll resolution is the 72 bucket; after 150 ms of pointer/scroll stillness the visible pages are re-requested at the target bucket, nearest the viewport centre first.
- Cancellation is a **generation counter per page slot**, incremented on any change to that page's inputs (rotation, dpi bucket, source). A raster that returns with a stale generation is discarded, never uploaded.
- The cache lives in `crates/libellus-app/src/render/texture_cache.rs`, not in `libellus-render`.

**This overrides the directive's placement of the texture cache in `libellus-render`, on a concrete defect.** `egui::TextureHandle` cannot exist without an `egui::Context`, and `libellus-cli` must depend on `libellus-render` to rasterise pages for PDF→PNG export. Putting the cache in `libellus-render` therefore forces `egui` (and through it `epaint`, `ab_glyph`, a font stack) into the headless CLI's dependency tree, for a cache the CLI never uses. `libellus-render` returns `RgbaImage` and nothing else; the app owns the GPU side. One cache, one eviction site, and the CLI stays a text-mode binary.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| Cache RGBA bitmaps, upload every frame | Uploading 8.7 MB per frame per visible page is ~520 MB/s of PCIe traffic. Measurable jank on integrated graphics, which is the reference machine. |
| Cache unbounded, rely on the OS | A 1000-page document scrolled top to bottom at 150 DPI would hold 8.7 GB. PRD M4 caps RSS at 500 MB. |
| Cache by `uid` instead of `(source_key, index, rotation, dpi)` | Two duplicate page entries share one render; that is the *desirable* behaviour for memory and the *wrong* behaviour for a cache keyed by uid, because rotating one duplicate would evict nothing and the other duplicate would show stale pixels. Keying by content means a rotation change produces a different key naturally. |
| Cache by page pixels at one fixed DPI | Either the fast path is slow (150 DPI on every scroll) or the still frame is blurry (72 DPI always). |
| Render at reduced resolution *into the same texture* during scroll | Texture resizing churns the GPU allocator and egui's texture manager; and it destroys the settled image the user was reading. |

**Consequences.** See `ARCHITECTURE.md` §6 for the exact state machine and §9 for the memory arithmetic (A4 at 150 DPI = 8.70 MB per texture; 5 textures = 43.5 MB, which is the figure PRD v1.1 §5 quotes; at most one texture above the 192 bucket is permitted, capping the worst case at 4 × 8.02 + 32.08 = 64.2 MB).

---

## ADR-08 — Annotations and `/AP` appearance streams

**Decision.** Every annotation is written into the page's `/Annots` array as a standard annotation dictionary with a generated `/AP /N` Form XObject. Subtypes: `/Highlight`, `/Text` (sticky note), `/Ink`, `/FreeText` (text comment). No annotation is ever rasterised into page content.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| Flatten into the content stream | Destroys the annotation's identity: the recipient cannot delete it, cannot see it in the comments pane, and cannot re-flow the highlight if the document is later edited. For a clinical-research coordinator reviewing a protocol (persona P1) that is a functional regression against Acrobat, and it makes our own "edit this highlight's colour" impossible without re-reading the file. |
| Keep annotations only in the session file | The PDF the user emails would contain nothing. Unacceptable. |
| Write `/Annots` without `/AP` | Legal PDF (a reader may synthesise an appearance from `/Subtype` + `/C`), but readers disagree: some draw nothing, some draw a default rectangle, some draw a default icon. pdfium draws nothing for a `/Highlight` with no `/AP`. Since our own viewer is pdfium, an annotation we cannot see is not an annotation. |
| A separate sidecar file (`.libellus-annots.json`) | Splits the document. The user emails the PDF and the annotations stay behind. |

**Two clauses of `docs/PRD-v1.1-native.md` §3.1 as first issued are not implemented literally, and the reason is a defect either way.**

| PRD clause | Why it cannot be implemented as written | What the design does |
|---|---|---|
| "Highlight and Ink can rely on reader-generated appearance" (§3.1 table) | True of Acrobat. **Not true of pdfium, which is our own renderer** (ADR-02): pdfium does not synthesise an appearance stream for an annotation that has none, so a `/Highlight` with no `/AP` is invisible in Libellus while being visible in Acrobat. The user would draw a highlight, see it (we paint from the model, not from the file), save, reopen, and find it gone. | Generate `/AP` for **all four** subtypes, as this ADR already specifies. The cost is one Form XObject per annotation (~40 operators); the alternative is an annotation layer that works everywhere except in the application that made it. `/FreeText` needs `/AP` regardless, per the same PRD row. |
| "When a page's `/Rotate` changes, every annotation on that page — ours and foreign — is transformed by the same rotation about the page centre, including `/QuadPoints` and `/InkList`" (§3.1 Rotation rule) | `/Rect`, `/QuadPoints` and `/InkList` are in the page's **default user space**, and `/Rotate` is an attribute that conforming viewers apply to page content *and* annotations together. Transforming the geometry as well applies the rotation twice, moving the mark off the text — this is the double-rotation defect the page plan exists to prevent (`docs/QA-REPORT.md` QA-04 lineage), reappearing in the annotation layer. | Leave annotation geometry **unchanged** when `/Rotate` changes. The PRD's own acceptance check ("Rotating a page 90° moves its highlights with the text, not off the page") is satisfied by *not* transforming. Geometry is transformed only when the page's crop box origin changes in a way that shifts user space, which this design never does. Annotations created on an already-rotated page need no inverse transform either, because capture already maps display space through `PageTransform` into user space. |

**Consequences.**

- We generate appearance streams for four subtypes. This is real work (ADR-04 covers the mechanics) and it is the part most likely to look wrong; `PLAN.md` T-18 makes each subtype's acceptance check "pdfium renders it at the expected place", which is checkable without a compiler only by rendering the file in any reader.
- The coordinate transform from screen to unrotated page space, including the page's own `/Rotate`, must be one function with a table-driven test over all four rotations. `docs/QA-REPORT.md` QA-12/QA-13 record two separate rotation-arithmetic bugs in the previous build; this is the third time the same class of bug would appear, so the design gives it a single implementation and a matrix test.
- Existing third-party annotations are copied through the graft with a per-page object remap. `/P` is **remapped to the new page object**, not stripped: a `/P` that points at the new page is valid and preserves more of the original dictionary, while a `/P` left pointing at the old page breaks readers. `/Parent` and `/Popup` are remapped when both ends of the popup link live on the same page; otherwise the popup link is dropped and both annotations are kept. **Nothing is ever dropped.** `docs/PRD-v1.1-native.md` §3.1 makes the foreign-annotation round trip release-blocking, so if any object in an `/Annots` array cannot be remapped the save fails with `Damaged` naming the page and the object — refusing to write is correct, silently deleting a signature is not. This supersedes the "drop the whole array" rule in `docs/ARCHITECTURE.md` §2.4.
- Foreign annotations are read-only in the UI: a supported subtype is editable only when it carries our `/NM`; anything else renders, is inspectable, and is labelled "Created in another application". Unsupported subtypes (`/Widget`, `/Link`, `/Stamp`, `/Square`, `/FreeText` from another producer) are preserved and never modified — including `/Widget`, which is never rendered as a form field (PRD v1.1 §6).
- Our own annotations are identified by `/NM` prefixed `libellus:`. On open, prefixed annotations are imported into the plan and **excluded** from the graft's `/Annots` copy; unprefixed ones are copied verbatim. That rule is what makes save → reopen → save idempotent instead of duplicating every highlight.

---

## ADR-09 — Watermark and page-number lifecycle

**Decision.** A watermark or page-number spec is a field of `DocumentModel.overlays`. It is applied to every selected output page during the single write path, after grafting, as a new content stream appended to the page and wrapped in `q`/`Q`. The PDF that leaves the app has the overlay baked into page content. There is no optional-content layer. The spec is live in memory for the life of the session so the operation is one undo step and the preview is live, and it is **not** persisted into `session-<id>.json`.

**The distinction that makes this work:** save is a *full re-materialisation from pinned source bytes*, not an incremental edit. The overlay is therefore idempotent by construction — it exists exactly once per output page because the page it is applied to is always the pristine source page. Applying a stamp twice in one session yields one stamp.

**One acceptance criterion in `docs/PRD-v1.1-native.md` §3.2 as first issued could not be met literally, and this is why.** The PRD asks that stamping pages 1–10 of a 300-page file leave the other 290 pages "byte-identical". Because save re-materialises every page from the pinned sources (ADR-06 — the fix for double-rotation), the output is a new file: untouched pages have **identical page dictionaries and identical content-stream bytes** (the streams are copied, never re-encoded), but object numbering, the cross-reference table and therefore the file's bytes differ. The honest restatement, which `PLAN.md` T-22 uses as its check, is: "the content-stream bytes of the 290 untouched pages are byte-identical, verified by hashing each page's stream with `libellus-cli inspect`". Guaranteeing whole-file byte identity would require an incremental-update writer, which is a second writer and is exactly what ADR-03 and the single-write-path rule forbid.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| Optional Content Groups (`/OCProperties`) so the watermark can be toggled in the reader | A layered watermark is invisible in print and in most non-Acrobat readers, which defeats the purpose (page numbers on a printed packet, PRD D-6). It also adds `/OCProperties` to the catalog, which every viewer must interpret and several ignore. |
| A separate page in front of the document | Not a watermark. |
| Apply the overlay destructively at the moment the user presses the button | Then changing the text means re-opening the original file, and undoing means the source is gone. Because save already re-materialises, "destructive at the button" is strictly worse than "applied at write". |
| Annotations-as-watermark (`/Watermark` subtype, PDF 1.6) | Deprecated in PDF 2.0 and support is inconsistent. It also puts a stamp in the annotation layer where a reader can delete it. |

**Honest limitation, stated in the UI and in `README.md`, in one sentence before the user applies anything:** the stamp is part of the page content once saved and **cannot be removed by Libellus afterwards**. Undo works until the document is saved; after that, removal is not supported. The dialog therefore defaults to **Save a copy** for any document that carries an overlay and says so. This is the accepted consequence recorded in `docs/PRD-v1.1-native.md` §3.2, and the reasoning there is sound: an OCG layer would be removable, but OCG visibility is honoured inconsistently across Acrobat, browsers and print drivers, so a layer can print a watermark the user believed hidden — a worse failure than a permanent one.

**Three panel states, because the spec stays live while the file is permanent.** The product owner has decided the spec is kept in the session and never serialised, so the dialog must not read as a removal path:

| State | What the panel shows |
|---|---|
| Before applying | The configured parameters and the permanence warning |
| After apply-and-save | The same live parameters, plus exactly: "Applied to the saved file; undo and save again to remove." Re-applying **replaces** the stamp rather than adding a second one, which is guaranteed by re-materialisation from the pinned source |
| After reopen | Empty, with the note that a stamp applied in an earlier session cannot be detected or removed. We cannot identify our own baked content streams across sessions — a session-unique marker would itself have to be written into the page, and inventing one would be a lie the user discovers by trying |

**Specification surface, taken from PRD v1.1 §3.2 and fixed here so the engineer does not have to invent it:**

| Parameter | Values |
|---|---|
| Placement | 3×3 anchor grid (nine anchors) plus X and Y offset in mm, resolved after rotation normalisation so "bottom centre" is the bottom of the page as displayed |
| Source | Text, or an image (PNG/JPEG) — image is P1 and reuses the XObject machinery of ADR-04 |
| Text size | 6–96 pt, default 24 |
| Colour | Token palette plus the current accent; written as `/C` |
| Opacity | 0–100 %, default 20 %, written as both `/ca` and `/CA` |
| Rotation | −90…90 in 15° steps, default 0; 45° is a one-click preset |
| Tiling | Text only, P1 |
| Pages | The Split range parser (`1-10,15,20-`), default all |
| Page-number format | Token template with `{page}`, `{total}`, `{page:03}`, `{date}`, plus prefix, suffix, start number (default 1) and "skip the first page" |

**Consequences.**

- Page numbers must be placed at the visually-correct corner *after* the page's effective rotation, which means the placement maths runs through the same `PageTransform` as annotations (ADR-08). A page number that appears on the left when the user chose "bottom-right" because the page carries `/Rotate 90` is the exact bug this forces us to avoid.
- Text is drawn with base-14 Helvetica in WinAnsiEncoding. Characters outside WinAnsi are transliterated (`—`→`-`, `’`→`'`) and anything still unmappable becomes `?` with a one-line warning in the dialog. Embedding a Unicode font would mean shipping a TTF, which cannot be authored in this environment and which is the same constraint that forces ADR-13's font position.
- Opacity uses `/ExtGState` with `/ca` (non-stroking alpha) and `/CA` (stroking alpha). Both must be set: setting only `/ca` leaves stroked text fully opaque, which is the classic half-transparent-watermark bug.
- Over 200 pages the operation runs as a job on the job thread with a status-bar page counter and Cancel; Cancel stops at a page boundary, applies nothing and leaves the document unchanged. Because the whole stamp is one undo step, undoing it restores the pre-stamp state exactly.
- The preview re-renders within 150 ms of a parameter change and never opens a modal spinner: it is a normal `RenderPage` request for the current page with the overlay applied to a *preview copy* of that page, so the preview path is the same code as the write path and cannot drift from it.

---

## ADR-10 — OCR feature gate and model sourcing

**Decision.** `--features ocr` compiles `crates/libellus-core/src/ocr/ocrs_engine.rs` and the OCR UI. Without the feature, no OCR command, no OCR menu entry, no OCR strings — the surface is absent, not disabled.

Model distribution follows `docs/PRD-v1.1-native.md` §3.3 and open question 4, which the product owner has answered: **the English recognition and detection models are bundled into the installer**; any additional language is **imported from a local file** the user selects; and **there is no download path in the application at all**, ever. That is the only reading consistent with PRD PP1 ("no network capability of any kind"), which is now easier to prove without a WebView and therefore should not be weakened for model weights. The repository still contains no model binary — packaging copies it from a developer-supplied path that `scripts/verify-ocr-pack.*` checks before the installer is built, because a binary weight file cannot be authored in this environment.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| **`leptess` / Tesseract** | Requires a native Tesseract build plus `leptonica` plus language data, per platform. That is three C dependencies added to a build that already carries one. Tesseract's accuracy on clean 300 DPI scans is comparable to ocrs; its footprint and build cost are not. |
| Bundle only English, import the rest from a local file (the chosen option) | It is the only shape that satisfies both constraints at once: OCR works out of the box for the reference user, no packet is ever sent, and the installer stays inside the ≤45 MB budget of PRD v1.1 §5. The cost is that a non-English user must obtain a pack by some means we do not provide — which is a limitation, not a capability gap, and `README.md` says so. |
| Download models on first use | Violates PRD PP1. Also unreproducible in an air-gapped deployment, which is the evaluator persona's environment. |
| Bundle every language | Pushes the installer past 45 MB on its own and slows cold start for a feature most users never invoke. |
| Ship OCR always-on | pdfium is already a mandatory native dependency; making OCR a second one raises the install failure surface for users who never scan anything. |
| A separate OCR binary | The "no external binaries" property is worth keeping. Feature gate, same binary. |

**Consequences.**

- The `OcrEngine` trait lives in core, unconditional. The `ocrs` implementation is behind `#[cfg(feature = "ocr")]`. This means the OCR *job* (rasterise 200 pages → recognise → write a text layer) is testable against a stub engine with no models and no native dependency.
- `ocrs`'s API is the least stable thing in this design. It is isolated in one file behind one trait with three methods; if the API differs, one file changes and nothing else does. `[VERIFY]` with a documented fallback: if `ocrs` cannot be made to work, the trait stays and the implementation is replaced — the job, the UI, the progress and the cancellation are all independent of it.
- Lazy load, unload on idle. The engine holds the models in memory (tens of MB) and there is no reason to keep them there: the first use in a session shows "Preparing recognition (one time)" with an indeterminate line and takes up to a second, later uses start immediately, and the engine is dropped after **5 minutes of no OCR activity**. PRD v1.1 §3.3 acceptance check 1 is a hard constraint on this: **Home-screen baseline memory must be unchanged when the feature has never been used**, which forbids loading anything at startup.
- The default page range is "pages with no text layer", computed from the existing text extraction rather than guessed, and the dialog offers an explicit override. An action on a page that already has text is disabled with the reason "This page already has text" — a second text layer over an existing one makes Find return duplicates and is worse than doing nothing.
- Cancellation keeps what finished: cancelling at page 4 of 20 leaves 3 pages searchable and 17 untouched, reports "Cancelled after 3 of 20 pages", and is one undo step. That is only possible because the whole job is a single model change applied at the end of each page and committed once.
- The quality caveat from PRD v1.1 §3.3 is shown **verbatim** in the dialog and in `README.md`: accuracy is good on clean 300 DPI scans and degrades sharply on faxes, skewed photos, handwriting, stamps and tables; digits in codes and amounts are the most likely to be wrong; the output is not corrected or verified and must not be trusted for figures without a visual check. A tool that quietly invents a wrong number in a legal document is worse than a tool that says it might.
- The output is a *text layer* written as invisible render-mode-3 text (`Tr 3`) positioned per recognised **word box**, appended to the page content with a font resource added to the page — the same manual-content-stream machinery as ADR-04, not a new dependency. That is why OCR depends on T-21. Word-level only: no line or paragraph structure is claimed, because a plausible-looking paragraph boundary that is wrong is worse for selection and copy than no structure at all.

---

## ADR-11 — Workspace layout and crate boundaries

**Decision.**

| Crate | Contains | Depends on | Must not contain |
|---|---|---|---|
| `libellus-core` | document model, page plan, source store, graft, annotations, overlays, crop, conversion planning, OCR trait, error taxonomy, session/settings serde | `lopdf`, `serde`, `serde_json`, `flate2` (T-15), `image` (T-16), `crossbeam-channel` (T-09 — the app's dependency, listed here because the protocol is defined here), `ocrs` behind the `ocr` feature (T-26) | `egui`, `eframe`, `pdfium`, any window, any dialog |
| `libellus-render` | pdfium binding, rasterisation, page geometry, text extraction with per-char boxes | `libellus-core` today; `pdfium-render` arrives with **T-06**, which is why nothing in the workspace pulls a native library into a build yet | `egui`, `eframe`, any mutation of a PDF |
| `libellus-app` | `eframe` binary, UI including the tab strip, render thread, job thread, texture cache, dialogs, settings, accessibility | `eframe`, `egui`, `rfd`, `dark-light`, `lru`, `crossbeam-channel`, `log`, `env_logger`, `libellus-core`, `libellus-render` | file-format logic that belongs in core |
| `libellus-cli` | headless command surface over core + render | `libellus-core`, `libellus-render`, `lopdf`, `serde`, `serde_json` — and **no `clap`**: `args.rs` parses the six subcommands by hand (`DEVIATIONS.md` T-04b) | `egui`, `eframe` |

**The dependency columns are a summary, not the authority.** `ARCHITECTURE.md` §2.2–§2.5 are, and each of those rows says which entries a manifest carries today and which task adds the rest. Three entries that used to be in this table are deliberately gone: `sha2` (never used — `source.rs` fingerprints with FNV-1a), `thiserror` (never used — `error.rs` hand-writes `Display` and `std::error::Error`, `DEVIATIONS.md` V18), and `clap` (rejected — `DEVIATIONS.md` T-04b). A dependency named in two places can be wrong in one of them, which is exactly how all three outlived their correction in §2.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| One crate | The UI and the PDF engine share a dependency tree, so `eframe`'s ~120 transitive crates are in the build for every core test, and nothing prevents UI types leaking into the engine. The `cargo test -p libellus-core` gate that this whole plan relies on becomes meaningless. |
| Two crates (core + app) | Puts pdfium in the app crate, so the CLI cannot rasterise and PDF→PNG export is untestable headlessly. |
| A `libellus-types` crate for shared structs | Premature. `core` is already the bottom of the graph; a types crate with no behaviour is a module pretending to be a crate. |
| Feature-gating the UI inside one crate | Cargo features are additive across a workspace: a `--features ui` build pulls the UI in for anyone who enables another feature that depends on it. Crates are the only reliable boundary. |

**Consequences.**

- The rule that makes the split pay off: **`libellus-core` has no `egui` and no `pdfium` in its dependency graph.** Every model invariant, every plan operation, every graft and every overlay is unit-testable on a machine with no display and no native library. That is the single most valuable property in this design given that nothing can be compiled or run today.
- Where core needs a raster (PDF→PNG) or extracted text (PDF→Markdown), it takes a **trait object** (`PageRasterizer`, `TextProvider`) implemented by `libellus-render`. Core therefore never names pdfium.
- `libellus-cli` exists partly to test graft correctness with no window (ADR-12).

---

## ADR-12 — The headless CLI

**Decision.** `libellus-cli` exposes `probe`, `pages`, `merge`, `split`, `rotate`, `crop`, `annot`, `watermark`, `convert`, `text`, `ocr`, and `inspect` (dump a PDF's page dictionaries and annotation arrays as JSON). It is built from `libellus-core` + `libellus-render`, has no `egui` in its graph, and is the primary acceptance surface for every structural decision in this document.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| Integration tests only (`cargo test`) | Tests are necessary and planned, but they cannot be run by a person who wants to know "did the watermark land in the right corner of this real 40 MB file". A CLI can, on any machine, with `pdftoppm` or any reader as the judge. |
| An `#[cfg(test)]`-only harness | Same problem: no way to inspect a real file's output. |
| A GUI debug panel | Requires a window, which is exactly what this environment does not have and what a CI runner does not have. |

**Consequences.**

- `inspect` is the diagnostic tool for every annotation and overlay acceptance check in `PLAN.md`: "the PDF written by the CLI contains `/Annots` with `/Subtype /Highlight` and an `/AP` stream" is a one-line `libellus-cli inspect out.pdf` away.
- The CLI forces the engine's API to be honest: every operation must be expressible without a UI state machine, which is what makes it testable.
- The CLI ships. It is ~1 MB and it is a legitimate feature for the kind of user who would use Libellus at all.
- Exit codes are a contract: `0` ok, `64` usage, `65` damaged input, `66` missing input, `73` unwritable target, `74` I/O, `76` unsupported/encrypted, `78` pdfium or OCR models missing.

---

## ADR-13 — Design language in immediate mode

**Decision.** The design tokens are preserved exactly from the shipped product: dark `#0D0E10` / surface `#14161A` / line `#262A31` / text `#E7E8EA` / accent `#C8A15A`; light `#F4F3F0` / `#FFFFFF` / `#E2E0DA` / `#1B1C1E` / `#8A6A2A`; page surface `#FFFFFF` in both themes. 1 px hairlines, radii 4 px (controls) and 8 px (panels) only, no gradients, no shadows except one low-opacity shadow on overlays, no emoji, motion ≤ 150 ms and suppressed under reduced motion.

Icons are drawn with `egui::Painter` path calls on a 16 px grid at 1.5 px stroke — `ui/paint/icons.rs` provides `fn glyph(painter, kind, rect, color)`. No icon font, no SVG, no PNG: none can be authored in this environment, and a font would be a second binary asset to license and ship.

**Font position, stated plainly.** Typography uses exactly **two bundled faces** — one UI face and one mono face — compiled into the binary, with every other family (including the emoji fonts egui ships) removed from `FontDefinitions`. There is no system-font fallback, because egui has none. This satisfies PRD v1.1 FR-32 ("bundled UI font, no web fonts") and the +0.3–1 MB estimate in PRD v1.1 §2. This means:

- The UI face is Ubuntu-Light at weights 400/500 approximated by `FontId` size and colour rather than true weights.
- **The serif wordmark is not achievable without shipping a font file.** The previous build used `Georgia, "Iowan Old Style", "Palatino Linotype", serif` from the OS. egui has no access to system fonts. Until a licensed serif TTF is added to `native/assets/fonts/` and registered with `egui::FontDefinitions`, the wordmark is set in the UI face at 16 px with `-0.5` letter spacing. This is a visible downgrade and it is recorded as such rather than hidden.
- Tabular figures are not available in Ubuntu-Light, so page counts, file sizes and percentages are right-aligned in fixed-width columns instead. `format.rs` pads with spaces at the call sites where alignment matters.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| Ship an icon font | Cannot be authored here. Also licensing and a second binary asset. |
| Ship SVG icons and rasterise at load | Needs an SVG rasteriser (`resvg`), which is a real dependency and a font-shaping chain, for 40 glyphs. |
| Load system fonts by path | Not portable, not deterministic, and it puts an OS-dependent file read in the startup path of an app whose invariant is "no surprises". |
| Reuse the WebView's design tokens verbatim including `--font-display` | egui cannot resolve a CSS font stack. Pretending otherwise produces a silent fallback to Ubuntu-Light anyway. |

**Consequences.**

- Every visual decision is code. That is more lines than CSS but it is inspectable, and it means the design tokens are `const Color32` values in one file with the same hex literals as `src/styles/tokens.css`, so the two products are verifiably the same design.
- Anti-slop rules that were CSS-enforced (spacing scale, radii, no gradients) become invariants the engineer must not violate. `theme.rs` exposes `SPACE_1..SPACE_7` and `RADIUS_CONTROL`/`RADIUS_PANEL` and nothing else, so an off-scale value requires writing a raw literal, which is greppable in review.
- The emoji font removal is a hard requirement, not a nicety: with `NotoEmoji` registered, `Label::new("⚠")` renders a coloured glyph and violates PRD PP2.
- **Reduced motion is an explicit setting, not an OS query.** There is no `prefers-reduced-motion` outside a browser, so PRD v1.1 FR-33 makes it a switch in Settings, default off, and `theme.rs` reads one boolean. OS dark-mode tracking uses `dark-light` (PRD v1.1 §2); reduced motion has no OS equivalent to track, and pretending otherwise by probing a platform API would be a per-platform branch for a P1 setting.

---

## ADR-14 — pdfium distribution and the missing-library state

**Decision.** The pdfium binary is never in the repository and never authored as text. **"Vendor" means a `vendor/pdfium/<platform>/` directory beside the executable** — for a shipped app and for a run from the repository alike; there is no second, repository-root vendor path. The fetch scripts `native/scripts/fetch-pdfium.ps1` and `fetch-pdfium.sh` are owed and have not been written, and no task in the current plan owns them; when they land they download the pinned `bblanchon/pdfium-binaries` release for the host platform into that one canonical directory. Until then the missing-library hint names this ADR and the canonical directory rather than a script that does not exist. At runtime the library is located by, in order:

1. `$LIBELLUS_PDFIUM_DIR`
2. `vendor/pdfium/<platform>/` beside the executable
3. the executable's own directory
4. the OS loader path (system pdfium, if any)

If none yields a loadable library, the app **still opens a window** and renders a single full-window panel: one-line cause, the four paths it searched, the canonical directory in which to place the library, and a citation of this decision. It does not panic, does not exit, and does not show an empty canvas. A copyable fetch command appears in that panel when the scripts owned by T-47 exist; until then the panel names no file a person cannot run. The CLI's opt-in `probe <file> --render` returns exit code 78 with the same text.

**The mechanism that makes this possible:** the library bind happens *after* the `eframe` app starts, on the render thread, and its failure arrives as `Event::RenderUnavailable { reason }`. `main()` never touches pdfium. A binding failure is therefore an ordinary application state, not a startup crash.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| Vendor the binary into the repo | Binaries in git, per platform, ~30 MB. And it cannot be done here: no file can be authored as a native library in this session. |
| Build pdfium from source in a build script | A Chromium-sized build (depot_tools, GN, ~30 min and ~20 GB) on every developer machine and in CI. Not a build dependency, a project dependency. |
| Fail fast at startup with `panic!` or `process::exit` | Produces the exact outcome the directive forbids: a blank window or no window with no explanation, and no way for the user to know that a download fixes it. |
| Statically link | See ADR-02. |
| Bundle at install time via a post-install script | Installers that fetch on install violate PRD PP1's spirit and P3's packet capture. The fetch is a *developer/build* step, documented, not an end-user step. |

**Consequences.**

- `native/THIRD-PARTY.md` records pdfium's BSD-3-Clause licence, the pinned release, the download URLs, and the fact that the binary is redistributed inside the installer at package time (which the BSD-3 permits with attribution).
- The `[VERIFY]` surface is the exact asset filenames in the `pdfium-binaries` release (`pdfium-win-x64.tgz`, `pdfium-mac-x64.tgz`, `pdfium-mac-arm64.tgz`, `pdfium-linux-x64.tgz`) and the pinned tag format. Fallback: the scripts accept `-Url`/`--url` and `LIBELLUS_PDFIUM_URL` so a maintainer can point at a known-good asset without editing the script.
- A version mismatch (wrong architecture, wrong ABI) must be distinguished from "missing": `ErrorCode::PdfiumIncompatible` names both the expected and the loaded library path.

---

## ADR-15 — Native file dialogs via `rfd`

**Decision.** `rfd` provides open, save and folder-pick dialogs, called from the UI thread for open/save (native modals are expected to block) and from the job thread for batch destination picking.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| `egui-file-dialog` | An in-app file browser drawn in egui. PRD A-1 requires the **OS-native** picker; an in-app browser is a different, worse, unfamiliar control, and it would need its own path completion, drives, network locations and recent-places implementation. |
| `tinyfiledialogs` | C dependency, and its API is a single blocking call with a stringly-typed filter. |
| Write per-platform dialogs | Three implementations of the least interesting code in the product. |

**Consequences.**

- `rfd` on Linux needs either the XDG desktop portal or GTK. The `xdg-portal` feature avoids a GTK build dependency; `[VERIFY]` whether it is sufficient on a bare Wayland session. Fallback: a minimal in-app path entry field for the Linux build only, recorded as a platform limitation.
- macOS requires dialogs on the main thread; `rfd`'s sync API handles this by dispatching internally. `[VERIFY]`.
- A blocking native dialog stops `egui` painting while it is open. That is correct behaviour (the app is modal to the user) and it means no repaint timer can fire mid-dialog, so no state can change underneath it.

---

## ADR-16 — Session and settings storage

**Decision.** Two files in the platform config directory:

| File | Contents | Written |
|---|---|---|
| `settings.json` | theme override, last open dir, last save dir, window geometry, rail/inspector visibility, recent list (≤ 12), OCR model path | debounced 500 ms after a change; atomic temp+rename |
| `session-<id>.json` | one file **per open tab** (PRD v1.0 R-35, carried over by PRD v1.1 §1): the `DocumentModel` minus `overlays` — sources by path + fingerprint, pages, annots, metadata draft, view rotation, history save point. Written only when the user explicitly saves a session. `overlays` is deliberately excluded, because ADR-09 makes a stamp permanent once saved and persisting the spec would imply it can be removed afterwards. | on demand |

Both are `serde` structs with `#[serde(default)]` on every field and a `schema_version: u32` at the top level, so a file written by a newer build loads with defaults instead of failing.

**Alternatives rejected.**

| Alternative | Concrete reason |
|---|---|
| SQLite (`rusqlite`) | A native C dependency and a query layer, for two files whose largest realistic size is 200 KB. The recent list is 12 entries. |
| `ron` / `toml` | Both fine; JSON wins because the PDF-inspection CLI already emits JSON and one serialiser in the tree is one fewer thing to get wrong. |
| Persist the session automatically | PRD §8 is explicit that history is not persisted across restarts. Auto-persisting a session with a full undo stack invites the user to believe closing is safe when the *file* is not saved. |
| Store absolute source paths only | The session also stores the fingerprint (`size`, `mtime_ms`, FNV-1a of the head and tail 64 KiB) so reopening a session can say "these sources changed" before the user acts on a stale plan. |

**Consequences.**

- A corrupt `settings.json` must not prevent startup: load failure falls back to defaults and renames the bad file to `settings.json.bad`, then continues. A non-critical file must never be a startup blocker (the previous build's QA-20 records the same principle for the recent list).
- Window geometry that is entirely off-screen falls back to centred (PRD F-5). The check is against the current monitor list, computed at startup.
- Session files reference sources by absolute path; a moved source is a "Locate…" prompt, not a failure.

---

## Summary table

This table is the authoritative one-line statement of each decision. The ADR headings below name subjects only, deliberately, so that a heading cannot contradict its own body.

| ADR | Decision | Primary reason |
|---|---|---|
| 01 | egui/eframe | Custom painting and gestures are the product's core interaction; immediate mode removes the gesture state machine |
| 02 | pdfium via `pdfium-render` | Most-exercised rasteriser; per-character text boxes; BSD-3 |
| 03 | lopdf for all mutation | Only pure-Rust writer with a usable object model for grafting |
| 04 | Hand-built content streams | Overlays must not introduce a second writer; two crates removed |
| 05 | Two dedicated threads | One thread lets a save starve rendering; a pool cannot exist because pdfium is not reentrant |
| 06 | Page plan + pinned source store | The proven fix for double-rotation; undo survives save without rebase |
| 07 | LRU 5, DPI buckets, generation counters, cache in app | 5 × A4@150 = 43.5 MB; `TextureHandle` needs an `egui::Context`, so the cache cannot live in the crate the CLI links |
| 08 | Real `/Annots` with `/AP` | Flattening destroys annotation identity; no `/AP` means pdfium draws nothing |
| 09 | Baked overlays, spec in memory only | Save is a full re-materialisation, so overlays are idempotent for free; not persisting the spec matches the PRD's accepted "not removable after save" |
| 10 | OCR behind a feature; English bundled, other languages imported, no download path | Only shape that satisfies PP1 and the ≤45 MB budget at once |
| 11 | Four crates | `libellus-core` must be testable with no display and no native library |
| 12 | CLI as a first-class crate | The only acceptance surface that works without a window or a compiler |
| 13 | Painter icons, bundled fonts | No asset can be authored here; wordmark limitation stated |
| 14 | pdfium fetched, absence designed | Blank window or panic are both forbidden outcomes |
| 15 | `rfd` native dialogs | PRD A-1 requires the OS picker |
| 16 | Versioned JSON | Two small files do not justify SQLite |

---

## Reconciliation with `docs/PRD-v1.1-native.md`

PRD v1.1 arrived after this ADR set was first written. Eight of its decisions change the design and have been adopted; three clauses would have produced a defect if implemented literally, were raised with the product owner, and **have been accepted and corrected in the PRD itself** — they are recorded here so the reasoning is not lost and nobody reintroduces the original wording. Nothing in PRD v1.1 §1's carry-over list was redesigned — the page plan, the source store, the single write path, the dirty model, the Organize operations, the tools behaviour and the design tokens are all unchanged. Two things PRD v1.1 §1 *does* carry over were missing from this design's first draft and are now in scope: PRD v1.0 R-35 (tabs, hence one session file per tab in ADR-16) and R-12 (search, which ADR-05 now places on the render thread).

**Identifier convention:** `N-xx` is **retired** — no document in this workspace uses it for anything. `FR-xx` is a PRD v1.1 requirement, `R-xx` a PRD v1.0 requirement cited but never redefined, `T-01`…`T-31` a plan task, `B1`…`B6` a batch. The table is at the top of this document.

**Adopted, with the ADR that changed**

| PRD v1.1 | Change to this design |
|---|---|
| §3.2 Overlays are baked, no OCG layer, not removable after save | ADR-09 rewritten: the spec is in-memory only, is not persisted in a session file, and the dialog states permanence before the user applies anything |
| §3.2 Parameter surface (3×3 anchor grid + mm offsets, tokens `{page}` `{total}` `{page:03}` `{date}`, 6–96 pt, −90…90 in 15° steps, image watermark P1) | ADR-09 gains a parameter table; the token template replaces the four-value format enum in `ARCHITECTURE.md` §3.3 |
| §3.3 English models bundled, other languages imported from a local file, no download path ever | ADR-10 rewritten; the model fetch scripts are replaced by `scripts/verify-ocr-pack.*` and an in-app "import language pack" flow; 5-minute idle unload and a zero-baseline-memory acceptance check added |
| §3.4 Crop writes `CropBox` only | ADR-09's crop clause loses the "also set `/MediaBox`" option (it would defeat "Reset crop"), and the "crop is not redaction" disclosure is required in the dialog |
| §5 Installer budget ≤45 MB, pdfium as a per-platform shared library; the v1.0 ≤15 MB target withdrawn | ADR-02 and ADR-14 restated; every mention of 15 MB removed. 18–24 MB was this design's own estimate and it was a symptom of the old target, not a finding |
| §5 Texture cache of 3–5 | ADR-07 and `ARCHITECTURE.md` §6–§9 use **5**, the top of the range, which is what the 43.5 MB arithmetic assumes |
| §1 R-35 (tabs) and R-12 (search) carry over | Both were missing from this design's first draft. Tabs become task T-29 with `ui/tabs.rs` and one session file per tab; search becomes `core/src/search.rs` + `state/search.rs` running on the render thread (ADR-05) |

**Raised with the product owner, accepted, and corrected in the PRD**

| PRD v1.1 (as first issued) | Defect if implemented literally | What this design does | Outcome |
|---|---|---|---|
| §3.1 "Highlight and Ink can rely on reader-generated appearance" | pdfium is our own renderer and does not synthesise an appearance stream. A highlight with no `/AP` is invisible in Libellus and visible in Acrobat — the user saves, reopens, and the mark is gone. | `/AP` for all four subtypes (ADR-08). | **Accepted as a defect fix.** The PRD now states all four carry a generated `/AP`, and its acceptance criterion reads "reopened in Libellus *and* in Acrobat Reader" — the original tested only the other vendor's reader, which is how this would have slipped through. |
| §3.1 "When a page's `/Rotate` changes, every annotation … is transformed by the same rotation about the page centre" | `/Rect`, `/QuadPoints` and `/InkList` are in default user space, and viewers apply `/Rotate` to content *and* annotations. Transforming the geometry too applies the rotation twice — the double-rotation defect, in the annotation layer. | Geometry unchanged when `/Rotate` changes. The only transform is at the UI boundary: pointer to default user space on create, back on hit-test. | **Accepted as an error.** The PRD's rotation rule is replaced, and its acceptance criterion now says "with no geometry transform" so nobody reintroduces it while chasing the old wording. |
| §3.2 "Stamping pages 1–10 of a 300-page file changes only those ten pages' content streams; the other 290 stay byte-identical" | Whole-file byte identity requires an incremental-update writer, which is a second writer and contradicts the single-write-path rule that fixes double-rotation. | Content-stream bytes of the untouched pages are byte-identical and verified by hashing; object numbering and the xref differ because the file is re-materialised. Restated as T-22's acceptance check. | **Accepted as a correctly weakened criterion.** The PRD now says whole-file byte identity is not required and names T-22. |

The third is the only one that weakens a stated acceptance criterion rather than correcting a mistake, and it is a consequence of a decision the product owner made deliberately (ADR-06). It is recorded in `native/docs/DEVIATIONS.md` at T-22 rather than left implicit.

**Two further decisions confirmed in the same exchange, recorded so they are not reopened:**

- **Search stays on the render thread.** PRD FR-30/FR-31 require that the UI thread never blocks; they do not require a separate thread. Text extraction is a pdfium call, and pdfium is owned by the render thread, so a separate search thread would be a pdfium-ownership violation. The product owner has stated this so nobody later "fixes" the PRD to demand one.
- **The overlay spec is never discarded at save.** It stays live in the session and is never serialised, so the whole stamp remains one undo step and the preview stays honest; re-applying replaces rather than duplicates. The dialog carries the three panel states in ADR-09.
