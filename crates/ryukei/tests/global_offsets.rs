//! Global offsets and shells (design 299, plan 14.D): where the local
//! build refuses, the envelope split against itself and kept by distance.
//! Every result passes the checker and the self-intersection check,
//! meshes without faults, and encloses the volume its shape gives.

use core::f64::consts::PI;
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Line2, Point2, Rigid, Vector3};
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::Derive;
use ryukei::name::{FaceRole, Name, OpKey, Role};
use ryukei::offset::{OffsetSpec, offset_body};
use ryukei::primitive;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
use ryukei::topo::Body;
use ryukei::{Error, OffsetError};

const K: OpKey = OpKey(0xc0);
const OFF: OpKey = OpKey(0xc1);

/// The volume a sound body's mesh encloses, after both checks.
fn volume(b: &Body, chord: f64) -> f64 {
    assert_eq!(check(b), []);
    assert_eq!(check_intersections(b), []);
    let m = tessellate(b, &MeshParams::new(chord, 0.1)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(b, &m).unwrap();
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

fn near(got: f64, want: f64, rel: f64) {
    assert!(
        (got - want).abs() <= rel * want.abs(),
        "{got} against {want}"
    );
}

fn by(d: f64) -> OffsetSpec {
    OffsetSpec {
        distance: d,
        faces: Vec::new(),
    }
}

fn face(key: OpKey, role: FaceRole) -> Name {
    Name::derive(key, Role::Face(role), &[])
}

/// A primitive's edge between two faces.
fn edge(key: OpKey, a: FaceRole, b: FaceRole) -> Name {
    let mut f = [face(key, a), face(key, b)];
    f.sort();
    Name::derive(key, Role::Edge, &f)
}

const SIDES: [FaceRole; 6] = [
    FaceRole::PlusX,
    FaceRole::MinusX,
    FaceRole::PlusY,
    FaceRole::MinusY,
    FaceRole::PlusZ,
    FaceRole::MinusZ,
];

/// A box with every edge rounded to `r`.
fn rounded(a: f64, b: f64, c: f64, r: f64) -> Body {
    let (bx, _) = primitive::block(K, a, b, c, &Rigid::IDENTITY).unwrap();
    let mut blends = Vec::new();
    for (i, &x) in SIDES.iter().enumerate() {
        for &y in &SIDES[i + 1..] {
            if i % 2 == 0 && y == SIDES[i + 1] {
                continue;
            }
            blends.push(ryukei::blend::EdgeBlend {
                edge: edge(K, x, y),
                kind: ryukei::blend::BlendKind::Fillet { radius: r },
            });
        }
    }
    ryukei::blend::blend(OpKey(0xc5), &bx, &blends).unwrap().0
}

/// A rounded box shrunk past its radius: the fillets and corner balls
/// vanish, and what is left is the core shrunk, sharp.
#[test]
fn a_rounded_box_shrunk_past_its_radius_is_sharp() {
    let b = rounded(1.0, 0.6, 0.4, 0.1);
    let (o, _) = offset_body(OFF, &b, &by(-0.15)).unwrap();
    assert_eq!(o.counts().faces, 6);
    near(volume(&o, 2e-4), 0.7 * 0.3 * 0.1, 1e-9);
}
/// A tray whose upright edges are rounded smaller than its wall, shelled
/// open at its top: the fillets' inner offsets vanish, the fills about
/// their rims are spindles, and the inner corners are sharp.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build (75 s on cox-worker-1); full.yml runs it in release"
)]
fn a_tray_shelled_past_its_fillets() {
    use ryukei::offset::{ShellSpec, shell};
    let (a, bb, c, r, t) = (1.0, 0.6, 0.4, 0.05, 0.08);
    let (bx, _) = primitive::block(K, a, bb, c, &Rigid::IDENTITY).unwrap();
    let upright = [
        (FaceRole::PlusX, FaceRole::PlusY),
        (FaceRole::PlusX, FaceRole::MinusY),
        (FaceRole::MinusX, FaceRole::PlusY),
        (FaceRole::MinusX, FaceRole::MinusY),
    ];
    let blends: Vec<ryukei::blend::EdgeBlend> = upright
        .iter()
        .map(|&(x, y)| ryukei::blend::EdgeBlend {
            edge: edge(K, x, y),
            kind: ryukei::blend::BlendKind::Fillet { radius: r },
        })
        .collect();
    let (b, _) = ryukei::blend::blend(OpKey(0xc8), &bx, &blends).unwrap();
    let spec = ShellSpec {
        thickness: t,
        outward: false,
        open: vec![face(K, FaceRole::PlusZ)],
        faces: Vec::new(),
    };
    let (o, _) = shell(OpKey(0xc9), &b, &spec).unwrap();
    let plan = (a * bb - (4.0 - PI) * r * r) * c;
    let want = plan - (a - 2.0 * t) * (bb - 2.0 * t) * (c - t);
    near(volume(&o, 2e-4), want, 1e-4);
}

