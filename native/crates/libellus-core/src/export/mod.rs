//! Export formats written from already-extracted content.
//!
//! Every exporter here takes text or rasters the caller obtained through the
//! renderer's `TextProvider` / `PageRasterizer` seam and produces bytes or a
//! string. None of them binds a renderer and none re-reads a PDF, so the same
//! function serves the CLI and the window without a second extraction path.

pub mod job;
pub mod text;
pub mod tiff;
