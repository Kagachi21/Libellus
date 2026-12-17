# Libellus — PRD v1.1 (native foundation)

**Version 1.1** — delta over `docs/PRD.md` v1.0. Not built, not benchmarked. Foundation: pure Rust, egui/eframe + pdfium. Reconciled with architecture; three clauses corrected. Requirement IDs are `FR-xx` because v1.0 already owns `R-xx`.

## 1. Delta summary

| Change | Detail |
|---|---|
| UI foundation replaced | Tauri 2 + React WebView → single Rust binary, egui/eframe on wgpu. No WebView, no JS, no HTML/CSS. |
| Renderer replaced | pdf.js → pdfium via `pdfium-render`. Justified by annotation coordinate accuracy and scroll speed. |
| Mutation engine | `lopdf` retained. `plan.rs`, `graft.rs`, `atomic.rs`, `compress.rs`, `meta.rs`, `fingerprint.rs`, `source_store.rs`, `jobs.rs`, `config.rs`, `error.rs` carry over as reference implementations of the same rules. |
| Four feature groups added | Annotations, watermark/page numbers, OCR, conversion/crop — all P0, all previously non-goals. |
| Scope discipline | No build starts until this feature set is specified. |

**Carries over unchanged — do not redesign.** Every v1.0 requirement stays in force except the rows named in §4. Specifically: recent files (R-03), continuous vertical viewer and virtualisation (R-05/06), thumbnail rail (R-07), page jump (R-08), zoom ladder and anchor preservation (R-09), view rotation as session state (R-10), text selection and copy (R-11), search semantics (R-12), paper-white page surface in both themes (R-13), Organize grid, multi-select, drag reorder, content rotation, delete, extract, duplicate, insert (R-14…R-21), the three-part dirty model (R-22), 20-level undo (R-23), merge/split/compress/metadata behaviour with their inline validation (R-24…R-27), atomic write-back and save-a-copy (R-28/29), batch folder + progress + cancel (R-30), read-only and mtime handling (R-31/44), palette with disabled-with-reason (R-32), shortcut sheet from live bindings (R-33), theme follows OS (R-34), tabs (R-35), window geometry (R-36), zero network capability (R-37), focus rings and tab order (R-38), settings surface (R-39), plus all of v1.0 §8 edge cases and §10 design tokens.

## 2. Foundation decision: egui, not Iced

Chosen: **egui/eframe**. Deciding factors: immediate-mode painting is the right model for annotation overlays and hand-drawn selection geometry; text layout (galley) is adequate for document chrome; `rfd` gives native file dialogs; the wgpu backend composites on the GPU without a DOM. Iced's retained widget tree and message/update cycle would cost more to bend to free-form canvas interaction than egui costs to make look authored.

Consequences stated plainly, because they are user-visible and permanent:

| Loss | What it means |
|---|---|
| No DOM | Text selection, find highlighting, caret movement and text hit-testing are hand-built from pdfium character boxes. Selection will not behave like a browser in the first release; it must be specified and tested, not assumed. |
| No CSS | v1.0 §10 becomes a Rust theme struct plus hand-drawn widgets. Every control egui does not ship — menus, tooltips, focus rings, tab order, modal focus trap, scrollbars — is our code. PP2 still binds: 4px/8px radii, hairline separation, no gradients, no emoji icons. |
| No web fonts | One UI font is bundled into the binary (+0.3–1 MB), no system fallback. Document fonts remain pdfium's problem. |
| No accessibility tree | AccessKit gives partial screen-reader output on Windows and macOS only. v1.0 G-1 (keyboard-only completion) is still P0 and achievable; screen-reader parity with a WebView is **not** claimed. State this in the README. |
| No `prefers-reduced-motion`, limited IME | Reduced motion becomes an explicit setting; OS dark-mode tracking via `dark-light`. Basic IME works, complex-script shaping depends on the bundled font. Annotation text input is the exposure point. |

## 3. Feature specifications

### 3.1 Annotations (FR-01…FR-08)

**Story.** As Amara, I want to mark up a protocol so the reviewer sees my notes in Acrobat, not in a private sidecar file. Four types only: highlight, sticky note, freehand ink, text comment.