fn refusal(r: Result<(Body, ryukei::name::Journal), Error>) -> OffsetError {
    match r {
        Err(Error::InvalidOffset(e)) => e,
        other => panic!("not an offset refusal: {:?}", other.map(|_| ())),
    }
}

/// Steiner's formula for a box `a × b × c` grown by `d`.
fn steiner_box(a: f64, b: f64, c: f64, d: f64) -> f64 {
    a * b * c
        + 2.0 * (a * b + b * c + c * a) * d
        + PI * (a + b + c) * d * d
        + 4.0 / 3.0 * PI * d * d * d
}

/// A prism of a polygon `h` tall.
fn prism(pts: &[(f64, f64)], h: f64) -> Body {
    let n = pts.len();
    let segments = (0..n)
        .map(|i| {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: ryukei::geom::Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: ryukei::geom::Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    extrude(K, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h)
        .unwrap()
        .0
}

/// Shrunk past half its thickness, or past its radius, nothing is left.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build (68 s on cox-worker-1); full.yml runs it in release"
)]
fn bodies_shrunk_away_are_empty() {
    let (b, _) = primitive::block(K, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    assert_eq!(
        refusal(offset_body(OFF, &b, &by(-0.25))),
        OffsetError::Empty
    );
    let (c, _) = primitive::cylinder(K, 0.3, 2.0, &Rigid::IDENTITY).unwrap();
    assert_eq!(
        refusal(offset_body(OFF, &c, &by(-0.35))),
        OffsetError::Empty
    );
    let (s, _) = primitive::sphere(K, 0.3, &Rigid::IDENTITY).unwrap();
    assert_eq!(refusal(offset_body(OFF, &s, &by(-0.4))), OffsetError::Empty);
}

/// A U whose slot is narrower than twice the distance, grown: the slot's
/// walls' offsets cross, and it closes.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build (260 s on cox-worker-1); full.yml runs it in release"
)]
fn a_slot_grown_shut() {
    let (h, d) = (0.5, 0.6);
    let u = prism(
        &[
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, 2.0),
            (2.0, 2.0),
            (2.0, 1.0),
            (1.0, 1.0),
            (1.0, 2.0),
            (0.0, 2.0),
        ],
        h,
    );
    let (o, _) = offset_body(OFF, &u, &by(d)).unwrap();
    let v = volume(&o, 2e-4);
    // Within the 3 × 2 box grown, past the 3 × 1 base grown.
    assert!(v < steiner_box(3.0, 2.0, h, d), "{v}");
    assert!(v > steiner_box(3.0, 1.0, h, d), "{v}");
    // The slot's middle is inside now.
    assert_eq!(
        ryukei::intersect::point_in_body(&o, ryukei::geom::Point3::new(1.5, 1.5, 0.25)),
        Ok(ryukei::intersect::Inclusion::Inside)
    );
}

