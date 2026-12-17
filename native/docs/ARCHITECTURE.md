# Libellus Native — System Architecture

| | |
|---|---|
| Document | Architecture for the pure-Rust desktop rewrite |
| Version | 2.2 |
| Upstream | `native/docs/ADR.md` (binding decisions), `docs/PRD-v1.1-native.md`, `docs/PRD-v1.2-native.md` and `docs/PRD-v1.3-native.md` (product contracts), `docs/QA-REPORT.md` (defects not to repeat) |
| Shape | Crate membership is in §2.1's workspace row. `libellus-net` is the phase-2 addition; `libellus-text` and `libellus-sign` are Tier B additions (PRD v1.3, `PLAN.md` §15). All three are workspace members in `native/Cargo.toml`; nothing has been compiled. File counts are in §2.7. |
| Status | **Nothing here has been compiled or run.** The shell in this environment exits `-1073741819` for every command, so no `cargo`, no `git`, no test runner was invoked. Every API marked `[VERIFY]` is unconfirmed against the installed crate version. Section 11 is honest about which of these can never be verified in this environment. |
| Rule for the engineer | If a `[VERIFY]` fails, take the documented fallback and record the deviation in `native/docs/DEVIATIONS.md`. Do not invent a third option mid-task. |

**Identifiers.** `N-xx` is **retired** and denotes nothing in this workspace.

| Prefix | Means |
|---|---|
| `FR-xx` | PRD requirement — `FR-01`…`FR-34` from v1.1, `FR-35`…`FR-83` from v1.2, `FR-84`…`FR-115` from v1.3 |
| `R-xx` | PRD v1.0 requirement — cited only, never redefined |
| `T-xx` | plan task; `PLAN.md` §0 is the only place that counts them |
| `B1`…`B16` | batch; B1…B6 are v1.1, B7…B9 v1.2 phase 1, B10 v1.2 phase 2, B11…B16 PRD v1.3 tiers |
| `N-xx` | **retired entirely — no document may use it for anything** |

**Citations.** Every path in this document is repo-root-relative. `native/docs/…` is this workspace. A bare `docs/ARCHITECTURE.md`, `docs/QA-REPORT.md` or `docs/PRD.md` is the **abandoned Tauri build's** document at the repository root, kept as the record of defects not to repeat — a `§` number in one of those does not exist here, and this file's own §2.4 is a file table, not a defect list. `docs/PRD-v1.1-native.md`, `docs/PRD-v1.2-native.md` and `docs/PRD-v1.3-native.md` are the current product contracts; each later file is a delta that cites and does not redefine the ids before it.

---

## 1. Context and component graph

One process, three threads, four crates in the phase-1 build; a fifth, feature-gated crate in phase 2. No WebView and no server. The default build launches only one external binary for rendering, the pdfium shared library it binds; Task 58 adds a documented exception: capture, clipboard and scanner input start utilities the operating system already provides, named and refused by name when absent (`DEVIATIONS.md`, Task 58). **Phase 1 has no network client of any kind** — that is the property T-31's audit tests. PRD v1.2 §5 supersedes it for phase 2 only: `libellus-net` is the sole crate permitted to open a socket, the default build excludes it, and a grep for `std::net` in the default build still finds nothing. Telemetry and update checks are out of scope in every phase.

