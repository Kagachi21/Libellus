//! SANE backend for FR-110.
//!
//! SANE is a system library loaded at run time. `libellus-core` forbids
//! `unsafe` and links no scanner library, so this build does not call it:
//! both entry points report [`ScanRefusal::PlatformNotWired`] naming SANE.
//! Wiring it means loading the system library in a crate allowed `unsafe`,
//! behind these two functions; no third-party driver is bundled either way.

use super::{ScanDevice, ScanRefusal};
use crate::error::CoreResult;
use crate::traits::RasterImage;

pub const API: &str = "SANE";

pub fn list_devices() -> CoreResult<Vec<ScanDevice>> {
    Err(ScanRefusal::PlatformNotWired { api: API }.error())
}

pub fn scan_page(_device: &str, _dpi: u16) -> CoreResult<RasterImage> {
    Err(ScanRefusal::PlatformNotWired { api: API }.error())
}