/// A box overhanging another: a vertex of four edges, convex and concave
/// in turn. Grown, it is the union of the two boxes grown.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build (135 s on cox-worker-1); full.yml runs it in release"
)]
fn a_saddle_grown() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let a = primitive::block(OpKey(1), 2.0, 2.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let bb = primitive::block(OpKey(2), 2.0, 2.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let place = Rigid::translation(Vector3::new(1.0, 1.0, 1.0));
    let tool = Tool {
        key: ToolKey(1),
        body: &bb,
        place,
    };
    let u = boolean(OpKey(3), BooleanOp::Unite, &a, &[tool]).unwrap().0;
    let d = 0.1;
    let (o, _) = offset_body(OFF, &u, &by(d)).unwrap();
    let ga = offset_body(OpKey(7), &a, &by(d)).unwrap().0;
    let gb = offset_body(OpKey(8), &bb, &by(d)).unwrap().0;
    let tool = Tool {
        key: ToolKey(1),
        body: &gb,
        place,
    };
    let want = boolean(OpKey(9), BooleanOp::Unite, &ga, &[tool]).unwrap().0;
    near(volume(&o, 2e-4), volume(&want, 2e-4), 1e-4);
}

/// A step thinner than the distance, shrunk: the step's face vanishes
/// and the inset rounds the reflex corner (built locally or globally,
/// the same answer).
#[test]
fn a_thin_step_shrunk_past_it() {
    let (h, s, d) = (0.6, 0.05, 0.1);
    let b = prism(
        &[
            (0.0, 0.0),
            (2.0, 0.0),
            (2.0, 1.0),
            (1.0, 1.0),
            (1.0, 1.0 + s),
            (0.0, 1.0 + s),
        ],
        h,
    );
    let (o, _) = offset_body(OFF, &b, &by(-d)).unwrap();
    // The inset profile: `1 + s - d` high left of the reflex corner's
    // circle (radius `d` about (1, 1)), `1 - d` right of it, from `d`.
    let a = (d * d - (d - s) * (d - s)).sqrt();
    let seg = |u: f64| 0.5 * u * (d * d - u * u).sqrt() + 0.5 * d * d * ryukei::math::asin(u / d);
    let top = (1.0 - a - d) * (1.0 + s - d) + (a - seg(a)) + (1.0 - d) * (1.0 - d);
    let area = top - d * (2.0 - 2.0 * d);
    near(volume(&o, 2e-4), area * (h - 2.0 * d), 1e-4);
}

/// A plate with filleted holes, shelled inwards past the fillets' radius
/// with its bottom open: the rims' inner offsets vanish and the inner
/// corners are sharp.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build (226 s on cox-worker-1); full.yml runs it in release"
)]
fn filleted_holes_shelled_past_their_radius() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::offset::{ShellSpec, shell};
    let n = 3;
    let side = 2.0 * n as f64;
    let plate = primitive::block(OpKey(1), side, side, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), 0.4, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let places: Vec<Rigid> = (0..n * n)
        .map(|k| {
            let (i, j) = (k / n, k % n);
            Rigid::translation(Vector3::new(
                1.0 + 2.0 * i as f64,
                1.0 + 2.0 * j as f64,
                -1.0,
            ))
        })
        .collect();
    let tools: Vec<Tool> = places
        .iter()
        .enumerate()
        .map(|(k, &place)| Tool {
            key: ToolKey(1 + k as u128),
            body: &rod,
            place,
        })
        .collect();
    let p = boolean(OpKey(3), BooleanOp::Subtract, &plate, &tools)
        .unwrap()
        .0;
    let rims: Vec<ryukei::blend::EdgeBlend> = p
        .edges()
        .filter(|&e| {
            let ed = p.edge(e).unwrap();
            matches!(p.curve(ed.curve), Some(ryukei::geom::Curve::Circle(c))
                if (c.frame().origin().z - 1.0).abs() < 1e-9)
        })
        .map(|e| ryukei::blend::EdgeBlend {
            edge: p.edge(e).unwrap().name,
            kind: ryukei::blend::BlendKind::Fillet { radius: 0.1 },
        })
        .collect();
    let (b, _) = ryukei::blend::blend(OpKey(4), &p, &rims).unwrap();
    let t = 0.2;
    let spec = ShellSpec {
        thickness: t,
        outward: false,
        open: vec![face(OpKey(1), FaceRole::MinusZ)],
        faces: Vec::new(),
    };
    let (o, _) = shell(OpKey(5), &b, &spec).unwrap();
    let k = (n * n) as f64;
    let inner = (side - 2.0 * t) * (side - 2.0 * t) * (1.0 - t)
        - k * PI * (0.4 + t) * (0.4 + t) * (1.0 - t);
    near(volume(&o, 2e-5), volume(&b, 2e-5) - inner, 1e-4);
}
/// A rounded box shrunk past its radius at two distances: its six
/// planar faces keep their names both times, its fillets and balls are
/// deleted, and nothing else is named differently.
#[test]
fn global_offsets_keep_names_across_distances() {
    use ryukei::name::Event;
    let b = rounded(1.0, 0.6, 0.4, 0.1);
    let names = |o: &Body| {
        let mut n: Vec<Name> = o
            .faces()
            .map(|f| o.face(f).unwrap().name)
            .chain(o.edges().map(|e| o.edge(e).unwrap().name))
            .chain(o.vertices().map(|v| o.vertex(v).unwrap().name))
            .collect();
        n.sort();
        n
    };
    let (a, ja) = offset_body(OFF, &b, &by(-0.15)).unwrap();
    let (c, _) = offset_body(OFF, &b, &by(-0.12)).unwrap();
    assert_eq!(names(&a), names(&c));
    for role in SIDES {
        assert!(a.by_name(face(K, role)).is_some(), "{role:?}");
    }
    // The 12 fillets and 8 balls are gone.
    let deleted = ja
        .events()
        .iter()
        .filter(|e| matches!(e, Event::Deleted(_)))
        .count();
    assert!(deleted >= 20, "{deleted}");
}