PRD v1.3 adds two leaf crates in Tier B: `libellus-text` (shaping, bidi, font metrics, subsetting) and `libellus-sign` (PKCS#7). Neither depends on pdfium, on egui or on `libellus-core`, so neither can create a cycle with the graph below. Both exist as workspace members and are listed in §2.6a.

```mermaid
graph TB
  subgraph APP["libellus-app — eframe binary"]
    UI["ui/ — immediate-mode screens<br/>home · viewer · organize · dialogs"]
    IN["input/ — shortcuts · commands<br/>keyboard · focus"]
    ST["state/ — session · prefs · recents<br/>jobs · ui · selection"]
    TC["render/texture_cache.rs<br/>LRU 5 · dpi buckets · generations"]
    RT["render/render_thread.rs"]
    JT["render/job_thread.rs"]
    UI --> ST
    IN --> ST
    UI --> TC
    TC --> RT
    ST --> JT
  end

  subgraph CORE["libellus-core — no egui, no pdfium"]
    PLAN["plan.rs · ops.rs · history.rs"]
    STORE["store.rs — pinned source store"]
    GRAFT["pdf/graft.rs"]
    SAVE["pdf/save.rs — the single write path"]
    ANN["annot/ — model · quad · ap · store · write · import"]
    OVL["overlay/ — watermark · pagenum · write"]
    CONV["pptx.rs · pdf/images.rs<br/>to_image · images_to_pdf · to_text · pptx"]
    OCR["ocr/ — engine seam · local pack · word-box text layer"]
    SAVE --> GRAFT
    SAVE --> ANN
    SAVE --> OVL
    SAVE --> STORE
  end

  subgraph REND["libellus-render — pdfium only"]
    LIB["library.rs — the one unsafe boundary"]
    DOC["doc.rs · raster.rs · text.rs"]
    ADAPT["adapter.rs — impl core traits"]
    DOC --> LIB
    ADAPT --> DOC
  end

  CLI["libellus-cli — headless"]
  NET["libellus-net — phase 2, feature-gated<br/>the sole socket owner"]

  ST -->|"--features net"| NET
  RT -->|"Command::RenderPage"| REND
  REND -->|"Event::PageRendered"| TC
  JT -->|"JobKind"| CORE
  CORE -->|"Progress / JobDone"| ST
  CLI --> CORE
  CLI --> REND
  CONV -->|"PageRasterizer trait"| REND
  OCR -->|"raster + text layer"| SAVE
  STORE --> DISK[("user files<br/>read-only in · temp+rename out")]
  STORE --> CACHE[("app cache<br/>hard links")]
```

Two engines, one agreement: **bytes**. pdfium renders the pinned bytes; lopdf grafts the pinned bytes. Neither knows the other exists, and the `DocumentModel` is the only description of the document either of them is asked about.

---

## 2. Module and file tree

One line per file. The engineer creates exactly these, including the phase additions collected at the end of each crate's table. A task that introduces a file not in this section adds its row in the same task, so this section and `PLAN.md` close against each other; counts live in §2.7, where one number can be corrected in one place.

### 2.1 Workspace root

| File | Responsibility |
|---|---|
| `native/Cargo.toml` | `[workspace]` with seven members — core, render, app, cli, sign, text and net — shared `[workspace.dependencies]`, `[profile.release]` with `opt-level = "s"`, `lto = true`, `codegen-units = 1`, `strip = true` and `panic = "unwind"`. The four size keys are the terms the ≤45 MB installer budget is argued from. `unwind`, not `abort`, because both workers run every command inside `catch_unwind`, which `abort` would turn into a no-op while still looking like it worked (`DEVIATIONS.md` V19). |
| `native/Cargo.lock` | **Not present in this tree.** Cargo generates it on the first build; commit it once so the three machines resolve the same versions. Every `[VERIFY]` entry stays open until that file exists. |
| `native/rust-toolchain.toml` | Pinned channel and components, so three machines agree |
| `native/.gitignore` | `target/`, `vendor/pdfium/*`, `vendor/ocr/*`, `*.libellus-tmp` |
| `native/README.md` | Seven-crate map, build commands, fetch-pdfium, local model packs, opt-in net features, CLI examples, known limits; rewritten for the files that actually exist (Task 60) |
| `native/THIRD-PARTY.md` | pdfium BSD-3-Clause with pinned release and URLs, plus the crates declared in `native/Cargo.toml`. Licence confirmations are pending the generated lockfile. There is no `ocrs`, `clap`, Cargo HTTP client or clipboard crate in the build graph; the opt-in net features call OS tools through `std::process::Command` and add no Cargo dependency. |
| `native/docs/ADR.md` | The 16 decisions |
| `native/docs/ARCHITECTURE.md` | This file |
| `native/docs/PLAN.md` | T-01…T-79 in B1…B16, with §0a recording source-complete versus evidence-open |
| `native/docs/DEVIATIONS.md` | Every `[VERIFY]` outcome and every accepted limit, appended as work proceeds |
| `native/docs/ACCESSIBILITY.md` | The keyboard-only completion record for every P0 story, and the measured contrast record (T-30) |
| `native/scripts/fetch-pdfium.ps1` | Downloads the pinned `bblanchon/pdfium-binaries` asset for `win-x64` into `vendor/pdfium/win-x64/`; `-Url` override |
| `native/scripts/fetch-pdfium.sh` | Same for `linux-x64`, `mac-x64`, `mac-arm64`; `--url` override |
| `native/scripts/verify-ocr-pack.ps1`, `.sh`, `verify-ai-pack.ps1`, `.sh` | **Not present in this tree**, although T-31/T-49 name them. Check `vendor/ocr/en/` and the assistant's local pack directory by hand until someone writes them. **There is no download script**: `docs/PRD-v1.1-native.md` §3.3 and open question 4 forbid a download path of any kind. |
| `native/packaging/macos/README.md` | Bundle layout, where the pdfium dylib sits, and the exact signing and notarisation commands (T-47) |
| `native/vendor/pdfium/.gitkeep` | Keeps the directory so path 2 of the loader exists in a fresh clone |
| `native/vendor/ocr/.gitkeep` | The location a developer places the English model pack in before packaging. The pack is not in the repository and cannot be authored here; additional languages are imported by the user from a local file at runtime and never pass through this directory. |

### 2.2 `crates/libellus-core`

No `egui`, no `eframe`, no `pdfium` in this crate's dependency graph. This is the property the whole plan rests on: every invariant is unit-testable with no display and no native library.

`lopdf` **is** in that graph, deliberately, and the reading surface is where it shows: `PdfCtx::page_dict` returns `Option<&lopdf::Dictionary>` and `inherit::Inherited::resources` is `Option<lopdf::Object>`, so anything that calls those accessors inherits the dependency and a crate that wants to stay clear of `lopdf` must not use them. That is why the list below cannot be shorter — not an oversight to be tidied away later.

**Crate root**

| File | Responsibility |
|---|---|
| `crates/libellus-core/Cargo.toml` | **Declares four: `lopdf`, `serde`, `serde_json` and `png`.** `png` is the leaf codec added for FR-91: a quick-sign PNG must be decoded before it can become an image XObject, and the same codec is available to screenshot capture and page-image export. Three more are planned, each marked with the task that adds it: `flate2` (rust_backend) for **T-15**, `image` (png, jpeg only) for **T-16**, `crossbeam-channel` for **T-09** — which is the *app's* dependency rather than this crate's, listed here because the protocol it carries is defined here — There is no `ocr` feature and no `ocrs` dependency: the seam in `src/ocr/engine.rs` is unconditional and the shipped stub refuses pixel recognition instead of inventing words (T-26/T-44). **No `sha2`:** `source.rs` fingerprints with a hand-rolled FNV-1a, chosen because it needs no dependency and the value detects accidental change rather than adversarial collision, which is the whole threat model of a local editor with no network. **No `log`:** core reports through `CoreError` values and never logs; the logger belongs to the binary (§2.4, **T-08**). **No error-derive dependency:** `error.rs` hand-writes `Display` and `std::error::Error` for `CoreError` and `ErrorCode`, which is the documented fallback for `thiserror` (`DEVIATIONS.md` V18). The `[workspace.dependencies]` entry stays as the workspace's single version string; no member depends on it. |
| `src/lib.rs` | Re-exports the public surface; `#![forbid(unsafe_code)]` |
| `src/error.rs` | `CoreError { code, message, detail }` with `CoreResult<T>`, `ErrorCode` (23 variants, counted by `ALL`), `Display`, `From<io::Error>`, `From<lopdf::Error>`, `user_message()` and `next_action()` |
| `src/limits.rs` | One place for every ceiling: open bytes, graft bytes, page count, texture DPI cap, batch file count; each with its message |
| `src/geom.rs` | `Rotation`, `PdfPoint`, `PdfRect`, **`PageTransform`** — the only implementation of display↔page-space mapping (§5) — and **`ImpositionTransform`** — the only implementation of page-onto-sheet placement for print (FR-87). The box type `PageTransform` returns, `PageBox`, lives in `traits.rs`; `PdfQuad` belongs to the annotation layer. |
| `src/source.rs` | `SourceKey`, `SourceRef`, `Stability`, `Fingerprint`; `SourceKey::of_path` (16 hex characters derived from the path) and the fingerprint (size, mtime, FNV-1a of the first and last 64 KiB). FNV-1a rather than a cryptographic digest, because the value detects accidental change and the crate takes no hashing dependency to do it. |
| `src/store.rs` | `SourceStore`: `open` (hard_link → copy → path), `entry`, `verify`, `note_saved`, `sweep_orphans`, `release` |
| `src/plan.rs` | `PageEntry`, `Uid`, `DocumentModel`, `Origin`, `HistoryPolicy`, `validate()` returning the first violation with a code |
| `src/ops.rs` | Pure plan operations returning a new `DocumentModel`: `move_pages`, `rotate`, `set_rotation`, `delete`, `duplicate`, `reverse`, `extract_subset`, `insert_from`, `split_segments`; never mutates in place. `rotate` composes and `set_rotation` replaces, and they are two functions because composing where replacing was meant turns an `R90` page into `R180` on a second click. (`DEVIATIONS.md` T-02b.) |
| `src/history.rs` | `History` — snapshot stack, `save_point`, `dirty()`, 50-level cap, `push`, `undo`, `redo`, `mark_saved` |
| `src/session.rs` | serde shapes for `session-<id>.json` and `settings.json`, `schema_version`, load-with-defaults, atomic save |
| `src/job.rs` | `JobId`, `CancelToken`, `Progress`, `Phase`, `JobPayload`, `JobKind`, `SaveMode`, `Segment`; `SaveWith` carries the UI's store clone and `Materialisation` so the dialog and the writer agree on crops and collision policy. `SplitToDir` is planned into output documents before the folder is created and uses the same write path once per file. Cancellation is checked at page and file boundaries. There is no `JobOutcome` type: a job's outcome is `Event::JobDone`'s `ok`/`code`/`message` triple, and its result is `JobPayload`. |
| `src/message.rs` | `Command`, `Event`, `DocInfo`, `RenderUnavailableReason`, and the re-exports `JobId`, `JobKind`, `JobPayload`, `Phase`, `Progress`, `SaveMode`, `Segment`, `CancelToken` — the thread protocol, shared by app and CLI. `Event::SearchHits` carries `search::Hit` directly rather than a protocol-shaped copy of it. `DocInfo.boxes` carries the renderer's page geometry; `DocInfo` also carries the decoded Info dictionary for the metadata editor, the adopted annotation store, the one scan's comment records, footprints keyed by source index and the serial floor. `Event::Opened` carries the path the worker actually opened, so the app pins the same file and never recomputes page boxes on the UI side. `ImageFormat` and `TextFormat` are **not** declared yet: they are named only by the four deferred `JobKind` variants and arrive with the tasks that add those variants (§3.4). |
| `src/format.rs` | Byte sizes, relative time, middle-ellipsised paths, suggested filenames (`<stem> - copy.pdf`, `<stem>_<start>-<end>.pdf`), page-range formatting |
| `src/textcodec.rs` | PDF literal string escaping, WinAnsi transliteration table, UTF-16BE encoding for metadata, PDF date formatting |
| `src/color.rs` | `Rgb`, its unit-component conversion and the palette constants. Shared by annotations, overlays, redaction and print marks, so it is not owned by any of them. |
| `src/traits.rs` | `PageRasterizer` and `TextProvider` — the two traits core needs from the renderer, so core never names pdfium — plus their protocol types `PageBox`, `RasterImage`, `TextLine` and `TextChar`. This is the one home for those four types: the renderer implements the traits and fills the types but does not define them. `TextChar` carries optional font name and size; FR-92 refuses to model a glyph that lacks them. |
| `src/layout.rs` | FR-92's one paragraph model. `TextProvider` lines are the only line grouping; this module joins them into blocks by vertical gap and left edge, chooses each block's dominant font by glyph count, and exposes `Block` as the single input for DOCX export, table extraction and text reflow. No alternative clustering rule is permitted. |
| `src/edit/mod.rs` | FR-93's refusal surface. Each condition has a stable code (`rotated_page`, `form_xobject`, `clipped_text`, `font_not_embedded`, and so on) that names *why* a plausible reflow was refused; `ErrorCode::Unsupported` carries the status while the detail carries the condition. |
| `src/edit/stream.rs` | The only remover of glyph-showing operators and the only content-stream tokenizer. Tracks `BT`/`ET`, `Tm`, `Td`/`TD`/`T*`, `Tf` and `Tj`/`TJ`/`'`/`"`, and refuses a Form XObject, a clip or a rotated text matrix before touching any byte. `remaining_in_rect` re-reads the produced bytes through the same pass; FR-93 and FR-99 use the remover, and FR-100 uses `content_operations` for `q`/`Q`/`cm`/`Do`, so there is no second remover and no second lexer. `TextMatrix::concat` is the one `cm` concatenation rule. |
| `src/edit/paragraph.rs` | FR-93's block reflow: finds the block's font resource, measures the replacement with the embedded `/Widths`, wraps at the block width, removes the old operators through `edit/stream.rs`, and appends the new lines at the first removed line's matrix. With a face supplied it takes the subset from `font_subset.rs` instead and writes two-byte CID codes. Refuses non-embedded or unmeasurable faces instead of guessing a substitute. Also owns the `/Contents` splice shared with FR-99. |
| `src/font_subset.rs` | FR-94's face embedding. Reads a user-supplied TrueType sfnt, maps the block's characters through the face's best Unicode cmap, closes over composite component glyphs and rewrites their indices, then rebuilds `glyf`, `loca`, `hmtx`, `head`, `hhea`, `maxp` and a fresh `cmap` into a complete sfnt with a valid `checkSumAdjustment`. Adds it as `/FontFile2` under a CIDFontType2 descendant with `/Identity-H` and a generated `/ToUnicode` CMap, and registers the font on the grafted page's `/Resources`. Refuses a missing path with the path in the message, a CFF face, and any character the face cannot map; `FONT_SUBSET_LIMITATION` states the TrueType-only boundary. |
| `src/redaction.rs` | FR-99's text redaction. Removes glyph operators through `edit/stream.rs`, re-reads the edited bytes and refuses the whole write if any operator still falls in the region, then paints an opaque rectangle through `ContentBuilder`. `verify` re-extracts through `TextProvider` and reports surviving glyph boxes; `covering_rect` turns hit boxes into the writer's region and `box_intersects` is the one overlap test shared with FR-100. `REDACTION_LIMITATION` states that image pixels are not removed. |
| `src/image_redaction.rs` | FR-100's image redaction. Finds `/Resources /XObject` images once for both `inventory` and the placement scan, follows `q`/`Q`/`cm`/`Do` through `edit/stream.rs`, and refuses a region over two images naming both, a rotated placement, a form, an inline image, a soft mask or an undecodable filter. Decodes 8-bit DeviceGray/RGB samples, clears the mapped pixel rows, re-encodes with `pdf/zlib.rs` under the **same object id** so placement and other pages are unchanged, then re-reads the new stream to prove every cleared pixel is zero. `IMAGE_REDACTION_LIMITATION` states that the pixel grid is kept and undecodable filters are refused. |
| `src/redact_candidates.rs` | FR-101's candidate detection. Matches 16-digit NIK runs, constrained email addresses and 13-19 digit Luhn-passing card numbers over one `TextLine`'s character vector, treating spaces and hyphens as grouping separators so a printed card number is one candidate. Each match's glyph boxes become the proposed rectangle. A 16-digit run is one candidate, NIK taking precedence over card when both kinds are requested. `scan` reports pages with no text layer instead of failing them, and `select` resolves confirmed ids with named refusals for an empty, duplicated or unknown set. It proposes only: confirmed boxes become `RedactionSpec` values and use FR-99's remover and proof. `CANDIDATE_LIMITATION` states that nothing is redacted without confirmation. |
| `src/search.rs` | `Query`, `Hit`, `HitRange`, case folding, phrase matching over `TextLine` data, snippet extraction. Pure functions over extracted text: no pdfium, no index, no persistence. |
| `src/platform.rs` | The one module that starts an OS utility for pixels: capture, clipboard image, scanner list and one-page scan. Writes a caller-owned scratch PNG and returns; it decodes nothing and writes no PDF. Uses `std::process::Command` only, adds no dependency and uses no `unsafe`. Every refusal names the utility and the saved-PNG fallback; a missing utility is never reported as an empty scanner list. `PLATFORM_LIMITATION` is the one sentence both surfaces print. |
| `src/scan/mod.rs` | FR-110's device list and one-page scan. `list_devices` calls `platform::scan_devices`; `scan_page` calls `platform::scan_page_png`, decodes the scratch PNG through `InputImage`, checks raster consistency and deletes the scratch on every path. `platform_api()` names WIA, ImageKit or SANE; neither this module nor any backend writes a PDF. `write_scanned` calls `images_to_pdf` only. |

**`spell/` — spelling, from a user-imported pack**

| File | Responsibility |
|---|---|
| `src/spell/mod.rs` | `Dictionary`, `Misspelling`, `contains`, `check`, `words`. Tokenisation that reports byte offsets and treats an apostrophe or hyphen as part of a word only when a letter follows it; the `is_standalone` / `can_be_stem` split, because a `NEEDAFFIX` stem may take affixes and may not stand alone; the lowercase fallback that keeps a sentence-initial capital from being a misspelling. `check_document` checks extracted page text through `TextProvider` and annotation bodies through `annot::all_contents` with the same dictionary. Never corrects anything: it reports positions. |
| `src/spell/hunspell.rs` | The `.aff` and `.dic` readers: `Condition` (literal, `.`, bracketed class), `AffixRule`, `ParsedAff`, `parse_aff`, `parse_dic`, and the three flag modes. A pack that is not UTF-8 is refused with its encoding named, because decoding one on a guess turns every accented word into a misspelling. |
| `src/spell/suggest.rs` | The pack's `REP` table first, then distance-one candidates, bounded by `MAX_CANDIDATE_CHECKS`; every suggestion is re-checked against the same tables that produced the misspelling, so it can never offer a word the checker would reject. |


**`pdf/` — the lopdf layer**

| File | Responsibility |
|---|---|
| `src/pdf/mod.rs` | Module wiring and the shared `PdfCtx` (document + resolved page id map) |
| `src/pdf/objects.rs` | **The single wrapper over every lopdf call.** Typed getters/setters: `dict_get`, `get_name`, `get_int`, `get_array`, `as_stream`, `make_stream`, `add_object`, `ref_of`, `set_ref`. If a lopdf signature differs, exactly this file changes. |
| `src/pdf/load.rs` | `Document::load` with password, header sniff, page-tree walk, `DocInfo` assembly, damaged-input tolerance |
| `src/pdf/inherit.rs` | `/Parent`-chain resolution of `/Resources`, `/MediaBox`, `/CropBox`, `/Rotate`, `/UserUnit` |
| `src/pdf/graft.rs` | The graft engine: per-page-entry fresh remap, `/Parent` skipped, inherited attributes materialised, `/Rotate` folded, `/Annots` copied with `/P` and `/Parent` **remapped rather than stripped** and no annotation dropped. An annotation-to-annotation link keeps its target when the target is an annotation of the same page, is corrected when it names the page itself, and is dropped only when the target is on another page that is not being copied — the one case where there is no correct target (`DEVIATIONS.md` T-03g). Catalog `/Outlines` `/Names` `/PageLabels` carried with the same remap |
| `src/pdf/metadata.rs` | Info-dict read and write; `/Keywords` string↔array; `/Producer` preserved, never overwritten |
| `src/pdf/compress.rs` | Lossless: `Document::compress`, own object-prune pass, unreferenced-stream removal, no-op guard |
| `src/pdf/atomic.rs` | Temp-in-destination-dir → fsync → rename; collision policy `Replace`/`Skip`/`KeepBoth`; cleanup on cancel; returns the *actual* written path (QA-03) |
| `src/pdf/append.rs` | `append_to_page` and `prepend_to_page`: grow a page's `/Contents` without rewriting what it already draws. Handles no entry, one reference, an inline array and a reference to an array; refuses a `/Contents` that is none of those, naming the page. Empty content adds no object. |
| `src/pdf/content.rs` | Content-stream builder: `q`/`Q`, `cm`, `rg`/`RG`, `gs`, `BT`/`ET`, `Tf`, `Tm`, `Tj`, `TJ`, `Tr`, `m`/`l`/`c`/`h`, `f`/`S`/`B`, `Do`, the one number formatter and `show_codes` for the two-byte CIDs of an embedded face. It builds a stream; appending it to a page's `/Contents` without touching the existing streams is the write path's job, so this file never sees a document. |
| `src/pdf/resources.rs` | The one Helvetica font dictionary and the one `/ExtGState` alpha dictionary shared by generated annotation and overlay streams. Writers cache the object ids; the dictionaries themselves have one definition. |
| `src/pdf/xobject.rs` | Image XObjects: JPEG bytes passed through with `/DCTDecode`, with size and component count read from its SOF marker; grayscale and RGB accepted, other colour spaces and other image formats refused. `raster_objects` is the one RGBA-to-PDF encoder: an RGB image plus an alpha `/SMask`, used by raster import and quick sign. PNG is decoded to 8-bit RGB and alpha planes by `decode_png`; `InputImage::to_raster` converts those planes into the RGBA8 `RasterImage` the pixel import path takes and refuses a JPEG, which is stored passthrough and never decoded. Form XObject construction lives in `overlay/write.rs`. |
| `src/pdf/zlib.rs` | The one zlib writer: stored DEFLATE blocks and Adler-32, for image samples this product creates. A writer only; reading a PNG's IDAT is the codec's job and is not duplicated here. |
| `src/pdf/fonts.rs` | Base-14 Helvetica resource object, WinAnsiEncoding, and the Helvetica advance-width table (256 entries) used for centring and wrapping |
| `src/pdf/images.rs` | FR-90's `images_to_pdf`: one entry point from `RasterImage` values to a PDF. It builds one intermediate source, pins it, and calls `write_document`, so screenshot, scanner and clipboard rasters do not add a second PDF writer. DPI page sizing and raster encoding are here and in `xobject::raster_objects`. `IMAGE_PDF_LIMITATION` is the single sentence the CLI reports for `convert --image` (FR-62), which reaches this function through `InputImage::to_raster`. |
| `src/pdf/sign.rs` | FR-105's certificate signature writer. `reserve` places the `/Sig` field and its fixed `/Contents` hole, `apply` fills the hole after the byte range is stable, and `verify` reports digest match and signer identity without claiming trust. `spec_from_pkcs12` is the one constructor shared by the GUI and the CLI, so neither surface depends directly on `libellus-sign`. |

**`annot/` — annotations**

| File | Responsibility |
|---|---|
| `src/annot/mod.rs` | Re-exports; the `libellus:` `/NM` prefix constant and its parse/format |
| `src/annot/model.rs` | `Annotation`, `AnnotationId`, `AnnotKind`, `InkStroke`, `Quadding`, `NoteIcon`; all geometry in unrotated page space. The colour type is `crate::color::Rgb`, not owned here. |
| `src/annot/quad.rs` | The four-corner form and its ordering: `PdfQuad`, the `/QuadPoints` array order (upper-left first), `/Rect` from quads, one quad per line box. Capture is **not** here: display→page is `PageTransform::rect_to_pdf`, and a second function for that mapping is the defect `geom` exists to prevent. |
| `src/annot/ap.rs` | Appearance-stream generation for every subtype the model has; `/BBox` from `/Rect`; the single `cm` that maps page space into appearance space; the resource names (`/F1`, `/GS0`) the writer must declare, reported as `needs_font` / `needs_alpha`. Centred and right-aligned free text is refused until the Helvetica advance-width table exists. `/BM` is not emitted. |
| `src/annot/store.rs` | Full annotation payloads keyed by serial, outside `DocumentModel`. `next_id_after` is the one serial allocator, so a new mark cannot reuse an imported or broken `/NM`; `iter` exposes stored marks in serial order so the app can derive removals from the plan/store difference. The plan's footprints stay cheap for undo; a write resolves each footprint through this store and refuses one it cannot find. |
| `src/annot/write.rs` | Attach annotations to a grafted page: an appearance Form XObject (with a transparency group when translucent), an annotation dictionary with `/Rect`, `/P`, `/AP`, `/NM` and the subtype's own keys, and an entry appended to the page's existing `/Annots`. One shared Helvetica object per writer. An existing entry with one of the written `/NM` serials is replaced, so a reopened mark is not duplicated on the next save. `remove_nms` strips named Libellus entries before writing and never matches a foreign annotation. |
| `src/annot/import.rs` | On open: adopt `libellus:`-prefixed annotations from a parsed source into the plan's footprints and the side store. Six subtypes round-trip; foreign marks stay where the graft put them, and a mark with our prefix that cannot be parsed is counted as skipped rather than deleted. `all_contents` separately lists every annotation body with text, including foreign comments, for spell check. The `/NM` serial, not array position, is the identity. |

**`overlay/` — watermark, page numbers, crop**

| File | Responsibility |
|---|---|
| `src/overlay/mod.rs` | `OverlaySpec`, `PageSelection`, `Anchor` (including `Anchor::ALL`), `Placement`, `PageContext` and `render`, which turns one spec and one page into a stream or `None` |
| `src/overlay/job.rs` | The one `WatermarkJobSpec` and `WatermarkContent` shared by CLI, batch and GUI, with their defaults and one `validate()`. Header/footer and Bates take their font defaults from the renderer modules that own them. |
| `src/overlay/watermark.rs` | Diagonal / horizontal / tiled layout maths, `Tm` construction, `/ExtGState` alpha, WinAnsi text emission |
| `src/overlay/pagenum.rs` | Nine-anchor placement resolved through `PageTransform` using the **written** rotation, format strings, `start_at` offset, `skip_first` |
| `src/overlay/write.rs` | Wraps a rendered stream in a Form XObject whose resources it owns, registers a collision-free `/LibellusOverlay<n>` on the page, and appends the `Do` invocation without rewriting existing content. `/BBox` is normalised to `[0 0 w h]` and a non-zero crop origin is carried once in `/Matrix`. Image stamps are refused until an image object is supplied. The page-resource and free-name helpers are shared with backgrounds. |
| `src/background.rs` | `BackgroundSpec` and `BackgroundWriter`: a solid fill or a JPEG image prepended to a page's `/Contents` through `pdf::append::prepend_to_page`. A JPEG becomes a collision-free `/LibellusBackground<n>` image XObject; a full-page opaque rectangle in the source can still cover it, and the surface says so before applying. |
| `src/crop.rs` | `CropRequest` (raw: absolute rect, margins from each media-box edge, or whole page) and `CropSpec` (validated against a page); normalised rect ↔ `/CropBox` in page space. Margins keep the dialog from guessing a media-box origin. The write path writes `/CropBox` only: no `/MediaBox` update and no annotation-dropping option |
| `src/media.rs` | Inventory of `/RichMedia`, `/Movie`, `/Sound`, `/Screen` annotations and `/3D` streams reached from a `3D` annotation. Each item carries its page, subtype, rectangle and the label `(not rendered here)`; the graft copies the nested dictionaries unchanged, and no codec is loaded. |
| `src/layers.rs` | `/OCProperties` inventory and layer-state writer: lists `/OCGs` with `/D /OFF` state, adds or removes references in `/D /OFF`, and registers each changed name in selected pages' `/Resources /Properties`. Decoded content is only scanned to report pages with no `/OC` operator; it is never rewritten. |
| `src/sign.rs` | Quick sign (FR-91): decode an 8-bit RGBA PNG or pass a JPEG through, write the image with an `/SMask` when it has alpha, and append one Form XObject carrying the image and one name/date `Tj`. Not a `/Sig` and no certificate claim; the caption date comes from the caller, never from a clock in core. |
| `src/print.rs` | Print imposition (FR-87): sheet sizes, N-up grid, booklet order, crop marks and a preflight gate. Copies each selected page's content into a Form XObject and replaces `/Pages` with sheet pages, all through `write_document`. No printer driver; annotations are not painted on the sheet and the report says so. Uses `ImpositionTransform` and no local matrix arithmetic. |
| `src/pptx.rs` | PPTX export (FR-86): one full-bleed raster per slide, encoded as PNG and stored through the shared `zip.rs` writer. No archive dependency and no text box. Takes `RasterImage` values from the renderer seam and returns an OPC package; `TEXT_NOT_EDITABLE` is the single limitation sentence. A second raster size is reported and stretched to the first slide's presentation size. |
| `src/docx.rs` | DOCX export (FR-95): builds WordprocessingML from `Vec<Vec<Block>>` supplied by the caller, one paragraph per FR-92 line in reading order and one page break between selected pages. It never clusters lines and never reads a PDF, so it cannot disagree with `layout.rs`. XML markup characters are escaped and XML-forbidden controls are dropped. Uses the same `zip.rs` as PPTX and prints `LAYOUT_NOT_RECONSTRUCTED` by value. |
| `src/table.rs` | FR-96 detection over FR-92 blocks. A column is a cluster of block left edges within a fixed tolerance; a row is blocks whose vertical ranges overlap by at least half the shorter box. A row needs two distinct columns before it is proposed, so a lone paragraph is not turned into a one-cell table. Reports proposed tables, rows, columns and untabulated blocks; `TABLE_DETECTION_LIMITATION` says it is a suggestion and claims no accuracy. Never groups characters into lines. |
| `src/xlsx.rs` | FR-96 workbook writer over `TableExtract`: one sheet per selected page, one row per proposed table row, inline-string cells with A1-style references past Z. Uses the shared `zip.rs` and `xml.rs`; no shared-string table can go stale when one sheet changes. |
| `src/xml.rs` | The one XML text escaper for generated Office packages. Escapes the five markup characters and drops XML-forbidden controls, so DOCX and XLSX cannot disagree on what an extracted character becomes. |
| `src/zip.rs` | The one uncompressed ZIP writer for OPC packages, shared by FR-86, FR-95 and FR-96. Fixed DOS timestamp and stored entries keep identical input byte-identical; a second archive writer would disagree on entry layout or CRC handling. |

**`convert/` — conversion**

| File | Responsibility |
|---|---|
| `src/convert/mod.rs` | `ExportPlan`, `ExportItem`, output filename generation, batch driver with progress and cancel |
| `src/convert/to_image.rs` | PDF→PNG/JPG: per page, take `&dyn PageRasterizer`, encode via `image`; DPI and page selection |
| `src/convert/images_to_pdf.rs` | Retired: the entry point now lives in `src/pdf/images.rs`, because an imported raster must reach `write_document` like every other PDF write. No `convert/` directory exists in this build; other conversion rows remain planned. |
| `src/convert/to_text.rs` | PDF→text and PDF→Markdown: take `&dyn TextProvider`, line grouping by baseline band, page separators, no invented headings |

**`ocr/` — unconditional seam, local packs, honest stub**

| File | Responsibility |
|---|---|
| `src/ocr/mod.rs` | Module wiring and the shared `RecognisedWord`, `words_from_lines` and `OCR_LIMITATION`. It does not own a renderer or a writer. |
| `src/ocr/engine.rs` | The one `OcrEngine` trait, pack-backed `StubOcrEngine`, `load_for_language`, `OCR_ENGINE_LIMITATION` and `RECOGNITION_UNAVAILABLE`. A local pack is validated before pixels are read; with no pixel recogniser linked the stub refuses rather than inventing words. A real engine replaces this impl only. |
| `src/ocr/text_layer.rs` | The page loop: rasterise one page, flatten engine lines into word boxes, drop non-finite or zero-area boxes, emit `Phase::Recognising` progress with the supplied `JobId`, and check cancellation at page boundaries. `pages_without_text` supplies the default page set. |
| `src/ocr/pack.rs` | Ordered local-pack resolution (`--pack` root, then default roots) with every searched path named on refusal. No bundled model and no download path. |
| `src/ocr/fontfit.rs` | Fits a substitute face's metrics to word boxes and writes render-mode-3 `Tr 3` text through `Materialisation.ocr_layers`; `--show-layer` writes mode 0 for visual checking. Deviations over the tolerance are reported, not hidden. |
| `src/ocr/detect.rs` | FR-107 language suggestion from characters already in the page. Evidence and script counts are reported; a tie or no evidence is `ambiguous`, never a guess. |

**`pdf/save.rs` — the one write path**

| File | Responsibility |
|---|---|
| `src/pdf/save.rs` | `write_document(model, store, dest, policy, cancel, progress, materialisation)` is the one function that decides what reaches disk. The numbered steps — fingerprint verification, both cancellation checks, annotation containment, sanitise, serialise and the single `atomic::write` — are in §4, which is the authority for their order and is not duplicated here; encryption is a step inside `serialise`, not a second writer. Save, save-a-copy, extract, merge and split all call this. It lives inside the `pdf/` layer because it depends entirely on `pdf::objects`, `pdf::atomic`, `pdf::metadata` and `pdf::graft`, and `pdf/mod.rs` declares it; moving it would be a five-file refactor of the single write path with no compiler to check the result (`DEVIATIONS.md` T-03f). |

**Tests — 3 files**

| File | Responsibility |
|---|---|
| `tests/plan_ops.rs` | Plan operations: identity after reorder, rotation normalisation, duplicate and delete rules, and undo behaviour |
| `tests/graft.rs` | Grafted output structure, rewritten object ids, preserved annotations and the double-save rotation regression |
| `tests/annot_quad.rs` | `PageTransform` over rotations and corners, `/Rect` normalisation and `/QuadPoints` ordering |

There is no `tests/support/` directory and no `tests/annot_write.rs`,
`tests/overlay_ops.rs` or `tests/convert.rs` in this build. Their assertions
live as inline `#[cfg(test)]` modules beside the modules they cover, so a
reader following those paths is looking for files that do not exist.

**Phase additions from `PLAN.md` T-37…T-50**

| File | Responsibility |
|---|---|
| `src/pdf/sanitise.rs` | Remove `/Metadata`, unset Info fields, `/Names /JavaScript`, `/EmbeddedFiles` and off `/OCProperties` entries; called from `write_document` after metadata and immediately before `serialise` (T-38) |
| `src/pdf/encrypt.rs` | Fallback AES-256 path when `lopdf` has no encryption state: takes the `Document`, not the bytes, and returns bytes for `serialise` (T-45) |
| `src/pdf/repair.rs` | Rebuild a damaged cross-reference table and page tree, drop unparsable objects, report what was rebuilt; never reconstructs content streams (T-45) |
| `src/pdf/outline.rs` | Create, edit, delete and nest `/Outlines` entries and remap their destinations across a page reorder (T-41) |
| `src/pdf/link.rs` | Link annotations: internal `/Dest` to a page in this document, external `/A << /S /URI … >>` (T-41) |
| `src/annot/scan.rs` | The one `/Annots` scan shared by `inspect --content`/annotation reporting, `annot --list` (FR-49) and `annot --summary` (FR-50): reads every entry a page carries, ours or foreign, caps at `limits::MAX_ANNOTS_PER_PAGE`, and reports `total` and `truncated` |
| `src/annot/summary.rs` | Comment records for author, page, date, body and resolved state; `SortKey::{Page, Author, Date}`, `sort`, `filter_author` and `filter_resolved` for the comment panel and `annot --summary` (T-39, FR-50) |
| `src/overlay/template.rs` | The one `{page}`, `{page:N}`, `{total}` and `{date}` token formatter shared by page numbers and header/footer slots; unknown tokens are refused rather than printed literally |
| `src/overlay/stamp.rs` | Dynamic and custom image stamps through the nine-anchor placement shared with watermarks (T-40): `StampKind::{Approved, Draft, Custom}` and `format_stamp` with the fixed `YYYY-MM-DD` date |
| `src/overlay/bates.rs` | Bates prefix, suffix, fixed width (`MAX_BATES_WIDTH`), start value and a counter owned by the batch rather than each file (`advance_past` continues across files) (T-40) |
| `src/overlay/header_footer.rs` | Three header and three footer slots (left, centre, right) with a millimetre margin and the shared template formatter, rendered per page (FR-53) |
| `src/export/job.rs` | The one outer export selector (`ExportFormat`), shared `ExportSpec`/`ExportFile`/`PreparedExport` and `prepare` over `TextProvider` + `PageRasterizer`. It reuses the format writers already in core; only the JPEG *file* encoder is new, and PDF JPEG import remains `/DCTDecode` passthrough. The render worker encodes here and the job worker writes the prepared bytes through `pdf::atomic::write`, so no UI code constructs a renderer and no second writer appears (T-42, T-43). |
| `src/export/tiff.rs` | FR-60's baseline TIFF encoder: little-endian, uncompressed RGB, one IFD per page, alpha flattened onto white. Hand-written because the `image` crate is not a dependency (`DEVIATIONS.md` V26). `convert --format tiff` and `batch --job convert --format tiff` call it; `TIFF_LIMITATION` is the one sentence they report. |
| `src/import/blank.rs` | Blank documents at a named standard page size (T-43) |
| `src/import/portfolio.rs` | `/Names /EmbeddedFiles` attach, list and byte-exact extract (T-43) |
| `src/compare/text.rs` | Per-page text diff between two versions (T-46) |
| `src/compare/pixels.rs` | Rendered-pixel difference at a stated DPI over one `PageRasterizer` (T-46) |
| `src/preflight.rs` | ICC/OutputIntent, font-embedding and image-DPI findings with page, category and severity (T-46) |
| `src/split.rs` | The one page-range grammar, `PageRange` and `parse_ranges`; ascending non-overlapping 1-based inclusive ranges with a gap allowed. The CLI's `cmd::parse_ranges` converts this module's error into a CLI usage failure, so the Tools dialog and the CLI cannot disagree about what a range list means. `SPLIT_LIMITATION` is the one sentence both surfaces print; size and bookmark boundary planning also live here (T-37). |
| `src/ai/mod.rs` | `PageText`, `AiRefusal` and `AI_LIMITATION`; no socket, no download, no prompt sent anywhere (T-49) |
| `src/ai/pack.rs` | Local pack discovery from caller roots / `default_roots()`, `pack.json` manifest, `ModelPack` and `LanguagePair` (FR-78, FR-79, FR-114) |
| `src/ai/summarize.rs` | Extractive, page-cited summaries with a sentence cap; no generated text (FR-78) |
| `src/ai/ask.rs` | Scores sentences from supplied text by shared question terms and cites the pages they came from (FR-79) |
| `src/ai/translate.rs` | `TranslationBackend` seam, `LexiconBackend::from_pack`, and page-cited reports; a pack without a lexicon refuses rather than guessing (FR-114) |

`ai/prompt.rs`, `ai/summary.rs` and `ai/qa.rs` were planned names and do not
exist. The five rows above are the files in the tree.
| `src/export/text.rs` | Shared text body for txt, RTF and HTML export so the three cannot drift (T-42) |

### 2.3 `crates/libellus-render`

| File | Responsibility |
|---|---|
| `crates/libellus-render/Cargo.toml` | Declares `libellus-core` and `pdfium-render`, both through `[workspace.dependencies]`. **T-32** binds the library; the earlier plan's T-06 binding task was never written against this crate. The Rust binding compiles on a machine with no pdfium binary because the native library is located at runtime, not linked — so the CLI's declared `libellus-render` dependency (§2.5) and the app's (§2.4) still compile without one, and a missing library is an application state rather than a build failure. **No `log`:** failure reasons are returned as `libellus_core::message::RenderUnavailableReason` values, including `LibraryMissing { searched, hint }`, which carries the diagnostic as data; the logger belongs to the binary (§2.4, **T-08**). No `thiserror`: there is no error-derive type in this crate (`DEVIATIONS.md` V18). |
| `src/lib.rs` | Re-exports exactly four names: `Renderer`, `libellus_core::message::RenderUnavailableReason` and the core traits `PageRasterizer` and `TextProvider`. The bound handle `PdfiumLibrary` is crate-private in `library.rs`, not a public type from here. The crate's `unsafe` is confined to `library.rs`. |
| `src/library.rs` | **The only `unsafe` boundary.** Locates and binds the pdfium dynamic library in the ADR-14 order, distinguishes missing from incompatible, and returns `RenderUnavailableReason::{LibraryMissing, Incompatible}` from `libellus-core`. `PdfiumLibrary` is a crate-private `Arc<Pdfium>` wrapper; nothing else in the workspace touches a raw handle. |
| `src/doc.rs` | `DocumentCache`, not `RenderDoc`: parses caller-supplied bytes once under a `SourceKey`, with an optional password, and never opens a file itself. Bounded by `limits::DOCUMENT_LRU_SIZE` from core, with least-recently-used eviction and an explicit close for the close-source path. |
| `src/raster.rs` | `impl PageRasterizer for Renderer`: `page_count`, `page_box` and `rasterize`. **`RasterImage` is defined in `libellus-core/src/traits.rs`, not here.** The BGRA→RGBA conversion and the row-stride check live in this file's `to_rgba8`, in one place. |
| `src/text.rs` | `impl TextProvider for Renderer`. **`TextLine` and `TextChar` are defined in `libellus-core/src/traits.rs`, not here.** Characters are copied into unrotated page space in points, then grouped into lines by baseline band; there is no per-document line cache. Font name and unscaled font size are carried on each `TextChar` for FR-92; the pdfium accessors are `[VERIFY]` entries. |
| `src/geometry.rs` | Pure numeric conversion from a measured page box to core's `PageBox`; it names no pdfium type. `/UserUnit` other than 1 is refused, and a source's declared rotation is normalised through `Rotation::from_degrees` — the one normaliser in the workspace — rather than local arithmetic. |
| `src/adapter.rs` | `Renderer` owns the bound library and the document cache and is constructed on the render thread. This module names no pdfium type; the two trait implementations are in `raster.rs` and `text.rs`, so an API mismatch stays in the four pdfium-facing files. |
| `src/VERIFY.md` | The crate's own register of pdfium API assumptions and their fallbacks, resolved against the version `Cargo.lock` pins. It names `library.rs`, `doc.rs`, `raster.rs` and `text.rs` as the four files a mismatch may change. |
| `tests/library_probe.rs` | Owed by T-32a and `#[ignore]`d: reports whether a pdfium library was found and its version without failing the build on a machine with none. |

### 2.4 `crates/libellus-app`

| File | Responsibility |
|---|---|
| `crates/libellus-app/Cargo.toml` | The manifest declares `eframe`, `egui`, `libellus-core`, `libellus-render`, `libellus-net`, `serde` and `serde_json`, plus wasm-only bindings. There is **no** `rfd`, `dark-light`, `lru`, `crossbeam-channel`, `log` or `env_logger`: Open is a path field, `System` theme resolves to dark, the cache is `TextureCache`, and channels are `std::sync::mpsc`. The planned dependency row is recorded here rather than left claiming packages the build does not carry. |
| `src/main.rs` | `eframe::run_native`; installs the panic hook that writes to `stderr` and shows a dialog rather than a silent abort; **never touches pdfium** |
| `src/app.rs` | `LibellusApp`: the `eframe::App` impl, the event drain, the modal stack, the mode switch, the per-frame ordering (input → state → jobs → paint) |
| `src/theme.rs` | `Theme` with the exact token constants from `src/styles/tokens.css`, `SPACE_1..7`, `RADIUS_CONTROL/PANEL`, `HAIRLINE`, `apply(ctx)` for egui visuals, reduced-motion flag |
| `src/format.rs` | UI-side formatting that needs the locale-free rules: right-aligned tabular columns, kbd labels, shortcut strings, relative time and the app's own `today_iso()` for a blank overlay date. Core still reads no clock. |
| `src/a11y.rs` | AccessKit labels and roles per widget, focus order table, `labelled_by` wiring, the focus-ring painter |
| `src/render/mod.rs` | Module wiring and the shared `Channels` struct |
| `src/render/texture_cache.rs` | The LRU of 5 `TextureHandle`s, DPI buckets, per-page generation counters, eviction (§6) |
| `src/render/render_thread.rs` | The render thread: binds `Renderer` on the first command, owns the source pin used for pdfium, streams raster/text/search replies, and echoes generations. Request coalescing is `TextureCache`'s job; a caught panic in this worker is not wired yet. |
| `src/render/job_thread.rs` | The job thread: owns nothing persistent, runs save and split jobs through `pdf::save::write_document`, stamps progress with the UI-owned `JobId`, and always ends with `JobDone`, including on cancel. Split validates every segment and filename before creating the destination folder. |
| `src/render/visible.rs` | Visible-page computation from the scroll offset, fast-scroll vs settled resolution, the 150 ms idle timer state machine |
| `src/render/viewer_state.rs` | App-side viewer runtime: uploaded `TextureHandle`s, a separate 64-slot Organize thumbnail cache, the visible set, and per-page failure badges. GPU resources stay out of `AppState`. |
| `src/state/mod.rs` | `AppState` aggregate and the single mutable borrow discipline. Owns the one running job, staged crops, staged document edits, and the send queue; stages markup from both the typed form and a page drag as one plan commit plus a side-store mark; converts drags through `PageTransform` into rectangles or ink strokes; stages all baked marks from the shared `WatermarkJobSpec` and core overlay/background/signature specs; stages layer, bookmark, link, field, redaction and certificate-signature instructions as writer input rather than plan edits; reads their inventories through core over pinned source bytes; builds merge plans from pinned inputs and queues split, compression, metadata and sanitise jobs through `SaveWith` or `SplitToDir`; derives deleted serials from the plan/store difference at save time; applies `Progress`/`JobDone`; adopts the written path on a successful write-back; and clears staged crops, baked marks and document edits only after that success. It also owns capture, clipboard and scanner input: each writes a scratch PNG through core, queues one `ImagesToPdf` job, and records the PNG by job id so `JobDone` deletes it on success, failure or cancel. A merge job has no tab, which is why the running job's tab is optional. It also owns the assistant: it discovers local packs, extracts output-page text with output page numbers, dispatches summarise, ask and translate through core, and shows a missing pack's import action as the refusal. |
| `src/state/session.rs` | Open sessions, active id, `DocumentModel` + `History`, every mutation routed through one `commit()` |
| `src/state/prefs.rs` | `settings.json` load/store, debounced 500 ms, atomic write, corrupt-file fallback |
| `src/state/recents.rs` | Recent list ≤ 12, missing-file detection, remove, clear, reveal |
| `src/state/jobs.rs` | The job slot: current job, progress, cancel token, last outcome, the 8 s undo toast |
| `src/state/ui.rs` | Theme override, rail/inspector visibility, mode, modal stack, palette state, last refusal, the Save/Crop/Annotate/Overlay/Tools/Import/Capture/Scan/Print/Preflight/Compare/Document-tools form values, the scanner list from the last successful refresh, comment sort/filter and inline-edit fields, the markup drawing flag and its one in-progress capture, the visible job progress, and `AssistantForm` with its operation, pack directory, loaded targets and report. `DocumentToolsForm` keeps the certificate password out of its `Debug` output. |
| `src/state/selection.rs` | Planned, not created. Page selection lives in `ui/tabs.rs` because it must follow a tab's undo and close lifecycle; annotation selection is not built yet. |
| `src/state/search.rs` | Find bar state, query, case toggle, streaming hit accumulation, current-hit index, cancel of an in-flight search pass |
| `src/ui/mod.rs` | Screen routing: Home ↔ Workspace, overlay mounts |
| `src/ui/paint/mod.rs` | Painting helpers: `hairline`, `focus_ring`, `panel`, `overlay_panel` |
| `src/ui/paint/icons.rs` | `Icon` enum and `glyph(painter, icon, rect, color)` — 16 px grid, 1.5 px stroke, `Shape::Path` and `line_segment` only. 40 glyphs. |
| `src/ui/paint/widgets.rs` | `button`, `icon_button`, `text_field`, `kbd`, `badge`, `checkbox`, `progress_line`, `toast`, `field_row`, `segmented` — the only place a control is drawn |
| `src/ui/paint/hairline.rs` | The 1 px line primitive that respects the pixel grid at any DPI |
| `src/ui/shell.rs` | Tab strip, 44 px toolbar, 24 px status bar, and the two side panels around the viewer. The toolbar includes Capture, Scan, Document tools, Assistant and Cloud and services alongside Import and Tools; the right panel routes to the comment panel in Comments mode; the status bar's job slot shows the current phase and Cancel; the FR-88 labels live in the inspector, not the shell. |
| `src/ui/tabs.rs` | The tab strip (PRD v1.0 R-35, carried over by PRD v1.1 §1): one tab per open `DocumentModel`, per-tab dirty dot, close with the per-tab save prompt, `Mod+Tab` / `Mod+Shift+Tab` cycling, drag reorder, overflow into a menu. A tab also stores the core's FR-88 multimedia inventory, the source Info dictionary for the metadata editor, its page selection keyed by `Uid` with an anchor for shift-click ranges, the side annotation store, the one scan's comments and the serial floor. Staged baked marks are keyed by the plan's history cursor, so Undo/Redo hide and restore them without a second history. The identities are pruned after an edit so a deleted page cannot stay selected. |
| `src/ui/home.rs` | Wordmark, Open, Merge, Compare, Scan, Cloud and services, live drop block, clickable recent list, footer strip. All five entry buttons resolve through the registry; Compare, Scan and Cloud and services join Open and Merge because none needs an open document. A dropped file goes through the same `queue_open` as a typed path. |
| `src/ui/viewer.rs` | Continuous centred column with the visible set, source-indexed page boxes, composed display rotation, zoom ladder, staged-mark footprints mapped through the one `PageTransform`, page drag capture through that transform, a drawing inspector with a real exit, and rail/inspector views of the active tab. The find bar mounts under the toolbar; its results appear in the inspector, and every highlight is mapped through the same `PageTransform` as a staged mark. |
| `src/ui/page_paint.rs` | One page: `#FFFFFF` surface, texture blit, rendering placeholder, a per-page failure badge with the cause and next action, staged mark outlines over the raster, and the active drag drawn in display points |
| `src/ui/text_layer.rs` | Extracted text with egui's native drag-selection and copy, page navigation, and the scanned-page/OCR empty state. Search has its own result list and page highlights in `viewer.rs`; this panel does not hit-test characters. |
| `src/ui/rail.rs` | 240/56 px rail; Pages (lazy thumbnails, cap 2 in flight), Outline (disabled with reason), Search results |
| `src/ui/inspector.rs` | 320 px right panel: Document and Page tabs, read-only values, "Edit metadata" link |
| `src/ui/organize.rs` | Fixed-tile grid over the shared plan rows, click / shift-click / Ctrl-click selection, thumbnail cache requests, and a registry-driven batch bar. Reorder is through Move left / Move right and Reverse; drag insertion is not wired. |
| `src/ui/dialogs/mod.rs` | The modal shell: title, one-line scope, body, footer, Escape policy, focus return. The focus trap is not wired yet and `ACCESSIBILITY.md` records it. |
| `src/ui/dialogs/open.rs` | Path-based Open dialog: typed path or recent file, no native picker dependency, validation of existence and file-ness before `Command::Open` |
| `src/ui/dialogs/save.rs` | Save / Save a copy in one dialog: typed destination, the core's three collision policies, staged-crop notice, and one queue call to `write_document`. A successful write-back adopts the path the worker actually wrote. |
| `src/ui/dialogs/confirm.rs` | One confirmation dialog for every guarded action; names the file in the body |
| `src/ui/dialogs/tools.rs` | One dialog hosting Merge, Split, Compress, Metadata and Sanitise. Merge pins every input before queuing; the other four seed from the active tab and queue one write job. Each tool prints the core's own limitation sentence and keeps a refusal until the form changes. |
| `src/ui/dialogs/merge.rs` | Retired: the ordered input list lives in `ui/dialogs/tools.rs`. Page counts are read from pinned sources before the job is queued. |
| `src/ui/dialogs/split.rs` | Retired: range input and validation live in `ui/dialogs/tools.rs` through `core::split::parse_ranges`; per-file results arrive through `JobDone`. |
| `src/ui/dialogs/compress.rs` | Retired: preset, quality and destination live in `ui/dialogs/tools.rs`; the pass runs inside `Materialisation.compress`. |
| `src/ui/dialogs/metadata.rs` | Retired: the two-column form lives in `ui/dialogs/tools.rs`, with the source Info dictionary read at open and untouched fields left out of the draft. |
| `src/ui/dialogs/annotate.rs` | Markup form for all six core kinds: 1-based page list, colour, opacity, optional centred placement, explicit unrotated rectangle, author and body. Typed placement stages the mark; "Draw on page" leaves the dialog with the selected tool active for pointer capture; Save writes both routes. |
| `src/ui/dialogs/overlay.rs` | One dialog for all eight baked-mark kinds: text and image watermarks, dynamic stamps, six header/footer slots, Bates numbering, page numbers, page backgrounds and quick signatures. It stages core specs only, shows the nine-anchor grid as an ordered list, reads the shared permanence sentence, and sends every kind through the one write path. |
| `src/ui/dialogs/convert.rs` | One export dialog over core's `ExportFormat::ALL`: text/Markdown/RTF/HTML, PNG, JPEG, TIFF, DOCX, XLSX and PPTX. It collects pages, destination, DPI and JPEG quality, prints the format's own limitation, and queues one `ExportSpec`; it never rasterises or writes. The render worker encodes and the job worker writes the prepared bytes through `pdf::atomic::write`. Per-page export folders are created by that writer, not by the dialog (T-42). |
| `src/ui/dialogs/crop.rs` | Page list and four margin fields in PDF points, plus a Reset choice. Crops are staged, not written; Save carries them through `Materialisation.crops`. A structural Organize edit clears them because they are keyed by output index. The dialog states that crop is not redaction, and there is no "also set MediaBox" option. Drag handles arrive with Organize. |
| `src/ui/dialogs/ocr.rs` | Planned, not mounted. T-26/T-44 implemented the unconditional engine seam, page loop and CLI `--recognize`; there is no OCR `Modal` and no `JobKind::Ocr` arm in the app. When wired, it will use core pack resolution, `Phase::Recognising` progress, page-boundary cancellation and the shared `Tr 3` writer. This build exposes the three CLI modes instead. |
| `src/ui/dialogs/settings.rs` | Theme, reduced motion, the last successful save folder, OCR language-pack directory, shortcut sheet link. It states that this build has no folder picker. |
| `src/ui/dialogs/shortcuts.rs` | The shortcut reference, generated from `input/shortcuts.rs` |
| `src/ui/dialogs/capture.rs` | FR-90 capture handoff, mounted on `Modal::Capture`. Output path and DPI go to `AppState::queue_capture`, which calls `platform::capture_to_png` and queues one scratch PNG through `ImagesToPdf`. The dialog adds no encoder and no writer, and shows the platform's one limitation sentence. |
| `src/ui/palette.rs` | 640 px command palette, fuzzy filter, disabled-with-reason, arrow/Enter/Escape |
| `src/ui/file_dialog.rs` | Planned `rfd` wrappers, **not created**: Open and Save are typed-path dialogs (`ui/dialogs/open.rs`, `ui/dialogs/save.rs`), and no file-dialog crate is in the manifest. An image picker arrives with Import. |
| `src/ui/dropzone.rs` | Planned multi-file drop handler, **not created**: `ui/home.rs` handles one dropped file through `queue_open`; N-file merge drop arrives with the Merge dialog. |
| `src/ui/startup_error.rs` | The full-window failure panel: cause, the paths searched, the command to run. Used for pdfium and OCR-model failures. |
| `src/input/mod.rs` | Module wiring |
| `src/input/shortcuts.rs` | The single binding table: id, key spec, modifiers, platform `Mod`, human label, category |
| `src/input/commands.rs` | The command registry: id, label, category, availability predicate plus reason, run handler. Palette, toolbar, menus and shortcuts all resolve here. `Add markup`, `Watermark / stamp`, `Comments panel`, `Merge files`, `Split document`, `Compress`, `Edit metadata`, `Sanitise before sharing` and `Tools` are registered and enabled. `Find in document` is enabled with `Ctrl+F` and opens the streaming find bar. `Print` writes an imposed copy, `Preflight for offset` runs the read-only checks and `Compare files` is available without an open document. `Import image`, `Export` and `Export as image` are enabled and output-side commands read the copy permission. `Document tools` is enabled for an editable document. `Capture screen` and `Scan a page` are enabled without a document: both write a new PDF, and a missing utility is reported by the command with that utility's name. `Document assistant` opens the local assistant, and `Cloud and services` opens the read-only connector and service-client status surface without an open document. The registry has 52 ids and one row per id. |
| `src/input/keyboard.rs` | Dispatch, text-focus suppression, the Escape precedence chain (search → overlay → selection → mode), `Mod` resolution |
| `src/input/focus.rs` | Focus order, `next`/`prev`, focus return after a modal, the visible-focus decision |

**Phase additions from `PLAN.md` T-39…T-50**

| File | Responsibility |
|---|---|
| `src/ui/annotation_inspector.rs` | List every annotation on a page or in the document with type, author, colour, page and a jump; foreign ones read-only (T-39) |
| `src/ui/comment_panel.rs` | Sort the one annotation scan by page, author or date; filter by author and resolved state; edit a Libellus mark's author and text, resolve or reopen it, or stage it for deletion; show foreign marks as read only. Summary export remains a CLI surface. |
| `src/ui/dialogs/stamp.rs` | Dynamic, custom and Bates stamp configuration on the existing watermark placement path (T-40) |
| `src/ui/outline_editor.rs` | Create, edit, delete and nest bookmark entries, with the destination page named (T-41) |
| `src/ui/link_editor.rs` | Draw a link rectangle and choose an internal page or an external URI (T-41) |
| `src/ui/dialogs/sanitise.rs` | Retired: the four hazard choices and `SANITISE_LIMITATION` live in `ui/dialogs/tools.rs`, and the pass runs inside `Materialisation.sanitise` (T-38) |
| `src/ui/dialogs/compare.rs` | Mounted on `Modal::Compare`. Two typed paths go to `Command::Compare` on the render worker; the dialog never opens a PDF itself. It prints the one `Event::ComparePrepared` report — page counts, changed pages, text removals and additions, differing-pixel ratio — and the shared `COMPARE_LIMITATION`. A worker failure has no report, so its reason is routed to the dialog's own notice (T-46). |
| `src/ui/dialogs/document_tools.rs` | Mounted on `Modal::DocumentTools`. Six sections — layers, bookmarks, links, fields, redaction and certificate signing — stage one kind of writer instruction each. Inventory text is read through core from pinned source bytes; the dialog binds no renderer, opens no PDF and writes no file. Every staged value reaches disk only through `Materialisation` in the single write path, and the staged count is shown before Save. |
| `src/ui/dialogs/preflight.rs` | Mounted on `Modal::Preflight`. It collects the `offset` profile and an optional minimum image DPI, calls the same `preflight::run_with_options` the CLI uses on every pinned source, and prints core's findings, unavailable checks and limitation sentence. It binds no renderer and writes nothing (T-46). |
| `src/ui/dialogs/print.rs` | Mounted on `Modal::Print`. Sheet, orientation, N-up, booklet, marks, page range and output are resolved against core enums, then one `PrintJob` is queued through `Materialisation.print` on the single write path. The dialog says that the OS print dialog is the handoff and drives no printer (T-65). |
| `src/ui/dialogs/import.rs` | FR-62 image import, mounted on `Modal::Import`. The dialog collects a saved PNG, output path, DPI and collision choice and queues one `ImagesToPdf` job; the job thread decodes through `InputImage::to_raster` and calls `images_to_pdf`, the same entry point capture and scanner use. There are no dialog-local decode or write helpers. The clipboard button calls `platform::clipboard_image_to_png` and queues the same job, so an empty clipboard reports its cause and leaves the file route working; the headless route is `libellus-cli convert --image <file.png> -o <out.pdf>` (T-43). |
| `src/ui/dialogs/scan.rs` | FR-110 scanner handoff, mounted on `Modal::Scan`. It shows the device list from core, an empty-list cause with the PNG fallback, DPI, output and collision choice. `AppState::queue_scan` calls `platform::scan_page_png` and queues one scratch PNG through `ImagesToPdf`; the dialog binds no renderer and writes no PDF. |
| `src/ui/dialogs/batch.rs` | Per-file queue, results and cancel at a file boundary (T-47) |
| `src/ui/dialogs/assistant.rs` | Mounted on `Modal::Assistant`. Three operations — summarise, ask and translate — run only from a local imported pack and output-page text. It loads pack targets from `pack.json`, cites pages from core reports and prints `AI_LIMITATION`; it has no provider field, no download and no socket (FR-78, FR-79, FR-114). |
| `src/ui/dialogs/connections.rs` | Mounted on `Modal::Connections`. Read-only: prints `NET_LIMITATION`, the linked transport and keychain APIs, connector settings keys and prerequisites, and the four FR-80…FR-83 service-client statuses. No sign-in, no upload and no telemetry; no signature-validity claim. |

### 2.5 `crates/libellus-cli`

| File | Responsibility |
|---|---|
| `crates/libellus-cli/Cargo.toml` | **Declares five in the build T-01…T-31 produced: `libellus-core`, `libellus-render`, `lopdf`, `serde`, `serde_json`.** **T-47 replaces the hand parser with `clap` and deletes this one** (`DEVIATIONS.md` T-04c); the row describes the build before that task. **No `clap` yet:** `src/args.rs` parses every subcommand by hand, which keeps the whole `clap` 4 tree — a dozen-odd crates, by `T-04b`'s own estimate, which it marks as an estimate because there is no lockfile and no network to resolve one — out of a binary that ships at ~1 MB, and the dependency surface is audited (`DEVIATIONS.md` T-04b). The trade is not free: `--output=x` is refused as an unknown option and `-fj` is two unknown flags. `libellus-render` is declared and not yet called: the raster commands arrive with B2 and are the ones that exit 78 when pdfium or a model pack is missing. OCR is not a feature gate: the CLI calls the unconditional core seam, and this build's engine refuses pixel recognition with a reason (T-26/T-44). **`lopdf`:** core's own reading API hands the CLI a `lopdf` value — `PdfCtx::page_dict` returns `Option<&lopdf::Dictionary>` and `inherit::Inherited::resources` is `Option<lopdf::Object>` — so `inspect.rs` names the crate for the same reason core does; the alternative is a newtype around `lopdf::Dictionary` that core would carry for one caller and no other. **`serde`:** every report struct in `output.rs` derives `Serialize`, and the single consumer is `emit_json<T: Serialize>`; the derive is not a convenience but the price of the invariant stated in `output.rs`'s module doc — that the JSON is never a map assembled at the call site, so a report is always a struct with named fields and every field always present — and `serde_json` alone cannot substitute because `to_string_pretty` takes the trait and nothing implements it without the derive. |
| `src/main.rs` | Parse, dispatch, map `CoreError` to the documented exit codes, print |
| `src/args.rs` | The argument surface, **parsed by hand**: a `Scanner` that understands `--`, one parser per subcommand, `--json` on all of them, and a single `USAGE` string that is both what `--help` prints and what a usage failure quotes, so it cannot drift from the parser without a reader noticing. It re-exports core's `WatermarkJobSpec` and `WatermarkContent` rather than owning a CLI-only copy. No `clap` (`DEVIATIONS.md` T-04b). |
| `src/output.rs` | Human and JSON renderers; the JSON shape is stable and is what `inspect` emits |
| `src/context.rs` | Builds a `SourceStore` in a temp dir, opens sources, owns `Renderer` when a command opts in to raster |
| `src/cmd/mod.rs` | Shared helpers: parse a page spec, resolve the output path, open the store. Range parsing is delegated to `core::split::parse_ranges`; this file only turns a `CoreError` into a CLI usage failure. |
| `src/cmd/probe.rs` | Page count, version, encryption, permissions, metadata, per-page box and rotation |
| `src/cmd/pages.rs` | List, reorder, rotate, delete, duplicate, extract — operates on a JSON page plan |
| `src/cmd/merge.rs` | N inputs, one output, optional bookmark preservation |
| `src/cmd/split.rs` | Ranges, every-N, all; per-file results; collision policy |
| `src/cmd/rotate.rs` | Rotate selected pages by 90/180/270 |
| `src/cmd/crop.rs` | `crop <in> --rect "llx,lly,urx,ury" -o <out>` or `--reset`, with a 1-based page selection; sends unresolved `CropRequest` values to the single write path |
| `src/cmd/annot.rs` | `annot <kind> <in> --rect "llx,lly,urx,ury" -o <out>` imports existing marks, allocates a serial with `AnnotationStore::next_id_after`, and adds footprints plus one full mark. `annot delete <in> --nm "libellus:3" -o <out>` removes the footprint and sends the serial through `Materialisation.removed_annots`. `annot --list [--page N] [--json]` (FR-49) and `annot --summary [--filter-author] [--sort page\|author\|date] [--resolved\|--unresolved] [--json]` (FR-50) read through the one `annot::scan` that `inspect` uses and write nothing. |
| `src/cmd/watermark.rs` | Text watermark stamp from a fixed string; page numbers have their own subcommand in the phase additions below |
| `src/cmd/convert.rs` | `convert --format pptx <file> --dpi 150 -o <out.pptx>` rasterises each selected page through the one renderer seam and reports the DPI and no-editable-text limit. `convert --format docx -o <out.docx>` asks the same renderer for `layout::page` blocks and passes them to `libellus_core::docx` without re-clustering lines; it reports block and paragraph counts and `LAYOUT_NOT_RECONSTRUCTED`. `convert --format xlsx -o <out.xlsx>` passes the same blocks through `table::detect` then `xlsx::write`, reporting proposed tables/rows/columns and `TABLE_DETECTION_LIMITATION`. `convert --format tiff` writes one multi-page TIFF through `libellus_core::export::tiff` and reports the file count and IFD count (FR-60). `convert --image <file.png> -o <out.pdf>` decodes the PNG with `InputImage` and calls `libellus_core::images_to_pdf`, the same pixel entry point scanner and capture use (FR-62); it needs no renderer. `--dpi` is refused with both Office formats because an unused resolution would imply a layout reconstruction neither export does. All four write through the shared atomic byte writer. |
| `src/cmd/layout.rs` | `layout <file> --page 3 [--json]`: binds the renderer, asks `libellus_core::layout::page` for one page's blocks, and prints them through `LayoutReport`. It writes nothing and never groups glyphs into lines again. |
| `src/cmd/edit.rs` | `edit <file> --page 3 --block 2 --text "…" -o <out>`: binds the renderer only to read FR-92's block, sends an `EditSpec` through `Materialisation.edits`, and prints the core's operator count and unchanged origin through `EditRunReport`. With `--font-file` and `--font` it supplies a `FontFace` and reports the embedded `/BaseFont` and glyph count; the two flags are one decision and the parser refuses either alone. It never builds a second paragraph model or a second PDF writer. |
| `src/cmd/redact.rs` | `redact <file> --page 4 --rect "…" --apply -o <out>` selects the writer's region from renderer glyph boxes, sends a `RedactionSpec` through `Materialisation.redactions`, and prints both the requested rectangle and the core's operator count. `--verify` re-extracts a saved file through core's `verify` and exits non-zero on survivors. `--image-pixels --apply` binds no renderer: it sends an `ImageRedactionSpec` and prints the stored stream lengths and unchanged resolution reported by core. FR-101's `--find nik,email,card --dry-run` reports each match's page, box and text and names pages with no text layer; `--find … --confirm 1,3 -o <out>` resolves those ids against the same scan and sends the selected boxes through `Materialisation.redactions`. No mode writes a PDF of its own. |
| `src/cmd/text.rs` | PDF→text, PDF→Markdown |
| `src/cmd/ocr.rs` | Three modes in one command: `--detect` suggests a language from an existing text layer with its evidence, `--rebuild-font` fits a substitute face to existing word boxes and writes the `Tr 3` layer, and `--recognize` resolves a local pack, rasterises through `PageRasterizer`, calls `ocr::recognise_pages` and routes any returned words through `Materialisation.ocr_layers`. With no pixel recogniser linked, `--recognize` fails honestly rather than inventing words; every mode reports through `output.rs`. |
| `src/cmd/inspect.rs` | Dump the output PDF's page dictionaries, `/Rotate`, `/CropBox`, `/Annots` subtypes, `/AP` presence, and content-stream operator counts as JSON. With `--media`, report only multimedia annotations and 3D streams with their page and placeholder label. With `--images`, report the image XObjects from core's one inventory with their stored stream lengths, so a re-encode can be read back. The two modes are exclusive. |
| `tests/cli.rs` | Retired: no `crates/libellus-cli/tests/` directory exists. Parser and report assertions are inline `#[cfg(test)]` modules in `src/args.rs` and `src/output.rs`; `inspect` output is asserted from the core fixtures instead. |

**Phase additions from `PLAN.md` T-38…T-50**

| File | Responsibility |
|---|---|
| `src/cmd/sanitise.rs` | `--json` result naming every removed class (T-38) |
| `src/cmd/bookmarks.rs` | Add, edit, delete and nest outline entries; `inspect --outline` is the check (T-41) |
| `src/cmd/links.rs` | Internal `/Dest` and external `/URI` link creation (T-41) |
| `src/cmd/new.rs` | Blank document at a named standard size (T-43) |
| `src/cmd/attach.rs` | Portfolio attach, list and byte-exact extract (T-43) |
| `src/cmd/encrypt.rs` | AES-256 with an open password and permission flags, reported by `probe` (T-45) |
| `src/cmd/repair.rs` | Scoped xref and page-tree rebuild with an object count, no content reconstruction (T-45) |
| `src/cmd/compare.rs` | Per-page text and rendered-pixel diff at a stated DPI (T-46) |
| `src/cmd/preflight.rs` | ICC, font and image-DPI findings with page, category and severity (T-46) |
| `src/cmd/batch.rs` | One result per input across a file queue; continues after a per-file failure (T-47) |
| `src/cmd/action.rs` | Record and replay a parameter-only action sequence (T-47) |
| `src/cmd/ai.rs` | Local-model summarise and question-answer, unavailable with a reason when no pack is present (T-49) |
| `src/cmd/review.rs` | Service-backed review status; unavailable with a reason when no service is configured (T-50) |
| `src/cmd/esign.rs` | Send and track; records the service status and never asserts signature validity (T-50) |
| `src/cmd/annotations.rs` | `annotations <file>`: parse a file, adopt `libellus:` marks through `import_source`, and report the plan's footprints and skipped marks without writing anything |
| `src/clock.rs` | The one clock read in the CLI: `today_iso()` returns the system UTC date as `YYYY-MM-DD` for a stamp or header/footer `{date}` when `--date` is absent. Core has no clock; the report states when this fallback was used. |
| `src/cmd/watermark.rs` | `watermark <in> (--text … | --stamp … | --image … | --header-…/--footer-… | --bates …) -o <out>`: build one `OverlaySpec` from the shared anchor names, page selection and opacity, resolve the stamp date or header/footer tokens through `overlay::{stamp, template, header_footer, bates}`, and hand it to `write_document` as `Materialisation.overlays`. `--stamp` with no `--date` reads the clock once through `clock::today_iso` and says so in the report. |
| `src/cmd/pagenum.rs` | `pagenum <in> -o <out> [--format …]`: build one `NumberSpec` (Bates formats included), apply the shared anchor and page selection, pass `{date}` through `Materialisation.date`, and write through the same single path |
| `src/cmd/background.rs` | `background <in> --colour RRGGBB -o <out>` or `--image <file.jpg>`, with a 1-based page selection: build one `BackgroundSpec`, pass it through `Materialisation.backgrounds`, and report the limitation about opaque source rectangles |
| `src/cmd/layers.rs` | `layers <file> --list` reads `/OCProperties`; `--hide`/`--show "Name" -o <out>` sends one `LayerChange` through `Materialisation.layers` and reports pages with no `/OC` marked content |
| `src/cmd/sign.rs` | `sign --quick <file> --image <file.png> --name "…" --date "…" -o <out>`: read the image, build one `QuickSign` on the shared anchor, and report the FR-14 permanence line from the core constant. No clock is read. |
| `src/cmd/print.rs` | `print <file> -o job.pdf [--sheet …] [--nup …] [--booklet] [--marks crop]`: parse sheet/grid/marks at the boundary, run the source-dictionary preflight, pass one `PrintJob` through `Materialisation.print`, and report the sheet count plus the OS-handoff sentence. No spooler code. |
| `src/cmd/spell.rs` | `spell --pack --text` and `spell --pack --file <pdf> [--pages 1-3]`: resolve the pack (one `.aff` in a directory, or the `.aff` path), report every unknown word with byte offsets and its origin, and add suggestions only when asked. `--file` binds the renderer only for extracted page text and checks annotation bodies from the PDF dictionary with the same pack (T-71, FR-84). |

### 2.6 `crates/libellus-net` — the sole socket owner

`libellus-net` is a workspace member and `libellus-app` depends on it; it is the one crate permitted to open a socket. The default build has **no transport and no OS keychain**: both are opt-in Cargo features (`os-client`, `os-keychain`), neither adds a Cargo HTTP client, and `transport_api()` reports `none` in a default build. It has no `serde` dependency: token types never derive `serde`, and the manifest is where that rule is checkable.

| File | Responsibility |
|---|---|
| `crates/libellus-net/Cargo.toml` | Depends on `libellus-core` and `sha2` only — no `serde`, no Cargo HTTP client, so the token rule is visible in the manifest. `[features]` declares `default = []`, `os-client` and `os-keychain`; both opt-in features use OS tools through `std::process::Command`, not a linked client. |
| `src/lib.rs` | Module list, re-exports and `NET_LIMITATION` |
| `src/json.rs` | Hand-written JSON reader; the provider responses are read without `serde` |
| `src/pkce.rs` | OAuth 2.0 PKCE S256 pair from caller entropy, base64url and percent encoding (FR-73) |
| `src/token.rs` | `AccessToken`, `RefreshToken`, `TokenPair`; manual `Debug` prints `<redacted>`, no serde derive |
| `src/keychain.rs` | `TokenStore` trait, `MemoryTokenStore` and `KeychainNotWired` in the default build. `os-keychain` adds `OsKeychain` over Windows Credential Manager and Linux Secret Service; macOS refuses with its API name because a command-line tool cannot read a secret back without an interactive prompt. Records are percent-encoded lines; secret material goes to stdin, never argv. |
| `src/transport.rs` | Added by `os-client`. `CurlTransport` is the one HTTP transport: GET/POST/PUT/PATCH/DELETE through system curl, headers on stdin and body/output in scratch files that are deleted on every path. No Cargo dependency and no token in argv; `TRANSPORT_LIMITATION` states the boundary. |
| `src/provider.rs` | `CloudProvider` trait, `ProviderKind`, `NetRefusal`, `HttpTransport`, `exchange_code`, `save_local_then_upload` (FR-77: local save first). `NetRefusal` also carries `TransportFailed` and `KeychainFailed`, each naming the backend that failed. |
| `src/settings.rs` | `ProviderSetting`/`ProviderSettings` with no token field; SharePoint tenant-consent and Adobe terms prerequisites (FR-112, FR-113) |
| `src/providers/mod.rs` | `provider_for(kind)` and the shared provider tests |
| `src/providers/google.rs` | Drive browse, open and save-back with OAuth 2.0 + PKCE (FR-73) |
| `src/providers/onedrive.rs` | Same shape for OneDrive (FR-74) |
| `src/providers/dropbox.rs` | Same shape for Dropbox (FR-75) |
| `src/providers/box_provider.rs` | Same shape for Box (FR-76) |
| `src/providers/sharepoint.rs` | Microsoft Graph with the tenant in the authorize and token URLs; names tenant consent (FR-112) |
| `src/providers/adobe.rs` | Adobe IMS OAuth; names Adobe's terms (FR-113) |

### 2.6a Tier B leaf crates and the web target

| File | Responsibility |
|---|---|
| `crates/libellus-text/Cargo.toml` | Zero-dependency leaf crate: no pdfium, no egui, no `libellus-core` (FR-106) |
| `crates/libellus-text/src/lib.rs` | Re-exports and `TEXT_LIMITATION` |
| `crates/libellus-text/src/bidi.rs` | Single-paragraph UAX #9 subset and the logical↔visual caret mapping |
| `crates/libellus-text/src/shape.rs` | Arabic joining and presentation forms; `has_rtl` |
| `crates/libellus-text/src/metrics.rs` | TrueType advance widths and vertical ratios |
| `crates/libellus-text/src/subset.rs` | sfnt parsing and glyph subsetting; the one sfnt parser in the workspace |
| `crates/libellus-sign/Cargo.toml` | PKCS#7/PKCS#12 leaf crate built on RustCrypto primitives (FR-105) |
| `crates/libellus-sign/src/{lib,der,kdf,cipher,x509,pkcs12,pkcs7,verify}.rs` | DER reader, KDF and cipher, X.509, PKCS#12, detached PKCS#7, digest verification |
| `crates/libellus-app/src/platform/mod.rs` | FR-115 target seam; the web half is `#[cfg(target_arch = "wasm32")]` only |
| `crates/libellus-app/src/platform/web.rs` | Web file access: the browser's `<input type="file">` picker only, no path and no desktop dialog; the wasm entry point |
| `native/packaging/web/README.md` | FR-115: target, wasm asset, exact commands |
| `native/packaging/web/index.html` | The page the wasm module mounts on (`<canvas id="libellus-canvas">`) |

### 2.7 File count

Counts are per crate, counted from the tree. The plan-time total that used to be here was never recomputed and had drifted; it is gone rather than restated. Each row is `manifest + source + test + doc`.

| Group | Files |
|---|---|
| `libellus-core` (1 manifest + 116 source, including `src/platform.rs` and `src/scan/mod.rs`, + 3 test) | 120 |
| `libellus-render` (1 manifest + 7 source + 1 `VERIFY.md`) | 9 |
| `libellus-app` (1 manifest + 50 source, including `ui/dialogs/assistant.rs` and `ui/dialogs/connections.rs`, `platform/mod.rs`, `render/job_thread.rs`, `render/viewer_state.rs`, `ui/viewer.rs`, `ui/organize.rs`, `ui/comment_panel.rs`, `ui/dialogs/save.rs`, `ui/dialogs/crop.rs`, `ui/dialogs/annotate.rs`, `ui/dialogs/overlay.rs`, `ui/dialogs/tools.rs`, `ui/dialogs/import.rs`, `ui/dialogs/convert.rs`, `ui/dialogs/print.rs`, `ui/dialogs/preflight.rs`, `ui/dialogs/compare.rs`, `ui/dialogs/document_tools.rs`, `ui/dialogs/scan.rs` and `platform/web.rs`) | 51 |
| `libellus-cli` (1 manifest + 46 source; tests are inline) | 47 |
| `libellus-net` (1 manifest + 15 source, including `src/transport.rs` under `os-client`) | 16 |
| `libellus-text` (1 manifest + 5 source) | 6 |
| `libellus-sign` (1 manifest + 8 source) | 9 |
| `native/packaging/web` (`README.md`, `index.html`) | 2 |

---

## 3. Data model

All types below are `serde`-derived with `#[serde(default)]` on every field, and field names serialise as written — snake_case, with `#[serde(rename_all = "snake_case")]` on the enums that need it. `Rotation` serialises as a plain `u16`. A `schema_version` is carried by `DocumentModel` itself as well as by the session file that wraps it (§3.1): a consumer holding a model with no wrapper — a payload, a debug dump, a future recovery file — has no other way to state its shape.

### 3.1 Source and plan

```rust
/// FNV-1a of the absolute path, 16 lowercase hex characters. Opaque to the UI.
pub struct SourceKey(pub String);

pub enum Stability { Linked, Copied, Unstable }

/// Hex-encoded rather than `[u8; 32]`, so a stale-fingerprint report is a value
/// a person can compare by eye.
pub struct Fingerprint {
    pub size_bytes: u64,
    pub mtime_ms: i64,
    pub head_hash: String,       // FNV-1a of the first 64 KiB
    pub tail_hash: String,       // FNV-1a of the last 64 KiB
}

pub struct SourceRef {
    pub key: SourceKey,
    pub path: PathBuf,           // the user path: display, reveal, fingerprint only
    pub page_count: u32,
    pub pdf_version: String,     // "1.7"
    pub encrypted: bool,
    pub editable: bool,          // false when lopdf cannot decrypt or permissions forbid
    pub stability: Stability,
    pub size_bytes: u64,
    pub fingerprint: Fingerprint,
}

/// Monotonic per session. Not a UUID: 8 bytes keeps undo snapshots small and
/// makes a plan diff readable in a debugger.
pub struct Uid(pub u64);

#[serde(try_from = "u16", into = "u16")]
pub enum Rotation { R0, R90, R180, R270 }   // no other value can be constructed

pub struct PageEntry {
    pub uid: Uid,
    pub source_key: SourceKey,
    pub source_index: u32,       // 0-based into the source document
    pub rotation: Rotation,      // relative to the source page's own effective rotation
}

pub struct Origin { pub path: PathBuf, pub fingerprint: Fingerprint }

pub enum HistoryPolicy { Keep, TrimOnSave }

/// Identity plus the geometry the plan invariants need, and nothing else.
pub struct AnnotFootprint { pub id: String, pub rect: PdfRect }
pub type AnnotMap = BTreeMap<Uid, Vec<AnnotFootprint>>;

// Four fields below are not in the code yet, and each names the task that builds
// it: `origin` (T-14), `overlays` (T-22), `view_rotation` and `damaged` (T-10).
pub struct DocumentModel {
    pub schema_version: u32,                  // 2 — see the note below this block
    pub id: String,                           // session id, for the tab and the session file
    pub title: String,
    pub origin: Option<Origin>,               // T-14
    pub sources: Vec<SourceRef>,              // append-only for the session's life
    pub pages: Vec<PageEntry>,                // the plan proper; identity is uid, not position
    pub annots: AnnotMap,                     // see the note below this block
    pub overlays: OverlaySpec,                // T-22
    pub metadata: MetadataDraft,
    pub save_point: usize,                    // history cursor at the last write — see below
    pub view_rotation: Rotation,              // display only; never written to a file — T-10
    pub damaged: bool,                        // T-10
    pub history_policy: HistoryPolicy,
}

pub struct MetadataDraft {
    pub title: Option<String>, pub author: Option<String>,
    pub subject: Option<String>, pub keywords: Option<Vec<String>>,
    pub creator: Option<String>,
}
```

`Fingerprint`'s two hashes are FNV-1a in hex, not SHA-256 in a fixed-size array. The value answers one question — did the file change under the plan — and the threat model of a local editor with no network is accidental change, not an adversarial collision. §2.2's `source.rs` row is where that trade is argued; this block only states the shape, so that a reader comparing the document to the code sees the same field names.

`Rotation` and `PdfRect` are declared in `geom.rs`, not `plan.rs`: the blocks in this section draw them where they are used, and the serde attributes shown are the ones `geom.rs` carries — `Rotation`'s `#[serde(try_from = "u16", into = "u16")]` means a hand-edited `450` in a session file is rejected rather than floored.

`schema_version` on the model is **2**, not 1: `MetadataDraft::keywords` became three-state (`None` untouched, `Some(vec![])` clear, `Some(v)` write), which changes what an empty list means in the serialised form, so the model's number and `SessionFile`'s moved to 2 together. An absent value deserialises to **0**, meaning "written before this field existed" — a number this crate has never written, so it cannot be mistaken for a version. **Migration keys on `SessionFile::schema_version` and never on this field**: a version field that guesses its own value for old files is worse than one that admits it does not know. (`DEVIATIONS.md` T-02a.)

`save_point` is the history cursor value at the last successful save, and it lives on the model because the model is what a payload, a debug dump or a recovery file holds — a wrapper that contains the model gains nothing by repeating a field of it. While a session is live, `History` is the authority; `Session::to_file` stamps this field from it into the clone it is about to write, so the file cannot record a stale position whichever order `mark_saved` and `to_file` were called in (`DEVIATIONS.md` T-02c).

`annots` is a side map rather than a field of `PageEntry` for two reasons: a `PageEntry` is cloned into every undo snapshot (50 levels × 500 pages) so it must stay 40 bytes; and page splices must not have to reason about annotation payloads. `AnnotFootprint` is not a placeholder for `Annotation`. It is what the plan can afford to hold: `id` for I7's identity and `rect` for I8's containment, which are the only two facts an invariant reads. The annotation's own payload — kind, colour, opacity, quads, contents — belongs to the editing model (T-17) and lives outside `DocumentModel`, keyed by the footprint's `id`, because a snapshot clones the whole model and must not clone every mark on every page fifty times over. **If T-17 puts the payload in this map, this paragraph is what it has to argue against.** `duplicate` clones the map entry, `extract_subset` subsets by uid, `delete` drops it.

**Invariants**, checked by `plan::validate` before any write. I4 and I6 hold by construction rather than by check; I8 is checked in two places because its containment half needs the page's box and `validate` never sees a PDF — `validate` checks the rectangle is finite and ordered, `pdf::save::check_annotation_containment` checks it lies inside the source page's crop box (T-03i).

| # | Invariant | Failure |
|---|---|---|
| I1 | `pages.len() >= 1` | `EmptyPlan` |
| I2 | every `pages[i].source_key` exists in `sources` | `InvalidPlan` |
| I3 | `pages[i].source_index < sources[key].page_count` | `PageIndexOutOfRange` |
| I4 | `Rotation` is one of four values | impossible by type |
| I5 | `uid` unique within the model | `InvalidPlan` |
| I6 | `sources` never removed while referenced | enforced by `ops` never removing a source |
| I7 | every `annots` key is a `uid` present in `pages` | `InvalidPlan` |
| I8 | every annotation's geometry lies within its page's crop box, expanded by 1 pt | `InvalidPlan` (clamped on capture instead) |

### 3.2 Annotations

Geometry is stored in **unrotated page space** (PDF user space, y-up, points), never in screen space. This is the decision that makes rotation safe: the page's `/Rotate` and the plan rotation both act on the same frame as the content, so a highlight follows the text it highlights when the page is rotated after the annotation was made.

```rust
pub struct PdfPoint { pub x: f64, pub y: f64 }
pub struct PdfRect  { pub llx: f64, pub lly: f64, pub urx: f64, pub ury: f64 }
pub struct PdfQuad  { pub ul: PdfPoint, pub ur: PdfPoint,
                      pub ll: PdfPoint, pub lr: PdfPoint }

pub struct Rgb { pub r: f32, pub g: f32, pub b: f32 }   // 0..=1, written as /C

pub struct AnnotationId(pub String);      // the /NM value; always "libellus:<counter>"

pub struct Annotation {
    pub id: AnnotationId,
    pub kind: AnnotKind,
    pub color: Rgb,
    pub opacity: f32,                     // 0.05..=1.0, written as /CA
    pub contents: Option<String>,         // /Contents
    pub author: Option<String>,           // /T
    pub created: Option<String>,          // /M, PDF date "D:YYYYMMDDHHmmSSZ"
    pub locked: bool,                     // /F flag bit 128
}

pub enum AnnotKind {
    Highlight { quads: Vec<PdfQuad> },                    // one quad per selected text line
    Note      { at: PdfPoint },                           // icon lower-left, fixed 20x20 pt
    Ink       { strokes: Vec<InkStroke> },
    FreeText  { rect: PdfRect, font_size: f32, quadding: Quadding, text: String },
}

pub struct InkStroke { pub points: Vec<PdfPoint>, pub width: f64 }  // width in points
pub enum Quadding { Left, Centre, Right }
pub enum NoteIcon { Comment, Note, Help, Insert }
```

### 3.3 Overlays

```rust
pub enum OverlayContent { Text(TextStamp), Image(ImageStamp), Number(NumberSpec) }

pub struct OverlaySpec {
    pub content: OverlayContent,
    pub placement: Placement,
    pub pages: PageSelection,
    pub opacity: f64,              // 0.0..=1.0, written to BOTH /ca and /CA
}

pub enum PageSelection { All, Indices(BTreeSet<u32>) }  // 0-based output indices

/// Nine anchors, resolved in display space and mapped once through PageTransform.
pub enum Anchor { TopLeft, TopCentre, TopRight,
                  MiddleLeft, Centre, MiddleRight,
                  BottomLeft, BottomCentre, BottomRight }
pub struct Placement {
    pub anchor: Anchor,
    pub offset_mm: (f64, f64),     // positive moves inward from the edge
    pub rotation_degrees: f64,     // clockwise on screen
}

pub struct TextStamp {
    pub text: String,
    pub font_size: f64,            // 6..=96, default 24
    pub color: Rgb,
    pub tiled: bool,
}
pub struct ImageStamp { pub width_pt: f64, pub height_pt: f64, pub resource_name: String }
pub struct NumberSpec {
    pub format: String,            // tokens: {page}, {page:03}, {total}, {date}
    pub prefix: String,
    pub suffix: String,
    pub start_at: u32,
    pub skip_first: bool,
    pub font_size: f64,
    pub color: Rgb,
}

pub struct CropSpec { rect: PdfRect }  // private; validated against the page
```

`PageSelection` takes 0-based output indices because the range parser is the CLI's and the viewer's, and a second parser in core would disagree with the first about `1-3,`. `Placement` is resolved in display space and mapped once, and its text angle is the sum of the user's angle and the page's written `/Rotate`.

`OverlaySpec` lives in `pdf::save::Materialisation`, not in `DocumentModel`, and is not written to `session-<id>.json`. Once a stamp is saved it is page content and cannot be removed; persisting the spec would imply an undo that does not exist. The dialog states this in one line before the user applies anything and defaults the action to Save a copy.

`BackgroundSpec` is a side input for the same reason, kept apart from `Overlays` so the write path can prepend it while overlays are appended. It reuses `PageSelection` rather than growing a second page-range type. A JPEG is embedded as `/DCTDecode` bytes with a collision-free `/LibellusBackground<n>` name; other formats are refused rather than silently re-encoded.

`QuickSign` is a third side input in `Materialisation.signatures` and is placed after overlays, so the image and its one name/date `Tj` sit on top of a stamp applied in the same save. It reuses `PageSelection`, `Placement` and the shared `STAMP_PERMANENCE` sentence. PNG samples go through the `png` leaf codec and are written as `/FlateDecode` with the alpha as `/SMask`; JPEG bytes pass through unchanged. A supplied date is part of the spec — no clock is read below the caller, so the same command writes the same caption twice.

`CropSpec.rect` is normalised against the *displayed* box so the user's drag is rotation-independent; `crop.rs` converts it to an unrotated `/CropBox` through `PageTransform`. It has no "also set `/MediaBox`" option and no "drop annotations outside the crop" option: the first would defeat "Reset crop" (PRD v1.1 §3.4) and the second would delete user data on a display operation. `CropRequest` is what crosses the caller boundary; `pdf/save.rs::materialise_crops` resolves it against the grafted page's media box and writes `/CropBox` after the graft, before annotations and overlays are placed.

### 3.4 Jobs and the thread protocol

```rust
pub struct JobId(pub u64);

pub struct CancelToken(Arc<AtomicBool>);
impl CancelToken { pub fn cancel(&self); pub fn is_cancelled(&self) -> bool; }

pub enum Phase { Reading, Grafting, Overlaying, Writing, Rasterising, Recognising,
                 Encoding, Searching }

pub struct Progress { pub job: JobId, pub phase: Phase, pub done: u32, pub total: u32 }

pub enum SaveMode { WriteBack, Copy, Extract }

pub struct Segment { pub first: u32, pub last: u32, pub filename: String }

pub enum JobKind {
    Save            { dest: PathBuf, mode: SaveMode, model: Box<DocumentModel> },
    SplitToDir      { dir: PathBuf, segments: Vec<Segment>, model: Box<DocumentModel> },
    Compress        { dest: PathBuf, model: Box<DocumentModel> },
    Open            { path: PathBuf },        // no password — see the note below
    // The four below have no variant in the code yet. Each belongs to the task
    // that builds the work it names, and is listed here so the gap has an owner
    // rather than looking like an oversight (`DEVIATIONS.md` T-01b).
    ExportImages    { dir: PathBuf, format: ImageFormat, dpi: u16,          // T-23
                      pages: PageSelector, model: Box<DocumentModel> },
    ImagesToPdf     { inputs: Vec<PathBuf>, dest: PathBuf,                  // T-24
                      page_size: PageSize, margin: f64 },
    ExportText      { dest: PathBuf, format: TextFormat, pages: PageSelector }, // T-16
    Ocr             { dest: PathBuf, langs: Vec<String>, dpi: u16,          // T-26
                      pages: PageSelector, model: Box<DocumentModel> },
}

pub enum Command {
    Open        { path: PathBuf, password: Option<String> },
    CloseSource { key: SourceKey },
    RenderPage  { uid: Uid, key: SourceKey, index: u32,
                  rotation: Rotation, dpi_bucket: u16, generation: u64 },
    ExtractText { key: SourceKey, index: u32, generation: u64 },
    /// Search runs on the RENDER thread, because text extraction is a pdfium
    /// call and pdfium is owned by that thread (ADR-05). `generation` invalidates
    /// a scan whose query has already been superseded.
    Search      { key: SourceKey, pages: Vec<u32>, query: String,
                  case_sensitive: bool, generation: u64, cancel: CancelToken },
    /// Compare runs on the render thread; the worker and the CLI call the same
    /// core `compare()` rather than each owning a matcher.
    Compare     { id: JobId, first: PathBuf, second: PathBuf, cancel: CancelToken },
    Run         { job: JobKind, cancel: CancelToken },
    Cancel      { job: JobId },
    Shutdown,
}

pub enum Event {
    Opened            { key: SourceKey, info: DocInfo },
    OpenFailed        { code: ErrorCode, message: String, detail: Option<String> },
    PageRendered      { uid: Uid, generation: u64, dpi_bucket: u16,
                        width: u32, height: u32, pixels: Arc<[u8]> },   // RGBA8
    PageRenderFailed  { uid: Uid, generation: u64, code: ErrorCode, message: String },
    TextExtracted     { key: SourceKey, index: u32, generation: u64,
                        lines: Vec<TextLine> },
    /// The one shared `CompareReport`; the dialog never builds a second one.
    ComparePrepared   { job: JobId, report: Arc<CompareReport> },
    /// Streamed per page so first hits appear before the scan finishes.
    SearchHits        { generation: u64, index: u32, hits: Vec<Hit> },
    SearchDone        { generation: u64, scanned: u32, cancelled: bool },
    Progress          { progress: Progress },
    JobDone           { job: JobId, ok: bool, code: Option<ErrorCode>,
                        message: Option<String>, payload: Option<JobPayload> },
    RenderUnavailable { reason: RenderUnavailableReason },
    /// A fact worth telling the user that is not an error: a substituted-character
    /// count, a source that could not be pinned. Grouped last because it is the
    /// general-purpose variant later batches are most likely to extend.
    Info(String),
    Shutdown,
}
```

`pixels` is `Arc<[u8]>`, not `Vec<u8>`: an A4 page at 150 DPI is 8.7 MB and it crosses the channel exactly once, so it must be a pointer move, not a copy.

One name here is the protocol's own rather than the type a domain module would reach for, and the reason matters (`DEVIATIONS.md` T-01a). `JobPayload` is a three-scalar summary of what a job produced — path, bytes, pages — and not a per-kind result, because the job slot shows one line and `write_document`'s own return value (`Option<atomic::Written>`, which is a path and a `created` flag) should not cross a channel. `SearchHit` used to be a second name of this kind while `search.rs` did not exist; with the matcher in place, `Event::SearchHits` carries `Hit` itself. Keeping a protocol-shaped copy beside the domain type would have made one search result two definitions. **`JobPayload` is what an open job reports.** Its three scalars are exactly what a file just opened produces, and the type was written for this job before the variant existed: an open result and a save result are the same three numbers, so one summary serves both. The session is answered separately with the richer `Event::Opened { key, info }`, which also carries the version, the encryption state and the Info dictionary; `Event::JobDone` still closes the job either way, because a job slot with no terminal event is a spinner that never stops.

**Comparison has one answer, not one per surface.** `Command::Compare` carries two paths to the render worker, which opens both files and calls core's `compare()` through the two renderer traits; the CLI calls the same function with the same rules. `Event::ComparePrepared` carries that one `CompareReport` as an `Arc`, and the dialog only formats it. A matcher in the dialog would be a second answer to "what changed" that no test could keep in step with the CLI's.

**There are two `Open`s and they are different jobs.** `Command::Open { path, password }` opens a document *for the renderer* and keeps the password, because pdfium is what handles passwords. `JobKind::Open { path }` pins, fingerprints and parses *for the plan*, and carries no password because this build's load path offers none — `load_sources` passes `None` deliberately, and an encrypted source is reported `NeedsPassword` with the sentence saying it can still be viewed. A job carrying a secret it cannot use could only fail later with a worse message. They run on different threads and neither replaces the other; a later batch that unifies them loses the distinction and one of the two behaviours with it.

`JobKind::Open` starts in `Phase::Reading`, because the pin, the fingerprint and the parse are the three things that phase names, and its `total_units()` is **0** — the page count is what the job is finding out, and `0` is `Progress`'s own "cannot say", so the surface shows an indeterminate bar rather than one that jumps from empty to done the instant the file opens.

**One thing about those two is not settled, and it belongs to B2.** `Event::Opened { key, info }` is currently the declared answer of *both* paths — `Command::Open`'s own doc says it reports the page tree as `Event::Opened`, and the paragraph above says the session is answered with it after the job. A UI that receives it twice for one file cannot tell which thread spoke, and the two would not even agree: the job's `DocInfo` comes from lopdf, the renderer's from pdfium. Either the job's answer becomes the only `Opened` and the renderer reports through an event of its own, or the event carries a discriminator. The question cannot be settled before a render thread exists, so it is written down here instead of guessed — and it is the same shape as the defect this project keeps producing: one fact, two owners.

### 3.5 On-disk shapes

```rust
// settings.json — not in the code yet. `state/prefs.rs` appears in two Files
// blocks: T-08 builds it and its load/store (acceptance 8), T-28 extends it
// with the settings dialog and the final field set (acceptance 5). One task
// creates the file, the later one adds to it.
pub struct Settings {
    pub schema_version: u32,              // decided when this file is implemented; see below
    pub theme: ThemeChoice,               // System | Light | Dark
    pub last_open_dir: Option<PathBuf>,
    pub last_save_dir: Option<PathBuf>,
    pub window: Option<WindowGeometry>,   // x, y, w, h, maximised
    pub rail_visible: bool,
    pub inspector_visible: bool,
    pub reduced_motion: bool,             // explicit setting: no OS query exists (PRD v1.1 FR-33)
    pub recents: Vec<RecentEntry>,        // <= 12, newest first
    pub ocr_model_dir: Option<PathBuf>,
}

pub struct RecentEntry { pub path: PathBuf, pub page_count: u32, pub last_opened_ms: i64 }

// session-<id>.json  — the whole DocumentModel, history position included
pub struct SessionFile {
    pub schema_version: u32,
    pub model: DocumentModel,
}
```

A version-1 file carried `save_point` at the top level **and** inside `model` — one fact, two keys. The wrapper's copy is gone and the model's is the only one: the model already had the field with a documented purpose and a `Default`, and a payload, a debug dump or a recovery file holds a model and has no wrapper to read a second copy from. A file that still has the top-level key is read with it — `migrate_v1_save_point` copies it into the model on load, and it is never written again (`DEVIATIONS.md` T-02c).

`Settings::schema_version` carries no literal here on purpose. Its value is decided when the file is implemented, and — like the model's — a file written before the field existed must read **0**, a number this crate has never written, rather than claiming the current shape. A number written into this document today would be contradicted the first time settings gains a field, and the person adding that field will not be reading this paragraph.

`window` is unowned by any acceptance criterion, and **T-08 decides whether it survives**. The two answers, both defensible: (a) `eframe`'s own window persistence owns placement, which makes this field a duplicate of a capability the framework already has, and it should be deleted; (b) `settings.json` owns it, which keeps every preference in one file and one format. T-08 is where the window is created, so it is where the question is answerable — deciding it here would be inventing scope for a task that has not been written. The field stays in the block until then: a design that quietly drops one reads as "this was never considered", and the next person adds it back without knowing there was a question.

Both files **must** be written `temp in the same directory → fsync → rename`, and both **must** tolerate a corrupt file by renaming it to `*.bad`, reporting once and continuing with defaults. `pdf/atomic.rs` implements the write half for the session file today; the preferences half arrives with **T-08**, so until then `settings.json` is a shape with no writer. A preferences file must never be a startup blocker.

---

## 4. The single write path

Every operation that produces a PDF calls `core::pdf::save::write_document`. There is no second writer. (`DEVIATIONS.md` T-03f: the module lives under `pdf/`, not at `src/save.rs`, because it depends on `pdf::objects`, `pdf::atomic`, `pdf::metadata` and `pdf::graft`.)

```mermaid
flowchart TD
  A["write_document(model, store, dest, policy, cancel, progress, materialisation)"] --> B{"validate(model)"}
  B -->|invalid| B1["Err EmptyPlan / InvalidPlan / PageIndexOutOfRange"]
  B -->|ok| V0{"distinct source bytes > MAX_GRAFT_BYTES"}
  V0 -->|over| V0b["Err TooLarge — nothing opened"]
  V0 -->|within| V1{"check_fingerprints — before any read"}
  V1 -->|changed| V2["Err SourceChanged"]
  V1 -->|ok| C["load each referenced source once<br/>lopdf::Document, cached by SourceKey"]
  C --> V3{"cancel.should_stop()"}
  V3 -->|cancelled| V4["Err Cancelled — nothing written"]
  V3 -->|ok| V5{"check_annotation_containment<br/>I8 — needs the page's box"}
  V5 -->|outside| V6["Err InvalidPlan"]
  V5 -->|ok| D{"for each PageEntry, in plan order — the box is the pending crop when one was requested"}
  D --> E["fresh remap map per entry<br/>deep copy page dict, skip /Parent"]
  E --> F["materialise inherited /Resources /MediaBox /CropBox /Rotate"]
  F --> G["/Rotate = fold(inherited + entry.rotation)"]
  G --> H["copy /Annots, remap /P to the new page,<br/>keep popup pairs on the same page,<br/>copy libellus: marks unchanged;<br/>/NM replacement happens in the second pass,<br/>never drop a foreign annotation"]
  H --> L["add page object to the output tree"]
  L --> D
  D -->|done| M["rebuild /Pages and catalog<br/>carry /Outlines /Names /PageLabels /OCProperties"]
  M --> CROP["resolve each CropRequest against its output page's media box<br/>write /CropBox only, before placement"]
  CROP --> LAY["edit /OCProperties /D /OFF and selected /Resources /Properties<br/>never rewrite content streams"]
  LAY --> BG["prepend each selected BackgroundSpec to /Contents<br/>register a collision-free image XObject when it is a JPEG"]
  BG --> I["remove Materialisation.removed_annots serials from /Annots,<br/>then resolve each /NM footprint in AnnotationStore and attach it"]
  I --> J["render each OverlaySpec against the written page box<br/>and attach through its own Form XObject"]
  J --> T["place each QuickSign after the overlays:<br/>one Form XObject with its image, an /SMask for PNG alpha,<br/>and one name-and-date Tj"]
  T --> U{"Materialisation.print set?"}
  U -->|yes| V["run print preflight, impose through ImpositionTransform,<br/>replace /Pages Kids and Count with sheet pages"]
  U -->|no| N
  V --> N["write MetadataDraft into Info dict,<br/>preserve /Producer"]
  N --> O{"compress requested?"}
  O -->|yes| P["Document::compress + prune<br/>if size >= input: discard, NoReduction"]
  O -->|no| V7{"cancel.should_stop()"}
  P --> V7
  V7 -->|cancelled| V4
  V7 -->|ok| Q["atomic write: temp, fsync, rename"]
  Q --> R["store.note_saved(written.path) — refresh fingerprint"]
  R --> S["Ok(Some(Written { path, created }))<br/>or Ok(None) when the Skip policy wrote nothing"]
```

Five rules the code must obey, each traceable to a recorded defect:

1. **The remap map is fresh per page entry.** A shared map makes two duplicate entries point at one page object with two `/Parent`s — an invalid page tree that readers resolve differently. `docs/ARCHITECTURE.md` §2.4 records this as Defect 3.
2. **`/Parent` is skipped during the copy** and re-set to the new `/Pages` node. Skipping it is also what stops the walk.
3. **`/Rotate` is folded after** adding the plan rotation, so a source at 270 plus a plan rotation of 180 yields 90, not 450.
4. **The catalog carries `/Outlines`, `/Names` and `/PageLabels`** with the same remap discipline as `/Annots`. `docs/QA-REPORT.md` QA-10 records that dropping them silently lost every bookmark on every save. This is a data-loss defect and the design closes it.
5. **No foreign annotation is ever dropped.** `/P` is remapped to the new page object; a popup pair is kept when both ends are on the same page and the linkage is dropped otherwise, keeping both annotations. If any object in an `/Annots` array cannot be remapped, the save **fails** with `Damaged` naming the page and the object. Writing a file without someone else's signature is worse than refusing to write: `docs/PRD-v1.1-native.md` §3.1 makes the foreign-annotation round trip release-blocking, and a silent deletion is not detectable by the user until they need the signature.

---

## 5. Coordinate systems and the rotation problem

Three frames exist and confusing them is the single most repeated bug in this product's history (`docs/QA-REPORT.md` QA-12, QA-13; `docs/ARCHITECTURE.md` §2.2 Defect 1).

| Frame | Definition | Where it lives |
|---|---|---|
| **Page space** | The frame annotations and overlays are stored in: origin at the crop box's lower-left, y up, points. **Normalised** — it is not PDF user space, whose origin is the media box; a writer adds the crop origin when it emits `/Rect` and `/QuadPoints` (QA-33). | `geom::PdfPoint` |
| **Display space** | Origin at the top-left of the page *as drawn on screen*, y down, points at 100 % zoom. The frame the pointer speaks. | a plain `(f64, f64)` pair, local to the UI |
| **Device space** | Physical pixels. Only `page_paint.rs` and `texture_cache.rs` know it. | never in core |

Let `w = crop.urx - crop.llx`, `h = crop.ury - crop.lly` (page space). Let

```
display_rot = norm90(page.rotate + entry.rotation + view_rotation)
written_rot = norm90(page.rotate + entry.rotation)
```

`display_rot` is what the user sees; `written_rot` is what gets stored as `/Rotate`. Annotations are captured with `display_rot` (the frame the pointer is in) and overlays are placed with `written_rot` (the frame the reader will show after the file is saved). Using one where the other belongs is how a page number lands on the left when the user chose bottom-right.

**Display → page space** (`PageTransform::to_pdf`), where `(u, v)` is display space and the result is `(x_pdf, y_pdf)`:

| `display_rot` | `x` | `y_from_top` | display size |
|---|---|---|---|
| 0 | `u` | `v` | `(w, h)` |
| 90 | `v` | `h − u` | `(h, w)` |
| 180 | `w − u` | `h − v` | `(w, h)` |
| 270 | `w − v` | `u` | `(h, w)` |

then `x_pdf = x`, `y_pdf = h − y_from_top` — the result is **page space**, normalised to the crop box. `PageTransform` does not carry the crop origin; a point becomes PDF user space only when a writer adds it: `user_x = crop.llx + x`, `user_y = crop.lly + y`. That step belongs to the annotation and overlay writers and to nothing else (QA-33).

**Page space → display** (`PageTransform::to_display`):

| `display_rot` | `u` | `v` |
|---|---|---|
| 0 | `x` | `y_from_top` |
| 90 | `h − y_from_top` | `x` |
| 180 | `w − x` | `h − y_from_top` |
| 270 | `y_from_top` | `w − x` |

`PageTransform` is the only implementation. `tests/annot_quad.rs` asserts, for all four rotations: the eight corner mappings above, and `to_pdf(to_display(p)) == p` over 10 000 pseudo-random points inside the box with a tolerance of 1e-9.

**Imposition is a different transform and also has exactly one implementation.** `geom::ImpositionTransform` computes the uniform scale and translation that put one source page into one slot on a sheet; `print.rs` calls it and writes the `cm`, and the print dialog computes no matrix of its own (PRD v1.3 §3 note on FR-87). Keeping the two transforms separate is deliberate: `PageTransform` rotates a pointer and a page relative to each other, while `ImpositionTransform` places a whole page relative to a sheet. One written in terms of the other would reintroduce the rotation bug the split exists to prevent.

`/UserUnit` (default 1) scales page space for very large pages. The design treats it as 1 and refuses with `Unsupported` if a page declares anything else, rather than silently misplacing annotations on the rare oversized-page file.

**The rule that follows, and the one PRD v1.1 §3.1 gets wrong.** Annotation geometry is **never** transformed when a page's `/Rotate` changes. `/Rect`, `/QuadPoints` and `/InkList` are in default user space; `/Rotate` is an attribute conforming viewers apply to page content *and* annotations together, so the mark moves with the text automatically. Transforming the geometry as well applies the rotation twice and moves the mark off the page — the same double-rotation class of defect that `docs/QA-REPORT.md` QA-04 records in the save path, reappearing in the annotation layer. The PRD's acceptance check ("Rotating a page 90° moves its highlights with the text, not off the page") is met by *not* transforming. Geometry is transformed in exactly one situation: when the crop box's lower-left moves, which shifts the origin of user space — and `crop.rs` never does that, it only shrinks the visible window, so no annotation transform is ever required.

---

## 6. Texture cache and the fast-scroll state machine

### 6.1 Key and capacity

```
Key = (SourceKey, u32 source_index, u8 rotation, u16 dpi_bucket)
dpi_bucket ∈ { 72, 96, 144, 192, 288 }        // target DPI is quantised UP
capacity  = 5 textures                        // PRD v1.1 FR-28/29 allows 3-5; 5 is the top of that range
rule      : at most one resident texture may be above the 192 bucket
```

Keying by content, not by `uid`, is deliberate: a rotation change produces a different key, so no stale pixels can be shown. **Duplicate page entries do not share a texture in this build** — slots are per-`uid`, so a duplicate costs a second slot rather than a second texture beyond the cap. The cap still bounds memory, so the cost is capacity rather than correctness; `native/docs/DEVIATIONS.md` T-32a records it, and sharing would need a refcounted texture map.

### 6.2 State machine

Each visible page slot has one state:

```mermaid
stateDiagram-v2
  [*] --> Empty
  Empty --> Draft: page becomes visible
  Draft --> Settled: PageRendered at target bucket, generation current
  Draft --> Draft: PageRendered at 72 bucket
  Settled --> Stale: rotation / zoom bucket / source changed
  Draft --> Stale: same
  Stale --> Draft: re-request at 72, at the generation the change already produced
  Draft --> Failed: PageRenderFailed
  Settled --> Evicted: LRU eviction while off-screen
  Failed --> Draft: retry on next visibility
  Evicted --> [*]
```

Transitions, with the exact trigger:

| From | To | Trigger |
|---|---|---|
| `Empty` | `Draft` | the page's rect intersects the viewport, or is within one viewport of it |
| `Draft` | `Settled` | a `PageRendered` arrives whose `generation` equals the slot's current generation and whose bucket equals the target bucket |
| `Draft`/`Settled` | `Stale` | `entry.rotation` changes, the zoom bucket changes, the source is replaced, or DPI cap policy changes |
| `Stale` | `Draft` | a 72-bucket request is queued **at the generation the input change already produced**. The transition does not increment again: one change is one generation, or a reply to the request it caused would be rejected as stale |
| `Settled`/`Draft` | `Evicted` | the key is the LRU victim and the page is not intersecting the viewport |

The generation counter lives in `HashMap<Uid, u64>` inside `texture_cache.rs`. Any input change to a slot increments it. A `PageRendered` whose generation is not the current one is dropped without upload — that is the whole cancellation mechanism, and it is why no `AtomicBool` is needed on the render path.

### 6.3 Fast scroll → idle re-render

```mermaid
sequenceDiagram
  participant U as User
  participant UI as ui/viewer.rs
  participant VS as render/visible.rs
  participant TC as texture_cache
  participant RT as render_thread

  U->>UI: wheel / drag scrollbar
  UI->>VS: on_scroll(offset, now)
  VS->>VS: last_scroll_at = now
  VS->>TC: ensure_visible(visible_set, bucket = 72)
  TC->>RT: RenderPage(uid, dpi_bucket 72, gen)
  RT-->>TC: PageRendered(72, gen)
  TC-->>UI: upload, slot = Draft
  Note over VS: request_repaint_after(150 ms)
  U->>UI: stops scrolling
  VS->>VS: now - last_scroll_at >= 150 ms
  VS->>TC: settle(visible_set, target_bucket, nearest to viewport centre first)
  TC->>RT: RenderPage(uid, target bucket, gen+1)
  RT-->>TC: PageRendered(target, gen+1)
  TC-->>UI: upload, slot = Settled
  Note over TC: at most one render in flight per page.<br/>obsolete requests are coalesced, not queued.
```

The render thread keeps a `HashMap<Uid, PendingRequest>` and drains the channel before starting work, so a scroll that outruns rendering leaves exactly one request per page — the newest. Without coalescing, a 60 fps scroll of a 100-page document queues 60 requests per second per page and the queue becomes the latency.

---

## 7. Annotation model in detail

### 7.1 Subtypes, and the keys each requires

| Subtype | Purpose | Required keys | Optional keys we set |
|---|---|---|---|
| `/Highlight` | Text selection highlight | `/Type /Annot`, `/Subtype /Highlight`, `/Rect`, `/QuadPoints`, `/C`, `/CA`, `/F`, `/AP`, `/P` | `/Contents`, `/T`, `/M`, `/NM`, `/BM /Multiply` |
| `/Text` | Sticky note | `/Type /Annot`, `/Subtype /Text`, `/Rect`, `/Name`, `/C`, `/F`, `/AP`, `/P` | `/Contents`, `/T`, `/M`, `/NM`, `/Open false` |
| `/Ink` | Freehand drawing | `/Type /Annot`, `/Subtype /Ink`, `/Rect`, `/InkList`, `/C`, `/CA`, `/BS`, `/F`, `/AP`, `/P` | `/Contents`, `/T`, `/M`, `/NM` |
| `/FreeText` | Typed comment box | `/Type /Annot`, `/Subtype /FreeText`, `/Rect`, `/DA`, `/Q`, `/C`, `/F`, `/AP`, `/P` | `/Contents`, `/T`, `/M`, `/NM`, `/BS` |

`/F 4` is the Print flag. Every annotation we create is printable, because a highlight that vanishes when the packet is printed is a defect the user discovers too late.

`/CA` is the constant opacity. `/C` is the colour in device RGB, 0..1, three numbers.

`/NM` is the unique name and is our identity: always `libellus:<counter>`. It is how §7.4 distinguishes our annotations from a third party's.

### 7.2 `/Rect` and `/QuadPoints` from page space

`/Rect` is the smallest axis-aligned rectangle enclosing all of the annotation's geometry, normalised so `llx < urx` and `lly < ury`:

```
rect.llx = min over all points of x      rect.urx = max over all points of x
rect.lly = min over all points of y      rect.ury = max over all points of y
```

For `/Highlight`, `/QuadPoints` is `8 × n` numbers: for each quad, `ulx uly urx ury llx lly lrx lry` — upper-left, upper-right, lower-left, lower-right. "Upper" is defined in the *unrotated page space of the annotation*, not on screen: the pair `(ul, ur)` is the side text reads along, so a highlight on a `/Rotate 90` page produces a quad whose "upper" edge is vertical in page space. The UI supplies display-space line rectangles, and `annot::quad::capture` maps each of the four corners through `PageTransform::to_pdf`, which produces exactly that.

The capture pipeline for a drag over text:

1. The text layer gives, for each selected line, a display-space rectangle `(u0, v0, u1, v1)`.
2. Four corners are mapped: `to_pdf(u0,v0)`, `to_pdf(u1,v0)`, `to_pdf(u0,v1)`, `to_pdf(u1,v1)`.
3. The corners are sorted into `ul / ur / ll / lr` by `(y descending, then x ascending)` in page space. For a rotated page this ordering is derived, never assumed.
4. The quad is stored. `/Rect` is computed from all quads at write time.

`[VERIFY]` — the `/QuadPoints` ordering convention. Some producers and some consumers disagree about whether the order is `UL UR LL LR` or `UL UR LL LR` with the *lower* pair first. The check is visual: after T-18, open the written file in any reader; if the highlight is vertically inverted, swap the `(ll, lr)` pair for `(ul, ur)`. Fallback documented in `PLAN.md` T-18 and localised to one function, `quad::to_array`.

`/Rect` must also be expanded by at least 1 pt on each side for `/Text` and `/FreeText`, because a zero-area rect is not clickable in some readers.

### 7.3 `/AP` appearance streams

Every annotation we write gets `/AP << /N <form> >>`. Without it pdfium draws nothing, which means our own viewer cannot show our own annotation. `docs/PRD-v1.1-native.md` §3.1 permits Highlight and Ink to rely on reader-generated appearance; that is true of Acrobat and false of pdfium, which is our renderer, so **all four subtypes get an appearance stream**. The cost is about 40 operators each; the alternative is a highlight the user can see only until they save and reopen.

The form XObject:

```
<</Type /XObject /Subtype /Form /FormType 1
  /BBox [0 0 W H]
  /Resources << /ExtGState << >> /Font << /Helv <font_ref> >> >>
  /Length <n>
>>
stream
… operators …
endstream
```

`W = rect.urx − rect.llx`, `H = rect.ury − rect.lly`. Inside the stream the origin is the **annotation's rect lower-left**, so every page-space point `p` becomes `(p.x − rect.llx, p.y − rect.lly)`.

| Subtype | Operators |
|---|---|
| `/Highlight` | one filled path per quad: `x1 y1 m x2 y2 l x3 y3 l x4 y4 l h f`, with `<r> <g> <b> rg` set once before the first path. Opacity comes from `/CA` on the annotation dict, so the AP draws full-saturation colour and the reader applies the alpha. Blend mode `/BM /Multiply` on the dict makes it behave like a marker over text. |
| `/Text` | a filled 20×20 rounded square plus two 1 pt rules, in `/C`: `0 0 20 20 re f` and `2 12 m 18 12 l S`, `2 8 m 12 8 l S`. Deliberately a glyph, not an emoji. |
| `/Ink` | `q`, `<w> w`, `<r> <g> <b> RG`, `1 J`, `1 j`, then per stroke `x y m x y l … S`, `Q`. Smoothing is applied before storage: the UI samples the pointer path and `quad`/`ap` emit straight segments at no more than 3 pt spacing. |
| `/FreeText` | `q`, `<r> <g> <b> rg`, optional background rect, `BT`, `/Helv <size> Tf`, `0 0 0 rg`, `1 0 0 1 <pad> <H − size − pad> Tm`, `<leading> TL`, one `(<line>) Tj T*` per wrapped line, `ET`, `Q`. Wrapping uses the Helvetica width table in `fonts.rs` against `W − 2·pad`. |

Opacity policy, stated once because it is easy to get wrong: **opacity is expressed only as `/CA` on the annotation dictionary; the appearance stream draws fully opaque colour.** Putting alpha in both places squares it in readers that honour both, producing a highlight at 16 % when the user chose 40 %. `[VERIFY]` whether every target reader honours `/CA`; if one does not, the highlight appears solid, which is a cosmetic variance and is recorded, not compensated.

### 7.4 Preserving third-party annotations

The graft copies each page's `/Annots` array with the same per-page remap used for the page dictionary, with these adjustments:

| Adjustment | Reason |
|---|---|
| **Remap** `/P` to the new page object | A `/P` pointing at the new page is valid and preserves more of the original dictionary. A `/P` left pointing at the old page makes some readers refuse the page, so it must never be left stale — and it must not be stripped either, because `docs/PRD-v1.1-native.md` §3.1 requires foreign annotations to survive unchanged. |
| Remap `/Parent` and `/Popup` when both ends of the popup link live on the same page; otherwise keep both annotations and drop only the linkage | A cross-page popup reference is not covered by the per-page remap. Dropping the *annotation* to avoid the reference would delete user data; dropping the *linkage* costs nothing visible. |
| Keep `/AP`, `/AS`, `/MK`, `/BS`, `/DA`, `/Q`, `/QuadPoints`, `/InkList`, `/C`, `/CA`, `/F`, `/NM`, `/T`, `/Contents`, `/M`, `/CreationDate` | These are the appearance and identity; dropping any of them turns a signature into a blank box or a comment into an anonymous one |
| **Never drop an annotation.** If any object in the array fails to remap, the save **fails** with `Damaged` naming the page and the object | A partially remapped `/Annots` is a corrupt file, and a silently deleted signature is undetectable by the user until the moment they need it. Refusing to write is the only safe failure. The release-blocking round-trip test in `docs/PRD-v1.1-native.md` §3.1 acceptance 2 (12 Acrobat comments in, 12 out, unchanged) is what enforces this. |

Then, per page, annotations from `model.annots[uid]` are appended as new objects. On open, `annot::import` walks the source's `/Annots` and adopts every annotation whose `/NM` starts with `libellus:` into `model.annots`, marking those object ids so the graft skips them. Result: save → reopen → save is idempotent, and a highlight the user made yesterday is still editable today while a signature someone else applied is copied through untouched.

`/Annots` ordering matters for hit-testing in some readers: we append, so our annotations are on top of the third party's. That is the correct z-order for a markup tool.

**What the user can do with a foreign annotation.** Only annotations carrying our `/NM` prefix are editable. A foreign annotation of a supported subtype renders from its own `/AP`, is inspectable (subtype, author, date, contents, `/Rect`), is labelled "Created in another application" in the annotation inspector, and cannot be moved, restyled or deleted. An unsupported subtype (`/Widget`, `/Link`, `/Stamp`, `/Square`, `/FreeText` from another producer) is preserved and never modified — `/Widget` in particular is never rendered as a form field (PRD v1.1 §6). This is stricter than the previous build and it is deliberate: the only annotation we can be certain we understand is one we wrote.

A document whose permissions forbid annotation disables all four tools with the reason "This document does not permit annotations." — `Permissions`, in the taxonomy of §10.

---

## 8. Overlay model in detail

Overlays are applied to the *grafted* page after the output tree has been rebuilt and after any requested crop has been written, so the box they are placed against is the one the reader will see. Nothing in this section rewrites an existing content stream: the new stream is appended, so the original bytes are untouched.

**Two consequences that are stated to the user, not hidden.** First, the stamp is baked: there is no optional-content layer, so once the file is saved the stamp cannot be removed by Libellus, and the dialog says so in one line before the user applies anything and recommends Save a copy. `docs/PRD-v1.1-native.md` §3.2 argues the trade correctly — an OCG layer is removable but is honoured inconsistently across Acrobat, browsers and print drivers, so a layer can print a watermark the user believed hidden, which is worse than a permanent one.

Second, "only the stamped pages change" is true of **page content**, not of the file's bytes. Because save re-materialises every page from the pinned sources, the untouched pages keep byte-identical dictionaries and byte-identical content streams (the streams are copied, never re-encoded), but object numbering and the cross-reference table are rebuilt, so the file's bytes differ throughout. `PLAN.md` T-22 verifies the claim that matters by hashing each page's content stream with `libellus-cli inspect` and asserting equality for the untouched pages. Whole-file byte identity would need an incremental-update writer, which is a second writer and therefore forbidden by ADR-03.

### 8.1 Supporting objects

**Base-14 font.** One per document, shared:

```
<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>
```

Registered on each page that needs it as `/Resources /Font /LBF1 <ref>`. Helvetica because it is the only font every reader is required to provide; WinAnsi because it is the only encoding whose byte values are defined without a `ToUnicode` map.

**Graphics state for opacity.** One per document:

```
<</Type /ExtGState /ca 0.12 /CA 0.12>>
```

Registered as `/Resources /ExtGState /LBGS0 <ref>`. Both keys are required: `/ca` is non-stroking alpha (fills and text), `/CA` is stroking alpha (lines). Setting only `/ca` leaves stroked text at full opacity, which is the classic half-transparent watermark.

### 8.2 Text watermark — exact operators

A worked example — 45°, 48 pt, 12 % opacity, mid-grey, at the `Centre` anchor on an A4 page (`w = 595.276`, `h = 841.890`). The shipped defaults are 24 pt and 20 %; these values are chosen to make the operators readable:

```
q
/LBGS0 gs
BT
/LBF1 48 Tf
0.55 0.55 0.55 rg
0.7071 0.7071 -0.7071 0.7071 210 480 Tm
(Confidential) Tj
ET
Q
```

`Tm` is `[a b c d e f]` and maps the text space to page space: `a = cos θ`, `b = sin θ`, `c = −sin θ`, `d = cos θ`, and `(e, f)` is the baseline origin. For 45°: `0.7071 0.7071 -0.7071 0.7071`. For horizontal: `1 0 0 1 e f`.

The centring maths, in `watermark.rs`, is the part that must not be guessed:

1. `string_width = Σ Helvetica_width[byte] / 1000 · font_size` from the table in `fonts.rs`.
2. The text's own bounding box in *text space* is `[0, −0.212·size] .. [width, 0.7·size]` (ascender/descender of Helvetica).
3. That box is rotated by θ about the origin, giving a rotated box.
4. The **anchor** is resolved to a display-space point on the page box for `written_rot`, then the user's X/Y offset in millimetres is added (1 mm = 2.834645 pt): `TopLeft` is `(0,0)`, `Centre` is `(dw/2, dh/2)`, `BottomRight` is `(dw, dh)`, and so on for the nine.
5. The rotated bounding box is placed against that anchor: left-anchored means the box's left edge sits at the anchor x, centre-anchored means its centre does, right-anchored means its right edge does. Same on the vertical axis. Only then is the anchor converted to page space with `PageTransform::to_pdf(written_rot)` and used as `(e, f)`.
6. For `tiled` (text only, P1), the same block is repeated on a lattice of `tile_spacing` points with the count derived from the page area; each tile is its own `BT … ET` inside the same `q … Q`.
7. For an **image** stamp (P1), the PNG/JPEG becomes an Image XObject (§8.4) drawn with `cm` at the same anchor and offset, with its own size in millimetres rather than a font size. The anchor maths is shared, which is why image stamps are cheap to add after text works.

Font size is constrained to 6–96 pt (default 24) and rotation to −90…90 in 15° steps (default 0), with 45° as a one-click preset. The 15° grid is not a limitation to work around: an arbitrary angle makes the centring maths in step 5 produce visibly off-centre stamps because the rotated box's corners no longer align with the page, and a user who wants 47° does not exist.

The text is escaped by `textcodec::escape_literal`: `\`, `(`, `)` become `\(` `\)` `\\`; bytes ≥ 128 or < 32 become `\ddd` octal. Characters outside WinAnsi are transliterated first (`—`→`-`, `’`→`'`, `“`/`”`→`"`); anything left unmappable becomes `?` and the dialog shows a one-line count of substituted characters before the user commits. Silently dropping a character in a "CONFIDENTIAL" stamp is not acceptable; silently substituting `?` and saying so is.

### 8.3 Page number — exact operators

Bottom-right, 10 pt, default offset, format `"{page} / {total}"`, page 3 of 12:

```
q
BT
/LBF1 10 Tf
0.2 0.2 0.2 rg
1 0 0 1 523.276 24 Tm
(3 / 12) Tj
ET
Q
```

The format is a **token template**, not an enum: `{page}`, `{total}`, `{page:03}` (zero-padded), `{date}`, plus a prefix and a suffix field. This is a strict superset of the four formats the first draft enumerated, and it removes the question "what if the user wants 'Page 3 — 12'?" from the code. Expansion happens in `pagenum.rs`; an unknown token is an inline validation error naming the token, not a silent literal.

The placement is derived, not hard-coded:

1. Resolve the anchor to a display-space point for `written_rot` (same nine-anchor table as §8.2), then add the user's offset in millimetres.
2. Convert that anchor to page space with `PageTransform::to_pdf` using `written_rot`.
3. Offset the baseline up by `0.212 · font_size` so the glyph bottoms sit on the anchor, and left by `string_width` for a right anchor, by half for a centre anchor. `start_at` is added to the page's plan index, not to the source page number, so "starting at 3" on a 12-page extract reads 3…14 while `{total}` stays 12.
4. Emit `Tm` with `a = 1, b = 0, c = 0, d = 1`.

`skip_first` and the shared `PageSelector` are applied before step 1, so a skipped page consumes no number and `{page}` stays contiguous.

The `display_rot` is **not** used here. A page with `/Rotate 90` that is asked for "bottom-right" gets a number at the visually bottom-right of the rotated page, which means a page-space position on one of the other edges. `tests/overlay_ops.rs` asserts this for all four rotations by checking the operator's `Tm` values against the expected corner.

### 8.4 Image XObject

```
<</Type /XObject /Subtype /Image
  /Width 2480 /Height 3508
  /ColorSpace /DeviceRGB
  /BitsPerComponent 8
  /Filter /FlateDecode
  /Length 1048576
>>
stream
… zlib-compressed RGB bytes, 3 per pixel, row-major, top row first …
endstream
```

Drawn with:

```
q
2480 0 0 3508 0 0 cm
/Im0 Do
Q
```

The image space is the unit square with origin at the **bottom-left** and y up, so `cm` maps it onto the destination rectangle. No `/Decode` array is needed for `/DeviceRGB`.

Two variants matter for `images_to_pdf`:

- **JPEG input is never re-encoded.** The file's own bytes are embedded with `/Filter /DCTDecode` and the dimensions and colour space read from the JPEG header. Re-encoding a 300 DPI client proof through a decoder and encoder pair is exactly the quality loss persona P2 would notice.
- **PNG with alpha** gets a separate `/SMask` XObject (`/ColorSpace /DeviceGray`, `/BitsPerComponent 8`, `/Filter /FlateDecode`) holding the alpha channel, referenced as `/SMask <ref>` on the image. The colour channel is flattened onto white first, so a transparent PNG composited onto the PDF page looks the same as in any image viewer.

Compression is `flate2` with `Compression::default()`. A 2480×3508 RGB image is 26 MB raw and roughly 8–14 MB compressed for photographic content, which is why `images_to_pdf` reports the output size before writing.

### 8.5 Crop

`/CropBox [llx lly urx ury]` in page space, and **nothing else**. `/MediaBox` and the page content are untouched, which is what makes "Reset crop" exact: removing the spec re-materialises the page from the pinned source, and the original view returns because nothing was destroyed. `docs/PRD-v1.1-native.md` §3.4 decides this, and the first draft's optional "also set `/MediaBox`" is removed — that option would have made Reset approximate for exactly the users who chose it.

Two disclosures are required in the dialog, in this order:

1. **Crop is not redaction.** Cropped-away content remains in the file and remains extractable by anyone who changes the box or copies the text. No redaction feature ships (PRD v1.1 §6), and a user who believes a crop removed a client's address from a proof is a liability the product must not create.
2. Viewers that ignore `/CropBox` will show the uncropped page. This is rare and it is the accepted cost of reversibility.

Annotations that fall outside the new crop box are kept in the file and clipped by the viewer. There is no option to drop them: deleting user data on a display operation is the wrong default, and PRD v1.1 §3.1 makes annotation preservation release-blocking.

The crop dialog accepts a drag rectangle with eight handles **and** numeric left/top/right/bottom fields in pt or mm with a unit toggle, because a proof trimmed to a printer's mark needs a number, not a drag. It applies to the current page, the selection, or all pages, and it is one undo step.

---

## 9. Memory budget

**Scope.** The tables below are arithmetic for the phase-1 build, not measurements. Phase-1 additions — TIFF and clipboard import, sanitise, encryption, repair, comparison, preflight and the new annotation and overlay modules — add small in-process state and are charged against the same 45 MB cap; TIFF export is the first thing dropped if measurement exceeds it. Phase-2 additions — `libellus-net`, its OAuth/TLS/keychain dependencies and the imported AI model pack — are feature-gated and outside this arithmetic; the cap binds the default build and the phase-2 build is measured separately.

Reference: A4 at 210 × 297 mm.

| DPI | Pixels | RGBA8 bytes |
|---|---|---|
| 72 | 595 × 842 = 0.501 Mpx | 2.00 MB |
| 96 | 794 × 1123 = 0.892 Mpx | 3.57 MB |
| 144 | 1191 × 1684 = 2.006 Mpx | 8.02 MB |
| 150 | 1240 × 1754 = 2.175 Mpx | 8.70 MB |
| 192 | 1588 × 2245 = 3.565 Mpx | 14.26 MB |
| 288 | 2381 × 3368 = 8.020 Mpx | 32.08 MB |

| Component | Worst case | Note |
|---|---|---|
| 5 textures at the 144 bucket | 40.1 MB | 5 × 8.02 |
| 5 textures at the 192 bucket | 71.3 MB | 5 × 14.26; only reachable at high zoom |
| 5 textures, cap-rule worst case | 64.2 MB | 4 × 8.02 + 1 × 32.08, because at most one texture may exceed the 192 bucket |
| One in-flight pdfium render | 14.3 MB | transient; a 192-bucket raster exists in pdfium's buffer before upload |
| 3 open pdfium documents | 120–300 MB | pdfium's parse is roughly 1.2–2× the file size for text-heavy files; the document LRU caps this at 3 |
| `egui` fonts (two bundled faces), meshes, atlas | 6–10 MB | independent of page count |
| Plan for a 1000-page document | ~0.1 MB | 1000 × 40-byte `PageEntry` + 1000 × 8-byte `Uid` keys |
| Annotation store, 500 annotations | ~0.2 MB | ~400 bytes each with quads |
| Undo history, 50 levels × 1000 pages | ~2 MB | 50 × 1000 × 40 bytes |
| Job thread: one `lopdf::Document` in and one out | 2 × file size | transient, freed on completion |

**Against the PRD v1.1 §5 targets, which are the numbers that bind:**

| Target | Budget arithmetic | Verdict |
|---|---|---|
| RSS at Home, no document, OCR never used ≤ 120 MB | No pdfium document open, no textures, ~10 MB of egui, plan empty. pdfium's library is *loaded* lazily on first open (ADR-14), so at Home only the binary and the UI exist. | Comfortable. The binding constraint is that OCR must not load models at startup (ADR-10). |
| RSS with 5 textures at 150 DPI ≤ 250 MB at 100 pages | 5 × 8.70 = 43.5 MB of texture + ~120 MB of one open pdfium document + 10 MB of UI + 2 MB of history ≈ **176 MB** | Inside, with ~74 MB of headroom for a heavier document parse |
| Same ≤ 350 MB at 1000 pages | Identical, because the plan is an index: 1000 pages costs 0.1 MB, not 8 GB of textures | Inside, and the gap between the two targets is real headroom rather than a claim |
| Cold start to interactive Home ≤ 500 ms | No pdfium load, no document parse, no OCR model. `settings.json` is the only file read. | Achievable only if pdfium is bound lazily. Binding at startup would put a library load on the critical path for a window that shows no page. |

**Ceilings, in `limits.rs`, each with a stated message:** warn above 1 GB of source bytes; refuse graft above 2 GB total or 20 000 pages; refuse a fourth simultaneous open pdfium document (evict the LRU one); refuse a texture above the 288 bucket.

The knob if measurement disagrees is the texture capacity and the 192 DPI cap, in that order. The one that must not be touched is the document LRU: closing and reopening a pdfium document costs a full re-parse. All numbers above are arithmetic from first principles, not measurements — PRD v1.1 §5 says the same about its own targets, and neither set has been observed.

---

## 10. Error taxonomy and its UI surface

`ErrorCode` is the contract. The UI maps code to presentation and never string-matches.

| Code | Trigger | Surface | Offered |
|---|---|---|---|
| `NotAPdf` | Header is not `%PDF-` | Inline message naming the file and the detected type; batch continues | Dismiss |
| `Damaged` | Parse fails part way, **or** a foreign annotation cannot be remapped during a save | Canvas error panel naming the page reached; for the annotation case, the save is refused and the document stays dirty with the page and object named | Try partial recovery, Open another file, Reveal in folder |
| `NeedsPassword` | Encrypted, user password required | Focused inline password field with the filename | Enter password, Cancel |
| `WrongPassword` | Decryption failed | Same field, "Incorrect password", no lockout | Retry |
| `Permissions` | Owner password forbids modification | Page operations disabled with the reason; Save disabled | Save a copy, if extraction is permitted |
| `PdfiumMissing` | Library not found on any of the four paths | **Full-window startup panel**, not a canvas error: cause, the four paths searched, the exact script to run | Copy path, Open docs, Quit |
| `PdfiumIncompatible` | Library loaded but wrong ABI or arch | Same panel, naming expected and loaded | Quit |
| `OcrModelMissing` | No local language pack at `--pack` or any default root | CLI failure and OCR dialog inline message naming every searched path; no pixels are read | Import pack, Choose directory |
| `OcrUnavailable` | A valid local pack was found, but this build has no pixel recogniser linked | `--recognize` failure names the missing engine and states that no words were invented; no success report and no written file | Use a build that includes recognition |
| `AiModelMissing` | No imported model pack (FR-114) at any searched path | Inline message naming every searched path | Import a model pack, Choose the pack directory |
| `EmptyPlan` | Zero pages | Blocked before the write; inline explanation | Select pages |
| `InvalidPlan` | An invariant failed | Toast plus `stderr` detail; treated as a bug and counted | Retry |
| `PageIndexOutOfRange` | Source shorter than the plan believes | Canvas banner: the file changed and can no longer be edited as opened | Save a copy, Reopen |
| `SourceMissing` | Pinned cache entry gone | Same banner | Save a copy |
| `SourceChanged` | Fingerprint mismatch before a destructive write | Confirmation naming the file and the change | Save a copy, Overwrite |
| `ReadOnly` | Target not writable or locked | Save disabled with the reason; Save a copy becomes the accent action | Save a copy instead |
| `DiskFull` | `ENOSPC` during a write | Error panel; original intact; document stays dirty | Save a copy elsewhere |
| `NoReduction` | Compress output ≥ input | Inline result; no file written | Dismiss |
| `TooLarge` | Above a ceiling | Refusal stating the number | Dismiss |
| `Unsupported` | e.g. `/UserUnit ≠ 1` | Inline message naming the construct | Dismiss |
| `Cancelled` | The user pressed Cancel | Silent; state returns to pre-operation; temp file removed | — |
| `Io` | Anything else | Error panel with the OS message in the detail line | Retry, Save a copy |
| `Internal` | A bug, including a caught panic | Error panel; increments the local-only counter surfaced in Settings when non-zero | Retry |

Two rules. No error is a modal except a confirmation that guards data. Every message states the cause and then the next action, in that order, without blaming the user.

---

## 11. Threading sequences

### 11.1 Open a file → first page on screen

```mermaid
sequenceDiagram
  participant U as User
  participant UI as ui/home.rs
  participant ST as state/session
  participant JT as job_thread
  participant CS as core::store
  participant RT as render_thread
  participant TC as texture_cache

  U->>UI: choose a file in the native dialog
  UI->>ST: open_path(path)
  ST->>JT: Run(JobKind::Open)
  JT->>CS: store.open(path)
  CS->>CS: hard_link to cache, else copy, else path only
  CS->>CS: fingerprint size, mtime, FNV-1a of head and tail
  JT->>JT: lopdf load, walk page tree, read Info dict
  JT-->>ST: Event::Opened(key, DocInfo)
  ST->>ST: build identity plan, uid per page, History empty
  ST->>TC: ensure_visible(first two pages, bucket 72)
  TC->>RT: RenderPage(page 0, 72 dpi, gen 1)
  RT-->>TC: PageRendered(72, gen 1)
  TC-->>UI: upload texture, slot Draft
  UI-->>U: page 1 visible at 72 dpi
  Note over TC: 150 ms idle timer starts
  TC->>RT: RenderPage(page 0, target bucket, gen 2)
  RT-->>TC: PageRendered(target, gen 2)
  TC-->>UI: replace texture, slot Settled
  ST->>ST: recents.touch(path), debounced prefs write
```

The window is interactive before `Event::Opened` arrives: Home renders, the Open button shows a pending state, and the canvas shows a page-shaped placeholder only once the first page's box is known. Nothing waits behind a full-document spinner.

### 11.2 Annotate → save

```mermaid
sequenceDiagram
  participant U as User
  participant UI as ui/viewer
  participant ST as state/session
  participant CORE as core::annot + pdf::save
  participant JT as job_thread
  participant D as Disk

  U->>UI: drag across text with the highlight tool
  UI->>UI: text_layer gives display rects per line
  UI->>CORE: quad::capture(rects, PageTransform with display_rot)
  CORE-->>UI: Vec<PdfQuad> in page space
  UI->>ST: commit(AddAnnotation(Highlight))
  ST->>ST: push undo snapshot, insert into annots[uid]
  ST-->>UI: repaint, annotation drawn from the model, not from the file
  U->>ST: Ctrl+S
  ST->>ST: validate, dirty, save_point candidate
  ST->>JT: Run(JobKind::Save, model.clone())
  JT->>CORE: write_document(model, store, dest, Replace, cancel, progress, materialisation)
  CORE->>CORE: graft page, copy third-party /Annots minus libellus:
  CORE->>CORE: resolve each CropRequest and write /CropBox only
  CORE->>CORE: copy /OCProperties, then apply /D /OFF and page /Properties
  CORE->>CORE: prepend each selected background before existing /Contents
  CORE->>CORE: remove deleted /NM serials from /Annots
  CORE->>CORE: resolve each /NM footprint in AnnotationStore
  CORE->>CORE: annot::write attaches the new annotation objects with /AP
  CORE->>CORE: overlay::render then overlay::write for watermark and page numbers
  CORE->>D: temp file, fsync, rename over the original
  CORE->>CORE: store.note_saved(written.path) refreshes the fingerprint
  JT-->>ST: Event::JobDone(ok, JobPayload { path, bytes, pages })
  ST->>ST: history.mark_saved(), dirty false
  ST-->>U: toast naming the file
```

`SaveMode` and `CollisionPolicy` are two vocabularies for one decision, and the diagram shows both: `JobKind::Save` carries a `SaveMode` — what the user asked for — while `write_document` takes a `CollisionPolicy` — what the writer is told, and the only thing it sees. `WriteBack` is `Replace`. Which policy `Copy` and `Extract` become is the job thread's choice and is **not fixed here**; it is not a detail either, because `KeepBoth` versus `Skip` decides whether an existing file is overwritten or the write is refused.

The annotation is visible on screen from the moment `commit` returns, because the viewer paints annotations from the model, not from a re-parsed file. That is what makes annotation feel instant and what makes undo of an annotation trivial.

### 11.3 OCR 200 pages → cancel

```mermaid
sequenceDiagram
  participant U as User
  participant UI as ui/dialogs/ocr
  participant ST as state/jobs
  participant JT as job_thread
  participant RT as render_thread
  participant OCR as core::ocr

  U->>UI: choose pages 1-200, language, press Run
  UI->>ST: start_job(Ocr, pages)
  ST->>JT: Run(Ocr, cancel token)
  JT-->>ST: Progress(Reading, 0, 200)
  loop each page until cancelled
    JT->>RT: synchronous rasterise at 300 dpi
    RT-->>JT: RasterImage
    JT->>OCR: recognise(image)
    OCR-->>JT: lines with boxes
    JT->>JT: accumulate text layer ops, not the image
    JT-->>ST: Progress(Recognising, n, 200) throttled to 10 per second
    JT->>JT: check cancel token at the page boundary
  end
  U->>UI: press Cancel
  UI->>ST: cancel(job id)
  ST->>JT: cancel token set
  JT->>JT: page boundary sees the token, deletes the temp file
  JT-->>ST: JobDone(ok = false, Cancelled)
  ST-->>U: no error, no partial file, dialog returns to configuration
```

The OCR job holds one page's raster at a time and drops it after recognition, so 200 pages of A4 at 300 DPI (35 MB each) never accumulate. Progress is emitted at page granularity and throttled, so a 200-page run produces roughly 200 events over its whole duration rather than one per word.

**Current source note.** The sequence above is the intended GUI wiring. T-26/T-44 implemented the reusable part: `ocr::recognise_pages` owns the page loop, progress and cancellation, and CLI `ocr --recognize` calls it with one page. There is no mounted OCR dialog and no `JobKind::Ocr` arm in the app's job thread yet, so the GUI boxes in this diagram are not present in this build. `StubOcrEngine` refuses pixel recognition after the pack check; no words are invented and no file is written. The diagram is kept because the core seam already has the shape it describes, not because the GUI sequence has been verified.

### 11.4 Images → PDF

```mermaid
sequenceDiagram
  participant U as User
  participant UI as ui/dialogs/convert
  participant ST as state/jobs
  participant JT as job_thread
  participant CV as core::convert
  participant D as Disk

  U->>UI: add 12 images, choose A4 fit, 12 pt margin
  UI->>UI: read each header only for dimensions and type
  UI-->>U: live total page count and estimated size
  U->>UI: press Create PDF
  UI->>ST: start_job(ImagesToPdf)
  ST->>JT: Run(ImagesToPdf, cancel token)
  loop each image
    JT->>CV: embed(image)
    alt JPEG
      CV->>CV: keep the file's bytes, /Filter /DCTDecode, no re-encode
    else PNG
      CV->>CV: decode to RGB, flatten alpha onto white
      CV->>CV: alpha channel to a separate /SMask
      CV->>CV: flate2 compress RGB
    end
    CV->>CV: page with /MediaBox sized to fit, image centred in the margin
    JT-->>ST: Progress(Encoding, n, 12)
  end
  CV->>D: temp file, fsync, rename
  JT-->>ST: JobDone(ok, page count and output size)
  ST-->>U: result summary with Reveal in folder
```

### 11.5 PDF → PNG batch

```mermaid
sequenceDiagram
  participant U as User
  participant UI as ui/dialogs/convert
  participant JT as job_thread
  participant CV as core::convert
  participant RS as render_thread
  participant D as Disk

  U->>UI: choose PNG, 150 dpi, pages 1-40, destination folder
  UI->>UI: compute expected filenames stem_p001.png and so on
  U->>UI: press Export
  UI->>JT: Run(ExportImages, cancel token)
  loop each page
    JT->>RS: rasterise(key, index, 150 dpi, rotation)
    RS-->>JT: RasterImage RGBA8
    JT->>CV: encode png
    CV->>D: write file directly, no temp needed for a new file
    JT->>JT: drop the raster before the next page
    JT-->>UI: Progress(Rasterising, n, 40)
  end
  JT-->>UI: JobDone with per-file results
```

Batch export writes straight to the destination because the destination does not exist yet. `write_document`'s atomic temp+rename exists to protect an existing file; a new PNG has nothing to protect, and a temp file would double the I/O for a 40-page batch.

### 11.6 Search across 1000 pages

```mermaid
sequenceDiagram
  participant U as User
  participant UI as ui/text_layer + state/search
  participant RT as render_thread
  participant CORE as core::search
  participant TC as texture_cache

  U->>UI: Ctrl+F, types "withdrawal"
  UI->>UI: debounce 120 ms, increment search generation
  UI->>RT: Search{key, pages 0..999, query, case_sensitive, gen, cancel}
  Note over RT: text extraction is a pdfium call,<br/>so the scan runs on the thread that owns pdfium
  loop each page, until cancelled or generation changes
    RT->>RT: extract text for this page, cached by (key, index)
    RT->>CORE: match(query, lines, case_sensitive)
    CORE-->>RT: matches, each with a rect and a snippet
    RT-->>UI: SearchHits{generation, index, hits}
    UI->>UI: append to results, update "n of m", repaint
    Note over RT: cancel token checked between pages,<br/>which is under 100 ms because one page is single-digit ms
  end
  RT-->>UI: SearchDone(gen, scanned, cancelled)
  U->>UI: press Enter on a hit
  UI->>TC: ensure_visible(hit page, target bucket)
  UI->>UI: scroll to the hit, paint the match overlay in accent
```

Two properties this buys, both from PRD v1.1 §5: first hits appear within 300 ms because the scan streams per page rather than returning at the end, and cancellation lands within 100 ms because the boundary is one page's extraction. The two mechanisms in the command answer two different questions. **Supersession** is the generation: typing another character increments it, and an in-flight scan for a query the user has already replaced is discarded at its next page boundary. **Stopping** is the cancel token: the user pressed Escape or closed the find bar, and the query is still the one they asked for but is no longer wanted. A command that carried only one of them would either show results against a stale query or leave a spinner the user could not stop.

### 11.7 Fast scroll → idle re-render

Covered in §6.3; it is the same state machine, and it is the one that decides whether PRD M5 is met.

---

## 12. Risk register

Ordered by how much of the design is invalidated if the risk is real. **Nothing here has been compiled, and the pdfium model cannot be exercised in this environment at all.**

| # | Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|---|
| R1 | `pdfium-render`'s API differs from expectation — binding, render config, bitmap format, text page iteration. This is the largest unverifiable surface, because no pdfium binary exists here and none can be created. | High | High — the entire viewer, the text layer, highlight capture and PDF→PNG depend on it | All pdfium contact is behind `libellus-render`'s five files, and the crate's public surface is three functions. `library.rs` is the only `unsafe`. `PLAN.md` T-06 and T-07 front-load it: fetch the binary, bind it, print the version, render one page to a file, before any UI exists. If the binding API is wrong, one file changes. If the *library* cannot be fetched on the target platform, the app is not shippable and that is known at T-06, not at T-31. |
| R2 | `/QuadPoints` ordering or `/AP` opacity semantics are wrong, so every highlight is inverted or double-faded | Medium | Medium — visible on every annotation, in every reader | Both are isolated to one function each (`quad::to_array`, `ap::opacity_policy`) and both are checked by eye at T-18 against a written file. `tests/annot_write.rs` asserts structure, not appearance; the appearance check is a human looking at one file. |
| R3 | lopdf's graft mishandles a real-world construct: object streams, cross-reference streams, `/Resources` inherited two levels up, a page tree whose `/Kids` are not all pages | High | High — the core operation produces a wrong file, and only some inputs fail | The graft is three small modules with the invariants written as comments. `tests/support/fixtures.rs` generates eleven fixture classes with lopdf at test time — no binary fixture is committed, which is the only way to have fixtures in an environment that cannot author a PDF. `inspect` makes a wrong output legible. Fail closed: if a remap raises, return `Damaged` rather than write a file. |
| R4 | The design cannot be validated end to end because nothing can be built in this environment. Every acceptance check in `PLAN.md` that says "compile" is a promise, not a result. | Certain | High — the plan may be wrong in ways only a compiler finds | Every acceptance check is written to be checkable by *reading* where possible, and the plan orders work so that the first thing built (T-01…T-05, the CLI) is also the thing that can be verified with no window and no pdfium. The `[VERIFY]` register in `PLAN.md` §8 lists 23 API assumptions with fallbacks, and each task's own `[VERIFY]` table lists the local ones. |
| R5 | `egui`/`eframe` version drift breaks the API assumed here (`run_native` signature, `ViewportBuilder`, `ScrollArea::show_viewport`, `load_texture`, AccessKit hooks) | Medium | Medium — mechanical, but it touches every UI file | Pin exact versions in `Cargo.lock` and never `cargo update` mid-plan. All of the assumed API is in `app.rs`, `ui/shell.rs` and `render/texture_cache.rs`; a signature change is a compile error in three files, not a redesign. |
| R6 | A save starves rendering anyway, because the job thread and the render thread contend for disk or for the OS file cache during a 500-page write | Medium | Medium — a visible stutter during save, which is PRD v1.1 §5's 60 fps row | Two threads is the mitigation; the fallback is to keep the 5-entry texture cache warm during a save (do not evict while a job is running) and to render the current page at the draft bucket before the write begins. |
| R7 | The texture cap of 5 is wrong for a 2-page-per-viewport layout at high zoom, producing visible re-render churn while scrolling slowly | Medium | Low — annoyance, not failure | The cap is a constant in one file, and PRD v1.1 FR-28/29 already permits 3–5, so raising it is not a scope change. The measured lever order is: raise the cap toward the top of that range, then lower the 192 bucket ceiling, then cache the draft texture alongside the settled one. |
| R8 | No pixel recogniser is linked, so a scan cannot produce searchable text from pixels | Certain in this build | Low — the missing step is explicit and no false words are written | `OcrEngine` is unconditional and `StubOcrEngine` validates the local pack and raster, then refuses with `OcrUnavailable`. The page loop, progress, cancellation and `Tr 3` writer are real and tested beside the modules; a real engine replaces one file. There is no download path and no bundled model. `DEVIATIONS.md` records the fallback, and every recognize report says no words were inferred. |

Deliberately not on this list, because they are settled: the double-rotation bug (ADR-06, with a named regression test), the lost-bookmark bug (QA-10, closed in the graft's catalog handling), the wrong-file-deleted-on-cancel bug (QA-03, closed by returning the actual written path), and the job-id-never-returned bug (QA-05, closed by `Event::JobDone` carrying the `JobId`).

---

## 13. What "no build" costs us, stated plainly

- No crate version is confirmed. `Cargo.lock` does not exist yet; the first task creates it and every `[VERIFY]` is resolved against what it resolves to.
- The pdfium binding cannot be tested here at all: the library is not present, cannot be downloaded, and no code can run. The design treats "pdfium is absent" as a first-class application state (ADR-14) precisely because that state is the one this environment is permanently in.
- No PDF can be rendered, so no visual acceptance check can be performed in this environment. `inspect` and the structural assertions in `tests/` are the substitute; they verify the bytes, not the appearance.
- No performance number can be produced. The memory budget in §9 is arithmetic from first principles, not a measurement. The targets in `docs/PRD-v1.1-native.md` §5 remain targets, and that document says the same about itself.
- **Reconciliation with PRD v1.1.** This document was written against PRD v1.0 plus the product owner's directives and was then reconciled with `docs/PRD-v1.1-native.md`. Eight PRD v1.1 decisions changed it (baked overlays, the overlay parameter surface, bundled-and-imported OCR models, crop writing `/CropBox` only, the ≤45 MB installer budget, a 3–5 texture cache, tabs, and search). Three clauses were raised with the product owner as defects and **corrected in the PRD**: `/AP` for Highlight and Ink, no geometric transform on `/Rotate` change, and page-content rather than whole-file byte identity for untouched pages. `native/docs/ADR.md`'s reconciliation section records all eleven with reasons and outcomes. PRD v1.1 §1's carry-over list is otherwise untouched — the page plan, source store, single write path, dirty model, Organize operations, tools behaviour and design tokens are unchanged.
- **Identifier convention.** `N-xx` is **retired** — no document in this workspace uses it for anything. `FR-xx` is a PRD v1.1 requirement, `R-xx` a PRD v1.0 requirement cited but never redefined, `T-01`…`T-31` a plan task, `B1`…`B6` a batch. The table is at the top of this document.
