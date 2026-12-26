//! Glued unites (ryukei 37, design 1739, #1541): the union of bodies
//! whose coincident faces the caller names, met along their shared
//! tangent edges as known seams.

use super::{BooleanOp, Tool, boolean, boolean_with, unite_glued, unite_glued_with};
use crate::geom::{Rigid, Vector3};
use crate::intersect::Glue;
use crate::name::{OpKey, ToolKey};
use crate::topo::Body;
use crate::work::Work;

fn tool(body: &Body) -> Tool<'_> {
    Tool {
        key: ToolKey(7),
        body,
        place: Rigid::IDENTITY,
    }
}

fn volume(b: &Body) -> f64 {
    crate::measure::mass(b, 1.0, &crate::measure::MassOptions::default())
        .unwrap()
        .volume
        .value()
}

fn widest_edge(b: &Body) -> f64 {
    b.edges()
        .map(|e| b.edges[e].tolerance.get())
        .fold(0.0, f64::max)
}

/// Equal counts, face names, volumes and checks, and no wider edges.
fn same(glued: &Body, plain: &Body, what: &str) {
    assert_eq!(
        glued.faces().count(),
        plain.faces().count(),
        "{what}: faces"
    );
    assert_eq!(
        glued.edges().count(),
        plain.edges().count(),
        "{what}: edges"
    );
    assert_eq!(
        glued.vertices().count(),
        plain.vertices().count(),
        "{what}: vertices"
    );
    let names = |b: &Body| {
        let mut n: Vec<_> = b.faces().map(|f| b.faces[f].name).collect();
        n.sort();
        n
    };
    assert_eq!(names(glued), names(plain), "{what}: face names");
    let (vg, vp) = (volume(glued), volume(plain));
    assert!((vg - vp).abs() <= 1e-12 * vp.abs(), "{what}: {vg} {vp}");
    assert!(crate::check::check(glued).is_empty(), "{what}");
    assert!(
        crate::check::check_intersections(glued).is_empty(),
        "{what}"
    );
    assert!(
        widest_edge(glued) <= widest_edge(plain) * 1.0001,
        "{what}: {} {}",
        widest_edge(glued),
        widest_edge(plain)
    );
}

#[test]
fn an_empty_glue_is_the_boolean() {
    let a = crate::primitive::block(OpKey(1), 2.0, 2.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let at = Rigid::translation(Vector3::new(1.0, 0.5, 0.5));
    let b = crate::primitive::block(OpKey(2), 2.0, 1.0, 1.0, &at)
        .unwrap()
        .0;
    let plain = boolean(OpKey(3), BooleanOp::Unite, &a, &[tool(&b)]).unwrap();
    let glued = unite_glued(OpKey(3), &a, &[tool(&b)], &[]).unwrap();
    assert_eq!(format!("{plain:?}"), format!("{glued:?}"));
}

#[test]
#[cfg_attr(debug_assertions, ignore = "a bead's tangent union: minutes in debug")]
fn a_glued_cap_is_the_union_in_a_tenth_of_its_units() {
    for flat in [false, true] {
        let (sweep, cap, glue) = crate::sheet_metal::glue_fixture(flat);
        let w = Work::unlimited();
        let plain = boolean_with(OpKey(3), BooleanOp::Unite, &sweep, &[tool(&cap)], &w)
            .unwrap()
            .0;
        let wg = Work::unlimited();
        let glued = unite_glued_with(OpKey(3), &sweep, &[tool(&cap)], &[glue], &wg)
            .unwrap()
            .0;
        same(&glued, &plain, if flat { "flat" } else { "round" });
        assert!(
            wg.spent() * 10 < w.spent(),
            "{flat}: {} units glued, {} traced",
            wg.spent(),
            w.spent()
        );
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "a bead's tangent union: minutes in debug")]
fn a_wrong_glue_is_the_boolean() {
    // The cap moved 0.1 mm on along the path: its half faces no longer
    // lie in the sweep's end face, no edges pair, and nothing is glued.
    let (sweep, cap, glue) = crate::sheet_metal::glue_fixture(false);
    let cap = cap
        .transformed(&Rigid::translation(Vector3::new(1e-4, 0.0, 0.0)))
        .unwrap();
    let plain = boolean(OpKey(3), BooleanOp::Unite, &sweep, &[tool(&cap)])
        .unwrap()
        .0;
    let glued = unite_glued(OpKey(3), &sweep, &[tool(&cap)], &[glue])
        .unwrap()
        .0;
    assert_eq!(format!("{plain:?}"), format!("{glued:?}"));
}

#[test]
fn a_sphere_cap_on_a_cylinder() {
    use crate::geom::{Axis, Circle2, Curve2, Frame, Frame2, Line2, Point2, Point3};
    use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, revolve};
    let r = 1.0;
    let rod = crate::primitive::cylinder(OpKey(1), r, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    // A quarter disc in the xz plane on the rod's top, turned whole about
    // z: a half ball standing on the rod.
    let line = |k: u128, a: Point2, b: Point2| Segment {
        key: SegmentKey(k),
        curve: Curve2::Line2(Line2::through(a, b).unwrap()),
        t0: 0.0,
        t1: a.distance(b),
    };
    let arc = Segment {
        key: SegmentKey(2),
        curve: Curve2::Circle2(
            Circle2::new(
                Frame2::new(
                    Point2::new(0.0, 0.0),
                    crate::geom::Vector2::new(1.0, 0.0),
                    true,
                )
                .unwrap(),
                r,
            )
            .unwrap(),
        ),
        t0: 0.0,
        t1: core::f64::consts::FRAC_PI_2,
    };
    let o = Point2::new(0.0, 0.0);
    let profile = ValidProfile::new(Profile {
        frame: Frame::new(
            Point3::new(0.0, 0.0, 3.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(1, o, Point2::new(r, 0.0)),
                arc,
                line(3, Point2::new(0.0, r), o),
            ],
        }],
    })
    .unwrap();
    let z = Vector3::new(0.0, 0.0, 1.0);
    let (ball, _) = revolve(
        OpKey(2),
        &profile,
        Axis::new(Point3::new(0.0, 0.0, 3.0), z).unwrap(),
        0.0,
        core::f64::consts::TAU,
    )
    .unwrap();
    let at = Point3::new(0.0, 0.0, 3.0);
    let glue = Glue {
        tool: 1,
        target_faces: crate::sheet_metal::end_faces_of(&rod, at, z),
        tool_faces: crate::sheet_metal::end_faces_of(&ball, at, z),
    };
    assert_eq!((glue.target_faces.len(), glue.tool_faces.len()), (1, 1));
    let plain = boolean(OpKey(3), BooleanOp::Unite, &rod, &[tool(&ball)])
        .unwrap()
        .0;
    let glued = unite_glued(OpKey(3), &rod, &[tool(&ball)], &[glue])
        .unwrap()
        .0;
    same(&glued, &plain, "sphere");
}