| Type | Create | Stored as |
|---|---|---|
| Highlight | Drag across text; snaps to line boxes producing quads. With no text layer, drag draws a rectangle. | `/Highlight`, `/QuadPoints`, `/C`, `/CA 0.4` |
| Sticky note | Click places a 20pt icon; a popover takes the comment body. | `/Text`, `/Name /Comment`, `/Contents` |
| Ink | Freehand polyline, light smoothing, 1–8pt width. | `/Ink`, `/InkList`, `/BS /W` |
| Text comment | Drag a rectangle, type inside; auto-size, 10pt. | `/FreeText`, `/DA` |

**Appearance streams.** All four subtypes carry a generated `/AP`. pdfium — our own renderer — does not synthesise one, so a mark without `/AP` would be invisible in Libellus after reopen while visible in Acrobat: the user draws, sees it, saves, and it is gone. `/FreeText` needs it twice over, because Acrobat will not synthesise one either. A mark is not "saved" until it is visible after reopen in both renderers.

Edit/delete: click selects (handles on a non-rotated bounding box), drag moves, Delete removes, double-click edits text. Each operation is one undo step. Every annotation carries `/NM` (our id), `/T` (author, default empty), `/CreationDate`.

**Rotation rule.** Geometry is stored in default (unrotated) user space and is **never transformed when `/Rotate` changes**. Conforming viewers apply the rotation to page content and annotations together, so a mark already moves with the text; transforming the geometry as well would double-rotate it off the page. The only transform sits at the UI boundary: pointer coordinates on a rotated page are mapped into default user space on create and back on hit-test.

**Foreign annotations.** A document may already carry `/Annots` from Acrobat, Preview or a form filler. Rule: **preserve untouched, never drop.** A supported subtype is editable only if it carries our `/NM`; foreign ones render read-only, are inspectable, and show "Created in another application". Unsupported subtypes (`Widget`, `Link`, `Stamp`, `Square`) are preserved byte-for-byte and never modified. Save must not lose any of them — release-blocking round-trip test.

| State | Behaviour |
|---|---|
| Empty | No annotations: the four tools enabled, no placeholder panel. |
| Loading | The layer draws after the page texture; a mark never appears before its page. |
| Error | Write failure on save names the page and keeps the document dirty. A document that forbids annotation disables the four tools with the reason "This document does not permit annotations." |
| Progress / cancel | None needed — one annotation is under a frame. Escape abandons an in-progress ink stroke with no object created. |

**Acceptance.** (1) A highlight over a clause appears in the same place, colour and opacity when the saved file is reopened in Libellus **and** in Acrobat Reader. (2) Saving a file that already holds 12 Acrobat comments leaves 12 comments, unchanged, in the output. (3) Rotating a page 90° moves its highlights with the text, not off the page — with no geometry transform. (4) A text comment survives save-and-reopen with visible text, not an empty box. (5) Undo after save re-marks the document dirty (R-23).

### 3.2 Watermark and page numbers (FR-09…FR-14)

**Story.** As Tomas, I want a DRAFT stamp and page numbers on a proof so the client cannot mistake it for final.

Placement model: a **3×3 anchor grid** (top-left … bottom-right) plus X/Y offset in mm, resolved after rotation normalisation so "bottom centre" is the bottom of the page as displayed. Parameters: text or image source; font size 6–96pt (default 24); colour; opacity 0–100% (default 20%); rotation −90…90 in 15° steps (default 0, 45° as a one-click preset); page range reusing the Split parser (`1-10,15,20-`, default all); tile-across-page for text only (P1).

Page numbers are the same engine with a fixed format string — tokens `{page}`, `{total}`, `{page:03}`, `{date}`, prefix and suffix fields, start number (default 1), "skip the first page" toggle.

**Destructive or layered — decision: baked into the page content stream.** The stamp is appended as a new content stream per page wrapped in `q`/`Q`; existing streams are untouched. Trade-off: an optional-content-group layer would be removable later, but OCG visibility is honoured inconsistently across Acrobat, browsers and print drivers, so a layer can print a watermark the user believed hidden — a worse failure than a permanent one. Accepted consequence: the operation is undoable until the document is saved and **not removable by Libellus after save**; the UI says so in one line before applying and recommends Save a copy.

