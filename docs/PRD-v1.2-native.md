# Libellus — PRD v1.2 (delta)

**This is a delta against `docs/PRD-v1.1-native.md`.** It contains only what changes. Every requirement already specified in v1.1 is cited by its `FR-xx` id and is not restated, renumbered or redefined. Nothing in this document has been built, compiled or run; every acceptance criterion below is checkable by reading a file or by running one `libellus-cli` command, and none has been checked.

| | |
|---|---|
| Product | Libellus |
| Version | 1.2 — scope expansion in two phases |
| Upstream | `docs/PRD-v1.1-native.md` (FR-01…FR-34, binding), `native/docs/ARCHITECTURE.md` v2.0 (§1, §2, §9, §10 cited), `docs/PRD.md` v1.0 (R-xx, cited only) |
| Identifier rule | `FR-01…FR-34` are frozen. This document issues `FR-35…FR-83` only. |

## 1. What this document changes

v1.1 specified 18 capabilities for a local page editor. The product owner has expanded the scope to 40, in two phases. **Phase 1** (24 features, 16 task groups) adds the things a page editor needs to be complete for daily work — text markup, comment management, bookmarks and links, size- and bookmark-based splitting, Bates numbering, sanitisation, encryption, repair, comparison and preflight, batch and recorded actions — plus the renderer and shell behaviours the architecture already assumes but v1.1 never stated as requirements. **Phase 2** adds network features: cloud connectors, a local-model AI assistant, and review/eSign/audit/admin/analytics that require a service. Phase 2 reverses a product principle that v1.1 called an invariant, and §5 names that reversal and its consequences rather than absorbing it quietly.

Three constraints bind every requirement below and are not negotiable by any FR in this document: **installer ≤ 45 MB**, **offline by default**, **no download path of any kind for model packs**. Where a phase-2 requirement presses on one of them, §5 says so.

## 2. Phase 1 requirements — FR-35 … FR-72

38 new requirements across the 16 task groups. Each acceptance criterion is a file to read or one `libellus-cli` command; where the command or flag does not exist yet, the criterion is the reason it must be added.

