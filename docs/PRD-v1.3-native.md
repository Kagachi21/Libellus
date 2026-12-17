# Libellus — PRD v1.3 (competitive feature set)

**This is a delta against `docs/PRD-v1.1-native.md` and `docs/PRD-v1.2-native.md`.** It cites every requirement those documents already specify and restates none of them. Nothing here has been built, compiled or run. Every acceptance criterion is a file to read or one `libellus-cli` command, and none has been checked.

| | |
|---|---|
| Product | Libellus |
| Version | 1.3 — the competitive feature set, in three tiers |
| Upstream | `docs/PRD-v1.1-native.md` (FR-01…FR-34, binding), `docs/PRD-v1.2-native.md` (FR-35…FR-83, binding), `native/docs/ARCHITECTURE.md` v2.2 (§1 and §2 cited) |
| Identifier rule | `FR-01…FR-83` are frozen. This document issues `FR-84…FR-115` only. |

## 1. What this document changes

The product owner supplied a 37-item comparison of two commercial PDF suites and said these are the features. Most of the 37 were already specified: they keep their ids and §2 cites them rather than restating them. The rest need work, and six of the requirements they need were refused as non-goals by v1.2 §4, so §6 reverses them rather than pretending they were always planned. §2 is the only place that divides the list; no count of it is repeated here, because a count of a table is the copy that drifts from it first.

One structural change. v1.2 split scope into two phases: local, then network. The list does not divide that way. It mixes three costs that fail differently, so this document replaces the phases with **tiers** (§8):

- **Tier A** fits the existing crates. No new subsystem, no new dependency of consequence.
- **Tier B** is a new subsystem, still offline: a text layout engine, a redactor, a form model, a signature path, a print imposer. Each can silently corrupt a document if it ships half-built, so each ships only when its own subsystem is green.
- **Tier C** needs a service or a second platform. No client work makes it ship earlier.

The two columns in the owner's list describe two competitors, not two modes. **Libellus ships one application.** No requirement below is conditioned on which column a capability came from, and the product must not grow a "basic mode / advanced mode" split to mirror a comparison table. Where a capability was exclusive to one column, the union is the target and the tier says when.

Three constraints still bind every requirement and are not negotiable by any FR here: **installer ≤ 45 MB**, **offline by default**, **no download path of any kind for model packs**. Tier B presses on the first (shaping, crypto, XLSX and OOXML writers all add size) and §8 states how the cap is held.

## 2. Reconciliation — the owner's list against the specification

Every row is one item of the owner's list. `Specified as` names the id that owns it; a row with a v1.x id is **not** re-specified anywhere in this document, and a reader who wants the requirement follows the id.