/// #421: a ring whose rounded corners are revolutions of splines, shrunk
/// past their radius. Their offsets pass their focal surfaces whole and
/// are kept turned, as the analytic twin's tori are; what is left is the
/// sharp ring of the inset rectangle (Pappus), as the twin's is.
#[test]
fn a_spline_ring_shrunk_past_its_corners_is_its_analytic_twin() {
    use ryukei_testkit::rings::{Ring, ring};
    let r = Ring {
        inner: 1.0,
        width: 0.6,
        height: 0.4,
        radius: 0.1,
    };
    for spline in [false, true] {
        let (o, _) = offset_body(OFF, &ring(K, &r, spline).unwrap(), &by(-0.15)).unwrap();
        assert_eq!(o.counts().faces, 4, "spline {spline}");
        near(volume(&o, 2e-4), r.shrunk_volume(0.15), 1e-4);
    }
}

/// #421: an elliptic cylinder with its rims filleted, whose fillets are
/// pipes about the ellipses, shrunk past the fillets' radius: the pipes'
/// offsets pass their spines and are kept inverted, and what is left is
/// the inset elliptic cylinder, sharp: the ellipse's area less its
/// perimeter times the distance plus `π d²`, by the height less twice
/// the distance.
#[test]
fn an_elliptic_tube_rounded_at_its_rims_shrunk_past_them() {
    use ryukei::geom::{Curve, Curve2, Ellipse2, Frame, Frame2, Surface, Vector2};
    let (a, b, h, r, d) = (1.0, 0.6, 1.0, 0.1, 0.15);
    let f = Frame2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0), true).unwrap();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![Segment {
                key: SegmentKey(1),
                curve: Curve2::Ellipse2(Ellipse2::new(f, a, b).unwrap()),
                t0: 0.0,
                t1: 2.0 * PI,
            }],
        }],
    })
    .unwrap();
    let (tube, _) = extrude(K, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h).unwrap();
    let rims: Vec<ryukei::blend::EdgeBlend> = tube
        .edges()
        .filter(|&e| {
            matches!(
                tube.curve(tube.edge(e).unwrap().curve),
                Some(Curve::Ellipse(_))
            )
        })
        .map(|e| ryukei::blend::EdgeBlend {
            edge: tube.edge(e).unwrap().name,
            kind: ryukei::blend::BlendKind::Fillet { radius: r },
        })
        .collect();
    assert_eq!(rims.len(), 2);
    let (rounded, _) = ryukei::blend::blend(OpKey(0xc7), &tube, &rims).unwrap();
    let pipes = rounded
        .faces()
        .filter(|&f| {
            matches!(
                rounded.surface(rounded.face(f).unwrap().surface),
                Some(Surface::Pipe(_))
            )
        })
        .count();
    assert_eq!(pipes, 2);
    let (o, _) = offset_body(OFF, &rounded, &by(-d)).unwrap();
    assert_eq!(o.counts().faces, 3);
    // The perimeter by fine chords.
    let n = 200_000;
    let at = |i: usize| {
        let t = 2.0 * PI * i as f64 / n as f64;
        Point2::new(a * ryukei::math::cos(t), b * ryukei::math::sin(t))
    };
    let perimeter: f64 = (0..n).map(|i| at(i).distance(at(i + 1))).sum();
    let want = (PI * a * b - perimeter * d + PI * d * d) * (h - 2.0 * d);
    near(volume(&o, 2e-4), want, 2e-4);
}