| ID | Requirement | Acceptance criterion | Task group |
|---|---|---|---|
| FR-35 | pdfium discovery and binding: four search paths in the ADR-14 order (env override, `vendor/pdfium/<platform>/`, system path, adjacent to the binary), bound lazily on first open and never at startup | `libellus-cli probe <file>` exits 78 and prints the four searched paths when the library is absent; exits 0 and prints the page count when present | Renderer |
| FR-36 | Texture cache: LRU capacity exactly 5, DPI buckets 72/96/144/192/288, per-page generation counters, and at most one resident texture above the 192 bucket | Reading `render/texture_cache.rs` shows `CAPACITY = 5` and five bucket constants; the cache test asserts that a sixth page evicts the least-recently-used entry and that the cap rule holds | Renderer |
| FR-37 | Page transform: one implementation of display↔page-space mapping for all four rotations, used by annotation capture, crop, overlay placement and hit-testing | `geom.rs` declares `PageTransform` and no second matrix implementation exists under `ui/`; the quad test covers 4 rotations × 4 corners and a 10 000-point round trip | Renderer |
| FR-38 | Native window with a minimum size, and a full-window startup failure panel when pdfium or a model pack is missing | `main.rs` calls `run_native` with a `min_inner_size`; `ui/startup_error.rs` is the only screen reachable when the error code is `PdfiumMissing` or `OcrModelMissing` | Shell |
| FR-39 | Per-page failure badge: a page whose render fails shows a badge naming the reason and the rest of the document stays usable | `ui/page_paint.rs` branches on `RenderUnavailableReason` and paints a badge; the failure is never escalated to a modal or a document-level error | Viewer |
| FR-40 | Replace page: substitute one page's content with a page from another PDF, in place, preserving the page count and the page's position | `libellus-cli pages --replace 7:donor.pdf#2` writes a file where `inspect` reports page 7's `/MediaBox` equal to the donor page's and the page count unchanged | Organize |
| FR-41 | Collision policy on every write: Replace / Skip / Keep both, chosen once per batch, reported per file | Running the same `split` twice into one directory reports each output as exactly one of `replaced`, `skipped`, `kept-both` in the JSON result | Crop and save |
| FR-42 | Split by target file size | `libellus-cli split --by-size 5M` produces files each ≤ 5 MiB, except a single page that alone exceeds the target, which is written alone and reported | Merge, split, compress |
| FR-43 | Split at bookmark boundaries, by outline level | `libellus-cli split --by-bookmark --level 2` writes one file per level-2 outline entry, named from the entry title; `inspect --outline` on each output reports that title | Merge, split, compress |
| FR-44 | Compress presets: `web`, `print`, `archive`, each a stated policy over image downsampling and stream compression | `compress --preset web` on the 200-page fixture writes a smaller file and `inspect --images` reports every image at or below the preset's DPI cap; `--preset archive` re-encodes no image, leaving `/DCTDecode` streams byte-identical | Merge, split, compress |
| FR-45 | Custom image quality for compress: one 1–100 value applied to re-encoded images, with the count of re-encoded images reported | `compress --image-quality 60 --json` reports `images_reencoded > 0` and a smaller output; at `--image-quality 100` it reports `images_reencoded = 0` | Merge, split, compress |
| FR-46 | Sanitise before sharing: remove metadata, document scripts, hidden optional-content layers and embedded files | `libellus-cli sanitise in.pdf -o out.pdf`, then `inspect --json` reports no `/Info` key except `/Producer`, no `/Names /JavaScript`, no `/OpenAction` script, no `/EmbeddedFiles`, and no `/OCProperties` entry marked off | Metadata and sanitisation |
| FR-47 | Strikeout annotation, with the same quad capture and generated `/AP` as highlight | `libellus-cli annot --strikeout --page 3 --quad …` then `inspect` reports `/Subtype /StrikeOut` with 8 numbers per quad line and a `/AP` Form XObject | Annotations |
| FR-48 | Underline annotation, same rules | `inspect` reports `/Subtype /Underline` with 8 numbers per quad line and a `/AP` Form XObject | Annotations |
| FR-49 | Annotation inspector: list every annotation on a page or in the document with type, author, colour, page, and jump to it; foreign annotations listed as read-only | `libellus-cli annot --list --page 3 --json` returns the same set `inspect` reports for that page, including third-party annotations flagged `editable: false` | Annotations |
| FR-50 | Comment management: sort by page, author or date; filter by author and by resolved state; export a summary | `annot --summary --json` emits one record per annotation with author, page, date, body and `resolved`; `--filter-author` reduces the set and the run reports both counts | Annotations |
| FR-51 | Dynamic stamps: Approved / Draft / custom text plus an automatic date-time, placed through the nine-anchor model | `watermark --stamp approved` then `inspect --content page1` shows a `Tj` whose string contains today's date in the configured format | Stamps and overlays |
| FR-52 | Custom image stamps: a user-supplied PNG or JPEG placed at an anchor with scale and opacity | `inspect` reports an `/XObject /Subtype /Image` on the target page and an `/ExtGState` whose `/ca` equals the requested opacity | Stamps and overlays |
| FR-53 | Header and footer blocks: left, centre and right slots with the token template, independent of page numbers | `inspect --content` on a 3-page file shows the header text once per page in the expected corner; a page excluded by the range has no header operator | Stamps and overlays |
| FR-54 | Bates numbering: prefix, suffix, fixed width, start value, and continuation across a batch | `watermark --bates "ACME-" --width 6 --start 1` across two files yields `ACME-000001` continuing into the second file; `inspect --content` finds each string | Stamps and overlays |
| FR-55 | Bookmarks: create, edit, delete and nest to arbitrary depth, written as `/Outlines` and preserved by every later save | `bookmarks --add "Ch 1" --page 3` then `inspect --outline` reports the tree with title and destination page; a nested add reports depth 2 under its parent | Bookmarks and links |
| FR-56 | Internal links: a link annotation whose destination is a page in the same document | `links --add --page 1 --rect … --target-page 5` then `inspect` reports `/Subtype /Link` with `/Dest` naming page 5 | Bookmarks and links |
| FR-57 | External links: a link annotation with a `/URI` action | `inspect` reports `/Subtype /Link` with `/A << /S /URI /URI (https://…) >>` | Bookmarks and links |
| FR-58 | Export RTF | `text --format rtf` writes a file starting `{\rtf1` whose text equals the `--format txt` output, with page breaks as `\page` | Export |
| FR-59 | Export HTML | `text --format html` writes one `<section>` per page, no invented headings, and text content equal to the txt output | Export |
| FR-60 | Export TIFF | `convert --format tiff` at 150 DPI writes TIFF output with one image per page, the file count and IFD count reported | Export |
| FR-61 | New blank document: n pages at a chosen standard size | `libellus-cli new --pages 3 --size a4 -o blank.pdf` then `probe` reports 3 pages and an A4 box | Import |
| FR-62 | Image from clipboard as a new page or a new document | The clipboard path in `ui/dialogs/import.rs` calls the same `images_to_pdf` entry point as the file path, with no second encoder; the file path is covered by `convert --image` | Import |
| FR-63 | PDF Portfolio with attachments: attach files, list them, extract them byte-identically | `attach add a.pdf --file notes.txt` then `inspect --attachments` reports `notes.txt` with its size; `attach extract` writes bytes equal to the original | Import |
| FR-64 | AES-256 encryption with an open password | `encrypt --aes256 --user-password …` then `probe` reports `encrypted: true` and the AES-256 security handler; a wrong password exits with the `WrongPassword` code | Security and repair |
| FR-65 | Open password: the document opens only with the password | `probe` without a password reports `needs_password: true` and no page count; with the password it reports both | Security and repair |
| FR-66 | Permissions restricting print, copy and edit, honoured by the app as disabled commands with a reason | `encrypt --no-print --no-copy --no-edit` then `probe --permissions` reports all three false; the command registry marks those three commands unavailable with a reason string | Security and repair |
| FR-67 | Repair: rebuild a damaged xref or page tree and report what was reconstructed | `libellus-cli repair truncated.pdf -o fixed.pdf` exits 0, `probe` on the output reports the recovered page count, and the run prints the number of objects rebuilt | Security and repair |
| FR-68 | Compare two versions: text diff and visual diff, with a report | `compare a.pdf b.pdf --json` emits a per-page `changed` flag, the text diff for changed pages and a rendered-pixel difference ratio; two identical files report zero changed pages | Compare and preflight |
| FR-69 | Preflight: ICC / OutputIntent presence, font embedding, image resolution below a threshold | `preflight in.pdf --min-dpi 150 --json` emits one finding per issue with page, category and severity; a file with a non-embedded font produces that finding | Compare and preflight |
| FR-70 | Batch queue across files for convert, OCR, compress and watermark, with per-file results and cancel | `libellus-cli batch --job convert --files a.pdf b.pdf --out dir/` writes one result record per input and continues after a per-file failure | Batch and packaging |
| FR-71 | Action Wizard: record a sequence of operations and replay it on other files | `action run plan.json --files a.pdf b.pdf` replays and reports per-file results; `action record` writes the same JSON shape from an interactive session | Batch and packaging |
| FR-72 | macOS packaging: an app bundle with the pdfium dylib inside, with the signing and notarisation steps written down | `packaging/macos/README.md` states the bundle layout and the exact commands; no criterion here requires running them, because no command can be run in this environment | Batch and packaging |

