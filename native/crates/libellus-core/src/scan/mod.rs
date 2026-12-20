//! FR-110: scanner acquisition through the platform's own API.
//!
//! The API is named per operating system — WIA on Windows, ImageKit on macOS,
//! SANE on Linux — and [`crate::platform`] is the one module that calls it.
//! Windows WIA and Linux SANE are reached through utilities the operating
//! system already provides; macOS ImageKit still reports
//! [`ScanRefusal::PlatformNotWired`] with its name, so an unwired platform is
//! unavailable with a reason instead of silently finding no devices. No
//! third-party driver is bundled.
//!
//! One call scans one page into a scratch PNG, decodes it through
//! [`crate::pdf::xobject::InputImage`] and returns a [`RasterImage`]. The caller
//! hands it to [`crate::pdf::images::images_to_pdf`], the same entry point
//! screenshots and pasted images use; this module never writes a PDF of its own.

use std::fs;
use std::path::Path;

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::limits::{EXPORT_DPI_MAX, EXPORT_DPI_MIN};
use crate::traits::RasterImage;

pub mod clean;

pub use clean::{
    clean as clean_scan, ScanCleanup, ScanCleanupReport, DESKEW_MAX_DEGREES,
    SCAN_CLEAN_LIMITATION, SPECKLE_MAX_PIXELS,
};

#[cfg(target_os = "windows")]
mod win_wia;
#[cfg(target_os = "windows")]
use win_wia as backend;

#[cfg(target_os = "macos")]
mod mac_imagekit;
#[cfg(target_os = "macos")]
use mac_imagekit as backend;

#[cfg(all(unix, not(target_os = "macos")))]
mod sane;
#[cfg(all(unix, not(target_os = "macos")))]
use sane as backend;

#[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
mod unwired;
#[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
use unwired as backend;

/// The DPI a scan is requested at when the caller names none.
pub const DEFAULT_SCAN_DPI: u16 = 300;

/// The one honest statement about what a scan is.
pub const SCAN_LIMITATION: &str = "A scan is one page per call, returned as pixels and written through the images-to-PDF entry point at the requested DPI. The platform's scanner API is named per operating system (WIA, ImageKit, SANE); where it is not wired in this build the command is unavailable with that name and no third-party driver is bundled. Libellus does not correct the scanner's colour or crop; deskew, despeckle and sharpening are optional steps in the scan dialog before the page is written.";

/// One scanner the platform reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanDevice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanRefusal {
    /// The platform's scanner API is not wired in this build.
    PlatformNotWired { api: &'static str },
    /// The target has no scanner API this product names.
    NoBackend,
    /// DPI outside the range pixels may enter the document at.
    InvalidDpi { dpi: u16 },
    /// No device id was given for a scan.
    DeviceRequired,
    /// The device id is not one the platform listed.
    DeviceNotFound { device: String },
    /// The backend returned pixels whose buffer does not match its size.
    RasterInconsistent,
}

impl ScanRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::PlatformNotWired { .. } => "scan_platform_not_wired",
            Self::NoBackend => "scan_no_backend",
            Self::InvalidDpi { .. } => "scan_invalid_dpi",
            Self::DeviceRequired => "scan_device_required",
            Self::DeviceNotFound { .. } => "scan_device_not_found",
            Self::RasterInconsistent => "scan_raster_inconsistent",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::PlatformNotWired { api } => format!(
                "Scanner acquisition through {api} is not wired in this build, so no devices are listed and no page is scanned. No third-party driver is bundled."
            ),
            Self::NoBackend => {
                "This target has no scanner API Libellus can name, so no devices are listed and no page is scanned. No third-party driver is bundled."
                    .to_string()
            }
            Self::InvalidDpi { dpi } => format!(
                "Scan DPI {dpi} is outside the range pixels may enter a document at, {EXPORT_DPI_MIN} to {EXPORT_DPI_MAX}."
            ),
            Self::DeviceRequired => {
                "A scan needs the device id printed by `scan --device`.".to_string()
            }
            Self::DeviceNotFound { device } => format!(
                "No scanner with id {device:?} was listed by the platform API."
            ),
            Self::RasterInconsistent => {
                "The scanner backend returned pixels that do not match the size it reported."
                    .to_string()
            }
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

