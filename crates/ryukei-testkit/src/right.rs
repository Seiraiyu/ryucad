//! Whether a boolean's result is the right shape, not only a valid one: an
//! empty body and an uncut one have no faults (#2546).

use crate::Lcg;
use ryukei::boolean::{BooleanOp, Tool};
use ryukei::geom::{Box3, Point3};
use ryukei::intersect::{Inclusion, face_box, point_in_body};
use ryukei::measure::{MassOptions, mass};
use ryukei::topo::Body;

/// A body's volume by quadrature over its faces, to about 1e-9 of it; 0 of
/// an empty body.
pub fn volume(b: &Body) -> f64 {
    if b.faces().next().is_none() {
        return 0.0;
    }
    // The chord is the bound's, not the value's: coarse, to be quick.
    let options = MassOptions {
        chord: Some(1e-2),
        ..MassOptions::default()
    };
    mass(b, 1.0, &options).unwrap().volume.value()
}

/// Points of `n` seeded ones that `got` has on the wrong side, by where
/// each lies in the operands, and how many of the `n` were judged. Half lie
/// about the tools. A point on an operand's boundary, by its tolerances, is
/// left out. It finds a lost cut or a lost solid; what is small beside the
/// tools needs [`misplaced`] at points chosen for it.
pub fn misplaced_of(
    op: BooleanOp,
    target: &Body,
    tools: &[Tool],
    got: &Body,
    n: usize,
) -> (Vec<Point3>, usize) {
    let bounds = |b: &Body| {
        b.faces()
            .map(|f| face_box(b, f))
            .reduce(|a, b| a.union(&b))
            .expect("an operand has faces")
    };
    let whole = bounds(target);
    let boxes: Vec<Box3> = tools
        .iter()
        .map(|t| bounds(&t.body.transformed(&t.place).unwrap()))
        .collect();
    let mut g = Lcg::new(2546);
    let points: Vec<Point3> = (0..n)
        .map(|i| {
            let b = if i % 2 == 0 {
                &whole
            } else {
                &boxes[i / 2 % boxes.len()]
            };
            let (lo, hi) = (b.min(), b.max());
            Point3::new(
                g.next_f64(lo.x, hi.x),
                g.next_f64(lo.y, hi.y),
                g.next_f64(lo.z, hi.z),
            )
        })
        .collect();
    misplaced(op, target, tools, got, &points)
}

/// [`misplaced_of`] at `points`.
pub fn misplaced(
    op: BooleanOp,
    target: &Body,
    tools: &[Tool],
    got: &Body,
    points: &[Point3],
) -> (Vec<Point3>, usize) {
    let inside = |b: &Body, p: Point3| match point_in_body(b, p) {
        Ok(Inclusion::Inside) => Some(true),
        Ok(Inclusion::Outside) => Some(false),
        Ok(Inclusion::Boundary) | Err(_) => None,
    };
    let empty = got.faces().next().is_none();
    let (mut wrong, mut judged) = (Vec::new(), 0);
    for &p in points {
        let Some(a) = inside(target, p) else { continue };
        let of_tools: Option<Vec<bool>> = tools
            .iter()
            .map(|t| inside(t.body, t.place.inverse().apply_point(p)))
            .collect();
        let Some(of_tools) = of_tools else { continue };
        let t = of_tools.contains(&true);
        let right = match op {
            BooleanOp::Subtract => a && !t,
            BooleanOp::Intersect => a && t,
            BooleanOp::Unite => a || t,
        };
        let is = if empty { Some(false) } else { inside(got, p) };
        judged += 1;
        // Clear of every operand's boundary, so of the result's too.
        if is != Some(right) {
            wrong.push(p);
        }
    }
    (wrong, judged)
}

/// Panics where `got` has one of 400 seeded points on the wrong side.
pub fn assert_right(what: &str, op: BooleanOp, target: &Body, tools: &[Tool], got: &Body) {
    let (wrong, judged) = misplaced_of(op, target, tools, got, 400);
    assert!(judged >= 100, "{what}: only {judged} points judged");
    assert!(
        wrong.is_empty(),
        "{what}: {} of {judged} points on the wrong side, the first {:?}",
        wrong.len(),
        wrong[0]
    );
}
