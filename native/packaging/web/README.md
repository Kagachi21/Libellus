# Libellus web target

A separate build of `libellus-app` for the browser. It is the same crate and the
same `LibellusApp`; the one thing that differs is how a file arrives
(`crates/libellus-app/src/platform/web.rs`).

## What the target is

| | |
|---|---|
| Target triple | `wasm32-unknown-unknown` |
| Crate | `libellus-app` (the only member built for this target) |
| Renderer asset | `pdfium.wasm`, a wasm build of pdfium placed beside `index.html` |
| File access | the browser's file picker only — `<input type="file">`, bytes read in the page |
| Entry point | `platform::web::start`, mounted on the page's `<canvas id="libellus-canvas">` |

The desktop build is unchanged: the picker's dependencies are declared under
`[target.'cfg(target_arch = "wasm32")'.dependencies]` in
`crates/libellus-app/Cargo.toml`, the desktop `main` is compiled for every other
target, and no desktop module imports the web half.

## The wasm asset

`pdfium.wasm` is **not in this repository and no code downloads it**. A wasm build
of pdfium is produced outside this project and copied next to `index.html` by
whoever packages the web build. When the asset is absent the page reports the
renderer as unavailable, exactly as the desktop reports a missing `pdfium.dll`.

## Commands

Run from the repository root. The first two lines are one-time setup.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli

cargo build --manifest-path native/Cargo.toml -p libellus-app \
    --target wasm32-unknown-unknown --release

wasm-bindgen --target web \
    --out-dir native/packaging/web/dist \
    native/target/wasm32-unknown-unknown/release/libellus-app.wasm

python -m http.server 8080 --directory native/packaging/web
```

Open `http://localhost:8080/index.html`. `wasm-bindgen-cli` must be the same
version as the `wasm-bindgen` crate the build resolved (`wasm-bindgen --version`
reports it); a mismatch is refused by the CLI, not silently accepted.

## What the target does not claim

- **No native dialog.** The only file access is `platform::web::pick_file`, which
  creates an `<input type="file">` in the page and reads the chosen `File` into
  memory. There is no path to read, so nothing in the web target reads one.
- **No disk write.** A save produces a download through the browser; the page
  cannot overwrite a file it was not handed again.
- **No settings file.** The web entry uses `Settings::default()`; browser storage
  is not wired.
- **No build has been run.** Nothing in this repository has been compiled for
  `wasm32`, and the `[VERIFY]` notes in `platform/web.rs` and `native/Cargo.toml`
  mark the unbuilt API assumptions. The wgpu backend eframe is configured with
  needs a browser that provides WebGPU; a browser without it is a startup error,
  not a fallback renderer.
