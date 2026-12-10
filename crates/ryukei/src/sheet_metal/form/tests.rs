use super::section::bent;
use crate::geom::Point2;
use core::f64::consts::FRAC_PI_4;

fn closes(s: &[crate::sweep::Segment]) {
    for (a, b) in s.iter().zip(s.iter().cycle().skip(1)) {
        let (p, q) = (a.curve.point(a.t1), b.curve.point(b.t0));
        assert!(p.distance(q) < 1e-12, "{p:?} {q:?}");
    }
}

#[test]
fn a_straight_section_is_a_rectangle() {
    let s = bent(&[Point2::new(0.0, 0.0), Point2::new(0.01, 0.0)], 0.001, 0.001, false).unwrap();
    assert_eq!(s.len(), 4);
    closes(&s);
}

#[test]
fn each_corner_takes_two_arcs_about_one_centre() {
    // Flat, down 45 deg, flat: the material on the right (below).
    let d = 0.002;
    let pts = [
        Point2::new(0.0, 0.0),
        Point2::new(0.005, 0.0),
        Point2::new(0.005 + d, -d),
        Point2::new(0.012, -d),
    ];
    let s = bent(&pts, 0.001, 0.0005, false).unwrap();
    // 3 lines and 2 arcs a side, two end caps.
    assert_eq!(s.len(), 12);
    closes(&s);
    let arcs: Vec<_> = s
        .iter()
        .filter_map(|x| match &x.curve {
            crate::geom::Curve2::Circle2(c) => Some((c.radius(), x.t1 - x.t0)),
            _ => None,
        })
        .collect();
    assert_eq!(arcs.len(), 4);
    for (r, a) in arcs {
        assert!((a - FRAC_PI_4).abs() < 1e-12, "{a}");
        assert!((r - 0.0005).abs() < 1e-15 || (r - 0.0015).abs() < 1e-15, "{r}");
    }
}

#[test]
fn a_corner_that_eats_a_line_is_refused() {
    let pts = [
        Point2::new(0.0, 0.0),
        Point2::new(0.0001, 0.0),
        Point2::new(0.0002, -0.01),
    ];
    assert!(bent(&pts, 0.001, 0.001, false).is_none());
}