| # | Owner item | Specified as | Tier |
|---|---|---|---|
| 1 | Edit text directly with automatic reflow, plus colour, alignment and add/remove paragraph | **FR-93**, **FR-94**, **FR-92** | B |
| 2 | Edit images and objects, layers, Photoshop round-trip, plus insert/replace/crop/rotate/resize/opacity | **FR-97**, **FR-89**, **FR-98** | A, B |
| 3 | Integrated spell check over text and comments | **FR-84** | A |
| 4 | Links and hierarchical bookmarks | FR-55, FR-56, FR-57 | done |
| 5 | Header, footer and numbering, including an automatic date | FR-53, FR-12 | done |
| 6 | Watermark and page background, single or mass | FR-09…FR-14, FR-70, **FR-85** | A |
| 7 | Multimedia and interactive 3D | **FR-88** | A |
| 8 | Full page control: insert, delete, rotate, extract, replace, crop, reorder | R-14…R-21, FR-40, FR-23 | done |
| 9 | Merge and split by page, size or bookmark | R-24, R-25, FR-42, FR-43 | done |
| 10 | Targeted compression with custom image quality | FR-44, FR-45 | done |
| 11 | Repair a damaged file | FR-67 | done |
| 12 | PDF Portfolio | FR-63 | done |
| 13 | Preflight and professional print | FR-69, **FR-111**, **FR-87** | A, B |
| 14 | Create a PDF from blank, Office, images, clipboard, scanner, web page, screenshot | FR-61, FR-62, FR-20…FR-22, **FR-109**, **FR-110**, **FR-90**; web capture refused (§7) | A, B |
| 15 | Export to Word, Excel, PowerPoint, text, RTF, HTML, EPS, JPEG/PNG/TIFF | FR-58, FR-59, FR-60, FR-20…FR-22, **FR-95**, **FR-96**, **FR-86**; EPS refused (§7) | A, B |
| 16 | Table and form extraction to Excel with column structure intact | **FR-96** | B |
| 17 | High-accuracy OCR with language detection and font reconstruction | FR-15…FR-19, **FR-107**, **FR-108** | B |
| 18 | Right-to-left editing and OCR | **FR-106**, **FR-107** | B |
| 19 | Complete markup tools | FR-01…FR-08, FR-47, FR-48 | done |
| 20 | Dynamic and custom stamps | FR-51, FR-52 | done |
| 21 | Structured comment management with export | FR-49, FR-50 | done |
| 22 | Shared review: cloud session and a browser link with no login | FR-80 | C |
| 23 | Cloud integrations: Drive, OneDrive, Dropbox, SharePoint, Box, Adobe Document Cloud | FR-73…FR-76, **FR-112**, **FR-113** | C |
| 24 | Automatic interactive form creation with field detection | **FR-102**, **FR-103** | B |
| 25 | Form scripts and calculations | **FR-104**; arbitrary JavaScript refused (§7) | B |
| 26 | Local signatures: visual and certificate | **FR-91**, **FR-105** | A, B |
| 27 | Send and track eSign | FR-81 | C |
| 28 | Full audit trail | FR-82 | C |
| 29 | Encryption and access control | FR-64, FR-65, FR-66; certificate-based encryption refused (§7) | done |
| 30 | Permanent redaction with automatic pattern detection | **FR-99**, **FR-100**, **FR-101** | B |
| 31 | Document sanitisation | FR-46 | done |
| 32 | Bates numbering | FR-54 | done |
| 33 | Compare two versions | FR-68 | done |
| 34 | AI assistant: summary, question and answer, translation | FR-78, FR-79, **FR-114** | C |
| 35 | Batch automation and a recorded action wizard | FR-70, FR-71 | done |
| 36 | Windows, macOS, Web, iOS, Android | Windows target, macOS T-47, **FR-115**; iOS and Android refused (§7) | C |
| 37 | Team administration and analytics | FR-83 | C |

The `Specified as` column is the coverage record: a row naming only v1.x ids needs no work from this document, a row naming a bold id is specified below, and a row naming a v1.x id plus a tier is already specified but cannot ship before that tier. `Tier` names the tier of the row's new requirement; `done` means no requirement in this document touches the row. A row whose only ids are v1.x and whose tier is C is specified and blocked on a service, not on this document: FR-80, FR-81, FR-82 and FR-83 are that case, and their client halves are T-50.

## 3. Tier A requirements — FR-84 … FR-91