### 2.1 Group items already specified in v1.1 — cited, no new ID

These were named in the scope brief but are not new. They keep their v1.1 ids, and the architect must not re-specify them.

| Group item | Already specified as |
|---|---|
| Continuous vertical scroll, virtualisation, zoom ladder, text layer and selection | FR-34, and v1.1 §1 carry-over of R-05, R-06, R-09, R-11 |
| Tabs, command palette, keyboard-only access to every command, design tokens | v1.1 §1 carry-over of R-32, R-35, R-38, G-1; FR-32 for the bundled font |
| Thumbnail reorder, rotate, delete, duplicate, extract, insert from file | v1.1 §1 carry-over of R-14…R-21 |
| Crop box only, reset crop, write-back / save a copy / extract, dirty state | FR-23, FR-24; R-22, R-28, R-29 |
| Merge; split by range; lossless compress with the no-reduction guard | R-24, R-25, R-26 |
| Metadata editing | R-27 |
| Highlight, ink, sticky note, text comment, all with `/AP` | FR-01…FR-08 |
| Text and image watermark, tiled watermark, page numbers | FR-09…FR-14 |
| PDF→text, PDF→Markdown, PDF→PNG/JPG, images→PDF | FR-20…FR-22 |
| Offline OCR with an imported pack, invisible text layer, streaming search | FR-15…FR-19, FR-30, FR-31 |
| Fast-scroll draft → settled rendering, low-res during motion | FR-29 |