**Overlay lifecycle — decided.** The overlay spec stays live in the session after apply-and-save, so the step remains one undo step, the preview stays honest and re-applying replaces rather than duplicates; the panel then reads "Applied to the saved file; undo and save again to remove". It is **never serialised into the session file**, because a persisted spec would imply a removal path that does not exist. On reopen the panel is empty, with the note that a stamp from an earlier session cannot be detected or removed.

| State | Behaviour |
|---|---|
| Empty | Live preview of the current page with the stamp at the chosen anchor; primary action disabled until input is valid. |
| Loading | Preview re-renders within 150 ms of a parameter change, no modal spinner. |
| Error | Invalid range token → inline error naming the token, primary disabled. A range selecting no pages reads "This range selects no pages." |
| Progress / cancel | Over 200 pages, a status-bar progress line with a page counter; Cancel stops at a page boundary, applies nothing, leaves the document unchanged. |

**Acceptance.** (1) A 45°, 20%-opacity DRAFT stamp at bottom-centre appears in the same position and opacity in Acrobat and in a browser viewer. (2) Stamping pages 1–10 of a 300-page file leaves the content-stream bytes of the other 290 pages identical (per-page hash) and re-encodes no page content; whole-file byte identity is **not** required, because save re-materialises every page through the single write path (PLAN task T-22). (3) `Page {page} of {total}` on a 12-page file starting at 3 renders "Page 3 of 12" first. (4) Undo restores the pre-stamp file exactly.

### 3.3 OCR (FR-15…FR-19)

**Story.** As Amara, I want a scanned consent form to be searchable so I can find "withdrawal" without reading 40 pages.

Trigger: explicit only — Tools → Make searchable, or the inline action in the "no text layer" state. Never automatic on open. Page range defaults to "pages with no text layer". Language list shows bundled and imported packs; one active language in v1.1, multi-language deferred. Whether English ships bundled is settled by the installer contingency in §5, and the panel must state the requirement before the user clicks anything.

**What "searchable" means.** OCR adds an invisible text layer per page: a new content stream drawing each recognised word in render mode 3 (`Tr 3`), positioned from the recognised word box, with a font resource added to the page. The scanned image is untouched. Consequence: our search finds the word, selection over the scan copies it, and Acrobat's Find finds it too — a normal sandwich PDF, not a private index. Word-level boxes only; no line or paragraph structure is claimed.

Progress: per page, `page i of n`. Cancellation stops within one page, keeps finished pages searchable, and reports "Cancelled after 14 of 40 pages."

Quality caveat, shown verbatim in the dialog and the README: accuracy on clean 300 DPI scans is good; on faxes, skewed photos, handwriting, stamps and tables it degrades sharply, and digits in codes and amounts are the most likely to be wrong. Output is not corrected and not verified, and must not be trusted for figures without visual check.

| State | Behaviour |
|---|---|
| Empty | Page already has text: the action reads "This page already has text" and is disabled with that reason. |
| Loading | First use loads the model once with "Preparing recognition (one time)" and an indeterminate line; later uses start immediately. |
| Error | Model missing or corrupt → "Recognition data is unavailable." with a path to import a pack. A page-level failure is reported per page and does not abort the batch. |
| Progress / cancel | Status-bar job slot: page counter, elapsed, Cancel. The UI thread never blocks. Cancel keeps completed pages; one undo step reverts the whole job. |

**Acceptance.** (1) OCR on a 10-page 300 DPI English scan leaves Home-screen baseline memory unchanged when the feature has never been used. (2) After OCR, searching a word visible in the scan returns the right page and highlights a plausible word box. (3) Cancelling at page 4 of 20 leaves 3 pages searchable and 17 unchanged. (4) The saved file opens in Acrobat with the image visible and Find working.

### 3.4 Conversion and crop (FR-20…FR-26)

**Story.** As Tomas, I want a PNG of page 3 for a slide, and the client's letterhead cropped off a proof.

