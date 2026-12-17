# Render crate `[VERIFY]` register

Repo-root-relative citations: `native/docs/ADR.md`, `native/docs/ARCHITECTURE.md`,
`native/docs/PLAN.md`. Nothing in this workspace has been compiled and no pdfium
binary exists here, so every signature below is an assumption recorded before a
build, not an observation after one. Resolve each against the version that
`Cargo.lock` actually pins and record the outcome in `native/docs/DEVIATIONS.md`.

When one of these is wrong, take the fallback written in its row. Do not
invent a second one while implementing. While the API permits it, corrections
stay in `library.rs`, `doc.rs`, `raster.rs` and `text.rs`; `geometry.rs` names
no pdfium type. `adapter.rs` is written to name none either, but a
lifetime-bound document type may force ownership back into that module — see
the `PdfDocument` row rather than assuming it is immune.

## Version declaration

| Item | Assumption | Fallback |
|---|---|---|
| `pdfium-render = "0.8"` in `native/Cargo.toml` | The crate exposes the binding, document, page, render-config, bitmap and text-page API used below. | Try the nearest published version and correct only the four pdfium-facing files. If no version offers the API, keep the trait implementations and have `Renderer::new` return `RenderUnavailableReason::Other` naming the missing capability; do not fake a raster. |

## Assumed signatures

| Call | File | Assumed signature | Fallback if wrong |
|---|---|---|---|
| Types from `pdfium_render::prelude::*` | `library.rs`, `doc.rs`, `raster.rs`, `text.rs` | `Pdfium`, `PdfiumBindings`, `PdfiumError`, `PdfDocument`, `PdfPage`, `PdfPageRotation`, `PdfRenderConfig`, `PdfBitmap`, `PdfTextPage`, `PdfPageTextChar` and `PdfRect` are all in the prelude | Import the missing type from its concrete module in the file that uses it; no other file changes. |
| `Pdfium::bind_to_library(path)` | `library.rs` | `unsafe fn(&Path) -> Result<PdfiumBindings, PdfiumError>` | `Pdfium::bind_to_library` may be safe or differently named; remove the `unsafe` keyword or use the documented constructor. If the constructor set differs entirely, add a `DynamicLibrary` + `Pdfium::new(bindings)` route behind `library.rs` (`PLAN.md` T-32). |
| `Pdfium::bind_to_system_library()` | `library.rs` | `unsafe fn() -> Result<PdfiumBindings, PdfiumError>` | Same constructor fallback as above; the OS-loader candidate still records `<OS loader path>` in the search list. |
| `Pdfium::new(bindings)` | `library.rs` | `fn(PdfiumBindings) -> Pdfium` | Construct through the binding's documented constructor; no other module changes. |
| `pdfium.version()` | `library.rs` | `fn(&self) -> Option<T: Debug>`; `None` means the loaded library cannot report a version | Match on the actual return type in `library.rs` only. If no version call exists, keep ADR-14's distinction: a bind that succeeds but cannot be checked is `Incompatible`, naming the expected build and the loaded path; only a failed bind at every candidate, including the loader path, is `LibraryMissing`. Never collapse one into the other. |
| `libpdfium.so` / `libpdfium.dylib` / `pdfium.dll` | `library.rs` | The fetched archives extract to these filenames under `vendor/pdfium/<platform>/` | Read the actual extracted filename from the pinned release and change `library_file_name()` only (`ADR.md` ADR-14). |
| `pdfium.load_pdf_from_bytes(bytes, password)` | `doc.rs` | `fn(&[u8], Option<&str>) -> Result<PdfDocument, PdfiumError>` | Use the binding's equivalent byte loader (`load_mem` / `load_from_bytes` are both named in `PLAN.md` §8's outside-register list); one line in `doc.rs`. |
| `document.pages()` | `doc.rs` | `fn(&self) -> PdfPages` | Use the document's page-collection accessor under its actual name; `doc.rs` only. |
| `pages.len()` | `doc.rs` | `fn(&self) -> usize` | Convert through whatever count accessor exists; keep the `u32` conversion and its `TooLarge` refusal. |
| `pages.get(index)` | `doc.rs` | `fn(&self, usize) -> Result<PdfPage<'_>, PdfiumError>` | If indexing is `u32`, drop the cast; if pages iterate instead, index the iterator once here. |
| `PdfDocument` (no lifetime parameter) | `doc.rs` | The document is independent of a borrow of the `Pdfium` wrapper, so the cache can own both the `Arc<Pdfium>` and the documents in one struct | If `PdfDocument<'a>` borrows `&Pdfium`, a cache owning both is self-referential and cannot be written in safe Rust. Fallback: construct documents in `doc.rs` from an `Arc<PdfiumBindings>` clone if the binding exposes one. If it does not, `adapter.rs` must own the handle and pass `&Pdfium` into `doc.rs` on each call; that is the case where `adapter.rs` can no longer avoid naming a pdfium type. |
| `page.width()`, `page.height()` | `raster.rs` | `fn(&self) -> f32`, in points, before rotation | Use `page_size()` or the crop-box accessor under its actual name; convert to `f64` in the same place. |
| `page.rotation()` | `raster.rs` | `fn(&self) -> PdfPageRotation` with `Normal`/`Rotate90`/`Rotate180`/`Rotate270` | Read the page's own rotation through the accessor under its actual name in `raster.rs`; keep `Rotation::from_degrees` as the only normaliser. |
| `PdfPageRotation::degrees()` | `raster.rs` | `fn(&self) -> i32`-like value for `Rotation::from_degrees` | If there is no degrees accessor, match the four `PdfPageRotation` variants to `Rotation`'s four values in `raster.rs` only; add no second normaliser. |
| `page.user_unit()` | `raster.rs` | `fn(&self) -> f64` | Likely absent. Add a `user_unit(&page)` helper in `doc.rs` that reads `/UserUnit` from the page dictionary and have `raster.rs` call it. An absent key takes the PDF default of 1; a present but unreadable or non-1 value fails closed with `Unsupported` in `geometry::page_box`. Never substitute 1.0 for a value that could not be read. |
| `PdfRenderConfig::new().set_target_dpi(u32).rotate(PdfPageRotation)` | `raster.rs` | Builder methods consuming and returning `Self` | Use `PdfRenderConfig`'s actual setters, or `PdfBitmap::new` + `render_into_bitmap` (`PLAN.md` V1 fallback). |
| `PdfRenderConfig::rotate(...)` — replace or compose with the page's own `/Rotate` | `raster.rs` | It sets the displayed rotation, replacing the page's own, so `page_rotation.add(rotation)` is the complete rotation to pass | Do not change the arithmetic before the build answers. Build-time check: render the same content twice — page `/Rotate 90` with caller `R0`, and page `/Rotate 0` with caller `R90`. Identical images mean `rotate` replaces the page's own and the current code is right. If the first image is at 180, `rotate` composes with the page's own; pass only the caller's `rotation` to `rotate()` in `raster.rs`. `geom::Rotation` stays the only normaliser either way. |
| `page.render_with_config(&config)` | `raster.rs` | `fn(&self, &PdfRenderConfig) -> Result<PdfBitmap, PdfiumError>` | Use `render_into_bitmap` with the alternative entry point named in `PLAN.md` V1. |
| `bitmap.width()`, `bitmap.height()`, `bitmap.stride()` | `raster.rs` | Dimensions as `u32`, stride as `usize` bytes per row | Convert the actual integer types at the call site; if no stride accessor exists, pass `width * 4` only when the API guarantees packed rows, otherwise refuse with `Internal`. |
| `bitmap.as_raw_bytes()` | `raster.rs` | Native BGRA bytes, top-down, with `stride()` bytes per row | If the API returns packed RGBA (`as_rgba_bytes()`), skip the channel swap in `to_rgba8` and pass `width * 4` as the stride (`PLAN.md` T-32 bitmap/stride row). |
| `PdfPageRotation::{Normal, Rotate90, Rotate180, Rotate270}` | `raster.rs` | Those four enum variants exist | Map `Rotation`'s four values onto the actual variant names in `pdf_rotation()` only. |
| `page.text_page()` | `text.rs` | `fn(&self) -> Result<PdfTextPage, PdfiumError>` | Use the text-page accessor under its actual name; no other module changes. |
| `text_page.chars()` | `text.rs` | Iterator of `PdfPageTextChar` | Iterate the character collection through the binding's actual method in `text.rs`. |
| `character.loose_bounds()` | `text.rs` | `fn(&self) -> Result<PdfRect, PdfiumError>` with `left`/`bottom`/`right`/`top` as `f32`, in points | Use `tight_bounds()` with the same error fallback, then a `Damaged` error when neither succeeds; change `char_box()` only. |
| `character.unicode_char()` | `text.rs` | `fn(&self) -> Option<char>` | A glyph without Unicode maps to U+FFFD so it keeps its width in the line; change the unwrap in `text.rs` only. |
| `character.font_name()` | `text.rs` | `fn(&self) -> String` | Return `None` from the seam when the binding has no font-name accessor; FR-92 then refuses to guess a font. |
| `character.unscaled_font_size()` | `text.rs` | `fn(&self) -> PdfPoints`, with a public `value: f32` field | Use the binding's real point accessor in `text.rs`; no core type changes. |