/// #421: a cylinder whose rims are spline circles, shrunk past its
/// radius: the fills about its rims are pipes that fold past the rims'
/// curvature, dropped untested as inverted fills are, and nothing is
/// left, as of its analytic twin.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_spline_cylinder_shrunk_away_is_empty() {
    use ryukei_testkit::prisms::spline_cylinder;
    let s = spline_cylinder(K, 0.5, 1.0).unwrap();
    assert_eq!(refusal(offset_body(OFF, &s, &by(-0.6))), OffsetError::Empty);
    let (c, _) = primitive::cylinder(K, 0.5, 1.0, &Rigid::IDENTITY).unwrap();
    assert_eq!(refusal(offset_body(OFF, &c, &by(-0.6))), OffsetError::Empty);
}

/// #421: a prism whose rounded corners are spline arcs, shrunk past the
/// corners' radius: the corners' faces pass their focal surfaces whole,
/// the fills about their rims fold and are dropped, and what is left is
/// the inset box, sharp, as of the analytic twin.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_spline_cornered_prism_shrunk_past_its_corners_is_the_inset_box() {
    use ryukei_testkit::prisms::rounded_prism;
    let (a, b, h, q, d) = (1.0, 0.6, 0.5, 0.05, 0.08);
    for spline in [false, true] {
        let p = rounded_prism(K, a, b, h, q, spline).unwrap();
        let (o, _) =
            offset_body(OFF, &p, &by(-d)).unwrap_or_else(|e| panic!("spline {spline}: {e:?}"));
        assert_eq!(o.counts().faces, 6, "spline {spline}");
        near(
            volume(&o, 2e-4),
            (a - 2.0 * d) * (b - 2.0 * d) * (h - 2.0 * d),
            1e-6,
        );
    }
}

/// Design 1448 (question 2013): cylinders grown past their radius, a
/// thin pin and a thick one, and a rounded prism grown past its
/// corners: the fills about the circles are bands of spindle tori, and
/// each encloses Steiner's volume.
#[test]
fn pins_and_prisms_grown_past_their_radius() {
    use core::f64::consts::PI;
    use ryukei_testkit::prisms::{grown_volume, rounded_prism, rounded_section};
    for (r, h, d) in [(0.04, 0.5, 0.05), (0.5, 1.0, 0.6)] {
        let (c, _) = primitive::cylinder(K, r, h, &Rigid::IDENTITY).unwrap();
        let (o, _) = offset_body(OFF, &c, &by(d)).unwrap_or_else(|e| panic!("r {r} by {d}: {e:?}"));
        near(
            volume(&o, 2e-4),
            grown_volume(PI * r * r, 2.0 * PI * r, h, d),
            2e-3,
        );
    }
    let (a, b, h, q, d) = (1.0, 0.6, 0.5, 0.05, 0.08);
    let p = rounded_prism(K, a, b, h, q, false).unwrap();
    let (o, _) = offset_body(OFF, &p, &by(d)).unwrap();
    let (area, perimeter) = rounded_section(a, b, q);
    near(volume(&o, 2e-4), grown_volume(area, perimeter, h, d), 2e-3);
}

/// Design 1448: a spline sphere offset through its poles either way
/// (the ball's volume), and past its centre (nothing left, as its
/// analytic twin).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn spline_spheres_offset_through_their_poles() {
    use ryukei_testkit::domes::{ball_volume, sphere};
    let s = sphere(K, 0.3, true).unwrap();
    for d in [0.1, -0.1, -0.2] {
        let (o, _) = offset_body(OFF, &s, &by(d)).unwrap_or_else(|e| panic!("{d}: {e:?}"));
        near(volume(&o, 1e-3), ball_volume(0.3 + d), 5e-4);
    }
    assert_eq!(refusal(offset_body(OFF, &s, &by(-0.4))), OffsetError::Empty);
}