Local, inside the crates that exist. Each is a feature, not a subsystem: if a task here grows a new engine, it belongs in Tier B.

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-84 | Spell check: a Hunspell-format pack (`aff` + `dic`) imported from a local file, checking annotation text and the extracted text layer, with suggestions but never automatic correction | `libellus-cli spell --pack vendor/spell/en_US --text "teh cat" --json` reports `teh` at offset 0 and nothing for `cat`; a `/FreeText` body is checked through the same entry point and no second checker exists under `ui/`; with no pack the command is unavailable with a reason naming the import path |
| FR-85 | Page background: a solid colour or an image painted **behind** existing content, over a page range, in one file or a batch | `background in.pdf --colour FFF8E1 --pages 1-3 -o out.pdf` then `inspect --content page1` shows the fill operator in the **first** content stream, and page 4's stream bytes are unchanged; an image background shows the `/XObject` in that first stream |
| FR-86 | Export PPTX: one slide per page, the page raster as a full-bleed picture at a stated DPI, with no text boxes | `convert --format pptx --dpi 150` writes a `.pptx` whose slide count equals the page count and whose slides each hold one picture; the run reports the DPI and states that the text is not editable |
| FR-87 | Print: sheet size, orientation, N-up, booklet, crop marks, and a preflight gate, produced as a print-ready PDF and handed to the OS print subsystem | `print --nup 2x2 --sheet a4 --marks crop -o job.pdf` writes `ceil(n/4)` pages at A4 with four placed page XObjects per sheet; the app's Print command writes that file and opens the OS dialog for it, and reading `ui/dialogs/print.rs` shows no printer-driver code |
| FR-88 | Multimedia and 3D: `/RichMedia`, `/Movie`, `/Sound`, `/Screen` annotations and 3D content in a `/3D` stream are inventoried, preserved byte-for-byte, and drawn as a labelled placeholder that says the object is not rendered here | `inspect --media` lists each with subtype and page; a save through the plan leaves their dictionaries byte-identical; the viewer paints the subtype name and attempts no rendering |
| FR-89 | Optional-content layers: list the groups from `/OCProperties`, show and hide them by writing `/D /OFF` and per-page `/Resources /Properties`, and report a page whose content carries no `/OC` marked content | `layers --list` prints each name and its default state; `layers --hide "Watermark"` writes a file where `layers --list` reports it hidden and every content stream is unchanged |
| FR-90 | Screenshot capture as a new page or a new document, through the same `images_to_pdf` entry point as the file path | reading `ui/dialogs/capture.rs` shows the capture yields a `RasterImage` passed to `images_to_pdf`, with no second encoder; on a platform whose capture API is not wired the command is unavailable with a reason |
| FR-91 | Quick sign: a drawn or imported signature image placed at an anchor with the signer's name and a date, baked like a stamp | `sign --quick --image sig.png --name "A. Rahman" --anchor bottom-right` then `inspect --content` shows the image XObject and a `Tj` containing the name and today's date; the block is one undo step and carries the same pre-apply permanence line as FR-14 |

Two notes that are decisions, not commentary.

**FR-85 has a stated limit, and the dialog must show it before applying.** Background is painted first, so any page whose own content paints an opaque full-page rectangle covers it. Most files exported from word processors do exactly that. The preview shows the result on the current page, and the dialog says the background may be invisible on such pages; it does not offer to rewrite their content streams, which would be a different and destructive operation.

**FR-87 introduces one new transform and must not introduce a second.** Placing a page onto a sheet is an imposition transform, and `geom::ImpositionTransform` is its only implementation, on the same rule that makes `PageTransform` the only display↔page mapping (FR-37). The print dialog computes no matrix of its own.

## 4. Tier B requirements — FR-92 … FR-111

New subsystems, all offline. Ordered so each depends only on what precedes it.

### 4.1 One paragraph model, three consumers (FR-92)

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-92 | A paragraph model derived from extracted glyph boxes: lines by baseline, blocks by vertical gap and left edge, each block carrying its box, font resource, size and text. It is the **single** source for DOCX export, table extraction and text reflow | `libellus-cli layout in.pdf --page 3 --json` emits blocks with box, font name, size, line count and text; `docx.rs`, `table.rs` and `edit/paragraph.rs` all import `Block` from `layout.rs`, and no module re-clusters lines |

This is the load-bearing decision of the tier. Three features need to know where a paragraph begins and ends. Written three times, they would disagree with each other and with the page, which is the defect class this project keeps finding. One model, three readers.

### 4.2 Text editing (FR-93, FR-94)

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-93 | Replace the text of one block and re-lay it out at the block's own width, in the block's own font and size. The original glyphs are removed from the content stream and the new text is written in their place | `edit --page 3 --block 2 --text "…"` writes a file where `text --page 3` returns the new text and no remnant of the old; the block's first-line origin and width are unchanged within 0.5 pt; a block that is rotated, inside a Form XObject, under a clip, or whose font is not embedded is refused with a code naming the condition and the file is written unchanged |
| FR-94 | Set a different face on an edited block: the face is subset to the glyphs used and embedded with a `/ToUnicode` map | `edit --font-file … --font "Source Sans 3"` writes a file whose edited page carries a `/FontFile2` covering exactly the glyphs used, and `text` returns the same string; an absent face file is refused with a reason naming the expected path |

