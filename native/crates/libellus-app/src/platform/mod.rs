//! FR-115: where a target obtains a file.
//!
//! The desktop and the web build differ in one place: where a file's bytes
//! come from. The desktop receives a path the operating system handed the
//! window; the web page has no path it may read, so its only door is the
//! browser's file picker. The web half is compiled for `wasm32` only, which
//! is what keeps the desktop build's code and dependencies unchanged.

#[cfg(target_arch = "wasm32")]
pub mod web;