/// Design 1448: a spline dome shrunk (the cap of the shrunk sphere above
/// the moved plane) and grown (Steiner's formula).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn spline_domes_offset_either_way() {
    use ryukei_testkit::domes::{dome, dome_shrunk};
    let d = dome(K, 0.3, true).unwrap();
    for by_ in [0.05, 0.1] {
        let (o, _) = offset_body(OFF, &d, &by(-by_)).unwrap();
        near(volume(&o, 1e-3), dome_shrunk(0.3, by_), 5e-4);
    }
    // Grown (Steiner's formula for a convex body: the cap's mean
    // curvature `2πr` and the rim's right angle `π² r / 2` give its
    // quadratic term). Its rim's edge starts `1.7e-16` into its periodic
    // curve's domain, and the fill took a clamped part of the rim, so
    // its rings ran round a direction with no period and it meshed
    // `BadDomain` (#1717).
    let (r, g) = (0.3, 0.05);
    let (o, _) = offset_body(OFF, &d, &by(g)).unwrap();
    let want = 2.0 / 3.0 * PI * r * r * r
        + 3.0 * PI * r * r * g
        + (2.0 * PI * r + PI * PI * r / 2.0) * g * g
        + 4.0 / 3.0 * PI * g * g * g;
    near(volume(&o, 1e-3), want, 5e-4);
}

/// Design 1448's bar case: a spline torus shell (major 3, minor 1, its
/// cavity's minor 0.7) grown by 0.75: the cavity's face passes its core
/// circle with a factor of `−0.07` (turned) and is dropped, and what is
/// left is the solid torus of minor 1.75 (Pappus). Grown by 0.65 the
/// cavity is 7 % short of its core circle (regular).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_torus_shell_grown_past_its_cavity() {
    use ryukei_testkit::domes::{pappus, torus_shell};
    let shell = torus_shell(K, 3.0, 1.0, 0.7, true).unwrap();
    let (o, _) = offset_body(OFF, &shell, &by(0.75)).unwrap();
    assert_eq!(o.faces().count(), 1);
    // A centimetre's chord: the cavity's offset at 0.65, a tube 0.05 about
    // a circle of 3, bounds its derivatives loosely so near its focal
    // surface that a millimetre's asks for 52 million triangles; this
    // one is within 1.3e-4 of the volume.
    near(volume(&o, 1e-2), pappus(3.0, 1.75), 5e-4);
    let (o, _) = offset_body(OFF, &shell, &by(0.65)).unwrap();
    near(
        volume(&o, 1e-2),
        pappus(3.0, 1.65) - pappus(3.0, 0.05),
        5e-4,
    );
}

/// The egg of `geom::offset::tests::one_piece_egg`: one cubic Bézier
/// piece from pole to pole, leaving the axis square at both ends.
fn one_piece_egg() -> (Body, ryukei::geom::Curve) {
    use ryukei::geom::{Curve, Frame, KnotVector, NurbsCurve, Point3, Revolution, Surface};
    use ryukei::topo::Sense;
    use std::sync::Arc;
    let knots = KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
    let pts = vec![
        Point3::new(0.0, 0.0, -1.0),
        Point3::new(1.2, 0.0, -1.0),
        Point3::new(0.8, 0.0, 1.3),
        Point3::new(0.0, 0.0, 1.3),
    ];
    let c = Curve::Nurbs(Arc::new(NurbsCurve::new(knots, pts, None).unwrap()));
    let egg = Surface::Revolution(Arc::new(Revolution::new(Frame::WORLD, c.clone()).unwrap()));
    // A sphere's one face, moved onto the egg with the sense that keeps
    // it outward.
    let (mut b, _) = primitive::sphere(K, 1.0, &Rigid::IDENTITY).unwrap();
    let f = b.faces().next().unwrap();
    let p = egg.point(0.3, 0.5);
    let n = egg.normal(0.3, 0.5).unwrap().get();
    let out = n.dot(Vector3::new(p.x, p.y, 0.0)) > 0.0;
    let sense = match (b.face(f).unwrap().sense, out) {
        (Sense::Forward, true) | (Sense::Reversed, false) => Sense::Forward,
        _ => Sense::Reversed,
    };
    let id = b.add_surface(egg);
    ryukei::euler::set_surface(&mut b, f, id, sense).unwrap();
    ryukei::pcurve::fill(&mut b).unwrap();
    (b, c)
}