| Direction | Options | Naming |
|---|---|---|
| PDF → PNG / JPG | DPI 72/150/300/600; colour or greyscale; JPG quality High 90 / Medium 75 / Low 60 (JPG only); page range; output folder | `<stem>_p001.png`, zero-padded to the total page count |
| Images → PDF | PNG and JPEG only; orderable list with per-row dimensions; page size fit-image / A4 / Letter; margin 0/10/20 mm; one page per image | default `<first-stem>-combined.pdf` |
| PDF → text / Markdown | `.txt` or `.md`; page range; one output file | `<stem>.txt` / `<stem>.md` |
| Crop | Drag rectangle with 8 handles plus numeric left/top/right/bottom fields in pt or mm, unit toggle; apply to current page, selection, or all | in place, undoable |

Honesty rules: **text and Markdown are extraction, not reconstruction** — no column detection, no table rebuilding, no heading or emphasis inference. `.md` is plain text with `## Page N` separators. A page with no text layer is reported, never silently skipped, and the dialog offers "Run OCR first". Cropping **writes `CropBox` only, leaving `MediaBox` and page content untouched**, which makes it reversible via "Reset crop" and correct in Acrobat, but also means cropped-away content stays in the file and stays extractable — **crop is not redaction**, stated in the dialog. No redaction feature ships.

| State | Behaviour |
|---|---|
| Empty | No range entered → whole document, stated in the summary line. |
| Loading | The folder picker is native; the run starts only after a folder is chosen. |
| Error | Failures are listed per file (disk full, permission denied, name collision) and the batch continues. Collisions offer Replace / Skip / Keep both for the whole batch (v1.0 §8). |
| Progress / cancel | `file i of n` with Cancel; partial output is removed on cancel and the report says what completed. |

**Acceptance.** (1) Exporting page 3 of 12 at 150 DPI produces `stem_p003.png` at the expected pixel size (±1 px). (2) Three images become a 3-page PDF in the given order. (3) A crop applied to all pages survives save-and-reopen, and "Reset crop" restores the original view. (4) PDF→text on a scan with no text layer produces an explicit message, not an empty file.

## 4. Requirement pool

| ID | Requirement | Pri | v1.0 relation |
|---|---|---|---|
| FR-01…FR-04 | Four annotation types: highlight (text-snap, rectangle fallback), sticky note, freehand ink, text comment, each with a generated `/AP` | P0 | Replaces v1.0 §1.1 non-goal |
| FR-05…FR-08 | Annotation edit/move/delete with undo; foreign `/Annots` preserved byte-for-byte; geometry stays in default user space and is never transformed on `/Rotate`; encrypted-permission gate | P0 | Extends R-23, R-17, R-28, v1.0 §8 |
| FR-09, FR-10, FR-12, FR-13 | Anchor grid + mm offset; text stamp (size, colour, opacity, rotation); page-number tokens; page-range parser shared with Split | P0 | Replaces R-41 |
| FR-11 | Image watermark (PNG/JPEG) | P1 | Replaces R-41 |
| FR-14 | Baked stamping with a pre-apply permanence warning | P0 | New |
| FR-15…FR-18 | On-demand per-page OCR; invisible `Tr 3` layer as standard PDF; lazy model load with zero baseline cost; language packs imported from a local file only | P0 | Replaces non-goal; extends R-37 |
| FR-19 | OCR quality caveat surfaced in the UI | P0 | New |
| FR-20…FR-22 | PDF→PNG/JPG (DPI, colour); images→PDF; PDF→text/Markdown, extraction only | P0 | Replaces non-goal |
| FR-23, FR-24 | Crop by drag rectangle and numeric fields, `CropBox` only; "crop is not redaction" disclosure | P0 | New |
| FR-25 | Batch naming, collision policy, per-file reporting for conversion | P0 | Extends R-30 |
| FR-26 | Convert and crop exposed in the command palette with disabled reasons | P0 | Extends R-32 |
| FR-27 | egui/eframe shell on wgpu, single binary, no WebView | P0 | Replaces v1.0 §0 locked constraints |
| FR-28, FR-29 | pdfium rendering with an LRU cache of 3–5 textures; low-res during scroll, full-res ≤150 ms after stop | P0 | Replaces the R-06 mechanism, keeps R-06 behaviour |
| FR-30, FR-31 | Text extraction and search off the UI thread; UI thread draws only | P0 | Extends R-12 |
| FR-32 | Bundled UI font, no web fonts | P0 | Replaces v1.0 §10 type row |
| FR-33 | Reduced motion as an explicit setting | P1 | Replaces the G-2 mechanism |
| FR-34 | Hand-built text selection, find highlight and caret from character boxes | P0 | Replaces the R-11 mechanism, keeps R-11 behaviour |