**What FR-93 refuses, and why the refusal is the feature.** The four conditions in its criterion are the cases where a reflow would look right and be wrong. Rotated text has no horizontal line to re-break. Text inside a Form XObject is drawn once and instanced, so editing the instance edits every instance. Text under a clip is clipped to a shape the reflow does not know. Text whose font is not embedded has no metrics to lay out with, so any layout is a guess drawn in a substitute face at a width the document never had. In each case the command refuses and leaves the file untouched. A silent best-effort here produces a document that reads correctly and prints wrong, which is worse than a refusal.

**Font change is a separate requirement on purpose.** "Change the font, size and spacing" is one sentence in the owner's list and two subsystems in the code. FR-93 can re-lay out in the font the document already carries. FR-94 has to subset a face, embed it, and map its glyphs back to text. Gating them separately means the first is usable while the second is unfinished, and it means nobody ships a font selector that silently falls back to the original face.

**Content-stream surgery has one home.** Removing glyphs from a text object is required by FR-93 and by FR-99. `edit/stream.rs` owns it, both callers use it, and no second implementation of "remove these glyph-showing operators" may exist.

### 4.2a Editable export (FR-95, FR-96)

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-95 | Export text flow to DOCX from the FR-92 paragraph model: one paragraph per block line in reading order, with a page break between selected pages | `convert --format docx in.pdf -o out.docx` writes a WordprocessingML package whose document XML contains the extracted text as editable paragraphs; `docx.rs`, `table.rs` and `edit/paragraph.rs` all import `Block` from `layout.rs`; the report states that positions, columns, images and font faces are not reconstructed |
| FR-96 | Export table and form structure to XLSX from the same paragraph model, keeping detected column boundaries as cells | `convert --format xlsx in.pdf -o out.xlsx` writes one sheet per selected page with one row per detected table row and text in separate cells; detection reports how many rows and columns it proposed rather than claiming accuracy; the report states that free text outside a detected table stays untabulated |

**Editable export is text flow, not layout reconstruction.** A DOCX that claimed to preserve the page would need a second layout engine — the thing this product does not contain. The paragraph model already answers where a line ends, so that is what is exported. Each format states its own limit in its own report; the two limits are different and are not merged into one disclaimer.

### 4.3 Objects and redaction (FR-97 … FR-101)

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-97 | Replace, crop, rotate, resize and set the opacity of an image already placed on a page, without moving the page or the rest of its content | `image --page 2 --object 1 --replace new.png` leaves every other page's stream bytes identical and the placement matrix unchanged; `--opacity 0.4` writes an `/ExtGState` with `/ca 0.4`; `--rotate 90` composes into the placement matrix, not into the image |
| FR-98 | Send a page or a region to an external image editor at a stated DPI with the page's transform, and place the returned file back at the same rectangle | `handoff --page 2 --rect … --dpi 300` writes a PNG and a JSON sidecar naming page, rect and DPI; `handoff --place sidecar.json --file edited.png` writes it back at that rect; a sidecar whose rect no longer matches the page is refused rather than scaled |
| FR-99 | Text redaction: remove the glyphs inside a marked region, paint an opaque rectangle, and verify by re-extraction that no text survives in that region | `redact --page 4 --rect … --apply` writes a file where `text --page 4` returns nothing inside the rect; `redact --verify` re-extracts and exits non-zero if any glyph remains; the run reports the number of glyph-showing operators removed |
| FR-100 | Image redaction: remove the pixels inside a region that falls on an image by re-encoding that image with the region painted out, and report the re-encode | `redact --page 4 --rect … --image-pixels` re-encodes the affected image; `inspect --images` reports the new stream length; the run states the resolution change and refuses a region that spans two images, naming both |
| FR-101 | Redaction candidates: search the extracted text for 16-digit NIK, email addresses and card numbers that pass Luhn, and present each with page, box and matched text. Nothing is redacted without an explicit confirmation | `redact --find nik,email,card --dry-run --json` lists candidates with page, box and match; the apply step refuses an empty confirmation set; on a page with no text layer the run says so and produces no candidate |

