# Third-party notices

**Status.** The pdfium row is filled in as of T-47: the pinned release is
recorded because the fetch scripts install exactly that release. The crate
table lists the dependencies declared in `native/Cargo.toml`; their exact
versions and licences are **not confirmed** because this tree has no
`Cargo.lock`. Complete the table from the generated lockfile after the owner's
first build. `N-xx` is retired; the old "at N-30" marker in this file has been
removed.

## Native binaries redistributed in the installer

| Component | Licence | Pinned release | Notes |
|---|---|---|---|
| pdfium | BSD-3-Clause | `bblanchon/pdfium-binaries` tag `chromium/8206` (PDFium 161.0.8206.0) | Fetched by `scripts/fetch-pdfium.ps1` and `scripts/fetch-pdfium.sh` into `vendor/pdfium/<platform>/` beside the executable, never committed to the repository. Redistributed inside the installer at package time, which the BSD-3-Clause permits with attribution. |

### Pinned pdfium release

| | |
|---|---|
| Project | pdfium (Chromium's PDF engine), binaries published by `bblanchon/pdfium-binaries` |
| Licence | BSD-3-Clause |
| Pinned tag | `chromium/8206` — PDFium 161.0.8206.0 |
| Tag in download URLs | `chromium%2F8206` (the `/` is percent-encoded) |

The four asset URLs the scripts use when no override is given:

| Platform tag | Asset |
|---|---|
| `win-x64` | `https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8206/pdfium-win-x64.tgz` |
| `mac-x64` | `https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8206/pdfium-mac-x64.tgz` |
| `mac-arm64` | `https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8206/pdfium-mac-arm64.tgz` |
| `linux-x64` | `https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8206/pdfium-linux-x64.tgz` |

Both scripts accept an explicit override — `--url` / `LIBELLUS_PDFIUM_URL` on
Unix, `-Url` / `LIBELLUS_PDFIUM_URL` on Windows — because no download can be
exercised from the repository. A failed or empty download, an archive that does
not unpack, or an archive that does not contain the library fails the script
loudly and installs nothing; the library is staged beside the target name and
renamed into place only after a complete copy.

The archive layout of the pinned release puts the library under a subdirectory
(`bin/` on Windows, `lib/` on macOS and Linux); the scripts locate the file by
name inside the unpacked tree, so a layout change in a later release is a
missing-file failure rather than a wrong copy.

## Crates

| Crate | Declared version | Used by | Licence |
|---|---|---|---|
| `lopdf` | 0.34 | core, cli | MIT OR Apache-2.0 (confirm from lockfile) |
| `serde` / `serde_json` | 1 / 1 | core, app, cli | MIT OR Apache-2.0 (confirm from lockfile) |
| `png` | 0.17 | core | MIT OR Apache-2.0 (confirm from lockfile) |
| `jpeg-encoder` | 0.6 | app, core | MIT (confirm from lockfile) |
| `flate2` | 1 | core | MIT OR Apache-2.0 (confirm from lockfile) |
| `getrandom` | 0.2 | core | MIT OR Apache-2.0 (confirm from lockfile) |
| `sha1` / `sha2` / `hmac` / `aes` / `des` / `rsa` | 0.10 / 0.10 / 0.12 / 0.8 / 0.8 / 0.9 | sign, net, core | MIT OR Apache-2.0 (confirm from lockfile) |
| `eframe` / `egui` | 0.31 / 0.31 | app | MIT OR Apache-2.0 (confirm from lockfile) |
| `wasm-bindgen` / `wasm-bindgen-futures` / `js-sys` / `web-sys` | 0.2 / 0.4 / 0.3 / 0.3 | app, wasm32 only | MIT OR Apache-2.0 (confirm from lockfile) |

`thiserror` is declared in `[workspace.dependencies]` but no member depends on
it; `DEVIATIONS.md` V18 records why. No OCR recogniser crate, no Cargo HTTP
client and no `clap` are in the build graph. The table is completed from
`Cargo.lock`, not from memory.