## Points named by the plan

These are the assumptions `PLAN.md` §8 calls out by name. They are repeated here
so the first build knows where to look; each keeps the plan's own fallback.

| Point | Where it lands here | Fallback |
|---|---|---|
| `Pdfium::bind_to_library` constructors | `library.rs` | `DynamicLibrary` + `Pdfium::new(bindings)` third route behind `library.rs` (`PLAN.md` T-32). |
| `Pdfium::version()` | `library.rs` | Match the real return type there. If absent, a successful bind that cannot be checked is still `Incompatible` with the expected build and loaded path named; `LibraryMissing` is only for a failed bind at every candidate, including the loader path. |
| pdfium-render page and render API (`load_pages`, `PdfPage`, `PdfRenderConfig`, `render_into_bitmap_with_config`) — `PLAN.md` V1 | `doc.rs`, `raster.rs` | Confine the change to those two files; alternative entry points `PdfBitmap` + `render_into_bitmap`. |
| `load_mem` vs `load_from_bytes` | `doc.rs` | One-line change to the byte loader. |
| BGRA row stride | `raster.rs` | Read the stride from the API if exposed; otherwise use packed `width * 4` only when guaranteed, and refuse a short buffer. |
| pdfium text-page char-box units — `PLAN.md` V20 | `text.rs` | Derive the scale once from a known page and assert it in a test; localised to `text.rs`. |
| pdfium-binaries asset names and pinned tag — `PLAN.md` V2 | `library.rs` filenames | The fetch scripts ADR-14 names are absent from this repository, so the route that exists today is manual placement in `vendor/pdfium/<platform>/` beside the executable, as stated in `library.rs`'s hint. If scripts are added later, the plan's fallback is an explicit URL flag with the working filename recorded per platform. |

## Unchecked behaviour

- No library can be loaded, so `Renderer::new` has only been read, not run.
  Its failure paths return `RenderUnavailableReason`; they do not panic.
- No page has been rendered, so the BGRA-to-RGBA swap, the row stride and the
  y-down order are checked only by the pure `to_rgba8` test in `raster.rs`.
- No text page has been extracted, so the char-box units and the line grouping
  threshold remain assumptions; the grouping function has its own test.