**"Permanent" has one meaning here.** A black rectangle over live text is not redaction: the text is still in the file and still extractable, and the user believes it is gone. FR-99 therefore removes the glyphs first and paints second, and then proves it by extracting again. If verification fails, the file is not written. `redact --verify` exists so the proof can be repeated on a saved file, by the user, later.

**Crop keeps its disclosure and gains a pointer.** FR-23 says in the dialog that crop is not redaction. That sentence stays, and it now ends by naming Redact as the operation that removes content. Two operations, two sentences, one of which points at the other.

### 4.4 Forms without a script engine (FR-102 … FR-104)

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-102 | Create text fields, checkboxes and dropdowns as `/Widget` annotations with `/FT`, `/T`, `/DA` and a generated `/AP`; fill them by writing `/V` and regenerating the appearance | `form --add text --page 2 --rect … --name total` then `inspect --fields` reports `/FT /Tx`, that `/T` and an `/AP`; `form --fill total=1200` writes `/V (1200)` and a regenerated `/AP` whose text reads 1200 |
| FR-103 | Propose fields from layout: a label adjacent to a rule or a blank rectangle becomes a candidate with a type and a box. Every candidate is user-confirmed, and detection's accuracy is stated rather than claimed | `form --detect --json` lists candidates with page, box, proposed type and the label text used; applying requires an explicit selection; the dialog shows the candidate count and says detection is a suggestion |
| FR-104 | Compute a field's value from other fields using Acrobat's simplified field notation (`=A+B`, `SUM(...)`, `A*0.11`) plus a named whitelist of formatting functions. Arbitrary JavaScript is not executed | `form --calc total=A+B` writes the computed `/V`; a notation using a function outside the whitelist is refused with a code naming the function; reading `form/calc.rs` shows an expression parser and no script engine |

**The line that makes FR-104 safe, stated once.** Libellus evaluates the notation itself and writes the resulting `/V`. It also writes the `/AA /C` action so that other readers recalculate. It **never executes** an `/AA` action it did not itself write. Those are two different acts: writing a calculation that this product generated is a feature, and executing a script that arrived inside someone else's document is the hazard v1.1 §6 refused. A file opened from a stranger can carry any `/AA` it likes; Libellus will preserve it, display the field's stored `/V`, and run nothing.

**Interactive fields are no longer refused, and the reason is narrow.** v1.2 §4 refused them because `/Widget` was preserved and never rendered. That refusal was about *executing* a document's behaviour. Painting a field from `/Rect` and our own `/AP`, and writing `/V`, executes nothing. The refusal that remains is the one about scripts, and FR-104 keeps it.

### 4.5 Certificate signatures (FR-105)

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-105 | Sign with a certificate from a PKCS#12 file or the OS store: a `/Sig` field, `/ByteRange`, detached PKCS#7 with `/SubFilter /adbe.pkcs7.detached`, applied as the last step of the single write path | `sign --cert signer.p12 --reason …` writes a file whose `/ByteRange` covers everything except the signature hole and whose signature verifies against that certificate; `sign --verify` reports the digest match and the certificate subject and never the word "valid" without a trust anchor; one flipped byte makes verification fail with a code |

**The hole is reserved before the bytes exist.** A detached signature names a byte range, so the range's length must be known while the file is still being assembled. `pdf/save.rs` reserves a placeholder of fixed length at serialise time and the signature fills it after serialisation, before `atomic::write`. This is a **step** in the one write path, not a second writer: the same argument v1.2 §5 makes for encryption, and it holds for the same reason.