/// The volume the egg's profile offset by `d` turns out (Pappus,
/// `∫ π ρ² dz` along it), by the trapezoidal rule.
fn turned_volume(c: &ryukei::geom::Curve, d: f64) -> f64 {
    let n = 20_000;
    let at = |i: u32| {
        let e = c.eval(f64::from(i) / f64::from(n));
        let len = (e.d1.x * e.d1.x + e.d1.z * e.d1.z).sqrt();
        // Outward: down at the bottom pole, where the profile starts.
        (e.point.x + d * e.d1.z / len, e.point.z - d * e.d1.x / len)
    };
    let mut v = 0.0;
    let mut a = at(0);
    for i in 1..=n {
        let b = at(i);
        v += PI * (a.0 * a.0 + b.0 * b.0) / 2.0 * (b.1 - a.1);
        a = b;
    }
    v
}

/// Review of #1739: an offset through a revolution's poles, where one
/// piece of profile reaches from one pole to the other, builds, checks
/// clean and meshes, grown and shrunk, to the volume its offset profile
/// turns out.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_one_piece_egg_offset_through_both_poles() {
    let (b, c) = one_piece_egg();
    near(volume(&b, 1e-3), turned_volume(&c, 0.0), 1e-3);
    for d in [0.1, -0.2] {
        let (o, _) = offset_body(OFF, &b, &by(d)).unwrap_or_else(|e| panic!("{d}: {e:?}"));
        near(volume(&o, 1e-3), turned_volume(&c, d), 1e-3);
    }
}

/// #1687: a cylinder shrunk by every hundredth of its radius builds,
/// checks clean and meshes, to the cylinder its shrink gives. Shrinks of
/// a third to two thirds of the radius left a rim circle's interval one
/// ulp long, `[2π − ulp, 2π]`, and refused `Uncertain`.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_cylinder_shrunk_by_every_hundredth_of_its_radius() {
    let mut cases: Vec<(f64, f64, f64)> = Vec::new();
    for h in [1.0, 3.0] {
        for i in 1..50 {
            cases.push((0.5, h, i as f64 / 100.0));
        }
    }
    for d in [0.1, 0.15] {
        cases.push((0.3, 0.5, d));
    }
    for (r, h, d) in cases {
        let (c, _) = primitive::cylinder(K, r, h, &Rigid::IDENTITY).unwrap();
        let (o, _) = offset_body(OFF, &c, &by(-d))
            .unwrap_or_else(|e| panic!("r {r}, h {h}, by -{d}: {e:?}"));
        let want = PI * (r - d) * (r - d) * (h - 2.0 * d);
        near(volume(&o, 2e-4), want, 1e-3);
    }
}

/// #1720: an elliptic prism (`1 × 0.6`) shrunk past the radius of
/// curvature at the ends of its major axis (0.36): its side's offset
/// folds near each end, and is split beside its folds, the parts past
/// them dropped. What is left is the ellipse's inner parallel set (its
/// supporting half-planes moved in) by the height less twice the
/// distance.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn an_elliptic_prism_shrunk_past_its_ends() {
    use ryukei_testkit::folds::{elliptic_prism, eroded_ellipse};
    let (a, b) = (1.0, 0.6);
    for (h, d) in [
        (1.0, 0.42),
        (1.0, 0.45),
        (1.0, 0.48),
        (2.0, 0.48),
        (2.0, 0.5),
    ] {
        let p = elliptic_prism(K, a, b, h).unwrap();
        let (o, _) =
            offset_body(OFF, &p, &by(-d)).unwrap_or_else(|e| panic!("h {h}, by -{d}: {e:?}"));
        let (area, _) = eroded_ellipse(a, b, d, 4096).unwrap();
        near(volume(&o, 2e-4), area * (h - 2.0 * d), 5e-4);
    }
}

