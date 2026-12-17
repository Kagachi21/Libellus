//! pdfium page geometry into the core's authoritative page box.
//!
//! This module knows no pdfium type: the caller extracts plain numbers and
//! this one function decides whether they can be trusted. Keeping the
//! conversion free of pdfium types means a binding API change cannot disturb
//! the geometry the plan is validated against (`native/docs/ARCHITECTURE.md`
//! §5).

use libellus_core::error::{CoreError, ErrorCode};
use libellus_core::geom::Rotation;
use libellus_core::traits::PageBox;

/// Turns a page's measured box into a [`PageBox`].
///
/// A page whose `/UserUnit` is not 1 is refused: accepting it would scale page
/// space without scaling the annotation geometry stored in that space, and
/// every highlight would land beside its text rather than on it.
pub(crate) fn page_box(
    width_pt: f64,
    height_pt: f64,
    rotation_degrees: i32,
    user_unit: f64,
) -> Result<PageBox, CoreError> {
    if !width_pt.is_finite() || !height_pt.is_finite() || width_pt <= 0.0 || height_pt <= 0.0 {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("This page reports a size Libellus cannot place on screen.")
            .with_detail("the page box was not finite and positive"));
    }

    // A small tolerance accepts float noise from the binding while still
    // refusing a declared scale that would move annotations.
    if (user_unit - 1.0).abs() > 1e-9 {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("This page uses a custom unit that Libellus cannot place annotations on.")
            .with_detail(format!("user_unit={user_unit}")));
    }

    // A source may declare -90 or 450. `Rotation::from_degrees` is the only
    // normaliser in the workspace, so it is also the one used here.
    let rotation = Rotation::from_degrees(rotation_degrees);
    Ok(PageBox::new(width_pt, height_pt, rotation, user_unit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_scale_is_accepted() {
        let box_ = page_box(595.0, 842.0, 0, 1.0).expect("an ordinary page has user unit 1");
        assert_eq!(box_.width_pt, 595.0);
        assert_eq!(box_.rotation, Rotation::R0);
    }

    #[test]
    fn a_declared_scale_is_refused() {
        let err = page_box(595.0, 842.0, 0, 1.25).expect_err("a scaled page must be refused");
        assert_eq!(err.code, ErrorCode::Unsupported);
    }

    #[test]
    fn the_page_own_rotation_uses_the_single_normaliser() {
        assert_eq!(
            page_box(10.0, 20.0, 450, 1.0).expect("450 is legal").rotation,
            Rotation::R90
        );
        assert_eq!(
            page_box(10.0, 20.0, -90, 1.0).expect("-90 is legal").rotation,
            Rotation::R270
        );
        assert_eq!(
            page_box(10.0, 20.0, 45, 1.0).expect("a malformed quarter floors").rotation,
            Rotation::R0
        );
    }

    #[test]
    fn a_damaged_page_size_is_refused() {
        for size in [(f64::NAN, 842.0), (595.0, 0.0), (-1.0, 842.0)] {
            assert_eq!(
                page_box(size.0, size.1, 0, 1.0)
                    .expect_err("a nonsensical box must not become a page")
                    .code,
                ErrorCode::Unsupported
            );
        }
    }
}
