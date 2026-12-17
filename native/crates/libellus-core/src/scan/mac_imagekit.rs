//! ImageKit backend for FR-110.
//!
//! ImageKit is an Objective-C framework. `libellus-core` forbids `unsafe` and
//! carries no Objective-C bindings, so this build does not call it: both
//! entry points report [`ScanRefusal::PlatformNotWired`] naming ImageKit.
//! Wiring it means a binding in a crate allowed `unsafe`, behind these two
//! functions; no third-party driver is involved either way.

use super::{ScanDevice, ScanRefusal};
use crate::error::CoreResult;
use crate::traits::RasterImage;

pub const API: &str = "ImageKit";

pub fn list_devices() -> CoreResult<Vec<ScanDevice>> {
    Err(ScanRefusal::PlatformNotWired { api: API }.error())
}

pub fn scan_page(_device: &str, _dpi: u16) -> CoreResult<RasterImage> {
    Err(ScanRefusal::PlatformNotWired { api: API }.error())
}