/// #1720: shrinks of the elliptic prism 31.D still refuses, pinned until
/// the follow-up: 2 tall by 0.4, a fill's pcurve onto the rim's folding
/// pipe through the side's cusp; and 2 tall by 0.45, a side's part
/// non-manifold where its crossing meets itself.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn elliptic_prism_shrinks_still_refused() {
    use ryukei_testkit::folds::elliptic_prism;
    let p = elliptic_prism(K, 1.0, 0.6, 2.0).unwrap();
    for d in [0.4, 0.45] {
        assert!(
            matches!(
                refusal(offset_body(OFF, &p, &by(-d))),
                OffsetError::Uncertain { .. }
            ),
            "by -{d}"
        );
    }
}

/// #1720: the elliptic prism shrunk past its ends and grown back by as
/// much: the shrunk prism is convex, so it grows by Steiner's formula
/// from its section's area and perimeter, lies inside the original, and
/// passes the checks, self-intersection included. By 0.42 and 0.45: by 0.45 took about 12 minutes until ryukei 36.B
/// capped offsets' pcurve fits (#2066).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn an_elliptic_prism_shrunk_and_grown_back() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei_testkit::folds::{elliptic_prism, eroded_ellipse};
    use ryukei_testkit::prisms::grown_volume;
    let (a, b, h) = (1.0, 0.6, 1.0);
    let p = elliptic_prism(K, a, b, h).unwrap();
    for d in [0.42, 0.45] {
        let (shrunk, _) = offset_body(OFF, &p, &by(-d)).unwrap();
        let (back, _) = offset_body(OpKey(0xc2), &shrunk, &by(d)).unwrap();
        assert_eq!(check(&back), [], "by {d}");
        assert_eq!(check_intersections(&back), [], "by {d}");
        let (area, perimeter) = eroded_ellipse(a, b, d, 4096).unwrap();
        near(
            volume(&back, 2e-4),
            grown_volume(area, perimeter, h - 2.0 * d, d),
            5e-4,
        );
        // Nothing of it outside the original.
        let tool = Tool {
            key: ToolKey(1),
            body: &p,
            place: Rigid::IDENTITY,
        };
        match boolean(OpKey(0xc3), BooleanOp::Subtract, &back, &[tool]) {
            Ok((rest, _)) => assert!(volume(&rest, 2e-4).abs() < 1e-6, "by {d}"),
            Err(e) => assert!(matches!(e, Error::InvalidBoolean(_)), "by {d}: {e:?}"),
        }
    }
}

/// #1720 (question 2121): a local offset whose face would fold in part is
/// still refused: only the global offset splits a face along its folds.
#[test]
fn a_local_offset_folding_in_part_is_still_refused() {
    use ryukei_testkit::folds::elliptic_prism;
    let p = elliptic_prism(K, 1.0, 0.6, 2.0).unwrap();
    let side = p
        .faces()
        .find(|&f| {
            !matches!(
                p.surface(p.face(f).unwrap().surface),
                Some(ryukei::geom::Surface::Plane(_))
            )
        })
        .unwrap();
    let name = p.face(side).unwrap().name;
    let spec = OffsetSpec {
        distance: -0.1,
        faces: vec![(name, -0.45)],
    };
    assert!(matches!(
        refusal(offset_body(OFF, &p, &spec)),
        OffsetError::FaceCollapses { .. }
    ));
}

/// #1720 (departure 2 of plan 1669): a spline cone shrunk so its side
/// folds round its axis: the fold's offset is a point on the axis, not a
/// cuspidal edge, and stays refused.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_spline_cone_folding_to_its_axis_is_refused() {
    let (mut c, _) = primitive::cone(K, 0.5, 1.0, &Rigid::IDENTITY).unwrap();
    ryukei_testkit::nurbs::convert_body(&mut c).unwrap();
    let r = refusal(offset_body(OFF, &c, &by(-0.1)));
    assert!(matches!(r, OffsetError::FaceCollapses { .. }), "{r:?}");
}
