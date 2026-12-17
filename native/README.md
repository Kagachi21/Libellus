# Libellus Native

The pure-Rust desktop rewrite of Libellus. Seven workspace crates, one process,
two background threads, no WebView and no server.

**Status: source complete for the hand-off, never compiled in this workspace.**
The shell here exits `-1073741819` for every command, so no `cargo`, `git`, test
runner or application was invoked. Everything marked `[VERIFY]` in the docs is
a claim about an installed crate version that nobody has confirmed. Build and
verify on your machine; record any mismatch in `docs/DEVIATIONS.md`.

The design lives in `docs/` and the PRDs at the repository root; those are the
authorities. This file describes how to use the source, not a new feature list.

| Document | What it decides |
|---|---|
| `docs/ADR.md` | The 16 binding decisions |
| `docs/ARCHITECTURE.md` | Crates, file tree, data model, coordinates, error taxonomy |
| `docs/PLAN.md` | `T-01` … `T-xx` in batches, with each acceptance check |
| `docs/DEVIATIONS.md` | Every `[VERIFY]` outcome and accepted limitation, appended as work proceeds |
| `docs/ACCESSIBILITY.md` | Keyboard completion and contrast record |
| `../docs/PRD-v1.1-native.md`, `../docs/PRD-v1.2-native.md`, `../docs/PRD-v1.3-native.md` | Product requirements `FR-01` … `FR-115`; later files are deltas |

`N-xx` is retired and denotes nothing in this workspace. Task ids are `T-xx`
in the plan; batch ids are `B1` … `B16`.

## Crates

| Crate | Responsibility |
|---|---|
| `crates/libellus-core` | Plan, operations, history, pinned source store, single PDF write path, annotations, overlays, conversion, OCR seam, local assistant, platform utilities. No egui, no pdfium. |
| `crates/libellus-render` | The pdfium binding and the only `unsafe` boundary. Renders bytes the core pinned. |
| `crates/libellus-app` | The `eframe` desktop binary. Owns the render and job threads; the UI never constructs a renderer. |
| `crates/libellus-cli` | Headless commands. The route to verify most core behavior without a window. |
| `crates/libellus-net` | Cloud connectors. The sole socket owner, with no socket in the default build. |
| `crates/libellus-text` | Text shaping and subsetting leaf crate. Tier B. |
| `crates/libellus-sign` | PKCS#7/PKCS#12 leaf crate. Tier B. |

## Build

From `native/`, with the pinned channel in `rust-toolchain.toml`:

```sh
cargo build --release -p libellus-app
cargo build --release -p libellus-cli
cargo run -p libellus-cli -- --help
```

There is no committed `Cargo.lock` in this tree. Cargo will generate one on the
first build; commit it afterwards so all three machines resolve the same
versions. Every dependency version is a `[VERIFY]` guess until that build
succeeds. If a version or API is wrong, follow the fallback recorded in
`docs/DEVIATIONS.md` rather than inventing a third option.

### pdfium

The Rust binding compiles without the native library; a missing library is an
application state with a startup panel that names the searched directory. To
install the pinned pdfium beside the executable:

```sh
sh scripts/fetch-pdfium.sh --dest target/release          # Linux and macOS
powershell -File scripts/fetch-pdfium.ps1 -Dest target\release   # Windows
```

Both scripts accept a URL override (`--url` / `-Url`, or
`LIBELLUS_PDFIUM_URL`) because no download could be confirmed from this
environment. The pinned release and licence are in `THIRD-PARTY.md`; ADR-14
defines the lookup order.

### Model packs

No model, OCR language pack or AI pack is bundled, and there is no download
path. OCR loaders look in `vendor/ocr/en/` and in the paths named by `--pack`.
The assistant loads a pack from a local directory through its dialog; a missing
pack reports the searched paths and the action that imports one. The
`verify-ocr-pack.*` and `verify-ai-pack.*` scripts named in the architecture
tree are **not present** in this build; until someone writes them, check the
pack directory by hand before packaging.

### Feature-gated network and keychain

`libellus-net` defaults to no transport and no OS keychain. There is no Cargo
HTTP client; the opt-in transport calls system curl, and the opt-in keychain
calls OS credential utilities. Token material goes to stdin, never argv.

```sh
cargo build --release -p libellus-app --features libellus-net/os-client
cargo build --release -p libellus-app --features libellus-net/os-keychain
```

macOS keychain storage is not implemented: the command-line tool cannot read a
secret back without an interactive prompt, so that build refuses with the API
name. Client-side telemetry and update checks are absent from every build.
FR-80 … FR-83 remain service-backed clients: they show "requires a configured
service" and do not claim signature validity.

## CLI examples

Commands are discovered with `cargo run -p libellus-cli -- --help`. The parser
is hand-written and accepts one flag at a time; `--output=x` and bundled short
flags such as `-fj` are refused.

```sh
cargo run -p libellus-cli -- probe document.pdf
cargo run -p libellus-cli -- pages document.pdf --json
cargo run -p libellus-cli -- rotate document.pdf --pages 2 --by 90 -o out.pdf
cargo run -p libellus-cli -- convert --format tiff document.pdf -o out.tiff
cargo run -p libellus-cli -- convert --image scan.png -o scan.pdf
```

## Known limits

- Nothing was compiled, tested or run here. See `docs/DEVIATIONS.md` for the
  accepted fallbacks and `crates/libellus-render/src/VERIFY.md` for pdfium API
  assumptions.
- Captures, clipboard images and scans call OS utilities. A missing utility
  reports its name and the saved-PNG fallback; the utilities are not bundled.
- OCR word recognition is an honest refusal in this source: the engine seam,
  page loop and `Tr 3` writer work, but no pixel recogniser is linked.
- Translation is limited to the imported pack's lexicon unless a backend is
  linked. Summaries and answers are extractive sentences with page citations.
- Installer budget is 45 MB. `strip`, `lto` and one codegen unit are set in
  `Cargo.toml`; the size has not been measured.
- Print produces a print-ready PDF and ends at the OS print dialog; it does
  not drive a printer.
- The web target exists behind `wasm32` and a picker-only file surface; it has
  not been built.

Owner hand-off: all fourteen source tasks are implemented in code. Build,
test and package are yours to run.