## 3. Phase 2 requirements — FR-73 … FR-83 (network)

**Phase 2 is scheduled, not refused.** These are real requirements with a phase boundary. **Dependency note:** FR-73…FR-76 need a new `libellus-net` crate and the reversal recorded in §5; they cannot ship while `libellus-app`'s dependency graph is audited as socket-free. FR-77 and FR-78 need an imported model pack and no network at all. FR-79…FR-83 need a service that someone operates; **they cannot ship until that service exists**, and no client work makes them ship earlier.

| ID | Requirement | Acceptance criterion | Task group |
|---|---|---|---|
| FR-73 | Google Drive connector: browse, open, save back, with client-side OAuth 2.0 plus PKCE and tokens in the OS keychain | Reading `crates/libellus-net/src/providers/google.rs` shows the PKCE flow and that token material is passed to the keychain crate and never to `serde`; `settings.json`'s shape has no token field | NET-A |
| FR-74 | OneDrive connector, same shape and same token rule | As FR-73, for `providers/onedrive.rs` | NET-A |
| FR-75 | Dropbox connector, same shape and same token rule | As FR-73, for `providers/dropbox.rs` | NET-A |
| FR-76 | Box connector, same shape and same token rule | As FR-73, for `providers/box.rs` | NET-A |
| FR-77 | Degrade to offline with no data loss when the network fails: a failed connector operation leaves the local document and its dirty state exactly as they were | The connector write path returns a `CoreError` with a stated code before any local state is mutated; reading the module shows the local save and the upload are separate steps, in that order | NET-A |
| FR-78 | AI assistant: summarise the open document | `libellus-cli ai summarize` with no model pack present exits with a stated error naming the searched paths and opens no socket; with a pack it writes a summary citing page numbers | NET-B |
| FR-79 | AI assistant: question and answer over the open document, with page citations | The prompt is assembled from extracted text only; reading the module shows no HTTP client and no download call, and every answer carries at least one page reference | NET-B |
| FR-80 | Review via share link, on a service | The client command is unavailable with the reason "requires a configured review service"; the upload and link-display code is the only client half | NET-C |
| FR-81 | eSign send-and-track, on a service | The client records the status the service returns and never asserts signature validity in any string it displays; the status enum has no `valid` variant | NET-C |
| FR-82 | Audit trail, on a service | Events are appended by the service; the client's only obligation is a stable document identifier, and reading the client shows no event queue | NET-C |
| FR-83 | Team admin and analytics, on a service | Roles, seats and usage figures exist only in the service; no client telemetry is added, and the client emits no event that the service does not already receive from the operation itself | NET-C |

## 4. Non-goals