**No validity claim.** Verification answers two questions: does the digest match the range, and which certificate signed it. Whether that certificate is *trusted* is a third question that needs a trust store, and this product does not ship one. `sign --verify` therefore prints "the signature matches" or "the signature does not match", plus the subject and the signing time, and never "valid".

### 4.6 Language, capture and offset print (FR-106 … FR-111)

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-106 | Right-to-left text in annotation bodies, free text and edited blocks: bidi reordering and Arabic or Hebrew shaping through `libellus-text`, with the caret and the selection following visual order | `annot --freetext --text "…"` with an Arabic string writes an `/AP` whose glyph order is visual and whose extraction returns the logical string; a click after the last visual glyph places the caret at the logical end |
| FR-107 | OCR language detection: infer the script and language of a page from its recognised characters and offer the matching pack; detection is a suggestion and the pack actually used is reported | `ocr --detect --page 3 --json` reports the detected language and the evidence it used; the run reports the pack used per page; an ambiguous page is reported ambiguous rather than guessed |
| FR-108 | OCR font reconstruction: fit the recognised text's size and position to the scanned glyphs and choose a substitute face whose metrics fit, so the invisible layer aligns with the image and can be shown | `ocr --rebuild-font --page 3` writes a `Tr 3` layer whose word boxes are within 1 pt of the recognised boxes; `--show-layer` renders it visibly; the run names the substitute face per page and states that it is a substitute |
| FR-109 | Office import: DOCX, XLSX and PPTX through a user-supplied converter binary named in settings, invoked with an argument vector and no shell. No converter is bundled and none is downloaded | `import --from docx report.docx --converter <path>` writes a PDF through the same write path as every other import; with no converter the command is unavailable with a reason naming the setting; a command containing a shell metacharacter is refused |
| FR-110 | Scanner acquisition: pages from a scanner through the platform API (WIA on Windows, ImageKit on macOS, SANE on Linux), one page per scan, into the images→PDF path | `scan --device` lists devices through the platform API; a scan produces a `RasterImage` passed to `images_to_pdf`; on a platform whose API is not wired the command is unavailable with a reason, and no third-party driver is bundled |
| FR-111 | Preflight for offset output: add bleed and trim box presence, page-size consistency, spot colours and total ink coverage where the colour space allows, each a finding with a severity | `preflight --profile offset --json` emits findings for a document with no `/TrimBox`, mixed page sizes and a Separation colour space; a check that cannot be computed from the dictionary is reported unavailable, never guessed |

**"Font reconstruction" is a claim about alignment, not about the typeface.** The scan's original face cannot be recovered from pixels. FR-108 makes the invisible layer's boxes sit on the recognised glyphs and names the substitute face it used, which is what makes the layer usable for selection and for showing. A product that said it restored the font would be lying about something a user could check by looking.

**FR-109 is the only requirement here that runs another program.** It is constrained on four points, all in its criterion: the user names the binary, it is spawned with an argument vector and no shell, nothing is downloaded, and its exit code and stderr reach the user rather than being swallowed. The "no external binary except pdfium" rule becomes "no binary the user did not name".

## 5. Tier C requirements — FR-112 … FR-115

| ID | Requirement | Acceptance criterion |
|---|---|---|
| FR-112 | SharePoint connector: Microsoft Graph, tenant consent, same token rule as FR-73 | As FR-73 for `providers/sharepoint.rs`, and the settings surface names the tenant-consent step as a prerequisite rather than failing at first use |
| FR-113 | Adobe Document Cloud connector: same shape, and the settings surface states that Adobe's terms govern the account | As FR-73 for `providers/adobe.rs` |
| FR-114 | Translation through an imported pack: the target languages offered are the pack's own list, and no language count appears in any string the product displays | `ai translate --to id` with no pack exits with `AiModelMissing` naming the searched paths; with a pack the output cites page numbers and the run names the pack and its language pair |
| FR-115 | Web build: a separate build target, wasm plus a wasm pdfium, file access only through the browser's picker, no native dialogs | `packaging/web/README.md` states the target, the wasm asset and the exact commands; reading the target's file access shows the picker and no native dialog call; the desktop build is unchanged |