/// The platform API this build targets: `WIA`, `ImageKit`, `SANE` or `none`.
pub fn platform_api() -> &'static str {
    backend::API
}

/// Lists the scanners the platform API reports. On an unwired platform this
/// is [`ScanRefusal::PlatformNotWired`], not an empty list: an empty list
/// would claim the machine has no scanner.
pub fn list_devices() -> CoreResult<Vec<ScanDevice>> {
    // One listing path for the CLI and the GUI. The platform module names the
    // utility it used and refuses with the API's name when none can be called.
    crate::platform::scan_devices()
}

/// Scans one page from `device` at `dpi`.
///
/// The DPI range is checked here, before the utility is called, so the pixels
/// handed to `images_to_pdf` are always at a DPI that entry point accepts. The
/// scratch PNG is deleted on every path, including a failed scan: a refused
/// command must not leave a page image behind in the temporary directory.
pub fn scan_page(device: &str, dpi: u16) -> CoreResult<RasterImage> {
    if !(EXPORT_DPI_MIN..=EXPORT_DPI_MAX).contains(&dpi) {
        return Err(ScanRefusal::InvalidDpi { dpi }.error());
    }
    if device.trim().is_empty() {
        return Err(ScanRefusal::DeviceRequired.error());
    }

    let scratch = crate::platform::scratch_png("scan");
    let scanned = (|| -> CoreResult<RasterImage> {
        crate::platform::scan_page_png(device, dpi, &scratch)?;
        let bytes = fs::read(&scratch).map_err(|error| {
            CoreError::new(ErrorCode::Io).with_message(format!(
                "The scan was written but could not be read back: {error}."
            ))
        })?;
        let image = crate::pdf::xobject::InputImage::from_bytes(bytes)?.to_raster()?;
        if !image.is_consistent() {
            return Err(ScanRefusal::RasterInconsistent.error());
        }
        Ok(image)
    })();
    let _ = fs::remove_file(&scratch);
    scanned
}

/// Writes scanned pages through the one images-to-PDF entry point.
///
/// Exists so the CLI has one name to call and the "scan goes through
/// `images_to_pdf`" rule is a single line rather than a comment.
pub fn write_scanned(
    pages: &[RasterImage],
    dpi: u16,
    dest: &Path,
    policy: crate::pdf::atomic::CollisionPolicy,
    cache_root: &Path,
) -> CoreResult<Option<crate::pdf::atomic::Written>> {
    crate::pdf::images::images_to_pdf(pages, dpi, dest, policy, cache_root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_platform_api_is_named() {
        let api = platform_api();
        assert!(
            ["WIA", "ImageKit", "SANE", "none"].contains(&api),
            "unexpected platform API {api:?}"
        );
    }

    #[test]
    fn an_out_of_range_dpi_is_refused_before_the_backend_is_called() {
        let error = scan_page("dev", 10).err().expect("refused");
        assert_eq!(error.detail.as_deref(), Some("scan_invalid_dpi"));
        let error = scan_page("dev", 601).err().expect("refused");
        assert_eq!(error.detail.as_deref(), Some("scan_invalid_dpi"));
    }

    #[test]
    fn an_empty_device_is_refused() {
        let error = scan_page("  ", 300).err().expect("refused");
        assert_eq!(error.detail.as_deref(), Some("scan_device_required"));
    }

    #[test]
    fn an_unwired_api_names_itself_in_the_message() {
        let error = ScanRefusal::PlatformNotWired { api: "WIA" }.error();
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert_eq!(error.detail.as_deref(), Some("scan_platform_not_wired"));
        assert!(error.message.contains("WIA"));
        assert!(error.message.contains("No third-party driver"));
    }
}