**Namespace.** v1.0 already uses `R-01…R-44` for its requirement pool, so reusing `R-` in v1.1 would give two documents two meanings for `R-23`. `FR-` is distinct and still reads as a requirement. **R-40** (initial view) and **R-41** (page-number stamping) are withdrawn as P2; R-41 is reissued as FR-12/FR-13 at P0. R-42…R-44 stand. All FR rows are P0 except FR-11 and FR-33. PLAN task IDs are `T-01`…`T-31`; `N-` is retired and used by no document.

## 5. Performance budget — targets, not results

Reference machine as v1.0 §0. No number below has been measured; no build has been attempted.

| Metric | Target | Note |
|---|---|---|
| Cold start to interactive Home | ≤ 500 ms | pdfium loads lazily on first open, not at startup |
| First page painted, 100-page 10 MB text PDF | ≤ 300 ms | Includes the one-time pdfium library load |
| Scroll, 100-page document | 60 fps, no frame over 16.7 ms | Low-res during motion, full-res ≤150 ms after stop |
| Search across 1000 pages | first hits ≤ 300 ms, complete ≤ 6 s, UI never blocks | Off the UI thread; cancel within 100 ms |
| RSS at Home, no document, OCR never used | ≤ 120 MB | Includes pdfium once loaded |
| RSS with 5 textures at 150 DPI | ≤ 250 MB at 100 pages; ≤ 350 MB at 1000 pages | A4 at 150 DPI ≈ 8.7 MB per RGBA texture; 5 ≈ 43 MB |
| OCR, one A4 page at 300 DPI | ≤ 1.5 s per page, after a one-time model load ≤ 1 s | Model unloaded after 5 minutes idle |
| Installer size | ≤ 45 MB compressed per platform | pdfium 8–15 MB, OCR engine and English model 10–20 MB, UI, fonts, our code |

**Installer contingency — decided, so it is not decided under deadline pressure.** If the bundled English OCR pack pushes the installer past 45 MB, the pack is **not bundled**. OCR then requires the user to import a model pack from a local file on first use, which §3.3 already permits and which keeps the no-download rule intact. The installer budget takes precedence over out-of-box OCR, and the OCR panel must state the requirement before the user clicks anything — not after a failure.

The v1.0 ≤ 15 MB target (M6) is **withdrawn** — pdfium alone can consume it. M1–M5 and M7–M14 remain in force with the numbers above substituted for M1–M5.

## 6. Non-goals (unchanged from v1.0 §1.1)

No cloud, no accounts, no telemetry, no crash reporting, no auto-update channel, no network capability of any kind (PP1 stands, and is now easier to prove without a WebView). No PDF → DOCX/XLSX/PPTX. No text-block editing or reflow. No digital signatures or certificates. No interactive form filling — existing `Widget` annotations are preserved, never rendered as fields. No printing in v1.1. No PDF creation from a blank page. No e-signature workflow. No redaction. No accessibility-tree parity claim beyond AccessKit's platform support. No plugin system, no scripting.

## 7. Open questions

| # | Question | Default if unanswered |
|---|---|---|
| 1 | ~~Is ≤45 MB acceptable?~~ **Answered: yes, with the §5 contingency.** | Settled. |
| 2 | Does the Tauri implementation stay in the repo as reference, or move to a branch? It cannot be built or shipped beside the native crate. | Keep it at the repo root, reference-only in the README, never built in CI. Native crate lives in `native/`. |
| 3 | Do highlights always snap to text when a text layer exists, or may the user force a free rectangle? | Both: snap by default, Shift forces a free rectangle. |
| 4 | OCR language coverage: bundle English only with local import for the rest, or bundle more and grow the installer? | English bundled; others imported from a local file, unless the §5 contingency fires, in which case English is imported too. No download path, ever. |