FR-114's criterion carries a rule that outlives it: **a language count is a claim about a pack, and the pack is not in the repository.** "80+ languages" is a competitor's number. The product says which languages the imported pack has, because that is the only thing it can know.

## 6. Decisions this document reverses

Each is named with its consequence. A reversal not listed here is not authorised.

| Decision reversed | Where it was made | Consequence, stated |
|---|---|---|
| **"Text editing with automatic reflow"**, whose reason read "It is a second program, not a missing feature" | v1.2 §4 | Reversed as a tier, not as a difficulty. It is a subsystem with four refusal conditions (FR-93), and it lands after the paragraph model it depends on. The old sentence was also wrong on the facts: it is one engine over a model we already need for two other features. |
| **"Object layers and Photoshop round-trip"** | v1.2 §4 | **Split.** Layers become a panel over `/OCProperties` (FR-89), which is a dictionary edit, not a rendering feature. The Photoshop handoff becomes a rect-preserving external-editor round trip (FR-98). A native PSD round trip stays refused (§7). |
| **"JavaScript in forms, and interactive form fields"** | v1.2 §4, v1.1 §6 | **Split.** Fields become creatable and fillable (FR-102, FR-103) because painting an `/AP` and writing `/V` executes nothing. Calculations become an expression evaluator (FR-104). Arbitrary JavaScript stays refused (§7), and the boundary is the sentence in §4.4: Libellus never executes an `/AA` it did not write. |
| **"Permanent redaction"** | v1.2 §4, v1.1 §6 | Reversed, with the definition tightened rather than loosened. Redaction means the glyphs are gone and the removal is proved by re-extraction (FR-99), not that a rectangle was drawn. The v1.1 objection, that a user who believes a crop removed an address is a liability, is the reason this requirement is written this strictly. |
| **"Web, iOS and Android builds"** | v1.2 §4 | **Partly reversed.** Web becomes a stated build target with a file-access constraint (FR-115). iOS and Android stay refused (§7), because the refusal there is about the renderer and the input model, not about the build system. |
| **"Multimedia and 3D"** | v1.2 §4 | **Re-scoped.** The requirement was never "render 3D"; it was "do not destroy the document that contains it". Preservation and inventory (FR-88) satisfy it. Rendering stays refused (§7). |
| **"No printing in v1.1"** | v1.1 §6 | Reversed. Printing is a print-ready PDF plus a handoff to the OS (FR-87). Libellus imposes the sheet and does not drive the printer. |
| **"No PDF → DOCX/XLSX/PPTX"** | v1.1 §6 | Reversed with stated limits. DOCX is text flow from the paragraph model (FR-95), XLSX is tables and form values (FR-96), PPTX is a page image per slide (FR-86). None claims layout reconstruction, and each says so in its own report. |
| **"No digital signatures or certificates"** | v1.1 §6 | Reversed for signing and verification (FR-105). Certificate-based *encryption* stays refused (§7), which is a different mechanism with a different interop story. |
| **"No interactive form filling"** | v1.1 §6 | Reversed (FR-102). The `Widget`-preservation rule survives unchanged for fields Libellus did not create. |

## 7. Still refused, with the mechanism that refuses it

A refusal that says "hard" is a preference. Each row names the thing that would have to be built, so a reader can judge the price instead of the adjective.

