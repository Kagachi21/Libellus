//! The `PageTransform` acceptance test promised by
//! `native/docs/ARCHITECTURE.md` §5.
//!
//! The corner table below is transcribed from §5, not computed from the code
//! under test: a second implementation of the same formula would agree with a
//! wrong answer, and this test exists to catch exactly that shared mistake.
//! The round-trip sweep uses a fixed LCG rather than a crate, so the sequence is
//! reproducible on every machine and the test adds no dependency.

use libellus_core::geom::{PageTransform, PdfPoint, Rotation};

const W: f64 = 595.0;
const H: f64 = 842.0;
const TOL: f64 = 1e-9;

fn near(point: PdfPoint, x: f64, y: f64) -> bool {
    (point.x - x).abs() < TOL && (point.y - y).abs() < TOL
}

#[test]
fn every_rotation_maps_all_four_display_corners_to_the_documented_page_corners() {
    // (rotation, display corners in TL, TR, BL, BR order, expected page points).
    // Quarter turns use the transposed display size from §5's table.
    let cases = [
        (
            Rotation::R0,
            [[0.0, 0.0], [W, 0.0], [0.0, H], [W, H]],
            [[0.0, H], [W, H], [0.0, 0.0], [W, 0.0]],
        ),
        (
            Rotation::R90,
            [[0.0, 0.0], [H, 0.0], [0.0, W], [H, W]],
            [[0.0, 0.0], [0.0, H], [W, 0.0], [W, H]],
        ),
        (
            Rotation::R180,
            [[0.0, 0.0], [W, 0.0], [0.0, H], [W, H]],
            [[W, 0.0], [0.0, 0.0], [W, H], [0.0, H]],
        ),
        (
            Rotation::R270,
            [[0.0, 0.0], [H, 0.0], [0.0, W], [H, W]],
            [[W, H], [W, 0.0], [0.0, H], [0.0, 0.0]],
        ),
    ];

    assert_eq!(cases.len(), Rotation::ALL_VALUES.len());
    for (rotation, display, expected) in cases {
        assert!(Rotation::ALL_VALUES.contains(&rotation));
        let transform = PageTransform::new(rotation, W, H);
        let (dw, dh) = transform.display_size();
        assert_eq!((dw, dh), (display[1][0], display[2][1]));
        for (corner, (u, v)) in display
            .iter()
            .map(|point| (point[0], point[1]))
            .enumerate()
        {
            let mapped = transform.to_pdf(u, v);
            assert!(
                near(mapped, expected[corner][0], expected[corner][1]),
                "{rotation:?}: display corner {corner} at ({u}, {v}) mapped to ({}, {}), not ({}, {})",
                mapped.x,
                mapped.y,
                expected[corner][0],
                expected[corner][1]
            );
        }
    }
}

/// A 64-bit linear congruential generator. The constants are the usual
/// Knuth/Lewis multiplier and increment; only the fixed seed is ours.
struct Lcg(u64);

impl Lcg {
    fn new() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    /// A float in `[0, 1)`, using the top 53 bits so the division is exact.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[test]
fn page_to_display_to_page_round_trips_ten_thousand_points_per_rotation() {
    let mut random = Lcg::new();
    for rotation in Rotation::ALL_VALUES {
        let transform = PageTransform::new(rotation, W, H);
        for sample in 0..10_000 {
            let point = PdfPoint::new(random.unit() * W, random.unit() * H);
            assert!(transform.page_box().contains(point));
            let (u, v) = transform.to_display(point);
            let back = transform.to_pdf(u, v);
            assert!(
                near(back, point.x, point.y),
                "{rotation:?} sample {sample}: ({}, {}) round-tripped to ({}, {})",
                point.x,
                point.y,
                back.x,
                back.y
            );
        }
    }
}
