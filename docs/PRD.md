# Libellus — Product Requirements Document

| | |
|---|---|
| Product | Libellus |
| Tagline | The PDF workspace that respects your machine. |
| Version | 1.0 — v1 scope, approved for architecture |
| Owner | Product |
| Repo | https://github.com/Kagachi21/Libellus |
| Status | Greenfield. Nothing in this document has been built or benchmarked. |

---

## 0. Conventions

- **Priority**: P0 must ship, P1 should ship, P2 may slip.
- **Requirement language**: *must* (blocking), *should* (expected), *could* (optional).
- **Reference machine** for every performance number in this document: 4-core CPU at or above Intel i5-1135G7 or Apple M1, 16 GB RAM, SSD, integrated graphics, 1280x800 logical window, Windows 11 / macOS 14 / Ubuntu 24.04.
- **Locked technical constraints** (not to be revisited in this document): Tauri 2 desktop shell; React 19 + TypeScript + Vite frontend; hand-written CSS design system with no utility framework and no component library; pdf.js for rendering in the WebView; lopdf for all PDF mutation in the Rust backend; no external binaries, no Ghostscript, no Python, no network calls; 100% offline, no telemetry, no accounts.

---

## 1. Problem statement

Knowledge workers who touch PDFs daily choose between two bad options.

**Heavyweight desktop suites** — Adobe Acrobat Pro, Nitro Pro, Foxit — install 1-3 GB, launch in 5-15 seconds, and greet the user with sign-in prompts, cloud upsells, and trial banners. The user pays for a feature set where roughly 90% is never touched.

**Web tools** — Stirling-PDF, Smallpdf, iLovePDF — are quick to reach but require uploading the document to someone else's server. For contracts, medical records, ID scans, and internal financials this is a compliance violation rather than a preference. It is also, for many users, simply not permitted by their employer.

A third option is technically viable now but rarely executed well: a native desktop binary written in Rust, where the UI is a WebView and all PDF mutation happens in-process. That combination yields a ~10 MB installer, sub-second cold start, and zero network capability — but only if the product is designed with discipline rather than as a 50-tool feature checklist.

Libellus is that option. It is not a smaller Acrobat. It is the 20% of Acrobat that 95% of users actually need, done fast, done offline, and done with a UI that does not look machine-generated.

### 1.1 Non-goals for v1

Explicitly out of scope. Do not build, do not scaffold, do not leave disabled menu entries hinting at them:

OCR and text recognition; PDF to DOCX/XLSX/PPTX conversion; direct text-block editing or reflow; digital signatures and certificates; interactive form filling; annotations, highlighting, comments, or markup; cloud sync or sharing; printing; PDF creation from a blank page; e-signature workflows.

Anything not present in the P0/P1 pool in section 5 is out of scope by default.

---

## 2. Personas

### P1 — Dr. Amara Osei, 38, Clinical Research Coordinator (primary)

Handles 60-150 page regulatory PDFs every day: protocols, consent forms, site reports. She routinely splits a 200-page submission packet into per-site bundles, removes the wrong appendix, and merges site responses back into one file. Her employer's IT policy forbids uploading patient-adjacent documents to third-party sites, which eliminates every web tool before evaluation begins. She has Acrobat Pro and resents it: eleven seconds to open, and a sign-in prompt for a cloud account she never asked for. Success for her is opening a 150-page PDF, jumping to page 87 by typing, extracting pages 87-94 to a new file, saving it, and being back in her email inside 90 seconds.

### P2 — Tomas Herrera, 27, freelance graphic designer (primary)

Receives client-supplied PDFs of every quality: 300 MB print proofs, four-page invoices, scans of signed contracts at twelve degrees of rotation. He needs to rotate and reorder pages, strip a file down so it can be emailed, fix metadata so the delivered file says the right title and author instead of "Microsoft Word - final_FINAL_v3", and export a copy without touching the client's original. He judges software visually within five seconds, and a purple gradient with a rounded card grid will make him distrust the tool before he tests a single feature. Success for him is an 8 MB deliverable instead of a 40 MB one, with correct metadata, produced without opening Photoshop.

### P3 — Kenji Watanabe, 45, IT Manager at a 200-person law firm (secondary, evaluator)

Does not use the tool daily but decides whether 200 people do. His criteria: install without unnecessary admin escalation on all three platforms, zero outbound network traffic (he will run it behind a firewall and check with a packet capture), no account provisioning, no auto-update channel that phones home, and a licence legal can read in one sitting. He is the gate for the entire deployment. One unexpected HTTPS request to a telemetry endpoint disqualifies the product outright. Success for him is installing on a locked-down test machine, running a full session, observing zero packets, and signing off.

**Not designed for in v1**: the casual user who opens one PDF a month. They will use whatever their OS ships. We do not optimise for them and we do not add features for them.

---

## 3. Product principles

Five, maximum. Each is a testable rule rather than a slogan. A proposed feature that violates one is cut or reshaped.

### PP1 — Offline is an invariant, not a setting

Run the app with the network interface disabled, and separately with a firewall dropping all egress. Every P0 and P1 feature must behave identically. Inspect the binary's outbound connections across a full session: the count must be zero, and no HTTP client dependency capable of making one may be linked. A feature that requires a network call is not a P2 — it is rejected.

### PP2 — Anti-slop: the UI must look authored, not generated

The following are prohibited outright:

- Purple or indigo-to-pink gradients as a brand or hero treatment. No gradient used as decoration; gradients are permitted only as a functional depth cue, if at all.
- Emoji used as an icon. All icons come from one consistent monochrome vector set at 1.5px stroke on a 16/20/24px grid.
- Uniform border radius on everything. At most two radii in the system: 4px for controls, 8px for panels. No pill-shaped buttons. No 20px+ radius on cards.
- Drop shadows as the default separation device. Separation comes from 1px hairline borders and surface tokens, not blur.
- Card-grid layouts where a list or a table is the correct structure.
- Filler copy: "Seamlessly manage your documents", "Unlock your workflow", "Powered by AI". Any string that would survive being deleted is deleted.
- Empty states consisting only of an illustration. Every empty state states the next action in one imperative sentence.
- Animated entrance effects on data. Motion is limited to state transitions under 150 ms and is disabled entirely under `prefers-reduced-motion`.
- A single density toggle, a "compact mode", or any duplicate layout mode that doubles the design surface without a validated need.