| Refused | Mechanism that refuses it | What a reader might mistake it for |
|---|---|---|
| EPS export | EPS is PostScript. A PDF content stream is not PostScript; translating one to the other is a second page-description renderer. An EPS wrapping a raster is not vector, and calling it EPS would be a false label | FR-86's PPTX, or a higher-DPI image export |
| PSD round-trip with layers | PSD's layer and text semantics have no PDF counterpart. A round trip needs a PSD writer plus a lossy mapping in both directions, and the text comes back as pixels | FR-98's external-editor handoff |
| Arbitrary JavaScript in forms | Needs a JS engine, a field object model to bind to, and a sandbox. The document would gain code execution, which is the hazard v1.1 §6 named | FR-104's notation evaluator |
| Rendering multimedia and 3D | pdfium exposes no such API. A codec and 3D stack is a second application inside the installer | FR-88's preservation |
| Capturing a web page from a URL | Needs an HTML/CSS layout engine. That is a browser, and the architecture has none by design (v1.1 §2) | FR-90's screenshot |
| iOS and Android builds | eframe plus a native pdfium binary is a desktop stack; mobile needs a different renderer binding and a different interaction model. It is a second product, not a second target | FR-115's web build |
| Certificate-based encryption (`/Adobe.PubSec`) | Adobe-proprietary with no open specification, unreadable outside Acrobat. A file only one program can open is a worse failure than a password, and FR-64's AES-256 already covers the need | FR-105's signatures |
| Soft-proof and overprint preview | Needs a colour-managed renderer. pdfium's CMYK path is not colour-managed, so the preview would be a guess displayed as a proof | FR-111's preflight findings |
| Client-side telemetry and update checks | Unchanged from v1.2 §5. FR-83's analytics stay server-derived | Nothing; it is listed so the next scope pass does not reopen it |

## 8. The tiers, and the build gate

The owner's rule is that nothing is built until the feature set is complete. That rule was written when "complete" meant 18 requirements. It now has to be given a definition, or it becomes unfalsifiable and nothing ships.

| Tier | What it means | When it ships |
|---|---|---|
| **A** | Fits the crates that exist. No new subsystem | Inside the phase-1 build, after FR-01…FR-83 |
| **B** | A new subsystem, still offline | Each ships when its own subsystem is green. A half-built reflow, redactor or signer corrupts documents silently, so no Tier B task ships behind a flag that hides an unfinished core |
| **C** | Needs a service or a second platform | Never earlier than the service or the platform |

**The installer cap is held by exclusion, not by shrinking.** Tier B adds two dependency trees (shaping and bidi; PKCS#7 and X.509) and two writers (OOXML, XLSX) that are code rather than dependencies. The two trees are feature-gated, because excluding them is what the cap is argued from. The two writers are not gated, because gating code saves no dependency and only removes a feature. The default build's budget still rests on the release-profile keys in `native/Cargo.toml`, unchanged. If one build must carry every tier, the cap rises, and that is the owner's decision, not this document's.

**Tier B does not block Tier A, and Tier C blocks nothing.** The dependency graphs in `native/docs/PLAN.md` §0 (through T-50) and §15.1 (T-51 onward) are the authority on order; this section only states which tier may ship without which.

## 9. Open questions

| # | Question | What would settle it | Default if unanswered |
|---|---|---|---|
| 1 | Does the build gate cover Tier A plus FR-01…FR-83, or all 115 requirements? | Owner decision. This is the one question that decides whether a build ever starts | Tier A plus FR-01…FR-83. Tier B ships per subsystem, Tier C per service |
| 2 | Text editing: same font only in the first release, or gated until font change lands too? | Owner preference | Same font first (FR-93 before FR-94) |
| 3 | Redaction on a page whose text sits inside a Form XObject: refuse, or rasterise the page and redact the raster? | Owner preference, because the second option loses all text on that page | Refuse and name the condition. Rasterising a page to redact one line destroys the rest of its text |
| 4 | Does a document's own `/AA` action ever run? | Settled by §4.4: never | Never. Preserve, display the stored `/V`, execute nothing |
| 5 | Signature trust: ship a trust store, or report only the digest match and the certificate? | Legal review, outside this document | Report only. No string in the product says "valid" |
| 6 | Is an OS print handoff acceptable as "printing", or must Libellus drive the spooler itself? | Owner preference | Handoff, stated in the dialog |
| 7 | Is a user-supplied converter binary acceptable for Office import under "no external binary except pdfium"? | Owner decision | Acceptable: the user supplies it, it is never downloaded, and it is spawned with an argument vector and no shell |
| 8 | Is the web build in scope at all, or does the answer to question 1 exclude Tier C? | Owner decision | In scope as a build target, not as a feature of the desktop product |
