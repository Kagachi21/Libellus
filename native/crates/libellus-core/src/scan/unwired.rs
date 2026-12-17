//! Fallback for targets that have none of the three named scanner APIs.

use super::{ScanDevice, ScanRefusal};
use crate::error::CoreResult;
use crate::traits::RasterImage;

pub const API: &str = "none";

pub fn list_devices() -> CoreResult<Vec<ScanDevice>> {
    Err(ScanRefusal::NoBackend.error())
}

pub fn scan_page(_device: &str, _dpi: u16) -> CoreResult<RasterImage> {
    Err(ScanRefusal::NoBackend.error())
}