**Design-review test**: screenshot any screen; a reviewer must be able to name the specific typographic and spacing decisions without saying "it looks like a template". If two different screens cannot be distinguished by layout structure, the design has failed.

### PP3 — The document is the interface; chrome recedes

With a document open, the canvas must occupy at least 70% of window area at 1280x800 with the inspector collapsed. No persistent toolbar may exceed 48px in height. Pages render on a paper-white (#FFFFFF) surface in both themes, so the page is the brightest object on screen and colour judgement is never affected by UI theming.

### PP4 — Never destroy data without an explicit confirmation

No operation overwrites a source file unless the user chose "Save" (not "Save a copy") on a document opened from disk, and even then the original is written via temp-file-then-rename so a crash cannot produce a truncated PDF. Every destructive page operation (delete, reorder, rotate) is undoable in-session with at least 20 levels of history. Closing with unsaved changes always prompts.

### PP5 — Keyboard-first, mouse-optional

Every P0 operation must be reachable without a mouse. Every interactive element must have a visible focus ring of at least 2px at 3:1 contrast against its adjacent background, never removed via `outline: none` without a replacement. The command palette must expose every command with its shortcut displayed. Tab order follows visual order on every screen.

---

## 4. User stories and acceptance criteria

### Group A — Launch and open

| ID | Story | Acceptance criteria | Pri |
|---|---|---|---|
| A-1 | As Amara, I want to open a PDF from a native file dialog so I can start working immediately. | The Open control or Ctrl/Cmd+O raises the OS-native file picker filtered to `.pdf`. Selecting a file opens it in the Workspace within M2. The window title becomes `<filename> — Libellus`. | P0 |
| A-2 | As Tomas, I want to drag a PDF onto the window so opening costs no clicks. | Dropping one or more `.pdf` files anywhere on Home or Workspace opens them. A single file opens in the viewer; multiple files open the Merge tool pre-populated in drop order. A non-PDF in a mixed drop shows an inline message naming the rejected file while the other files still open. The drop affordance appears only while a drag is over the window. | P0 |
| A-3 | As Amara, I want a recent-files list so I can reopen yesterday's packet in one click. | Home lists up to 12 entries: filename, absolute path (middle-ellipsised), page count, relative last-opened time ("2 hours ago"). Persisted locally across restarts. Each row offers remove-from-list and reveal-in-file-manager. A row whose file no longer exists renders disabled with the reason "File not found" and a "Locate…" action. | P0 |
| A-4 | As Kenji, I want the app to start fast so it does not annoy 200 people. | Cold start to an interactive Home screen within 1000 ms (M1). Warm start within 400 ms. | P0 |
| A-5 | As Tomas, I want to drop a PDF on the dock or taskbar icon so OS integration feels native. | Launching via OS "Open with", file association double-click, or a drop onto the taskbar/dock icon opens the app with that file loaded. | P1 |
| A-6 | As Amara, I want to remove entries from the recent list so it stays useful. | Individual removal and "Clear all" from the list's own header. Removal never deletes the file from disk and the copy states this. | P1 |

### Group B — Viewing

| ID | Story | Acceptance criteria | Pri |
|---|---|---|---|
| B-1 | As Amara, I want continuous vertical scrolling so reading a long document is natural. | Pages render in a single continuous centred column with a consistent gap. Scrolling is smooth at 60 fps in a 100-page document (M5). Page boundaries are separated by the gap only — no per-page border box. | P0 |
| B-2 | As Tomas, I want a thumbnail sidebar so I can navigate a print proof spatially. | The left rail in Pages mode shows one lazily-rendered thumbnail per page with its page number. Clicking a thumbnail scrolls that page into view and makes it current. The current page's thumbnail is highlighted with a 1px accent border plus an accent-tinted page number. The rail is interactive before all thumbnails have rendered. | P0 |
| B-3 | As Amara, I want to jump to a page by number so I can reach page 87 without scrolling. | Ctrl/Cmd+G or clicking the page indicator focuses a numeric input. Enter scrolls to that page. Out-of-range input clamps to the nearest valid page and shows a brief inline hint. Escape cancels without moving. | P0 |
| B-4 | As Tomas, I want zoom that fits the page so I can inspect detail. | Toolbar provides fit width, fit page, and a numeric zoom field accepting 25-400%. Ctrl/Cmd+`+` and `-` step a fixed ladder (25, 50, 75, 100, 125, 150, 200, 300, 400). Ctrl/Cmd+0 resets to fit width. A zoom change preserves the viewport-centre anchor. Fit-width recomputes on window resize; explicit zoom levels do not. | P0 |
| B-5 | As Tomas, I want to rotate the view so I can read a landscape scan without turning my head. | View rotation of 90 degrees CW/CCW via toolbar and shortcut. View rotation is a session-only display state and is visually distinct from a content rotation applied in Organize. A non-zero view rotation shows a small numeric badge on the rotate control. | P0 |
| B-6 | As Amara, I want text selection and copy so I can quote a clause into email. | A text layer overlays rendered pages. Drag-select shows a selection highlight. Ctrl/Cmd+C copies selected text. Ctrl/Cmd+A selects the current page's text only; a second press selects all pages and the first press shows a hint saying so. | P0 |
| B-7 | As Amara, I want in-document search so I can find a term without paging. | Ctrl/Cmd+F opens a search bar at the top-right of the canvas area. Matches are counted ("3 of 17"). Enter and Shift+Enter cycle matches. The active match uses a distinct accent; other matches use a muted tint. Case-sensitivity is off by default with a toggle. No-results is an inline message, never a modal. | P1 |
| B-8 | As Tomas, I want pages to stay paper-white in dark mode so I judge colours accurately. | In both themes the page surface renders at #FFFFFF with no dimming, tinting, or opacity on the canvas. UI chrome follows the theme. | P0 |
| B-9 | As Amara, I want to see where I am while scrolling. | A current-page indicator pinned bottom-centre appears during scroll and fades 1 s after scrolling stops. It is also always present in the status bar. | P1 |

### Group C — Organize (page management)

| ID | Story | Acceptance criteria | Pri |
|---|---|---|---|
| C-1 | As Amara, I want a dedicated Organize mode so page surgery is separate from reading. | A mode switch toggles Pages (read) and Organize. Organize renders a page grid at a fixed tile width with selection affordances, and the toolbar swaps its centre group for page operations. Esc exits Organize without discarding changes; if changes are unsaved the save indicator remains active. | P0 |
| C-2 | As Amara, I want multi-select so I can act on a range at once. | Click selects one page and clears others. Ctrl/Cmd+Click toggles. Shift+Click extends from the anchor. Ctrl/Cmd+A selects all. Escape clears. The toolbar shows the selected count ("4 pages selected") and only selection-applicable actions are enabled. | P0 |
| C-3 | As Amara, I want to drag pages to reorder so I can fix a wrong appendix order. | Dragging a selected page or selected group shows an insertion indicator between tiles. Dropping inserts at that position as a single undo step. Dragging to the very start or end works. The grid auto-scrolls when a drag nears its top or bottom edge. Alt+Up/Down moves the selection one position as a keyboard equivalent. | P0 |
| C-4 | As Tomas, I want to rotate pages in the document, not just the view. | Rotate 90 degrees CW/CCW applies a content rotation to selected pages, persisted on save. In Organize the thumbnail itself renders rotated, and the page-number badge carries a rotation marker. Rotations accumulate mod 360 and return to 0 after four rotations. | P0 |
| C-5 | As Amara, I want to delete pages so I can remove an appendix. | Delete removes selected pages. A confirmation appears only when more than 10 pages are selected; below that it acts immediately and is undoable. The status bar reports "3 pages deleted" with an inline Undo available for 8 s. Deleting every page is blocked with an inline explanation that a PDF must retain at least one page. | P0 |
| C-6 | As Amara, I want to extract a selection into a new PDF so I send only the relevant pages. | Extract produces a new unsaved document containing the selected pages in current order and opens it in the Workspace. The source document is untouched. The new document's suggested name is `<source-stem> - pages <first>-<last>.pdf`. | P0 |
| C-7 | As Tomas, I want to duplicate pages so I can reuse a template page. | Duplicate inserts copies of the selected pages immediately after the last selected page, preserving order, as one undo step. | P1 |
| C-8 | As Tomas, I want to insert pages from another PDF so I can assemble a packet without a separate merge step. | Organize offers "Insert from file…". The chosen file's pages are inserted after the current selection, or at the end when nothing is selected, via an inline choice of all pages or a range. One undo step. | P1 |
| C-9 | As Amara, I want the dirty state to be unambiguous so I never lose page edits. | Any page operation marks the document dirty. The window title gains a marker glyph, Save becomes the accent-filled primary action, and the tab shows a dot. Saving clears all three. Closing a dirty document prompts Save / Don't save / Cancel and names the file. The dirty marker must not be a colour change alone. | P0 |
| C-10 | As Amara, I want to undo page mistakes. | Ctrl/Cmd+Z and Ctrl/Cmd+Shift+Z traverse at least 20 levels of page-operation history within the session. Undoing past a save re-marks the document dirty. History is not persisted across restarts and the shortcut sheet states this. | P0 |

### Group D — Document tools

| ID | Story | Acceptance criteria | Pri |
|---|---|---|---|
| D-1 | As Amara, I want to merge multiple PDFs in a chosen order so I can build one packet. | Merge accepts two or more files via dialog or drag, presents an ordered list where each row supports drag-reorder, remove, and shows its page count, and updates a live total. Output is a new unsaved document. A single-file merge is rejected with the inline reason "Select at least two files." Encrypted members are rejected individually with the offending filename named while the rest proceed. | P0 |
| D-2 | As Amara, I want to split by ranges so I can produce per-site bundles. | Split offers three modes: by ranges (input `1-10, 11-24, 25`), every N pages (default 10), and all pages. A live preview lists output filenames and page ranges before running. Naming is `<stem>_<start>-<end>.pdf`. Overlapping or inverted ranges produce an inline error naming the offending token and the primary action stays disabled until valid. | P0 |
| D-3 | As Tomas, I want lossless compression so I can email a file. | Compress performs stream recompression and object/dictionary cleanup with no rasterising and no image downsampling. It shows input size before running and before/after/percentage after. If the result would be larger, the app keeps the original and reports "No reduction possible" instead of writing a bigger file. Compress never overwrites the opened source in place. | P0 |
| D-4 | As Tomas, I want to edit metadata so delivered files look professional. | The editor exposes Title, Author, Subject, Keywords, Creator, and a read-only Producer where it is a library identifier, plus read-only Created and Modified dates. Fields load current values; empty values show an em-dash placeholder rather than a blank field. Save applies to the working document and marks it dirty. A "Clear all" action empties editable fields. | P0 |
| D-5 | As Tomas, I want to set the document's initial view so the delivered file opens correctly for the client. | Configure initial page mode (single or continuous), initial zoom (fit page, fit width, or percentage), and initial page. | P2 |
| D-6 | As Tomas, I want page-number stamping so printed packets are navigable. | Stamp page numbers at a chosen position, starting number, and format. | P2 |

### Group E — Save and export

| ID | Story | Acceptance criteria | Pri |
|---|---|---|---|
| E-1 | As Amara, I want Save to write back to the file I opened so iterative editing is fast. | Ctrl/Cmd+S on a document with an on-disk origin writes to that path atomically (temp file in the same directory, then rename), leaving the original intact if the write fails. A toast confirms with the filename. | P0 |
| E-2 | As Tomas, I want Save a copy so the client's original is never touched. | Ctrl/Cmd+Shift+S always opens the native save dialog with a suggested name `<stem> - copy.pdf`, or `<stem>_edited.pdf` for a derived document, writes to the chosen path, and leaves the source untouched. Both Save and Save a copy appear in the File menu with their shortcuts visible. | P0 |
| E-3 | As Amara, I want split and extract output written to a folder I choose so I can find it. | Batch operations open a native folder picker, show progress with a Cancel action, report a per-file result summary, and offer "Reveal in folder" on completion. Partial failure is reported per file, never as one opaque error. | P0 |
| E-4 | As Tomas, I want the save dialog to remember my last location. | The last-used directory is persisted and used as the default, scoped per operation type (open vs save). | P1 |
| E-5 | As Amara, I want a clear warning when the target is read-only or in use. | A read-only or externally-locked target fails with a specific message naming the cause and offering "Save a copy instead…". | P0 |
| E-6 | As Amara, I want to know when the file changed on disk under me. | If the file's mtime differs from load time at save, the app warns before overwriting and offers Save a copy. | P0 |

### Group F — Application shell

| ID | Story | Acceptance criteria | Pri |
|---|---|---|---|
| F-1 | As Tomas, I want a command palette so I never hunt through menus. | Ctrl/Cmd+K opens a centred palette with a search input and a filtered command list. Each row shows command name, category, and shortcut right-aligned. Arrow keys move selection, Enter runs, Escape closes. Typing fuzzy-matches command names and aliases. Unavailable commands appear disabled with a reason rather than hidden. The palette opens in under 50 ms. | P0 |
| F-2 | As Kenji, I want the theme to follow the OS so the app looks native on either setting. | First launch follows the OS setting and tracks OS changes live while running. A manual override (System / Light / Dark) in Settings stops tracking when set to anything else. The choice persists. | P0 |
| F-3 | As Tomas, I want a shortcut reference so I can learn the keyboard model. | Reachable from the command palette and via Ctrl/Cmd+/, grouped by category, generated from the live bindings rather than a hardcoded duplicate list. | P0 |
| F-4 | As Amara, I want multiple documents open at once so I can compare and move pages between them. | Documents open as tabs above the canvas. Ctrl/Cmd+W closes the current tab, Ctrl/Cmd+Tab cycles, middle-click closes. Each tab carries its own dirty state and its own undo history. | P1 |
| F-5 | As Amara, I want the app to remember window geometry. | Size and position persist across restarts. Off-screen geometry from a removed monitor falls back to a centred default. | P1 |
| F-6 | As Kenji, I want to verify there is no network activity. | No update check, no telemetry, no crash reporter, no font or asset CDN fetch. The app is fully functional with all egress blocked (M10). | P0 |
| F-7 | As Tomas, I want a minimal settings surface. | Settings covers theme, default save directory, and shortcut reference. No account section, no sync section, no telemetry opt-in. | P1 |

### Group G — Accessibility

| ID | Story | Acceptance criteria | Pri |
|---|---|---|---|
| G-1 | As a keyboard-only user, I want to complete every P0 task without a mouse. | Full tab traversal, visible focus, and shortcut coverage across all P0 flows, verified by a manual keyboard-only pass of Groups A-E each release (M11). | P0 |
| G-2 | As a motion-sensitive user, I want animation suppressed. | `prefers-reduced-motion: reduce` disables all non-essential transitions, thumbnail fades, and skeleton shimmer. | P0 |
| G-3 | As a low-vision user, I want the UI to respect my system text scaling. | Chrome honours OS display scaling to 200% without clipping or overlap. Canvas zoom is independent of UI scale. | P1 |

---

## 5. Requirement pool

Consolidated for engineering triage. IDs cross-reference section 4.

| ID | Feature | Pri | Notes |
|---|---|---|---|
| R-01 | Native open dialog, `.pdf` filter | P0 | OS-native, not an in-app browser |
| R-02 | Drag and drop open, single and multi | P0 | Multi routes to Merge |
| R-03 | Recent files list, 12 entries, persisted | P0 | Handles missing files gracefully |
| R-04 | OS file association and open-with | P1 | Installer work |
| R-05 | Continuous vertical viewer | P0 | 60 fps target (M5) |
| R-06 | Lazy page rendering / virtualisation | P0 | Required to meet M2, M3, M4 |
| R-07 | Thumbnail sidebar | P0 | Progressive, interactive early |
| R-08 | Page jump by number | P0 | Clamped, cancellable |
| R-09 | Zoom: fit width, fit page, 25-400%, ladder | P0 | Anchor-preserving |
| R-10 | View rotation | P0 | Session-only, distinct from R-17 |
| R-11 | Text layer, select, copy | P0 | |
| R-12 | In-document search | P1 | Case toggle, match count |
| R-13 | Paper-white page surface in both themes | P0 | Design invariant (PP3) |
| R-14 | Organize mode grid | P0 | |
| R-15 | Multi-select: click, ctrl, shift, all | P0 | Visible anchor state |
| R-16 | Drag reorder plus Alt+Arrow keyboard reorder | P0 | Single undo step |
| R-17 | Content rotation 90 degrees | P0 | Persisted to file |
| R-18 | Delete pages with undo | P0 | Minimum one page enforced |
| R-19 | Extract selection to new document | P0 | Source untouched |
| R-20 | Duplicate pages | P1 | |
| R-21 | Insert pages from another PDF | P1 | |
| R-22 | Dirty-state model: title, toolbar, tab | P0 | Glyph plus colour, not colour alone |
| R-23 | Undo / redo page operations, 20+ levels | P0 | In-session only |
| R-24 | Merge with orderable file list | P0 | Per-file encrypted handling |
| R-25 | Split: ranges, every N, all pages | P0 | Live preview, token validation |
| R-26 | Lossless compress | P0 | Never overwrites source; no-op guard |
| R-27 | Metadata editor | P0 | |
| R-28 | Save with atomic write-back | P0 | Temp file plus rename |
| R-29 | Save a copy | P0 | Distinct shortcut and menu entry |
| R-30 | Batch output folder picker, progress, cancel | P0 | Per-file result reporting |
| R-31 | Read-only or locked target handling | P0 | Specific cause message |
| R-32 | Command palette | P0 | Disabled-with-reason, not hidden |
| R-33 | Shortcut reference from live bindings | P0 | No hardcoded duplicate |
| R-34 | Theme: follow OS, manual override | P0 | Live OS tracking |
| R-35 | Multi-document tabs | P1 | Per-tab history |
| R-36 | Window geometry persistence | P1 | Off-screen fallback |
| R-37 | Zero network capability | P0 | Architectural invariant (PP1, M10) |
| R-38 | Focus rings, tab order, reduced motion | P0 | |
| R-39 | Settings surface | P1 | Theme, save dir, shortcuts only |
| R-40 | Initial-view configuration tool | P2 | |
| R-41 | Page-number stamping | P2 | |
| R-42 | Recent list pruning and reveal-in-folder | P1 | |
| R-43 | Progress and cancel for long backend jobs | P0 | Required for 2 GB inputs |
| R-44 | External-modification detection at save | P0 | mtime comparison |

---

## 6. Screen and information architecture

Five surfaces. No more in v1. Any new need must be expressed as a region or a state within these five, never as a sixth screen.

```
+---------------------------------------------------------------+
| TitleBar:  [ tab | tab ]                          [-][^][x]   |
+----------+----------------------------------------------------+
| Toolbar (<=48px): open save | zoom rotate mode | search palette|
+----------+----------------------------------------+-----------+
| Left     |                                        | Right     |
| Rail     |          Canvas (page column)          | Inspector |
| 56-240px |                                        | 0-320px   |
+----------+----------------------------------------+-----------+
| StatusBar (24px): page x of y | zoom% | selection | job slot   |
+---------------------------------------------------------------+
```

### 6.1 Home / Recent

The launch surface. Its only job is to get the user into a document in one action. It is a launchpad, not a dashboard: resist statistics, tiles, and "what's new" panels.

**Regions**

- **Top bar (56px)**: wordmark left. A single primary "Open PDF" button and a secondary "Merge files…" action right. No search field, no avatar, no account affordance — there is no account.
- **Drop affordance**: the whole window is a drop target. At rest this is not a large dashed rectangle filling the screen. A hairline-bordered block containing one line ("Drop PDFs here, or use Open.") sits at the top of the recent region, sized to its content.
- **Recent list**: a list, not cards. Columns: filename (primary weight), path (muted, middle-ellipsised), pages, last opened. Row height 44px. Hover reveals trailing actions (remove from list, reveal in file manager). Rows are keyboard-navigable with Up/Down and Enter to open.
- **Footer strip (32px)**: version, and one factual line — "Runs entirely on this machine. No document ever leaves it." This is the only place marketing-adjacent copy is permitted, and it must remain a factual claim rather than an adjective.

**States**

| State | Behaviour |
|---|---|
| Empty (first launch) | Recent region replaced by a short block: heading "No documents yet", one imperative line "Open a PDF to get started.", and the Open action repeated inline. No illustration. |
| Loading | If reading recents exceeds 100 ms, render three skeleton rows at exactly the final row height to prevent layout shift. Shimmer disabled under reduced motion. |
| Error (store unreadable) | Inline message "Recent files could not be loaded." with a "Clear list" action. Open remains functional. Never a blocking modal for a non-critical failure. |
| Missing file | Row disabled, reason shown in the path column, "Locate…" action available. |

### 6.2 Workspace

The only surface where reading and editing happen. Three regions plus two bars.

**Left rail** — collapsible, 240px expanded / 56px collapsed to icons. A segmented control at the rail top selects the mode.

| Mode | Content |
|---|---|
| Pages | One thumbnail per page with page number. Scrolls independently and synchronises bidirectionally with the canvas: canvas scroll updates the active thumbnail; rail scroll does not move the canvas until a thumbnail is clicked. |
| Outline | The document's bookmark tree when present. When absent the mode is shown disabled with the reason "This document has no outline." rather than hidden, so the user learns the feature exists. |
| Search results | Contextual replacement of rail content while a search is active: matches with a snippet and page number. |

**Canvas** — the document column, occupying remaining width. Background is the canvas surface token (dark in dark theme, a light neutral in light theme, never pure white, so pages read as paper). Pages are centred with a consistent gap and no per-page border; light theme adds a single 1px hairline to stop the page bleeding into the background.

Overlays: current-page indicator pinned bottom-centre, appearing on scroll and fading 1 s after stillness; a zoom badge on zoom change with the same behaviour. Scrollbar is thin and custom with a page-count-aware thumb; clicking the track jumps one viewport, not to the click point.

**Right inspector** — collapsed by default, 320px when open, toggled from the toolbar or Ctrl/Cmd+I.

| Tab | Content |
|---|---|
| Document | Metadata values (read-only here), file path, page count, file size, PDF version, encryption status, plus an "Edit metadata" link that opens the Tools modal. |
| Page | Current page dimensions, effective rotation, and per-page actions. |

The inspector is read-mostly in v1. Metadata is edited only in the Tools modal — the same form must not exist in two places.

**Toolbar** (top, max 48px): Open, Save, Save a copy, Undo/Redo, zoom cluster (fit width, fit page, numeric field), rotate view, mode switch (View / Organize), search toggle, inspector toggle, palette button. Groups separated by 1px vertical hairlines. Icon-only controls carry accessible names and tooltips that include their shortcut.

**Status bar** (bottom, 24px): page x of y, zoom %, selection summary, and a job slot. The job slot reports progress and Cancel for long backend work (compress, split, merge). When idle it shows the document's file size — never an empty reserved region.

**States**

| State | Behaviour |
|---|---|
| Loading | A page-shaped placeholder matching the first page's aspect ratio once known. File-level toolbar actions disabled. A thin indeterminate progress line at the canvas top edge. Rendered pages appear progressively; do not hold the whole document behind a spinner. |
| Error | Canvas region replaced by an error panel: one-line cause, the file path, and two actions ("Open another file", "Reveal in folder"). Rail and toolbar stay visible and functional so the app never appears dead. |
| Dirty | Title marker glyph, accent-filled Save, tab dot. All three together. |
| Read-only target | Save disabled with a tooltip naming the cause; Save a copy becomes the accent action. |
| Password required | See section 8. |
| Large file | Warning banner above the canvas above 1 GB: "Large file: some operations will be slow." |
| Selection active | Status bar shows the selection summary; page-scoped actions enable. |

### 6.3 Organize mode

A mode of the Workspace, not a separate screen. The rail and status bar persist, the canvas is replaced by a page grid, and the toolbar's centre group becomes page operations (rotate, delete, duplicate, extract, insert).

**Layout**: fixed-width page tiles (default 160px, adjustable in three steps) in a responsive grid, left-aligned so the grid origin stays stable. Each tile carries the page render, a page-number badge in the top-left showing the *current* index rather than the original, a rotation marker when rotated, and a selection checkbox appearing on hover or whenever any selection exists.

**Selection**: selected tiles get a 2px accent border plus an accent-tinted badge. The shift-select anchor has a visually distinct state from the rest of the selection.

**Drag**: the dragged tile lifts with a slight scale and a border rather than a shadow; the insertion indicator is a 2px accent vertical rule between tiles.

**Batch bar**: when a selection exists, a bar appears at the bottom-centre of the canvas with the selection count and applicable actions. It sits 8px above the status bar and must never overlap it.

**States**

| State | Behaviour |
|---|---|
| No selection | Batch bar hidden; toolbar page actions disabled. |
| Single / multi selection | Batch bar shows count; applicable actions enabled; inapplicable actions shown disabled with a reason. |
| Drag in progress | Insertion indicator visible; grid auto-scrolls near edges; dropping outside the window cancels with no state change. |
| Operation in progress | Tiles dim to 60% with a non-blocking progress line. Cancellable for documents over 500 pages. |
| Undo available | Inline Undo in the status bar for 8 s after a destructive action. |

### 6.4 Tools modal

One modal shell for Merge, Split, Compress, and Metadata. These are all configure-then-run operations with the same lifecycle, so a single shell means the user learns the pattern once.

**Shell**: title, one line stating what the operation does and what it does not do, a configuration region, a live preview or result region, and a footer with Cancel plus a single primary action whose label names the outcome ("Merge 3 files into 1", "Split into 7 files", "Compress", "Save metadata"). The primary action stays disabled until configuration is valid, with the reason placed next to the field at fault.

| Tool | Notes |
|---|---|
| Merge | File list with drag handles, per-row page count and remove, live total summary, "Add files…" at the list's foot. Output is a new unsaved document. |
| Split | Three-option mode selector, range input with inline token validation, live output list (filename, page range, running total), destination folder as a path with a "Choose…" action. |
| Compress | Input size before running; one explanatory line that lossless here means stream recompression and object cleanup with no image downsampling; after running a compact three-column before/after/percentage comparison. No quality slider — there is no quality trade-off to offer, and implying one would be dishonest. |
| Metadata | Two-column form, labels left, inputs right, current values loaded. Keywords is a token input. "Clear all" sits footer-left as a secondary action. |

**Modal behaviour**: Escape cancels, with confirmation when work would be lost. Focus is trapped and returns to the invoking control on close. The modal is not dismissible by backdrop click once it has produced output. Width is set per tool — Split and Merge wider than Compress. Do not force all four to one width if the content does not need it.

### 6.5 Command palette

Overlay, 640px max width, anchored 18% from the window top.

| Region | Content |
|---|---|
| Search input | 48px, autofocused, placeholder "Type a command". |
| Result list | Max 8 visible rows before scrolling. Each row: icon, command label, category (muted, after the label), shortcut (right-aligned, monospace, muted). No descriptions — a command that needs a description needs a better name. |
| Footer strip | Result count and two hints ("Enter to run", "Esc to close"). |

**Grouping**: contextual commands first (valid for the current document and mode), then global, then navigation ("Go to page…", "Open recent…"). Disabled commands render with a muted label and the reason as a tooltip. Destructive commands route through their normal confirmation flow — the palette calls the same handlers as the menus and never has a separate code path.

---

## 7. Interaction and keyboard

### 7.1 Global

| Shortcut | Action |
|---|---|
| Ctrl/Cmd+O | Open file |
| Ctrl/Cmd+K | Command palette |
| Ctrl/Cmd+/ | Shortcut reference |
| Ctrl/Cmd+, | Settings |
| Ctrl/Cmd+W | Close current document |
| Ctrl/Cmd+Tab / Ctrl/Cmd+Shift+Tab | Next / previous document |
| Ctrl/Cmd+Q | Quit, prompting on dirty documents |
| Ctrl/Cmd+Z / Ctrl/Cmd+Shift+Z | Undo / redo page operations |
| F1 | Shortcut reference |

### 7.2 Viewing

| Shortcut | Action |
|---|---|
| Ctrl/Cmd+S | Save (write-back) |
| Ctrl/Cmd+Shift+S | Save a copy |
| Ctrl/Cmd+F | Find in document |
| Ctrl/Cmd+G | Go to page |
| Ctrl/Cmd++ / Ctrl/Cmd+- | Zoom in / out along the ladder |
| Ctrl/Cmd+0 | Fit width |
| Ctrl/Cmd+1 | Fit page |
| Ctrl/Cmd+2 | Actual size (100%) |
| PageDown / PageUp | Next / previous page |
| Home / End | First / last page |
| Space / Shift+Space | Scroll one viewport down / up |
| Ctrl/Cmd+I | Toggle inspector |
| Ctrl/Cmd+B | Toggle left rail |
| Ctrl/Cmd+C | Copy selected text |
| Ctrl/Cmd+A | Select page text; second press selects all pages |
| Ctrl/Cmd+Shift+R / Ctrl/Cmd+R | Rotate view clockwise / counter-clockwise |
| Esc | Clear search, close overlay, exit Organize (in that order) |

### 7.3 Organize

| Shortcut | Action |
|---|---|
| Ctrl/Cmd+A | Select all pages |
| Ctrl/Cmd+Click | Toggle page selection |
| Shift+Click | Extend selection from anchor |
| Alt+Up / Alt+Down | Move selected page(s) one position |
| Ctrl/Cmd+Shift+Up / Down | Move selected page(s) to start / end |
| Delete / Backspace | Delete selected pages |
| Ctrl/Cmd+D | Duplicate selected pages |
| Ctrl/Cmd+E | Extract selected pages to a new document |
| Ctrl/Cmd+Shift+R / Ctrl/Cmd+R | Rotate selected pages clockwise / counter-clockwise |
| Esc | Clear selection; second press exits Organize |

### 7.4 Focus and pointer behaviour

- Focus rings are 2px solid accent at 3:1 minimum contrast, offset 2px, never removed. Focus is visible on click for controls where focus carries meaning (inputs, page tiles) and suppressed for pointer-only chrome buttons.
- Every interactive element has a hover state, and no P0 action is discoverable by hover alone.
- Double-click a page tile in Organize to open a full-page preview overlay; Escape or click returns to the grid with selection intact.
- Right-click a page tile opens a context menu mirroring the batch bar for that page only.
- Drag operations use a grabbing cursor and tolerate a drop outside the window by cancelling cleanly with no state change.

---

## 8. Errors and edge cases

Every row is a required behaviour.

| Case | Required behaviour |
|---|---|
| Encrypted PDF, password required | Prompt for the password in a focused inline field with the filename shown. Three failed attempts keep the prompt open with "Incorrect password" and no lockout. Cancel aborts cleanly and the document never enters the workspace. The password is held in memory for the session only, never written to disk or to the recent list. |
| Encrypted PDF, owner-password only | Opens for viewing. If permissions forbid modification, page operations are disabled with an explanation, and Save a copy is allowed only where permissions permit. |
| Corrupt or truncated PDF | Error panel in the canvas naming the failure ("This file appears to be damaged and cannot be read past page 12."). Offers "Try partial recovery", which opens the readable pages and labels the document as a partial recovery in the title bar. Never crashes; never a blank canvas with no explanation. |
| Non-PDF file dropped or selected | Rejected with an inline message naming the file and the detected type. Other files in the same batch continue. |
| Zero-page PDF | Opens. The canvas shows an empty-document state, "This document contains no pages." Page operations requiring a page are disabled; Save is allowed. |
| Very large file (2 GB, 5000 pages) | First page renders within 3 s, the UI thread never blocks, and a non-modal progress indicator reports parse progress. A warning banner appears above the canvas above 1 GB. All long operations expose Cancel. If a hard limit is reached, the app states the limit and refuses with a clear message rather than hanging. |
| Memory pressure | Off-screen pages drop to a lower render resolution and the status bar reports the condition. An out-of-memory during an operation surfaces as an error with the source file untouched. |
| User cancels the open dialog | No state change, no error, no empty document created. |
| User cancels the save dialog | No state change; the document remains dirty. |
| Save a copy targets the source path | Path equality is detected and explicit confirmation is required, defaulting to "Choose another name". |
| Disk full or write permission denied | The write fails atomically, the original is intact, the message names the cause and offers "Save a copy elsewhere…". The document stays dirty. |
| Source file deleted or moved while open | Save fails with "The original file no longer exists." and offers "Save a copy…". The in-memory document is never discarded. |
| File modified externally while open | Detected by mtime at save time; warn before overwriting and offer Save a copy. |
| Split produces zero output files | Blocked before running with an inline validation error. |
| Split output filename collides | One dialog offers Replace, Skip, or Keep both (auto-number), applied to all collisions in the batch, with the chosen rule shown. |
| Merge with a single file | Primary action disabled with the reason "Select at least two files." |
| Compress yields no reduction | Keep the original and report "No reduction possible (12.4 MB). Nothing was changed." Write no file. |
| Operation cancelled mid-run | The working document returns to its pre-operation state, no partial file remains on disk, and the temp file is cleaned up. |
| Undo after a save | Allowed in-session; undoing past a save marks the document dirty again. |
| Two instances, same file | Files are not locked. External change is detected at save time and handled as above. |
| OS theme change while running | Chrome updates live; the page canvas does not re-render because it is always white. |
| Window resized to minimum | Minimum window is 900x600. Below that the inspector auto-collapses, then the rail, in that order. Controls never overlap; the toolbar overflows into an overflow menu. |
| High-DPI or display scale change | Pages re-render at the new device pixel ratio with no blurry canvases left behind. |
| Drag and drop while a modal is open | Ignored, with the drop target suppressed. |
| Non-embedded fonts | Rendered with system fallback, which can reflow text. No warning is shown (see open question 3). |

---

## 9. Success metrics

All measured locally and offline on the reference machine. "Cold start" is process spawn to an interactive Home screen with an empty OS cache for the app binary. "Open" is file-selected to first page painted at fit width, with the OS file cache warm.

| ID | Metric | Target | How measured |
|---|---|---|---|
| M1 | Cold start to interactive Home | < 1000 ms | Instrumented timestamp delta, written to a local file only under a debug flag |
| M1b | Warm start | < 400 ms | Same |
| M2 | Open a 100-page, 10 MB text-heavy PDF to first page painted | < 400 ms | Same |
| M3 | RSS with a 100-page document open, 5 pages rendered | < 300 MB | Process RSS sampling |
| M4 | RSS with a 1000-page document open, 5 pages rendered | < 500 MB | Validates virtualisation |
| M5 | Scroll frame rate, 100-page document | 60 fps sustained, no frame over 32 ms | Frame timing during a scripted 10-page scroll |
| M6 | Installer size (NSIS, DMG, AppImage) | <= 15 MB compressed | Artifact measurement in CI |
| M7 | Organize latency (rotate/reorder/delete, 10 pages of a 500-page doc) | < 150 ms perceived; UI never blocks over 100 ms | Instrumented |
| M8 | Split a 200-page PDF into 20 files | < 3 s | Instrumented |
| M9 | Lossless compress of a 40 MB PDF | completes < 10 s and reports exact before/after | Instrumented |
| M10 | Outbound network connections in a full session | exactly 0 | Packet capture, part of the release checklist |
| M11 | Keyboard-only completion of every P0 story | 100% | Manual checklist per release |
| M12 | Focus-ring visibility | every interactive element has a visible indicator | DOM audit plus manual pass |
| M13 | Crash-free sessions | >= 99.5% with no unhandled panic | Local counter surfaced in Settings only when non-zero; no reporting |
| M14 | Primary persona task (open 150-page PDF, jump to page 87, extract 87-94, save) | < 90 s for a first-time user with the shortcut sheet available | Moderated usability test, 5 participants |

M1-M5 are release blockers. M10 is a release blocker re-verified every release. M6 must not regress more than 10% release over release.

**Honesty note**: these are targets, not measurements. Nothing here has been benchmarked; the repository is greenfield. The first engineering task after scaffolding must be to instrument M1, M2, and M3, so the targets become falsifiable early rather than at the end.

---

## 10. Design system requirements

Specified here because "not slop" is a hard requirement and cannot be left to per-component improvisation. These are UX constraints, not implementation instructions.

- **Type**: one text family for UI, one for document chrome. Two UI weights (400 regular, 500 medium), plus one heading weight if required. Sizes on a 4px-derived scale: 11, 12, 13, 14, 16, 20. UI default 13px. Line height 1.4 for UI, 1.5 for prose. Tabular figures in tables, page counts, and file sizes.
- **Spacing**: 4px base unit. Permitted steps are 4, 8, 12, 16, 24, 32, 48. Any value outside this set is a defect.
- **Colour**: a neutral ramp of at least nine steps per theme, one accent hue reserved for selection, focus, and primary action, plus semantic tokens for destructive and warning. No second decorative accent. Contrast minimums: 4.5:1 for body text, 3:1 for UI boundaries and focus rings, in both themes.
- **Radii**: 4px controls, 8px panels and modals. Nothing else. No pills.
- **Elevation**: two levels. Flat, separated by a hairline border; and overlay (modal, palette), one border plus a single low-opacity shadow. No shadow on cards, buttons, or the toolbar.
- **Icons**: one monochrome stroke set at 1.5px on a 16/20/24 grid. No mixing filled and outlined. No emoji anywhere, including empty states and toasts.
- **Motion**: 120-150 ms, ease-out, opacity and small transforms only. No bounce, no spring, no staggered entrance. All motion suppressed under `prefers-reduced-motion`.
- **Copy**: sentence case for labels and buttons. Verbs for actions ("Extract pages"), nouns for destinations ("Recent"). No exclamation marks. No "please". No "Oops". Error messages state cause then next action, and never blame the user.
- **Density**: one density in v1. No compact-mode toggle.

---

## 11. Open questions

Five, each blocking or shaping architecture. Each carries a default so that work is not stalled.

**1. Document tabs versus one document per window (F-4, P1).** Multi-document is P1, but the shell differs materially: a tab strip changes the title bar, the dirty-state model, and the keyboard model. *Default if unanswered*: build the shell for tabs — shipping single-document behaviour inside a one-tab strip — so adding tabs later is a data-model change rather than a layout change. Confirm, or confirm that v1 ships one document per window.

**2. Where does Save write for a document with no on-disk origin?** Merge, split, and extract outputs have nothing to write back to. *Default*: Save on an origin-less document behaves exactly as Save a copy, raises the save dialog, and the menu entry reads "Save…" with an ellipsis in that state to signal it. Confirm, or specify that such documents must be saved before editing is permitted.

**3. Must v1 render PDFs with non-embedded fonts faithfully?** pdf.js falls back to system fonts, which changes glyph metrics and can visibly reflow text — this directly affects the implicit "what you see is the file" promise. *Default*: accept the fallback and do not warn, since warning on every such file would be noise. If fidelity is a stated requirement it needs a font-substitution policy, which is a real feature rather than a detail.

**4. What is the hard file-size and page-count ceiling?** M4 assumes 1000 pages is acceptable, and a 2 GB / 5000-page file appears in the edge cases, but the app needs a stated refusal threshold so behaviour is predictable rather than a function of available RAM. *Default*: no hard refusal, warn above 1 GB, treat out-of-memory as a handled error. Confirm, or give a number.

**5. Is there a licence or distribution decision that constrains the UI?** Kenji (P3) needs a licence legal can read. If the product will display a licence or about screen, or if an unlicensed state exists, that state is a screen and must be designed now rather than retrofitted. *Default*: assume open source (the repository is public), no licence gate, no about-screen nag — only a version string in the Home footer and in Settings. Confirm.
