//! The native rasteriser binding for Libellus.
//!
//! This crate is the only place in the workspace that loads a native library.
//! It locates and binds pdfium, turns a caller-supplied source's bytes into
//! page geometry, pixels and text lines, and implements
//! `libellus_core::traits::PageRasterizer` and
//! `libellus_core::traits::TextProvider` so the engine can ask for a raster
//! without naming a renderer.
//!
//! The public surface is [`Renderer`], the two traits it implements
//! (re-exported here so callers can name them), and
//! [`RenderUnavailableReason`]. Everything else is crate-private. The only
//! `unsafe` is in `library.rs`; the pixel-format conversion is only in
//! `raster.rs`.
//!
//! Nothing in this crate has been compiled. The pdfium calls are `[VERIFY]`
//! assumptions with local fallbacks listed in `VERIFY.md`; a missing library
//! is reported as data rather than treated as a startup failure
//! (`native/docs/ADR.md` ADR-14).

mod adapter;
mod doc;
mod geometry;
mod library;
mod raster;
mod text;

pub use adapter::Renderer;
pub use libellus_core::message::RenderUnavailableReason;
pub use libellus_core::traits::{PageRasterizer, TextProvider};