Each is refused for a stated reason, and none may be softened into a later phase by a reader.

| Non-goal | Reason |
|---|---|
| **Text editing with automatic reflow** — change font, size or spacing and let paragraphs re-lay-out | This is a text layout engine plus content-stream rewriting. The product is a page editor, not a word processor. It is a second program, not a missing feature. |
| **Object layers and Photoshop round-trip** | pdfium exposes no layer model, and a PSD handoff is an integration with another application's file format. |
| **JavaScript in forms, and interactive form fields** | v1.1 §6: a page reorder must never become the step that executes another document's scripts. `/Widget` is preserved and never rendered as a field. |
| **Permanent redaction** | v1.1 §6. Crop is documented as *not* redaction; a user who believes a crop removed a client's address is a liability the product must not create. |
| **Web, iOS and Android builds** | eframe plus a native pdfium binary is a desktop architecture. Other platforms need a different renderer. |
| **Multimedia and 3D** | pdfium cannot render them. |

## 5. Decisions this document reverses

Each is named with its consequence. A reversal that is not listed here is not authorised.

| Decision reversed | Where it was made | Consequence, stated |
|---|---|---|
| **PP1 — "offline is an invariant, not a setting"** | v1.0 §3, carried by v1.1 §6 | **Superseded for phase 2.** Offline remains the default and the only behaviour of the phase-1 build. The network audit changes shape: it is no longer "no HTTP client is linked anywhere" but "only `libellus-net` may open a socket, and the default build does not include it". A grep for `std::net` in the default build must still find nothing. |
| **R-37 — zero network capability** | v1.0 §5 | Superseded for phase-2 builds. Unchanged for the default build. |
| **"A feature that requires a network call is rejected"** | v1.0 PP1, last sentence | Superseded. A feature that requires a network call is now a phased requirement, provided it degrades to offline without data loss (FR-77). |
| **"No accounts"** | v1.1 §6 | Superseded for phase-2 features only. A local-only session remains fully valid with no account, no sign-in prompt and no cloud affordance on Home. |
| **"No network client"** | `ARCHITECTURE.md` §1, line 28 | Superseded. The component graph gains `libellus-net`, feature-gated, and §1's sentence must be rewritten rather than left to contradict the crate list. |
| **The Home footer copy "Runs entirely on this machine. No document ever leaves it."** | v1.0 §6.1 | **Becomes false the first time a user opens a Drive file.** It must be reworded in the phase-2 build. This is not cosmetic: it is a factual claim in the UI, and v1.1 §6 permits that strip only as a factual claim. |
| **"No telemetry"** | v1.1 §6 | **Not reversed**, on one condition: FR-83 analytics are derived server-side from events the service already holds. Client-side analytics would be a separate reversal and needs its own decision. |
| **Installer ≤ 45 MB** | v1.1 §5 | **Not reversed, but at risk.** TLS, HTTP, OAuth, TIFF decoding and clipboard access all add size. Consequence: the cap binds the default build; phase-2 crates are feature-gated. If one build must carry everything, the cap has to rise and that is the owner's decision, not this document's. |

## 6. Open questions

| # | Question | What would settle it | Default if unanswered |
|---|---|---|---|
| 1 | Does the 45 MB cap bind the default build only, or one build with connectors included? | A size measurement of `libellus-net` plus TLS, which cannot be taken here | Cap binds the default build; connectors ship behind `--features net` |
| 2 | Does a phase-2 account replace local identity, or coexist with it? | Owner decision | Coexist: local use never requires an account |
| 3 | May the client send usage events, or is analytics server-derived only? | Owner decision, because it reverses v1.1 §6 | Server-derived only |
| 4 | In eSign, is Libellus a courier of a signature or a party to it? | Legal review, outside this document | Courier; no signature-validity claim anywhere in the UI |
| 5 | Split by size: is a page that alone exceeds the target written alone, or refused? | Owner preference | Written alone and reported as an exception |
