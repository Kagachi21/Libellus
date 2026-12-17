# Libellus

A PDF workspace that runs entirely on your machine.

Libellus is a desktop application built with Tauri 2, React 19 and TypeScript. It opens a PDF, lets you read and search it, lets you reorganise its pages, and writes the result back atomically. It has no server, no account, no telemetry and no network calls.

> **Build status:** the code in this repository has not been compiled, type-checked or run in the environment where it was written. The development shell had no working `cargo`, `npm` or `git`. Treat the feature list below as a description of the implementation, not as a claim that a build has been verified.

## What v1 does

**Read**

- Opens local PDFs through the native file dialog or by dropping files onto the window.
- A virtualised page column: only the pages near the viewport exist as canvases. Zoom follows a 25–400% ladder, with fit-width and fit-page modes that hold the viewport centre still.
- Real text selection and copying, positioned from pdf.js text content. Search finds terms across all pages, counts matches (`3 of 17`), cycles them and lists them in the rail.
- Thumbnail rail, current-page indicator, page jump, and keyboard paging.
- Inspector showing file, page count, size, PDF version and encryption state.

**Organize**

- Select pages with click, Mod/Ctrl+Click and Shift+Click; Mod+A selects all, Escape clears.
- Rotate, duplicate, delete and extract pages. Every change is one undo step with 50 levels of history. Delete asks for confirmation at ten pages or more and offers Undo below that.
- Drag to reorder with an insertion rule; dropping outside the grid cancels without changing the document.

**Write**

- Save writes back atomically through a single path. Sources are pinned in an app-owned cache so a second save does not apply a rotation twice.
- Save a copy, merge several PDFs, split by ranges / every N pages / every page, and recompress streams.
- Editable metadata: Title, Author, Subject, Creator and Keywords.
- Before a destructive write, Libellus verifies that the source has not changed and offers a safe alternative if it has.

**Interface**

- Light and dark themes, following the system by default.
- Command palette (Mod+K), shortcut sheet (Mod+/ or F1), settings, and a focus ring on every interactive control.

## Honest limits

- **Encrypted PDFs are view-only.** pdf.js can display them, but the Rust engine cannot decrypt them, so pages from a password-protected file cannot be edited or saved.
- **Open ceiling: 256 MB.** Document bytes travel over IPC as base64; the transport, not the parser, sets the limit. Larger files are refused with a clear message.
- **No outline preservation on save.** A grafted output file carries the page tree and metadata, but not the source's outlines, page labels or named destinations. Saving a bookmarked PDF loses its bookmarks.
- **No OCR, no DOCX conversion, no signatures, no annotations, no form filling.** These are non-goals for v1.
- **No measurements yet.** Performance targets in the plan have not been benchmarked; nothing here claims to have met them.
- **The code is unverified in this environment.** See the build status note above.

## Architecture

Two engines share one document and never need to agree on state — only on bytes:

| Engine | Runs in | Owns |
|---|---|---|
| pdf.js 4 | WebView | Rendering, text, search, geometry |
| lopdf 0.34 | Rust process | Page grafting, rotation baking, metadata, compression |

The **page plan** is the contract between them: an ordered array of page entries, each naming a source page and a relative rotation. The **source store** pins each source's bytes in an app-owned cache so the bytes the viewer renders are the same bytes the writer grafts. Every write goes through a temp file and an atomic rename, so an interrupted save leaves either the old file or the new one, never a truncated one.

Layout:

```
src/                 React UI, styles, stores, hooks and the typed IPC surface
src-tauri/src/       Rust commands, PDF engine, source store, jobs and config
docs/                PRD, architecture, implementation plan and deviations
```

`docs/DEVIATIONS.md` records every item that differs from the plan and every unconfirmed API assumption (`[VERIFY]`). Read it before changing the PDF engine.

## Setup

Requires Node.js, Rust and the Tauri 2 prerequisites for your platform.

```sh
npm install
npm run icon
npm run tauri dev
```

`npm run icon` generates the bundled icon set from `app-icon.svg`. It only needs to be run once.

Other useful commands:

```sh
npm run build        # type-check and build the WebView bundle
npm run tauri        # the Tauri CLI, for packaging
```

There is no `.env` file, no API key, no service to sign in to and nothing to configure before the app starts.
