//! ryukei 32's fillet fixes from field use (design 1531), against exact
//! volumes: every result passes the checker and the self-intersection
//! check, meshes without faults, and encloses what Pappus says. Its own
//! helpers, so each plan cherry-picks onto `release/0.12` alone. The
//! cases are slow in a debug build: full.yml runs this file in release.

use ryukei::blend::{BlendKind, EdgeBlend, blend};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Rigid, Vector3};
use ryukei::math;
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::{Name, OpKey};
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei::{BlendError, Error};
use ryukei_testkit::Lcg;
use std::f64::consts::PI;

const K: OpKey = OpKey(0x32);
const MM: f64 = 1e-3;

/// The volume a sound body's mesh at `chord` encloses.
fn volume(b: &Body, chord: f64) -> f64 {
    assert_eq!(check(b), []);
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

fn near(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "{got} against {want}");
}

fn fillet(edge: Name, radius: f64) -> EdgeBlend {
    EdgeBlend {
        edge,
        kind: BlendKind::Fillet { radius },
    }
}

/// The area of the corner a fillet of radius `r` takes from a square
/// edge, and how far its centroid is from the edge along each face.
fn corner(r: f64) -> (f64, f64) {
    (
        (1.0 - PI / 4.0) * r * r,
        r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI),
    )
}

/// The blended body, checked clean.
fn blended(b: &Body, blends: &[EdgeBlend]) -> Body {
    let (r, _) = blend(K, b, blends).unwrap();
    assert_eq!(check_intersections(&r), []);
    r
}

/// The refusal of a blend that should be refused.
fn refused(r: Result<(Body, ryukei::name::Journal), Error>) -> BlendError {
    match r {
        Err(Error::InvalidBlend(e)) => e,
        Ok(_) => panic!("built"),
        Err(e) => panic!("{e:?}"),
    }
}

/// A `w` × `l` rectangle with its corners rounded `big`, from the origin
/// in the xy plane, extruded `h` along z, all placed by `at`.
fn rounded_prism(w: f64, l: f64, big: f64, h: f64, at: &Rigid) -> Body {
    use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Point3, Vector2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    use std::f64::consts::FRAC_PI_2;
    let p = Point2::new;
    let line = |key: u128, a: Point2, b: Point2| Segment {
        key: SegmentKey(key),
        curve: Curve2::Line2(Line2::through(a, b).unwrap()),
        t0: 0.0,
        t1: a.distance(b),
    };
    // A quarter circle of radius `big` about (x, y), counterclockwise
    // from `t0`.
    let arc = |key: u128, x: f64, y: f64, t0: f64| {
        let f = Frame2::new(p(x, y), Vector2::new(1.0, 0.0), true).unwrap();
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Circle2(Circle2::new(f, big).unwrap()),
            t0,
            t1: t0 + FRAC_PI_2,
        }
    };
    let (a, b) = (w - big, l - big);
    let up = at.apply_vector(Vector3::new(0.0, 0.0, 1.0));
    let frame = Frame::new(
        at.apply_point(Point3::ORIGIN),
        up,
        at.apply_vector(Vector3::new(1.0, 0.0, 0.0)),
    )
    .unwrap();
    let profile = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, p(big, 0.0), p(a, 0.0)),
                arc(12, a, big, -FRAC_PI_2),
                line(13, p(w, big), p(w, b)),
                arc(14, a, b, 0.0),
                line(15, p(a, l), p(big, l)),
                arc(16, big, b, FRAC_PI_2),
                line(17, p(0.0, b), p(0.0, big)),
                arc(18, big, big, PI),
            ],
        }],
    })
    .unwrap();
    extrude(OpKey(2), &profile, up, 0.0, h).unwrap().0
}

/// The names of the edges whose two ends pass `f`, read in the frame
/// `at` placed the body by.
fn edges_where(b: &Body, at: &Rigid, f: impl Fn([f64; 3], [f64; 3]) -> bool) -> Vec<Name> {
    let back = at.inverse();
    let local = |v| {
        let p = back.apply_point(b.vertex(v).unwrap().point);
        [p.x, p.y, p.z]
    };
    b.edges()
        .filter(|&e| {
            let x = b.edge(e).unwrap();
            f(local(x.start), local(x.end))
        })
        .map(|e| b.edge(e).unwrap().name)
        .collect()
}

fn at(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// A rounded prism's volume with its top edges filleted at `r` (Pappus):
/// each straight run takes the corner's area along its length, each
/// rounded corner that area turned a quarter about its axis at the
/// centroid's radius, `big − d`.
fn rounded_prism_filleted(w: f64, l: f64, big: f64, h: f64, r: f64) -> f64 {
    let prism = (w * l - (4.0 - PI) * big * big) * h;
    let (area, d) = corner(r);
    let runs = 2.0 * (w - 2.0 * big) + 2.0 * (l - 2.0 * big);
    prism - area * (runs + 2.0 * PI * (big - d))
}

/// How far a mesh at a 1 µm chord may miss a fillet's volume in mm³: the
/// chord along its arc, along `len` mm.
fn chord_bound(r: f64, len: f64) -> f64 {
    1e-3 * PI / 2.0 * r * len
}

/// The names of a body's faces on spheres.
fn balls(b: &Body) -> Vec<Name> {
    b.faces()
        .map(|f| b.face(f).unwrap())
        .filter(|f| matches!(b.surface(f.surface), Some(ryukei::geom::Surface::Sphere(_))))
        .map(|f| f.name)
        .collect()
}

/// #1782's plate, 40 × 20 × 5 mm with R3 corners drawn in the sketch: its
/// top edges filleted past half the corners' radius (each corner a band
/// of a spindle torus), up to just below it and at it (each corner a
/// patch of the ball itself, #1826), against Pappus and the issue's two
/// values (3937.0259 mm³ at r = 1, SOLIDWORKS's 3865.1935 at r = 2).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_rounded_plates_top_is_filleted_past_half_its_corners() {
    let (w, l, big, h) = (40.0, 20.0, 3.0, 5.0);
    let b = rounded_prism(w * MM, l * MM, big * MM, h * MM, &Rigid::IDENTITY);
    let top = edges_where(&b, &Rigid::IDENTITY, |p, q| {
        at(p[2], h * MM) && at(q[2], h * MM)
    });
    assert_eq!(top.len(), 8);
    near(rounded_prism_filleted(w, l, big, h, 1.0), 3937.0259, 1e-4);
    near(rounded_prism_filleted(w, l, big, h, 2.0), 3865.1935, 1e-4);
    for r in [1.0, 1.4, 1.5, 2.0, 2.9, 2.99, 2.998, big] {
        let blends: Vec<EdgeBlend> = top.iter().map(|&e| fillet(e, r * MM)).collect();
        let out = blended(&b, &blends);
        assert_eq!(out.faces().count(), 18, "10 faces and 8 blends");
        assert_eq!(balls(&out).len(), if r == big { 4 } else { 0 });
        let got = volume(&out, 1e-6) / (MM * MM * MM);
        near(
            got,
            rounded_prism_filleted(w, l, big, h, r),
            chord_bound(r, 120.0),
        );
    }
}

/// #1782's second case: a 20 mm cube with R3 on one vertical edge, then
/// the top edge chain that runs round it (line, R3 arc, line) filleted
/// past half the arc's radius, and at it (#1826).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_chain_round_an_earlier_fillet_past_half_its_radius() {
    let id = Rigid::IDENTITY;
    let s = 20.0 * MM;
    let cube = primitive::block(OpKey(1), s, s, s, &id).unwrap().0;
    let upright = edges_where(&cube, &id, |p, q| {
        at(p[0], s) && at(q[0], s) && at(p[1], s) && at(q[1], s)
    });
    assert_eq!(upright.len(), 1);
    let b = blended(&cube, &[fillet(upright[0], 3.0 * MM)]);
    let chain = edges_where(&b, &id, |p, q| {
        let side = |p: [f64; 3]| at(p[0], s) || at(p[1], s);
        at(p[2], s) && at(q[2], s) && side(p) && side(q)
    });
    assert_eq!(chain.len(), 3, "line, arc, line");
    let (area3, _) = corner(3.0);
    for r in [1.0, 2.0, 2.99, 3.0] {
        let (area, d) = corner(r);
        // The issue's value at r = 1 is 7953.139 mm³.
        let want = 8000.0 - area3 * 20.0 - area * (34.0 + PI / 2.0 * (3.0 - d));
        let blends: Vec<EdgeBlend> = chain.iter().map(|&e| fillet(e, r * MM)).collect();
        let out = blended(&b, &blends);
        assert_eq!(balls(&out).len(), usize::from(r == 3.0));
        let got = volume(&out, 1e-6) / (MM * MM * MM);
        near(got, want, chord_bound(r, 40.0));
        if r == 3.0 {
            near(want, 7888.635, 1e-3);
        }
    }
}

/// The edges of `b`, a body placed by `place`, whose ends are both at
/// `z` there.
fn edges_at(b: &Body, place: &Rigid, z: f64) -> Vec<Name> {
    edges_where(b, place, |p, q| at(p[2], z) && at(q[2], z))
}

/// Every edge named, filleted at `r`.
fn fillets(edges: &[Name], r: f64) -> Vec<EdgeBlend> {
    edges.iter().map(|&e| fillet(e, r)).collect()
}

/// #1826's pocket: the plate cut 5 mm into a block, its floor edge
/// filleted at the corners' own radius, so the fillet fills and each
/// corner is a hollow patch of the ball. What it adds is what the plate
/// loses.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_pockets_floor_is_filleted_at_its_corners_radius() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let id = Rigid::IDENTITY;
    let (w, l, big, h) = (40.0, 20.0, 3.0, 5.0);
    let under = Rigid::translation(Vector3::new(-10.0 * MM, -10.0 * MM, -7.0 * MM));
    let block = primitive::block(OpKey(7), 60.0 * MM, 40.0 * MM, 12.0 * MM, &under)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &rounded_prism(w * MM, l * MM, big * MM, h * MM, &id),
        place: id,
    };
    let (pocket, _) = boolean(OpKey(8), BooleanOp::Subtract, &block, &[tool]).unwrap();
    let floor = edges_at(&pocket, &id, 0.0);
    assert_eq!(floor.len(), 8);
    let out = blended(&pocket, &fillets(&floor, big * MM));
    assert_eq!(balls(&out).len(), 4);
    let empty = (60.0 * 40.0 * 12.0) - rounded_prism_filleted(w, l, big, h, big);
    near(
        volume(&out, 1e-6) / (MM * MM * MM),
        empty,
        // The four upright corners are arcs too.
        chord_bound(big, 120.0 + 4.0 * h),
    );
}

/// The plate's volume runs on through the corners' radius: 2 and 1.1 µm
/// below it the corners are bands, whose arcs may come no nearer their
/// axis than 1 µm, and at it they are balls (#1826).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_plates_corners_run_on_into_balls() {
    let id = Rigid::IDENTITY;
    let (w, l, big, h) = (40.0, 20.0, 3.0, 5.0);
    let b = rounded_prism(w * MM, l * MM, big * MM, h * MM, &id);
    let top = edges_at(&b, &id, h * MM);
    let mut last = f64::INFINITY;
    for (below, round) in [(2e-3, 0), (1.1e-3, 0), (0.0, 4)] {
        let r = big - below;
        let out = blended(&b, &fillets(&top, r * MM));
        assert_eq!(balls(&out).len(), round, "{below} mm below");
        let got = volume(&out, 1e-6) / (MM * MM * MM);
        let want = rounded_prism_filleted(w, l, big, h, r);
        near(got, want, chord_bound(r, 120.0));
        assert!(got < last, "{below} mm below: {got} after {last}");
        last = got;
    }
    // Nearer than that, and past it, there is neither band nor ball;
    // within the resolution of it the fillet takes the radius itself.
    for (off, built) in [
        (-9e-7, false),
        (-2e-8, false),
        (-9e-9, true),
        (9e-9, true),
        (2e-8, false),
    ] {
        let made = blend(K, &b, &fillets(&top, big * MM + off));
        if built {
            let (out, _) = made.unwrap_or_else(|e| panic!("{off}: {e:?}"));
            assert_eq!(check(&out), [], "{off}");
            assert_eq!(check_intersections(&out), [], "{off}");
            assert_eq!(balls(&out).len(), 4, "{off}");
        } else {
            let err = refused(made);
            assert!(
                matches!(err, BlendError::RadiusTooLarge { edge } if top.contains(&edge)),
                "{off}: {err:?}"
            );
        }
    }
}

/// Seeded rounded prisms, turned and moved up to 100 m, their tops
/// filleted at the corners' own radius (#1826), against Pappus.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn rounded_prisms_filleted_at_their_corners_radius() {
    let mut g = Lcg::new(0x3843_6261_6c6c);
    for case in 0..8 {
        let mut v = |m: f64| {
            let mut x = || g.next_f64(-m, m);
            Vector3::new(x(), x(), x())
        };
        let (axis, t) = (v(1.0).normalize().unwrap(), v(100.0));
        let place = Rigid::translation(t).then_after(&Rigid::rotation(axis, g.next_f64(0.0, PI)));
        let big = g.next_f64(1.0, 6.0);
        let [w, l, h] = [0, 1, 2].map(|_| 2.2 * big + g.next_f64(1.0, 40.0));
        let b = rounded_prism(w * MM, l * MM, big * MM, h * MM, &place);
        let top = edges_at(&b, &place, h * MM);
        assert_eq!(top.len(), 8, "case {case}");
        let (out, _) =
            blend(K, &b, &fillets(&top, big * MM)).unwrap_or_else(|e| panic!("case {case}: {e:?}"));
        assert_eq!(check_intersections(&out), [], "case {case}");
        assert_eq!(balls(&out).len(), 4, "case {case}");
        let want = rounded_prism_filleted(w, l, big, h, big);
        // Measured where it was drawn: a mesh's volume is summed from the
        // origin.
        let home = out.transformed(&place.inverse()).unwrap();
        let got = volume(&home, 1e-6) / (MM * MM * MM);
        assert!(
            (got - want).abs() <= 1e-4 * want,
            "case {case}: {got} against {want}"
        );
    }
}

/// A bar 20 mm between its end arcs' centres and `w` wide, 5 mm high,
/// its ends rounded at 3 mm: by one half turn each where `w` is 6, and by
/// two quarter turns with a flat between where it is wider.
fn bar(w: f64) -> Body {
    if w > 6.0 {
        return rounded_prism(26.0 * MM, w * MM, 3.0 * MM, 5.0 * MM, &Rigid::IDENTITY);
    }
    let (x, y) = (3.0 * MM, 3.0 * MM);
    arc_prism_of(&[
        Side::Line([x, 0.0], [x + 20.0 * MM, 0.0]),
        Side::Arc([x + 20.0 * MM, y], -PI / 2.0, PI),
        Side::Line([x + 20.0 * MM, 2.0 * y], [x, 2.0 * y]),
        Side::Arc([x, y], PI / 2.0, PI),
    ])
}

/// A side of a profile: a line, or an arc of 3 mm about a centre, from an
/// angle through a turn.
enum Side {
    Line([f64; 2], [f64; 2]),
    Arc([f64; 2], f64, f64),
}

/// The prism 5 mm high over a loop of sides.
fn arc_prism_of(sides: &[Side]) -> Body {
    use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Vector2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let p = |a: [f64; 2]| Point2::new(a[0], a[1]);
    let segments = sides.iter().zip(11..).map(|(side, k)| {
        let (curve, t0, t1) = match *side {
            Side::Line(a, b) => {
                let l = Line2::through(p(a), p(b)).unwrap();
                (Curve2::Line2(l), 0.0, p(a).distance(p(b)))
            }
            Side::Arc(c, from, turn) => {
                let f = Frame2::new(p(c), Vector2::new(1.0, 0.0), true).unwrap();
                let c = Circle2::new(f, 3.0 * MM).unwrap();
                (Curve2::Circle2(c), from, from + turn)
            }
        };
        Segment {
            key: SegmentKey(k),
            curve,
            t0,
            t1,
        }
    });
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: segments.collect(),
        }],
    })
    .unwrap();
    let up = Vector3::new(0.0, 0.0, 1.0);
    extrude(OpKey(2), &profile, up, 0.0, 5.0 * MM).unwrap().0
}

/// At the arcs' radius a bar's fillets from both sides meet where its
/// ends are half round: the top would shrink to a line, so they overflow
/// it. A bar a little wider keeps a top.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_bar_filleted_at_its_ends_radius_keeps_a_top_or_is_refused() {
    let id = Rigid::IDENTITY;
    let top = |b: &Body| edges_at(b, &id, 5.0 * MM);
    let half = bar(6.0);
    let edges = top(&half);
    assert_eq!(edges.len(), 4);
    let err = refused(blend(K, &half, &fillets(&edges, 3.0 * MM)));
    assert!(matches!(err, BlendError::Overflow { .. }), "{err:?}");
    // The same with no arcs: a bar's two long edges.
    let block = primitive::block(OpKey(1), 20.0 * MM, 6.0 * MM, 5.0 * MM, &id)
        .unwrap()
        .0;
    let long = edges_where(&block, &id, |p, q| {
        at(p[2], 5.0 * MM) && at(q[2], 5.0 * MM) && at(p[1], q[1])
    });
    assert_eq!(long.len(), 2);
    let err = refused(blend(K, &block, &fillets(&long, 3.0 * MM)));
    assert!(matches!(err, BlendError::Overflow { .. }), "{err:?}");
    for w in [6.1, 6.001] {
        let b = bar(w);
        let out = blended(&b, &fillets(&top(&b), 3.0 * MM));
        assert_eq!(check(&out), [], "{w}");
        assert_eq!(balls(&out).len(), 4, "{w}");
    }
}

/// What the ball standing still doesn't cover is refused as before: a
/// round top, which would shrink to a point, and a corner drawn as two
/// arcs, where two balls would share one point.
#[test]
fn other_arcs_at_the_balls_radius_are_refused() {
    let id = Rigid::IDENTITY;
    let too_large = |b: &Body, edges: &[Name]| {
        let err = refused(blend(K, b, &fillets(edges, 3.0 * MM)));
        assert!(
            matches!(err, BlendError::RadiusTooLarge { edge } if edges.contains(&edge)),
            "{err:?}"
        );
    };
    let pin = primitive::cylinder(OpKey(1), 3.0 * MM, 5.0 * MM, &id)
        .unwrap()
        .0;
    let rim: Vec<Name> = pin
        .edges()
        .map(|e| pin.edge(e).unwrap())
        .filter(|e| at(pin.vertex(e.start).unwrap().point.z, 5.0 * MM))
        .map(|e| e.name)
        .collect();
    assert_eq!(rim.len(), 1);
    too_large(&pin, &rim);
    // The 20 × 10 plate, its corner at the origin rounded in two arcs.
    let (x, y, r, q) = (20.0 * MM, 10.0 * MM, 3.0 * MM, PI / 4.0);
    let b = arc_prism_of(&[
        Side::Line([r, 0.0], [x, 0.0]),
        Side::Line([x, 0.0], [x, y]),
        Side::Line([x, y], [0.0, y]),
        Side::Line([0.0, y], [0.0, r]),
        Side::Arc([r, r], PI, q),
        Side::Arc([r, r], PI + q, q),
    ]);
    let chain = edges_where(&b, &id, |p, q| {
        let side = |p: [f64; 3]| p[0] <= r + 1e-9 && p[1] <= r + 1e-9;
        let (p1, q1) = (at(p[2], 5.0 * MM), at(q[2], 5.0 * MM));
        p1 && q1 && (side(p) || side(q))
    });
    assert_eq!(chain.len(), 4, "line, two arcs, line");
    too_large(&b, &chain);
}

/// A hole in the flat face under the ball, clear of both straight runs'
/// fillets: the ball would take it, so the fillet overflows the face.
#[test]
fn a_hole_the_ball_would_take_is_an_overflow() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let id = Rigid::IDENTITY;
    let b = rounded_prism(40.0 * MM, 20.0 * MM, 3.0 * MM, 5.0 * MM, &id);
    let drill = primitive::cylinder(OpKey(9), 0.3 * MM, 20.0 * MM, &id)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &drill,
        place: Rigid::translation(Vector3::new(1.9 * MM, 1.9 * MM, -5.0 * MM)),
    };
    let (drilled, _) = boolean(OpKey(8), BooleanOp::Subtract, &b, &[tool]).unwrap();
    let top = edges_where(&drilled, &id, |p, q| {
        let far = |p: [f64; 3]| math::hypot(p[0] - 1.9 * MM, p[1] - 1.9 * MM) > MM;
        at(p[2], 5.0 * MM) && at(q[2], 5.0 * MM) && far(p) && far(q)
    });
    assert_eq!(top.len(), 8);
    for r in [2.9, 3.0] {
        let err = refused(blend(K, &drilled, &fillets(&top, r * MM)));
        assert!(matches!(err, BlendError::Overflow { .. }), "{r}: {err:?}");
    }
}

/// The plate filleted at its corners' radius, here and 100 m away: a hole
/// through a ball, offsets both ways, and the fillet deleted by its
/// balls. The upright corners go with it: at that radius the shape
/// doesn't say which rounding came first.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_plate_filleted_at_its_corners_radius_goes_on_working() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::offset::{OffsetSpec, offset_body};
    use ryukei::tweak::{DeleteBlends, delete_blends};
    let axis = Vector3::new(1.0, 2.0, 3.0).normalize().unwrap();
    let away = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 0.7));
    let sound = |b: &Body, what: &str| {
        assert_eq!(check(b), [], "{what}");
        assert_eq!(check_intersections(b), [], "{what}");
    };
    for place in [Rigid::IDENTITY, away] {
        let b = rounded_prism(40.0 * MM, 20.0 * MM, 3.0 * MM, 5.0 * MM, &place);
        let plate = blended(&b, &fillets(&edges_at(&b, &place, 5.0 * MM), 3.0 * MM));
        let round = balls(&plate);
        assert_eq!(round.len(), 4);
        let drill = primitive::cylinder(OpKey(9), 0.5 * MM, 20.0 * MM, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let through = Rigid::translation(Vector3::new(2.0 * MM, 2.0 * MM, -5.0 * MM));
        let tool = Tool {
            key: ToolKey(1),
            body: &drill,
            place: place.then_after(&through),
        };
        let (holed, _) = boolean(OpKey(8), BooleanOp::Subtract, &plate, &[tool]).unwrap();
        assert_eq!(holed.faces().count(), 19);
        sound(&holed, "a hole");
        // Grown, the bottom's eight sharp edges are rounded too.
        for (d, faces) in [(0.5, 26), (-0.5, 18)] {
            let spec = OffsetSpec {
                distance: d * MM,
                faces: Default::default(),
            };
            let (grown, _) = offset_body(OpKey(3), &plate, &spec).unwrap();
            assert_eq!(grown.faces().count(), faces, "{d}");
            sound(&grown, "an offset");
            if d < 0.0 {
                // The smaller plate, its fillet at its corners' radius too.
                let home = grown.transformed(&place.inverse()).unwrap();
                let want = rounded_prism_filleted(39.0, 19.0, 2.5, 4.0, 2.5);
                let got = volume(&home, 1e-6) / (MM * MM * MM);
                near(got, want, chord_bound(2.5, 120.0));
            }
        }
        let gone = DeleteBlends {
            faces: round,
            ..Default::default()
        };
        let (sharp, _) = delete_blends(OpKey(4), &plate, &gone).unwrap();
        assert_eq!(sharp.faces().count(), 6);
        let home = sharp.transformed(&place.inverse()).unwrap();
        near(volume(&home, 1e-6) / (MM * MM * MM), 4000.0, 1e-6);
    }
}

/// The fuzz target's fillets at their arcs' radius
/// (`blend_bytes::still_case`, #1826): prisms and pockets, runs down to a
/// thousandth of the radius, 9 nm either side of it. All build where the
/// wall is higher than the fillet, and none where it is lower.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn the_fuzz_targets_still_balls_build() {
    use ryukei_testkit::blend_bytes::still_case;
    // A radius (3 mm but for every eighth), a run each way, a height, a
    // pocket or not, and how far off the radius: every one of the last
    // three together, each with one of the runs.
    for i in 0..24u8 {
        let (h, pocket, off) = (i % 4, i / 4 % 2, i / 8 % 3);
        let (q, w, l) = (if i % 8 == 0 { 1 } else { 2 }, i / 3 % 4, i / 5 % 4);
        let case = still_case(&[0, q, 0, w, 0, l, 0, h, 0, pocket, 0, off]).expect("a body");
        assert_eq!(case.blends.len(), 8, "{i}");
        let what = format!("{i}: q {q} w {w} l {l} h {h} pocket {pocket} off {off}");
        match blend(K, &case.body, &case.blends) {
            Ok((out, _)) => {
                assert!(h < 3, "{what}: built");
                assert_eq!(check(&out), [], "{what}");
                assert_eq!(check_intersections(&out), [], "{what}");
                assert_eq!(balls(&out).len(), 4, "{what}");
                let m = tessellate(&out, &MeshParams::new(1e-2, 0.5)).unwrap();
                assert!(m.faults.is_empty(), "{what}: {:?}", m.faults);
            }
            Err(Error::InvalidBlend(e)) => {
                eprintln!("{what}: {e:?}");
                assert!(h > 1, "{what}: {e:?}");
            }
            Err(e) => panic!("{what}: {e:?}"),
        }
    }
}

/// #1782 on seeded rounded prisms placed anywhere: the top rim filleted
/// from half to 0.95 of the corners' radius against Pappus. Every one
/// builds and checks clean.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn rounded_prisms_filleted_past_half_their_corners() {
    let mut g = Lcg::new(0x3241_6261_6e64);
    for case in 0..16 {
        let axis = loop {
            let v = Vector3::new(
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
            );
            if v.length() > 0.2 {
                break v.normalize().unwrap();
            }
        };
        let t = Vector3::new(
            g.next_f64(-3.0, 3.0),
            g.next_f64(-3.0, 3.0),
            g.next_f64(-3.0, 3.0),
        );
        let place = Rigid::translation(t).then_after(&Rigid::rotation(axis, g.next_f64(0.0, PI)));
        let big = g.next_f64(0.2, 0.6);
        let (w, l) = (g.next_f64(1.5, 3.0), g.next_f64(1.5, 3.0));
        let h = g.next_f64(1.0, 2.0);
        let r = big * g.next_f64(0.5, 0.95);
        let b = rounded_prism(w, l, big, h, &place);
        let top = edges_where(&b, &place, |p, q| at(p[2], h) && at(q[2], h));
        assert_eq!(top.len(), 8, "case {case}");
        let blends: Vec<EdgeBlend> = top.iter().map(|&e| fillet(e, r)).collect();
        let (out, _) = blend(K, &b, &blends).unwrap_or_else(|e| panic!("case {case}: {e:?}"));
        assert_eq!(check_intersections(&out), [], "case {case}");
        let want = rounded_prism_filleted(w, l, big, h, r);
        let got = volume(&out, 1e-4);
        assert!(
            (got - want).abs() <= 1e-4 * want,
            "case {case}: {got} against {want}"
        );
    }
}

/// #1786's squircle in mm: a square of half-width `half` with sides
/// bulged into arcs of radius `big` and corners rounded `small`, tangent
/// throughout, as eight (centre, start, end) arcs counterclockwise, the
/// points rounded to `digits` decimals as a sketch written by hand
/// leaves them.
fn squircle(half: f64, big: f64, small: f64, digits: Option<i32>) -> Vec<[[f64; 2]; 3]> {
    let a = half - big;
    let d = big - small;
    let c = (2.0 * a + (4.0 * a * a - 8.0 * (a * a - d * d)).sqrt()) / 4.0;
    let (ux, uy) = (c / d, (c - a) / d);
    let (tx, ty) = (big * ux, a + big * uy);
    let rd = |v: f64| match digits {
        Some(n) => {
            let k = (0..n).fold(1.0, |k, _| k * 10.0);
            (v * k).round() / k
        }
        None => v,
    };
    let p = |x: f64, y: f64| [rd(x), rd(y)];
    let t = [
        p(tx, ty),
        p(ty, tx),
        p(ty, -tx),
        p(tx, -ty),
        p(-tx, -ty),
        p(-ty, -tx),
        p(-ty, tx),
        p(-tx, ty),
    ];
    let side = |x: f64, y: f64| [x, y];
    let k = [p(c, c), p(c, -c), p(-c, -c), p(-c, c)];
    vec![
        [k[0], t[1], t[0]],
        [side(0.0, a), t[0], t[7]],
        [k[3], t[7], t[6]],
        [side(-a, 0.0), t[6], t[5]],
        [k[2], t[5], t[4]],
        [side(0.0, -a), t[4], t[3]],
        [k[1], t[3], t[2]],
        [side(a, 0.0), t[2], t[1]],
    ]
}

/// A prism of `arcs` (in mm) extruded `h` mm along z from the xy plane,
/// each arc made as ryucad's sketch makes it: the radius from its centre
/// to its start, swept counterclockwise to its end's direction.
fn arc_prism(arcs: &[[[f64; 2]; 3]], h: f64) -> Body {
    use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Point2, Point3, Vector2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let segments = arcs
        .iter()
        .enumerate()
        .map(|(i, &[c, s, e])| {
            let [c, s, e] = [c, s, e].map(|q| [q[0] * MM, q[1] * MM]);
            let x = Vector2::new(s[0] - c[0], s[1] - c[1]);
            let r = math::hypot(x.x, x.y);
            let f = Frame2::new(Point2::new(c[0], c[1]), x, true).unwrap();
            let (dx, dy) = (e[0] - c[0], e[1] - c[1]);
            let mut a = math::atan2(x.x * dy - x.y * dx, x.x * dx + x.y * dy);
            if a <= 0.0 {
                a += 2.0 * PI;
            }
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: Curve2::Circle2(Circle2::new(f, r).unwrap()),
                t0: 0.0,
                t1: a,
            }
        })
        .collect();
    let z = Vector3::new(0.0, 0.0, 1.0);
    let frame = Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let profile = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    extrude(OpKey(2), &profile, z, 0.0, h * MM).unwrap().0
}

/// The length (mm) of a loop of exact arcs.
fn arc_length(arcs: &[[[f64; 2]; 3]]) -> f64 {
    arcs.iter()
        .map(|&[c, s, e]| {
            let r = math::hypot(s[0] - c[0], s[1] - c[1]);
            let a0 = math::atan2(s[1] - c[1], s[0] - c[0]);
            let mut a1 = math::atan2(e[1] - c[1], e[0] - c[0]);
            if a1 <= a0 {
                a1 += 2.0 * PI;
            }
            r * (a1 - a0)
        })
        .sum()
}

/// #1786 item 1: the pedestal's outer squircle, its tangent points
/// written to four decimals (a kink of 1.68e-6 rad at every joint), its
/// top rim filleted 1 mm: the kinks are tangent for the fillet (1 mm
/// times the kink is far inside the touch tolerance), so the rim is one
/// closed chain of smooth joins, against Pappus on the exact squircle.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_squircles_rim_written_to_four_decimals_is_filleted() {
    let h = 38.0;
    let len = arc_length(&squircle(45.5, 200.0, 19.25, None));
    for (digits, r) in [(None, 1.0), (Some(4), 1.0), (Some(4), 3.0)] {
        let b = arc_prism(&squircle(45.5, 200.0, 19.25, digits), h);
        let top = edges_where(&b, &Rigid::IDENTITY, |p, q| {
            at(p[2], h * MM) && at(q[2], h * MM)
        });
        assert_eq!(top.len(), 8);
        let blends: Vec<_> = top.iter().map(|&e| fillet(e, r * MM)).collect();
        let f = blended(&b, &blends);
        // What the fillet takes, against the prism's own mesh: the walls'
        // chords cancel.
        let (a, d) = corner(r);
        let mm3 = MM * MM * MM;
        let got = (volume(&b, 2e-7) - volume(&f, 2e-7)) / mm3;
        near(got, a * (len - 2.0 * PI * d), 2.0 * chord_bound(r, len));
    }
}

/// A 40 × 30 × 10 mm prism with R5 corners notched from below at its
/// y = 0 side (x from 10 to 20 mm, 10 mm deep, `high` mm high), the
/// notch's edges along y filleted 3 mm: the bottom one at x = 10, or with
/// `all` its four. #1786 item 4's ground in small: a fillet's end curve on
/// the y = 0 wall runs on, tangent, into the wall's bottom edge, and the
/// rim round the prism's foot runs on from there through its corners.
fn notched_prism(high: f64, all: bool) -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let prism = rounded_prism(40.0 * MM, 30.0 * MM, 5.0 * MM, 10.0 * MM, &Rigid::IDENTITY);
    let notch = primitive::block(
        OpKey(3),
        10.0 * MM,
        11.0 * MM,
        (high + 1.0) * MM,
        &Rigid::IDENTITY,
    )
    .unwrap()
    .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &notch,
        place: Rigid::translation(Vector3::new(10.0 * MM, -MM, -MM)),
    };
    let b = boolean(OpKey(4), BooleanOp::Subtract, &prism, &[tool])
        .unwrap()
        .0;
    let along = edges_where(&b, &Rigid::IDENTITY, |p, q| {
        let x = |v: f64| at(p[0], v * MM) && at(q[0], v * MM);
        let z = |v: f64| at(p[2], v * MM) && at(q[2], v * MM);
        (x(10.0) && z(0.0)) || (all && (x(20.0) || x(10.0)) && (z(0.0) || z(high)))
    });
    assert_eq!(along.len(), if all { 4 } else { 1 });
    let blends: Vec<_> = along.iter().map(|&e| fillet(e, 3.0 * MM)).collect();
    blended(&b, &blends)
}

/// #1786 item 4 in small: after the notch's 3 mm fillet, a 1 mm pass
/// along the notch's upright edge, down that fillet's end curve and on
/// round the prism's foot to the notch's other side. The first stretch
/// rails on the wall (the joins there share it), the rest on the
/// underside (its corners' joins share that): the chain changes its rail
/// face where the wall's bottom edge meets the first corner arc. Against
/// Pappus: one section swept along the centroids' path.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_pass_round_an_earlier_fillets_end_changes_its_rail_face() {
    let b = notched_prism(5.0, false);
    let mm = |v: f64| v * MM;
    let on_wall = |p: [f64; 3]| at(p[1], 0.0) && p[0] > mm(6.0) && p[0] <= mm(10.0) + 1e-9;
    let chain = edges_where(&b, &Rigid::IDENTITY, |p, q| {
        let rim = at(p[2], 0.0) && at(q[2], 0.0);
        let in_notch = |s: [f64; 3]| s[1] > mm(0.5) && s[0] > mm(6.0) && s[0] < mm(21.0);
        (rim && !in_notch(p) && !in_notch(q))
            || (on_wall(p) && on_wall(q) && (p[2] > 1e-9 || q[2] > 1e-9))
    });
    // The upright edge, the end curve, and the foot's nine edges.
    assert_eq!(chain.len(), 11, "{chain:?}");
    let r = 1.0;
    let blends: Vec<_> = chain.iter().map(|&e| fillet(e, mm(r))).collect();
    let f = blended(&b, &blends);
    let (a, d) = corner(r);
    let quarter = PI / 2.0;
    let path =
        2.0 + quarter * (3.0 - d) + 2.0 + 4.0 * quarter * (5.0 - d) + 20.0 + 30.0 + 20.0 + 15.0;
    let mm3 = MM * MM * MM;
    let got = (volume(&b, 2e-7) - volume(&f, 2e-7)) / mm3;
    near(got, a * path, 2.0 * chord_bound(r, path));
}

/// A closed chain whose rail face changes twice: after the notch's four
/// 3 mm fillets, a 1 mm pass round the notch's mouth on the y = 0 wall
/// (its uprights, the four fillets' end curves, its ceiling) and round the
/// prism's foot. The mouth's joins share the wall, the foot's corners the
/// underside: the rail face switches where the wall's bottom edges meet
/// the first corner arcs. Against Pappus.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_closed_pass_round_a_notchs_mouth_switches_twice() {
    let (high, r) = (8.0, 1.0);
    let b = notched_prism(high, true);
    let mm = |v: f64| v * MM;
    let in_mouth = |p: [f64; 3]| at(p[1], 0.0) && p[0] > mm(6.0) && p[0] < mm(24.0);
    let chain = edges_where(&b, &Rigid::IDENTITY, |p, q| {
        let rim = at(p[2], 0.0) && at(q[2], 0.0);
        let in_notch = |s: [f64; 3]| s[1] > mm(0.5) && s[0] > mm(6.0) && s[0] < mm(24.0);
        let mouth = in_mouth(p) && in_mouth(q) && (p[2] > 1e-9 || q[2] > 1e-9);
        (rim && !in_notch(p) && !in_notch(q)) || mouth
    });
    // Two uprights, four end curves, the ceiling, and the foot's nine.
    assert_eq!(chain.len(), 16, "{chain:?}");
    let blends: Vec<_> = chain.iter().map(|&e| fillet(e, mm(r))).collect();
    let f = blended(&b, &blends);
    let (a, d) = corner(r);
    let quarter = PI / 2.0;
    let upright = high - 6.0;
    let mouth = 2.0 * upright + 4.0 * quarter * (3.0 - d) + 4.0;
    let foot = 2.0 + 4.0 * quarter * (5.0 - d) + 20.0 + 30.0 + 20.0 + 12.0;
    let path = mouth + foot;
    let mm3 = MM * MM * MM;
    let got = (volume(&b, 2e-7) - volume(&f, 2e-7)) / mm3;
    near(got, a * path, 2.0 * chord_bound(r, path));
}

/// The fuzz target's kinked prisms (`blend_bytes::kink_case`), every
/// kink, size, blend and choice of edges: each builds clean or is a typed
/// refusal, and a fillet or chamfer whose size times the kink is within
/// the touch tolerance builds, its kinked pair one chain.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
#[allow(clippy::needless_range_loop)] // the indices are the case's bytes
fn kinked_prisms_build_within_their_blends_reach() {
    use ryukei_testkit::blend_bytes::kink_case;
    let kinks = [1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4];
    let sizes = [0.01, 0.05, 0.1, 0.3];
    for k in 0..kinks.len() {
        for s in 0..sizes.len() {
            for only in 0..2u8 {
                for kind in [0u8, 1] {
                    let bytes = [k as u8, s as u8, 0, only, kind];
                    let case = kink_case(&bytes).expect("a body");
                    let within = sizes[s] * kinks[k] <= ryukei::tol::TOUCH_TOLERANCE;
                    match blend(K, &case.body, &case.blends) {
                        Ok((r, _)) => {
                            assert_eq!(check(&r), [], "{bytes:?}");
                            assert_eq!(check_intersections(&r), [], "{bytes:?}");
                            let m = tessellate(&r, &MeshParams::new(1e-3, 0.1)).unwrap();
                            assert!(m.faults.is_empty(), "{bytes:?} {:?}", m.faults);
                        }
                        Err(Error::InvalidBlend(e)) => {
                            assert!(!within, "{bytes:?} refused: {e:?}");
                        }
                        Err(e) => panic!("{bytes:?}: {e:?}"),
                    }
                }
            }
        }
    }
}

/// #1786 item 2 in small: a 40 × 30 × 10 mm prism with R5 corners,
/// notched from below beyond x = 6 mm (6 mm high, right through in y), so
/// the notch's bottom edge at x = 6 runs from the wall y = 0 to y = 30
/// just past where each wall's straight run turns into its corner arc
/// (x = 5). Filleted `r`, the rail on the underside, at x = 6 − r, misses
/// the straight rim from r = 1 and crosses the corner arc's instead: the
/// cut runs on past the smooth vertex. The ends are the vertical walls,
/// so the fillet takes its corner's section at x, times the prism's
/// length there. `key` is the notch's.
fn notched_corner_filleted(r: f64, key: u128) -> (Body, Body) {
    notched_corner_blended(key, fillet_or(r, false))
}

/// A fillet of `r` mm, or with `chamfer` an equal chamfer of `r` mm, as a
/// function of the edge.
fn fillet_or(r: f64, chamfer: bool) -> impl Fn(Name) -> EdgeBlend {
    move |edge| {
        if chamfer {
            EdgeBlend {
                edge,
                kind: BlendKind::Chamfer(ryukei::blend::Chamfer::Equal { distance: r * MM }),
            }
        } else {
            fillet(edge, r * MM)
        }
    }
}

/// The notched prism of [`notched_corner_filleted`] with `blend` of its
/// notch's bottom edge.
fn notched_corner_blended(key: u128, blend: impl Fn(Name) -> EdgeBlend) -> (Body, Body) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let prism = rounded_prism(40.0 * MM, 30.0 * MM, 5.0 * MM, 10.0 * MM, &Rigid::IDENTITY);
    let notch = primitive::block(OpKey(key), 35.0 * MM, 32.0 * MM, 7.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &notch,
        place: Rigid::translation(Vector3::new(6.0 * MM, -MM, -MM)),
    };
    let b = boolean(OpKey(4), BooleanOp::Subtract, &prism, &[tool])
        .unwrap()
        .0;
    let edge = edges_where(&b, &Rigid::IDENTITY, |p, q| {
        at(p[0], 6.0 * MM) && at(q[0], 6.0 * MM) && at(p[2], 0.0) && at(q[2], 0.0)
    });
    assert_eq!(edge.len(), 1);
    let f = blended(&b, &[blend(edge[0])]);
    (b, f)
}

/// What the notch's fillet of `r` mm takes, in mm³: its corner's height
/// above the underside at each x (`u = r sin θ` past its axis), times the
/// prism's length there (30 mm less the corner arcs' bites below x = 5),
/// by Simpson's rule over θ, split where x = 5.
fn notched_corner_taken(r: f64) -> f64 {
    notched_corner_taken_by(r, false)
}

/// As [`notched_corner_taken`], or with `chamfer` for an equal chamfer of
/// `r` mm: its corner's height at `u = r sin θ` past the chamfer's foot is
/// `u`.
fn notched_corner_taken_by(r: f64, chamfer: bool) -> f64 {
    let x0 = 6.0;
    let length = |x: f64| {
        if x < 5.0 {
            30.0 - 2.0 * (5.0 - math::sqrt(25.0 - (5.0 - x) * (5.0 - x)))
        } else {
            30.0
        }
    };
    let f = |t: f64| {
        let x = x0 - r + r * math::sin(t);
        let height = if chamfer {
            r * math::sin(t)
        } else {
            r * (1.0 - math::cos(t))
        };
        height * length(x) * r * math::cos(t)
    };
    let simpson = |a: f64, b: f64| {
        let n = 4000;
        let h = (b - a) / f64::from(n);
        (0..=n)
            .map(|i| {
                let w = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                w * f(a + h * f64::from(i))
            })
            .sum::<f64>()
            * h
            / 3.0
    };
    let s = (5.0 - x0 + r) / r;
    if s > 0.0 && s < 1.0 {
        let t5 = math::asin(s);
        simpson(0.0, t5) + simpson(t5, PI / 2.0)
    } else {
        simpson(0.0, PI / 2.0)
    }
}

/// #1786 item 2: a fillet whose rail runs past its cut's smooth end onto
/// the next rim edge, its end curve over both end faces.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_fillet_whose_rail_runs_past_its_cut_ends_across_the_run() {
    // The notch's key decides which face the rail takes: with 3 the
    // underside, whose cut runs on; with 4 the notch's side, so the chain
    // rails on the underside instead.
    for (key, r) in [(3, 0.5), (3, 2.0), (3, 4.0), (4, 2.0), (4, 4.0)] {
        let (b, f) = notched_corner_filleted(r, key);
        let mm3 = 1e-9;
        let taken = (volume(&b, 2e-7) - volume(&f, 2e-7)) / mm3;
        near(taken, notched_corner_taken(r), 2.0 * chord_bound(r, 30.0));
    }
    // Chamfers end the same way; their faces are planes, so only the
    // walls' arcs are meshed.
    for (key, d) in [(3, 0.5), (3, 2.0), (4, 2.0)] {
        let (b, f) = notched_corner_blended(key, fillet_or(d, true));
        let mm3 = 1e-9;
        let taken = (volume(&b, 2e-7) - volume(&f, 2e-7)) / mm3;
        near(
            taken,
            notched_corner_taken_by(d, true),
            2.0 * chord_bound(d, 30.0),
        );
    }
}

/// #1786's pedestal in the kernel: the outer squircle (45.5 mm half
/// across, R200 sides, R19.25 corners) 38 mm tall, its bore (38.5, R193,
/// R11.26) 35 mm deep from below, and the opening, `w` mm wide from y =
/// 30 mm, 22 mm high, its corners sharp.
fn pedestal_body(w: f64) -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let outer = arc_prism(&squircle(45.5, 200.0, 19.25, None), 38.0);
    let bore = arc_prism(&squircle(38.5, 193.0, 11.26, None), 35.0);
    let opening = primitive::block(OpKey(3), w * MM, 30.0 * MM, 23.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools = [
        Tool {
            key: ToolKey(1),
            body: &bore,
            place: Rigid::translation(Vector3::new(0.0, 0.0, -MM)),
        },
        Tool {
            key: ToolKey(2),
            body: &opening,
            place: Rigid::translation(Vector3::new(-w / 2.0 * MM, 30.0 * MM, -MM)),
        },
    ];
    boolean(OpKey(4), BooleanOp::Subtract, &outer, &tools)
        .unwrap()
        .0
}

/// [`pedestal_body`], and it with the opening's two bottom edges each
/// filleted `r`.
fn pedestal_feet(w: f64, r: f64) -> (Body, Body) {
    let b = pedestal_body(w);
    let feet = edges_where(&b, &Rigid::IDENTITY, |p, q| {
        let x = |s: [f64; 3]| at(s[0].abs(), w / 2.0 * MM);
        x(p) && x(q) && at(p[2], 0.0) && at(q[2], 0.0)
    });
    assert_eq!(feet.len(), 2, "{feet:?}");
    let blends: Vec<_> = feet.iter().map(|&e| fillet(e, r * MM)).collect();
    let f = blended(&b, &blends);
    (b, f)
}

/// What the pedestal's two feet of `r` mm take, in mm³: each corner's
/// height above the underside at x (`u = r sin θ` in from the opening's
/// side), times the wall's thickness there, from the bore's +y boundary
/// to the outer wall's (each its side arc out to its tangent point, then
/// its corner arc), by Simpson's rule over θ, split where either
/// boundary changes arc.
fn pedestal_feet_taken(w: f64, r: f64) -> f64 {
    let edge = |half: f64, big: f64, small: f64| {
        let a = half - big;
        let d = big - small;
        let c = (2.0 * a + (4.0 * a * a - 8.0 * (a * a - d * d)).sqrt()) / 4.0;
        let tx = big * c / d;
        (a, c, tx, big, small)
    };
    let y = |(a, c, tx, big, small): (f64, f64, f64, f64, f64), x: f64| {
        if x <= tx {
            a + math::sqrt(big * big - x * x)
        } else {
            c + math::sqrt(small * small - (x - c) * (x - c))
        }
    };
    let (outer, bore) = (edge(45.5, 200.0, 19.25), edge(38.5, 193.0, 11.26));
    let x0 = w / 2.0;
    let x_of = |t: f64| x0 + r - r * math::sin(t);
    let f = |t: f64| {
        let x = x_of(t);
        r * (1.0 - math::cos(t)) * (y(outer, x) - y(bore, x)) * r * math::cos(t)
    };
    let simpson = |a: f64, b: f64| {
        let n = 4000;
        let h = (b - a) / f64::from(n);
        (0..=n)
            .map(|i| {
                let k = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                k * f(a + h * f64::from(i))
            })
            .sum::<f64>()
            * h
            / 3.0
    };
    // θ where x reaches each tangent point, in order.
    let mut cuts: Vec<f64> = [outer.2, bore.2]
        .iter()
        .map(|&tx| (x0 + r - tx) / r)
        .filter(|s| *s > 0.0 && *s < 1.0)
        .map(math::asin)
        .collect();
    cuts.sort_by(f64::total_cmp);
    let mut ends = vec![0.0];
    ends.extend(cuts);
    ends.push(PI / 2.0);
    2.0 * ends.windows(2).map(|p| simpson(p[0], p[1])).sum::<f64>()
}

/// #1786 item 2: the pedestal's feet at 2.5, 3 and 4 mm with the opening
/// 50 mm wide. Past r = 27.026 − w/2 (2.03 mm) the rail on the underside
/// runs past the bore's side arc onto its corner arc, and past 2.19 mm
/// past the outer wall's too: each end lies across a smooth run.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn the_pedestals_feet_end_across_its_walls_smooth_runs() {
    for (w, r) in [
        (50.0, 1.0),
        (50.0, 2.5),
        (50.0, 3.0),
        (50.0, 4.0),
        (46.0, 4.5),
    ] {
        let (b, f) = pedestal_feet(w, r);
        let mm3 = 1e-9;
        let taken = (volume(&b, 2e-7) - volume(&f, 2e-7)) / mm3;
        near(
            taken,
            pedestal_feet_taken(w, r),
            2.0 * chord_bound(r, 2.0 * 8.0),
        );
    }
}

/// #1836: the pedestal's feet deleted and resized. Deleting them grows
/// the opening's side and the underside back to their sharp edge, and
/// the re-trim walks the outer wall's side arc, where the feet end. On
/// main at df6b7f725 every case was refused `HealAmbiguous` there (the
/// walk's `Ambiguous`). The sharp pedestal comes back whole; resized, it
/// takes what `pedestal_feet` takes at the new size. Each foot here ends
/// on the outer wall's side arc; a foot past its tangent vertex is
/// #1948's, below.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn the_pedestals_feet_are_deleted_and_resized() {
    for (w, r, to) in [
        (50.0, 1.0, 1.5),
        (50.0, 2.1, 1.0),
        (46.0, 2.0, 1.0),
        (46.0, 2.0, 3.0),
        (46.0, 3.0, 2.0),
    ] {
        delete_and_resize_feet(w, r, to);
    }
}

/// #1948: the pedestal's feet deleted and resized where each foot runs
/// past the outer wall's tangent vertex (x = 27.19 mm) onto its corner
/// arc: W 50 at 2.2 mm and more. The outer corner cylinder is then a
/// working face, and on main at dd86b8790 every case was refused
/// `HealAmbiguous`. W 46 at the same sizes stays on the side arc: the
/// controls.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn the_pedestals_feet_past_the_outer_tangent_are_deleted_and_resized() {
    for (w, r, to) in [
        (50.0, 2.2, 1.5),
        (50.0, 2.5, 1.5),
        (50.0, 3.0, 1.5),
        (50.0, 4.0, 1.5),
        (46.0, 2.5, 1.5),
        (46.0, 4.0, 1.5),
    ] {
        delete_and_resize_feet(w, r, to);
    }
}

/// The pedestal's feet of `r` mm at `w` deleted, checked against the
/// sharp pedestal's volume, then resized to `to` mm and checked against
/// what `pedestal_feet` takes at that size.
fn delete_and_resize_feet(w: f64, r: f64, to: f64) {
    use ryukei::tweak::{DeleteBlends, delete_blends, resize_blends};
    use std::collections::BTreeSet;
    let mm3 = 1e-9;
    let (b, f) = pedestal_feet(w, r);
    let before: BTreeSet<Name> = b.faces().map(|x| b.face(x).unwrap().name).collect();
    let feet: Vec<Name> = f
        .faces()
        .map(|x| f.face(x).unwrap().name)
        .filter(|n| !before.contains(n))
        .collect();
    assert_eq!(feet.len(), 2, "W {w} r {r}: {feet:?}");
    let spec = DeleteBlends {
        max_size: None,
        faces: feet.clone(),
        options: Default::default(),
    };
    let (d, _) = delete_blends(OpKey(0x33), &f, &spec)
        .unwrap_or_else(|e| panic!("W {w} r {r}: delete {e:?}"));
    assert_eq!(check(&d), [], "W {w} r {r}");
    assert_eq!(check_intersections(&d), [], "W {w} r {r}");
    near(
        volume(&d, 2e-7) / mm3,
        volume(&b, 2e-7) / mm3,
        2.0 * chord_bound(r, 2.0 * 8.0),
    );
    let sizes: Vec<(Name, BlendKind)> = feet
        .iter()
        .map(|&n| (n, BlendKind::Fillet { radius: to * MM }))
        .collect();
    let (z, _) = resize_blends(OpKey(0x33), &f, &sizes)
        .unwrap_or_else(|e| panic!("W {w} r {r} to {to}: resize {e:?}"));
    assert_eq!(check(&z), [], "W {w} r {r} to {to}");
    assert_eq!(check_intersections(&z), [], "W {w} r {r} to {to}");
    near(
        (volume(&b, 2e-7) - volume(&z, 2e-7)) / mm3,
        pedestal_feet_taken(w, to),
        2.0 * chord_bound(to, 2.0 * 8.0),
    );
}

/// The fuzz target's runs (`blend_bytes::run_case`), every corner, notch
/// and size over two notch keys: a rounded prism notched just past its
/// corner arcs' tangent vertices, its notch's foot blended across them or
/// not. Every blend that stays on the notch's side (below its 0.6 height)
/// and inside the corner arc builds, checks clean under
/// [`RUN_CHECK_BUDGET`] and meshes. A fillet whose rail runs onto the
/// corner arc, ending across its cylinder, cost up to 20 s in
/// `crossing_beside` until two analytic faces' shared trace got its own
/// cap (#1840); all 222 check in about 18 s in release.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn notched_prisms_end_across_their_runs() {
    let (built, checked) = run_cases();
    eprintln!("run cases: {built} built, {checked} checked");
    assert_eq!(checked, built);
    assert!(checked > 0);
}

/// #1840: a fillet ending across a corner arc's cylinder, sharing its end
/// curve with it, checks clean under [`RUN_CHECK_BUDGET`]. The issue's
/// case and the costliest of the 22 its class left past the budget (32.C:
/// 9.6 and 20 s, 10.8M and 19M units, nearly all of it the certificate's
/// after a capped trace that needs 8% more).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_fillet_ending_across_a_corner_cylinder_checks_under_a_budget() {
    for bytes in [
        [0, 0, 0, 0, 0, 3, 0, 7, 0, 1],
        [0, 0, 0, 2, 0, 3, 0, 0, 0, 1],
    ] {
        let case = ryukei_testkit::blend_bytes::run_case(&bytes).expect("a body");
        let (r, _) = blend(K, &case.body, &case.blends).unwrap();
        let work = ryukei::work::Work::unlimited().with_budget(RUN_CHECK_BUDGET);
        assert_eq!(
            ryukei::check::check_intersections_with(&r, &work).map_err(|e| format!("{e:?}")),
            Ok(vec![]),
            "{bytes:?}"
        );
    }
}

/// The run cases, over two notch keys: how many built, and how many were
/// checked clean under [`RUN_CHECK_BUDGET`].
#[allow(clippy::needless_range_loop)] // the indices are the case's bytes
fn run_cases() -> (usize, usize) {
    use ryukei_testkit::blend_bytes::run_case;
    let bigs = [0.3, 0.5, 0.8];
    let deltas = [0.02, 0.05, 0.1, 0.2];
    let times = [0.5, 0.9, 1.1, 2.0, 5.0];
    let (mut built, mut checked) = (0, 0);
    for g in 0..bigs.len() {
        for d in 0..deltas.len() {
            for t in 0..times.len() {
                for key in 0..2u8 {
                    for kind in 0..2u8 {
                        let bytes = [0, g as u8, 0, d as u8, 0, t as u8, 0, key, 0, kind];
                        let case = run_case(&bytes).expect("a body");
                        let size = deltas[d] * times[t];
                        let inside = size < 0.5 && size < bigs[g];
                        match blend(K, &case.body, &case.blends) {
                            Ok((r, _)) => {
                                assert_eq!(check(&r), [], "{bytes:?}");
                                let work =
                                    ryukei::work::Work::unlimited().with_budget(RUN_CHECK_BUDGET);
                                match ryukei::check::check_intersections_with(&r, &work) {
                                    Ok(faults) => {
                                        assert_eq!(faults, [], "{bytes:?}");
                                        checked += 1;
                                    }
                                    Err(e) => panic!("{bytes:?}: {e:?}"),
                                }
                                let m = tessellate(&r, &MeshParams::new(1e-3, 0.1)).unwrap();
                                assert!(m.faults.is_empty(), "{bytes:?} {:?}", m.faults);
                                built += 1;
                            }
                            Err(Error::InvalidBlend(e)) => {
                                assert!(!inside, "{bytes:?} refused: {e:?}");
                            }
                            Err(e) => panic!("{bytes:?}: {e:?}"),
                        }
                    }
                }
            }
        }
    }
    (built, checked)
}

/// The run cases' budget for a self-intersection check: above the most a
/// case outside #1840's class spends (1.8M units), which every case now
/// meets, #1840's settling in their shared trace.
const RUN_CHECK_BUDGET: u64 = 1 << 21;

/// The fuzz target's gussets (`blend_bytes::gusset_case`, #1816): every
/// tip angle, long and tip size, the closed loop or one long edge and
/// its tip, filleted or chamfered. Each is a typed refusal, or builds,
/// checks clean and meshes; of the 120 filleted loops at most
/// [`GUSSET_REFUSED`] are refused, every one `Uncertain` where the two
/// fillets' intersection can't be certified (see
/// `blends::seeded_gussets_close_their_loops`).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
#[allow(clippy::needless_range_loop)] // the indices are the case's bytes
fn gussets_cap_their_trims() {
    use ryukei_testkit::blend_bytes::gusset_case;
    let (mut built, mut refused) = (0, Vec::new());
    for a in 0..6u8 {
        for l in 0..4u8 {
            for t in 0..5u8 {
                for whole in 0..2u8 {
                    for kind in 0..2u8 {
                        let bytes = [0, a, 0, l, 0, t, 0, whole, 0, kind];
                        let case = gusset_case(&bytes).expect("a body");
                        match blend(K, &case.body, &case.blends) {
                            Ok((r, _)) => {
                                assert_eq!(check(&r), [], "{bytes:?}");
                                assert_eq!(check_intersections(&r), [], "{bytes:?}");
                                let m = tessellate(&r, &MeshParams::new(1e-3, 0.1)).unwrap();
                                assert!(m.faults.is_empty(), "{bytes:?} {:?}", m.faults);
                                built += 1;
                            }
                            Err(Error::InvalidBlend(e)) => {
                                if whole == 1 && kind == 1 {
                                    assert!(
                                        matches!(e, BlendError::Uncertain { .. }),
                                        "{bytes:?}: {e:?}"
                                    );
                                    refused.push(bytes);
                                }
                            }
                            Err(e) => panic!("{bytes:?}: {e:?}"),
                        }
                    }
                }
            }
        }
    }
    eprintln!("gusset cases: {built} built, filleted loops refused: {refused:?}");
    assert!(refused.len() == GUSSET_REFUSED, "{refused:?}");
}

/// The gusset cases whose trim the general tracer certified from one
/// order of the two fillets' surfaces only (#1711: which fillet comes
/// first is a tie of slot order, and under the neutral key it moved): main
/// refused the first, and the merge with ryukei 31.C the other four, each
/// `Uncertain` at a trim. `meet` tries the other order where the first is
/// uncertain, so every one builds, checks clean and meshes.
#[test]
fn gusset_trims_certify_in_either_order() {
    use ryukei_testkit::blend_bytes::gusset_case;
    for bytes in [
        [0, 1, 0, 0, 0, 3, 0, 1, 0, 1],
        [0, 0, 0, 2, 0, 2, 0, 0, 0, 1],
        [0, 0, 0, 2, 0, 2, 0, 1, 0, 1],
        [0, 3, 0, 0, 0, 2, 0, 1, 0, 1],
        [0, 3, 0, 1, 0, 3, 0, 1, 0, 1],
    ] {
        let case = gusset_case(&bytes).expect("a body");
        let (r, _) =
            blend(K, &case.body, &case.blends).unwrap_or_else(|e| panic!("{bytes:?}: {e:?}"));
        assert_eq!(check(&r), [], "{bytes:?}");
        assert_eq!(check_intersections(&r), [], "{bytes:?}");
        let m = tessellate(&r, &MeshParams::new(1e-3, 0.1)).unwrap();
        assert!(m.faults.is_empty(), "{bytes:?} {:?}", m.faults);
    }
}

/// How many of [`gussets_cap_their_trims`]'s 120 filleted loops may stay
/// `Uncertain`: none since their trims start at their double point
/// (#1882; bytes `[0, 1, 0, 0, 0, 3, 0, 1, 0, 1]` was the one).
const GUSSET_REFUSED: usize = 0;

/// #1786's pedestal at W = 46 with R8 on the opening's top corners, as
/// ryucad's `pedestal_1786` builds it (its `the_kernels_pedestal_is_this_
/// builders` holds this file to the builder).
fn pedestal_1835() -> Body {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/pedestal_1835.body"),
    )
    .unwrap();
    ryukei::codec::decode_body(&bytes).unwrap()
}

/// #1835's pass on that pedestal: `feet` mm on the opening's two bottom
/// edges, 1 mm on every other convex edge, the edges found by where they
/// are as ryucad's `pedestal_pass` finds them.
fn pedestal_1835_pass(b: &Body, feet: f64) -> Vec<EdgeBlend> {
    let w = 46.0;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let side = |p: [f64; 3]| near(p[0].abs(), w / 2.0);
    let reach = |p: [f64; 3]| p[0].abs().max(p[1].abs());
    let mut out = Vec::new();
    for e in b.edges() {
        let x = b.edge(e).unwrap();
        let [p, q] = [x.start, x.end].map(|v| {
            let p = b.vertex(v).unwrap().point;
            [p.x / MM, p.y / MM, p.z / MM]
        });
        let both = |z: f64| near(p[2], z) && near(q[2], z);
        if both(0.0) && side(p) && side(q) {
            out.push(fillet(x.name, feet * MM));
            continue;
        }
        let round_the_opening = p[1] > 29.0
            && q[1] > 29.0
            && p[2] < 22.0 + 1e-6
            && q[2] < 22.0 + 1e-6
            && !(near(p[0], q[0]) && near(p[2], q[2]))
            && !both(0.0);
        if both(0.0)
            || both(38.0)
            || (both(35.0) && reach(p) < 39.0 && reach(q) < 39.0)
            || round_the_opening
        {
            out.push(fillet(x.name, MM));
        }
    }
    out
}

/// #1835: the pedestal's pass with its feet at 3, 2 and 1.5 mm. At 2 and
/// 1.5 the bore rim's 1 mm rolls along each foot's end curve past half its
/// curvature radius, a banded pipe (ryukei 34.A). Each builds and checks
/// clean, and each change of the feet takes what `pedestal_feet_taken`
/// says the feet alone do, less what the 1 mm rim fillets already take at
/// the feet's four ends: at most each end's 1 mm of the feet's corner,
/// 4 (1 − π/4)(r_a² − r_b²) × 1 mm.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn the_pedestals_pass_rolls_past_half_its_feet_end_curves() {
    let b = pedestal_1835();
    let whole = volume(&b, 2e-6);
    let sizes = [3.0, 2.0, 1.5];
    let mut taken = Vec::new();
    for feet in sizes {
        let blends = pedestal_1835_pass(&b, feet);
        assert_eq!(blends.len(), 54, "{feet} mm");
        let (f, _) = blend(K, &b, &blends).unwrap_or_else(|e| panic!("{feet} mm: {e:?}"));
        assert_eq!(check_intersections(&f), [], "{feet} mm");
        taken.push((whole - volume(&f, 2e-6)) / (MM * MM * MM));
    }
    for i in 0..2 {
        let (ra, rb) = (sizes[i], sizes[i + 1]);
        let got = taken[i] - taken[i + 1];
        let feet = pedestal_feet_taken(46.0, ra) - pedestal_feet_taken(46.0, rb);
        let overlap = 4.0 * (1.0 - PI / 4.0) * (ra * ra - rb * rb);
        assert!(
            got <= feet && got >= feet - overlap,
            "{ra} to {rb} mm: {got} mm³ against the feet's {feet}, less at most {overlap}"
        );
    }
}

/// An ellipse's perimeter, by Simpson's rule over 20,000 panels.
fn ellipse_perimeter(a: f64, b: f64) -> f64 {
    let n = 20_000;
    let h = 2.0 * PI / f64::from(n);
    let f = |t: f64| math::hypot(a * math::sin(t), b * math::cos(t));
    (0..=n)
        .map(|i| {
            let k = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            k * f(h * f64::from(i))
        })
        .sum::<f64>()
        * h
        / 3.0
}

/// An elliptic prism's volume with its top rim filleted at `r` below the
/// rim's least curvature radius: the corner's area A = r²(1 − π/4) along
/// the rim's length L, less its first moment about the edge, M = r³(10 −
/// 3π)/12, times the rim's total curvature, ∫κ ds = 2π (a section's area
/// element at depth u in from a convex planar edge scales by 1 − κu).
fn elliptic_rim_filleted(a: f64, b: f64, h: f64, r: f64) -> f64 {
    let area = r * r * (1.0 - PI / 4.0);
    let moment = r * r * r * (10.0 - 3.0 * PI) / 12.0;
    PI * a * b * h - (area * ellipse_perimeter(a, b) - 2.0 * PI * moment)
}

/// #1835 on its simplest edge: 12 seeded upright elliptic prisms, 15 to
/// 30 mm across, b/a from 0.4 to 0.8, turned about z and placed anywhere,
/// their top rims filleted at 0.5 to 0.9 of their least curvature radius
/// b²/a. Past half of it the fillet's tube folds and its face is a pipe
/// banded between its feet (ryukei 34.A). Each builds, checks clean and
/// holds the closed form within 1e-3 (the mesh at a chord of a/1000 reads
/// up to 3.6e-4 off). Tilted placements are #1952's.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn elliptic_rims_filleted_past_half_their_curvature() {
    let mut g = Lcg::new(0x3441_7069_7065);
    let z = Vector3::new(0.0, 0.0, 1.0).normalize().unwrap();
    for case in 0..12 {
        let t = Vector3::new(
            g.next_f64(-50.0, 50.0),
            g.next_f64(-50.0, 50.0),
            g.next_f64(-50.0, 50.0),
        ) * MM;
        let place = Rigid::translation(t).then_after(&Rigid::rotation(z, g.next_f64(0.0, PI)));
        let a = g.next_f64(15.0, 30.0) * MM;
        let b = a * g.next_f64(0.4, 0.8);
        let h = g.next_f64(10.0, 20.0) * MM;
        let r = b * b / a * g.next_f64(0.5, 0.9);
        let body = ryukei_testkit::blend_bytes::elliptic_prism(a, b, h, &place).unwrap();
        let top = edges_where(&body, &place, |p, q| at(p[2], h) && at(q[2], h));
        assert_eq!(top.len(), 1, "case {case}");
        let (out, _) =
            blend(K, &body, &[fillet(top[0], r)]).unwrap_or_else(|e| panic!("case {case}: {e:?}"));
        assert_eq!(check_intersections(&out), [], "case {case}");
        let want = elliptic_rim_filleted(a, b, h, r);
        let got = volume(&out, 1e-3 * a);
        assert!(
            (got - want).abs() <= 1e-3 * want,
            "case {case}: {got} against {want}"
        );
    }
}

/// At the rim's least curvature radius (and just below it, past where the
/// band's margin leaves the section clear of the centres of curvature) the
/// fillet is refused, naming the rim.
#[test]
fn an_elliptic_rim_at_its_least_curvature_radius_is_refused() {
    let place = Rigid::IDENTITY;
    let b = ryukei_testkit::blend_bytes::elliptic_prism(20.0 * MM, 10.0 * MM, 10.0 * MM, &place)
        .unwrap();
    let top = edges_where(&b, &place, |p, q| {
        at(p[2], 10.0 * MM) && at(q[2], 10.0 * MM)
    });
    for r in [5.0, 4.999] {
        assert_eq!(
            refused(blend(K, &b, &[fillet(top[0], r * MM)])),
            BlendError::RadiusTooLarge { edge: top[0] },
            "{r} mm"
        );
    }
}

/// A prism tilted out of the upright (case 10 of a seeded tilted family:
/// a = 2.77 m, b/a = 0.52, any axis), its rim filleted at 0.64 of its
/// least curvature radius: a band regular in closed form that halving the
/// spine alone couldn't certify, its trigonometric box losing θ's
/// correlation with itself. Halving θ as well certifies it (ryukei 34.A).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_tilted_elliptic_rim_is_certified_across_its_band() {
    let mut g = Lcg::new(0x3441_7069_7065);
    for case in 0..=10 {
        let axis = loop {
            let v = Vector3::new(
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
            );
            if v.length() > 0.2 {
                break v.normalize().unwrap();
            }
        };
        let t = Vector3::new(
            g.next_f64(-3.0, 3.0),
            g.next_f64(-3.0, 3.0),
            g.next_f64(-3.0, 3.0),
        );
        let place = Rigid::translation(t).then_after(&Rigid::rotation(axis, g.next_f64(0.0, PI)));
        let a = g.next_f64(1.5, 3.0);
        let b = a * g.next_f64(0.4, 0.8);
        let h = g.next_f64(1.0, 2.0);
        let r = b * b / a * g.next_f64(0.5, 0.9);
        if case < 10 {
            continue;
        }
        let body = ryukei_testkit::blend_bytes::elliptic_prism(a, b, h, &place).unwrap();
        let top = edges_where(&body, &place, |p, q| at(p[2], h) && at(q[2], h));
        let (out, _) = blend(K, &body, &[fillet(top[0], r)]).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(check_intersections(&out), []);
        let want = elliptic_rim_filleted(a, b, h, r);
        let got = volume(&out, 1e-4);
        assert!((got - want).abs() <= 1e-4 * want, "{got} against {want}");
    }
}

/// #1952's placements: whether an elliptic rim's fillet built, and how
/// finely it meshed, depended on where the prism sat. A blend moved its
/// closed spine's seam beside a knot the fit already had, and the sliver
/// span left there divided its points' rounding by its length squared.
/// Each builds now, holds the closed form and meshes as the upright one
/// does (the last one built before too, in 8.8 M triangles at 1e-4 m
/// against 143,374). The metre-sized checks are #2189's: 35 to 330 s.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn an_elliptic_rim_builds_wherever_the_prism_sits() {
    use rayon::prelude::*;
    let z = Vector3::new(0.0, 0.0, 1.0).normalize().unwrap();
    let issue =
        Rigid::translation(Vector3::new(12.5, -3.25, 100.0)).then_after(&Rigid::rotation(z, 2.5));
    let family = tilted_rims(0x3441_7069_7065, 11);
    let (four, ten) = (family[4], family[10]);
    let cases = [
        ("the issue's", (2.0, 1.0, 1.0), issue, 0.4),
        ("the issue's, 20 mm", (0.02, 0.01, 0.01), issue, 0.4),
        ("case 4", four.0, four.1, 0.8),
        ("case 10", ten.0, ten.1, 0.4),
        ("case 10", ten.0, ten.1, 0.8),
        ("case 10", ten.0, ten.1, 0.3),
    ];
    cases.par_iter().for_each(|&(what, (a, b, h), place, k)| {
        let r = b * b / a * k;
        let made = |place: &Rigid| {
            let body = ryukei_testkit::blend_bytes::elliptic_prism(a, b, h, place).unwrap();
            let top = edges_where(&body, place, |p, q| at(p[2], h) && at(q[2], h));
            let (out, _) = blend(K, &body, &[fillet(top[0], r)])
                .unwrap_or_else(|e| panic!("{what} at {k}: {e:?}"));
            assert_eq!(out.faces().count(), 4, "{what} at {k}");
            let m = tessellate(&out, &MeshParams::new(1e-3 * a, 0.1)).unwrap();
            // Back at the origin, where a volume loses no digits.
            let home = out.transformed(&place.inverse()).unwrap();
            (volume(&home, 1e-3 * a), m.welded_triangles().count())
        };
        let (v, n) = made(&place);
        let (_, upright) = made(&Rigid::IDENTITY);
        let want = elliptic_rim_filleted(a, b, h, r);
        assert!(
            (v - want).abs() <= 1e-3 * want,
            "{what} at {k}: {v} against {want}"
        );
        assert!(
            4 * n <= 5 * upright,
            "{what} at {k}: {n} triangles against {upright}"
        );
    });
}

/// The seeded tilted family of #1952: elliptic prisms `(a, b, h)`, 1.5
/// to 3 m, each with a turn about any axis and a move of up to 3 m.
fn tilted_rims(seed: u64, count: usize) -> Vec<((f64, f64, f64), Rigid)> {
    let mut g = Lcg::new(seed);
    (0..count)
        .map(|_| {
            let axis = loop {
                let v = Vector3::new(
                    g.next_f64(-1.0, 1.0),
                    g.next_f64(-1.0, 1.0),
                    g.next_f64(-1.0, 1.0),
                );
                if v.length() > 0.2 {
                    break v.normalize().unwrap();
                }
            };
            let t = Vector3::new(
                g.next_f64(-3.0, 3.0),
                g.next_f64(-3.0, 3.0),
                g.next_f64(-3.0, 3.0),
            );
            let place =
                Rigid::translation(t).then_after(&Rigid::rotation(axis, g.next_f64(0.0, PI)));
            let a = g.next_f64(1.5, 3.0);
            let b = a * g.next_f64(0.4, 0.8);
            let h = g.next_f64(1.0, 2.0);
            // The family's own radius, unused here, keeps the seed's cases.
            g.next_f64(0.5, 0.9);
            ((a, b, h), place)
        })
        .collect()
}

/// The pedestal's six convex edges round its opening's top corners: the
/// four uprights at x = ±w/2 from the underside to z = 22 mm, two on the
/// R200 outer wall and two on the R193 bore, and the two top arcs at
/// z = 22 mm on each wall (#1844). The lines along y at the top corners
/// are concave and stay sharp.
fn opening_edges(b: &Body, w: f64) -> Vec<Name> {
    let on = |p: [f64; 3]| at(p[0].abs(), w / 2.0 * MM) && (at(p[2], 0.0) || at(p[2], 22.0 * MM));
    let along_y = |p: [f64; 3], q: [f64; 3]| at(p[0], q[0]) && at(p[2], q[2]);
    let e = edges_where(b, &Rigid::IDENTITY, |p, q| on(p) && on(q) && !along_y(p, q));
    assert_eq!(e.len(), 6, "{e:?}");
    e
}

/// Each of the opening's six edges filleted 1 mm alone (#1844). An
/// upright's rail on its wall crosses the opening's top plane past the top
/// arc's end, so its end is capped by the arc's circle carried on; before
/// 34.B only a line carried on, and the four uprights were `Overflow`.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn each_of_the_openings_corner_edges_is_filleted_alone_on_its_curved_wall() {
    let b = pedestal_body(50.0);
    for e in opening_edges(&b, 50.0) {
        let (f, _) = blend(K, &b, &[fillet(e, MM)]).unwrap_or_else(|x| panic!("{e}: {x:?}"));
        assert_eq!(check(&f), [], "{e}");
        assert_eq!(check_intersections(&f), [], "{e}");
    }
}
/// #1844 in the kernel: the opening's six corner edges at 1 mm together,
/// alone and with the top rim's 1 mm too. At each top corner the upright's
/// fillet and the top arc's trim each other from their double point on the
/// wall (33.B); the strip check then took the top arc's rail's far end for
/// the upright's rail's near one and refused it `Overflow` (34.B).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn the_openings_corners_on_its_curved_wall_take_a_uniform_pass() {
    let b = pedestal_body(50.0);
    let opening = opening_edges(&b, 50.0);
    let rim = edges_where(&b, &Rigid::IDENTITY, |p, q| {
        at(p[2], 38.0 * MM) && at(q[2], 38.0 * MM)
    });
    for (label, edges) in [
        ("opening", opening.clone()),
        ("and rim", [opening, rim].concat()),
    ] {
        let blends: Vec<_> = edges.iter().map(|&e| fillet(e, MM)).collect();
        let (f, _) = blend(K, &b, &blends).unwrap_or_else(|e| panic!("{label}: {e:?}"));
        assert_eq!(check(&f), [], "{label}");
        assert_eq!(check_intersections(&f), [], "{label}");
        let m = tessellate(&f, &MeshParams::new(1e-4, 0.1)).unwrap();
        assert!(m.faults.is_empty(), "{label}: {:?}", m.faults);
    }
}

/// The pedestal's flat-wall twin: a 91 × 91 × 38 mm block, a 77 × 77 mm
/// bore 35 mm deep from below, and the same `w` mm opening, so the
/// opening's walls are 7 mm planes where the pedestal's are R200 and R193.
fn flat_pedestal_body(w: f64) -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let at_corner = |half: f64| Rigid::translation(Vector3::new(-half * MM, -half * MM, 0.0));
    let outer = primitive::block(OpKey(1), 91.0 * MM, 91.0 * MM, 38.0 * MM, &at_corner(45.5))
        .unwrap()
        .0;
    let bore = primitive::block(OpKey(2), 77.0 * MM, 77.0 * MM, 35.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let opening = primitive::block(OpKey(3), w * MM, 30.0 * MM, 23.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools = [
        Tool {
            key: ToolKey(1),
            body: &bore,
            place: Rigid::translation(Vector3::new(-38.5 * MM, -38.5 * MM, -MM)),
        },
        Tool {
            key: ToolKey(2),
            body: &opening,
            place: Rigid::translation(Vector3::new(-w / 2.0 * MM, 30.0 * MM, -MM)),
        },
    ];
    boolean(OpKey(4), BooleanOp::Subtract, &outer, &tools)
        .unwrap()
        .0
}

/// What the opening's six edges at 1 mm take together, less what they take
/// one at a time, in mm³: the four corners' share, where each corner's two
/// fillets trim each other instead of each ending capped. Also checks every
/// single fillet of a flat body against (1 − π/4) r² L.
fn corners_share(b: &Body, flat: bool) -> f64 {
    use ryukei::measure::{MassOptions, mass};
    let mm3 = MM * MM * MM;
    let vol = |x: &Body| {
        mass(x, 1.0, &MassOptions::default())
            .unwrap()
            .volume
            .value()
    };
    let whole = vol(b);
    let opening = opening_edges(b, 50.0);
    let mut singles = 0.0;
    for &e in &opening {
        let (f, _) = blend(K, b, &[fillet(e, MM)]).unwrap_or_else(|x| panic!("{e}: {x:?}"));
        let taken = (whole - vol(&f)) / mm3;
        if flat {
            // An upright is 22 mm long, a top edge 50.
            let len = if taken < 7.0 { 22.0 } else { 50.0 };
            near(taken, (1.0 - PI / 4.0) * len, 1e-4);
        }
        singles += taken;
    }
    let blends: Vec<_> = opening.iter().map(|&e| fillet(e, MM)).collect();
    let (f, _) = blend(K, b, &blends).unwrap();
    (whole - vol(&f)) / mm3 - singles
}

/// #1844's corners on the R200 and R193 walls take what the flat-wall
/// twin's take, within 0.02 mm³: the twin's corners share 0.3835 mm³ and
/// the pedestal's 0.3896, the wall's curvature (r/R = 1/200 of terms of
/// order r³). `mass`'s values agree to about 1e-9 of the volume, far
/// inside that; its certified bounds on a 91 mm curved body are hundreds
/// of mm³, so they can't carry the check and only the values are compared.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn the_openings_curved_corners_take_what_flat_ones_do() {
    let flat = corners_share(&flat_pedestal_body(50.0), true);
    let curved = corners_share(&pedestal_body(50.0), false);
    assert!(flat > 0.3 && flat < 0.5, "{flat}");
    near(curved, flat, 0.02);
}

/// #1844's corners with the uprights and the top arcs at unequal sizes, as
/// the design asks of the bore side too: 0.5 and 1 mm each way, and 0.5 mm
/// on all six. 2 mm uprights under 1 mm arcs are still `Overflow` (the
/// docs' limit).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn the_openings_corners_take_unequal_sizes() {
    let b = pedestal_body(50.0);
    let opening = opening_edges(&b, 50.0);
    let upright = |n: Name| {
        let e = b.edges().find(|&e| b.edge(e).unwrap().name == n).unwrap();
        let x = b.edge(e).unwrap();
        !at(
            b.vertex(x.start).unwrap().point.z,
            b.vertex(x.end).unwrap().point.z,
        )
    };
    for (up, top) in [(0.5, 1.0), (1.0, 0.5), (0.5, 0.5)] {
        let blends: Vec<_> = opening
            .iter()
            .map(|&e| fillet(e, if upright(e) { up } else { top } * MM))
            .collect();
        let (f, _) = blend(K, &b, &blends).unwrap_or_else(|e| panic!("{up}/{top}: {e:?}"));
        assert_eq!(check(&f), [], "{up}/{top}");
        assert_eq!(check_intersections(&f), [], "{up}/{top}");
    }
}

/// The units [`a_squircles_rim_written_short_refuses_within_a_budget`]
/// gives the rim: it refuses in about 14.1M with each trim's start from
/// its double point capped, and spent 42.9M (41 s in release) without
/// the cap, one start alone taking 10.65M and finding nothing.
const SHORT_RIM_BUDGET: u64 = 24_000_000;

/// ryucad's `a_rim_written_short_is_filleted_or_says_how_far_off_tangent_it_is`
/// in the kernel: a squircle (9.1 mm half-width, R40 sides, R3.85
/// corners) written to two decimals, so its joints kink about 1e-3 rad,
/// extruded 2 mm and its rim filleted 1 mm. It is refused `Uncertain`,
/// within [`SHORT_RIM_BUDGET`]: every trim's meet is uncertain, and its
/// start from the double point is capped, so the refusal costs what it
/// did before 33.B rather than timing out ryucad's test.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn a_squircles_rim_written_short_refuses_within_a_budget() {
    let h = 2.0;
    let b = arc_prism(&squircle(9.1, 40.0, 3.85, Some(2)), h);
    let top = edges_where(&b, &Rigid::IDENTITY, |p, q| {
        at(p[2], h * MM) && at(q[2], h * MM)
    });
    assert_eq!(top.len(), 8);
    let blends: Vec<EdgeBlend> = top.iter().map(|&e| fillet(e, MM)).collect();
    let w = ryukei::work::Work::unlimited().with_budget(SHORT_RIM_BUDGET);
    let got = ryukei::blend::blend_with(K, &b, &blends, &w);
    assert!(
        matches!(got, Err(Error::InvalidBlend(BlendError::Uncertain { .. }))),
        "{:?} after {} units",
        got.err(),
        w.spent()
    );
}

/// 100 m off the origin and turned: a coordinate is rounded to 1.4e-14 m.
fn far_away() -> Rigid {
    let z = Vector3::new(0.0, 0.0, 1.0).normalize().unwrap();
    Rigid::translation(Vector3::new(12.5, -3.25, 100.0)).then_after(&Rigid::rotation(z, 2.5))
}

fn fillet_at(b: &Body, edge: Name, radius: f64) -> Result<Body, Error> {
    let kind = BlendKind::Fillet { radius };
    blend(OpKey(0x33), b, &[EdgeBlend { edge, kind }]).map(|(o, _)| o)
}

/// #1952: a sliver in the rim's own curve can't be moved out of the
/// fillet's way. At home it builds; where the coordinates' rounding is
/// larger than the sliver can bear it is refused as something the kernel
/// can't round yet, with the sliver's length, not as a radius too large.
/// Without the sliver the same fillet builds there, and with the rim left
/// out the rest of the part's edges do: what ryucad's hint advises.
#[test]
fn a_rim_whose_own_spline_has_a_sliver() {
    use ryukei::blend::short_span;
    let sliver_prism = |gap, place: &Rigid| {
        ryukei_testkit::prisms::sliver_prism(K, 20.0 * MM, gap, place).unwrap()
    };
    // The rim's least curvature radius is 6.3 mm.
    let r = 2.0 * MM;
    let edge = |b: &Body, n: Name| match b.by_name(n) {
        Some(ryukei::topo::EntityId::Edge(e)) => e,
        x => panic!("{n}: {x:?}"),
    };
    let (home, rim) = sliver_prism(Some(1e-6), &Rigid::IDENTITY);
    let o = fillet_at(&home, rim, r).unwrap();
    assert!(check(&o).is_empty());
    let (far, rim) = sliver_prism(Some(1e-6), &far_away());
    let refused = fillet_at(&far, rim, r).unwrap_err();
    assert_eq!(refused, BlendError::Unsupported { at: rim }.into());
    let short = short_span(&far, edge(&far, rim), r).expect("a short span");
    assert!((1e-9..1e-7).contains(&short), "{short}");
    // One truly too large says so, sliver or none.
    for (gap, k) in [
        (None, 6.0),
        (None, 7.0),
        (Some(1e-6), 6.0),
        (Some(1e-6), 7.0),
    ] {
        let (b, rim) = sliver_prism(gap, &far_away());
        let e = fillet_at(&b, rim, k * MM).unwrap_err();
        assert_eq!(
            e,
            BlendError::RadiusTooLarge { edge: rim }.into(),
            "{gap:?} at {k}"
        );
        assert!(
            k < 6.3 || short_span(&b, edge(&b, rim), k * MM).is_none(),
            "{gap:?} at {k}"
        );
    }
    // The advice.
    let (clean, rim) = sliver_prism(None, &far_away());
    assert_eq!(short_span(&clean, edge(&clean, rim), r), None);
    let o = fillet_at(&clean, rim, r).unwrap();
    assert!(check(&o).is_empty());
    let upright = far
        .edges()
        .map(|e| far.edge(e).unwrap())
        .find(|x| {
            let c = far.curve(x.curve).unwrap();
            let [p, q] = x.interval.map(|t| c.point(t));
            (p.z - q.z).abs() > 9.0 * MM
        })
        .unwrap()
        .name;
    let o = fillet_at(&far, upright, r).unwrap();
    assert!(check(&o).is_empty());
}

/// A fillet doesn't depend on where the body is (#1952): the tilted
/// family's prisms, 15 to 30 mm across, rounded upright at the origin and
/// under two placements each, turned about any axis and up to 100 m off.
/// Each builds or refuses alike, to the same entities by name, the closed
/// form's volume and no crossing faces. The mesher may halve the rims once
/// more at one place than at another about the same spine: up to 2.8 times
/// the triangles, where a seam's sliver took 9 to 61. `jobs` are cases of
/// the eleven and their radii over the rim's least curvature radius.
fn placed_alike(jobs: &[(usize, f64)], count: usize) {
    use rayon::prelude::*;
    let rims = tilted_rims(0x3441_7069_7065, 11);
    let mut g = Lcg::new(0x1952);
    let places: Vec<[Rigid; 2]> = (0..rims.len())
        .map(|_| {
            [0; 2].map(|_| {
                let mut v =
                    |m: f64| Vector3::new(g.next_f64(-m, m), g.next_f64(-m, m), g.next_f64(-m, m));
                let (axis, t) = (v(1.0).normalize().unwrap(), v(100.0));
                Rigid::translation(t).then_after(&Rigid::rotation(axis, g.next_f64(0.0, PI)))
            })
        })
        .collect();
    jobs.par_iter().for_each(|&(i, k)| {
        let ((a, b, h), _) = rims[i];
        let (a, b, h) = (a / 100.0, b / 100.0, h / 100.0);
        let r = k * b * b / a;
        let names = |o: &Body| {
            let mut n: Vec<Name> = o.faces().map(|f| o.face(f).unwrap().name).collect();
            n.extend(o.edges().map(|e| o.edge(e).unwrap().name));
            n.extend(o.vertices().map(|v| o.vertex(v).unwrap().name));
            n.sort();
            n
        };
        let rounded = |place: &Rigid| {
            let body = ryukei_testkit::blend_bytes::elliptic_prism(a, b, h, place).unwrap();
            let top = edges_where(&body, place, |p, q| at(p[2], h) && at(q[2], h));
            let (o, _) = blend(K, &body, &[fillet(top[0], r)]).map_err(|e| format!("{e:?}"))?;
            let mut m = tessellate(&o, &MeshParams::new(a / 1000.0, 0.1)).unwrap();
            let count = m.welded_triangles().count();
            // The volume about a point of its own, not 100 m away.
            let by = m.positions[0];
            for p in &mut m.positions {
                *p = ryukei::geom::Point3::ORIGIN + (*p - by);
            }
            let (v, _) = ryukei_testkit::mesh::volume_and_area(&m);
            Ok::<_, String>((names(&o), v, count, check_intersections(&o)))
        };
        let upright = rounded(&Rigid::IDENTITY);
        for place in &places[i][..count] {
            let placed = rounded(place);
            let what = format!("case {i} at {k}");
            match (&upright, &placed) {
                (Ok(u), Ok(p)) => {
                    assert_eq!(p.0, u.0, "{what}");
                    let want = elliptic_rim_filleted(a, b, h, r);
                    assert!((p.1 - want).abs() <= 1e-3 * want, "{what}: {} {want}", p.1);
                    assert_eq!(p.3, [], "{what}");
                    let ratio = p.2 as f64 / u.2 as f64;
                    eprintln!("{what}: {} triangles, {ratio:.2} times upright", p.2);
                    assert!(p.2 <= 4 * u.2, "{what}: {} against {}", p.2, u.2);
                }
                (u, p) => assert_eq!(p.as_ref().err(), u.as_ref().err(), "{what}"),
            }
        }
    });
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn three_placed_rims_are_alike() {
    placed_alike(&[(1, 0.3), (4, 0.8), (10, 0.4)], 1);
}

/// The whole family at each radius, under both placements.
#[test]
#[ignore = "minutes: full.yml runs it on Linux"]
fn placed_rims_are_alike() {
    let jobs: Vec<_> = (0..11)
        .flat_map(|i| [0.3, 0.4, 0.8].map(|k| (i, k)))
        .collect();
    placed_alike(&jobs, 2);
}

/// Where a pin's wall crosses a hole's inside a plate (issue #2962), the
/// blend of either crossing edge carries the pin's rim on past its old
/// end, and its pcurve on the plate's top, a spline fitted to the old
/// stretch, ran 78 to 101 nm off it. Fillets and chamfers of both edges
/// are sound.
#[test]
fn a_blend_where_two_round_walls_cross_is_sound() {
    use ryukei::blend::Chamfer;
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::UnitVector3;
    let at = |x: f64, y: f64, z: f64, spin: f64| {
        Rigid::translation(Vector3::new(x * MM, y * MM, z * MM))
            .then_after(&Rigid::rotation(UnitVector3::Z, spin))
    };
    let join = |k: u128, op: BooleanOp, a: &Body, b: &Body| {
        let tool = Tool {
            key: ToolKey(1),
            body: b,
            place: Rigid::IDENTITY,
        };
        boolean(OpKey(k), op, a, &[tool]).unwrap().0
    };
    let side = 24.0 * MM;
    let block = primitive::block(OpKey(1), side, side, 4.0 * MM, &at(-12.0, -12.0, -4.0, 0.0));
    let hole = primitive::cylinder(OpKey(2), 0.5 * MM, 6.0 * MM, &at(0.5, 0.0, -4.0, PI));
    let pin = primitive::cylinder(OpKey(3), 0.5 * MM, 2.0 * MM, &at(0.0, 0.5, -1.0, 1.0));
    let holed = join(4, BooleanOp::Subtract, &block.unwrap().0, &hole.unwrap().0);
    let part = join(5, BooleanOp::Unite, &holed, &pin.unwrap().0);
    let crossings: Vec<Name> = part
        .edges()
        .map(|e| part.edge(e).unwrap())
        .filter(|e| {
            let c = part.curve(e.curve).unwrap();
            let [p, q] = e.interval.map(|t| c.point(t));
            ryukei::math::hypot(p.x - q.x, p.y - q.y) < 1e-9 && (p.z - q.z).abs() > 0.5 * MM
        })
        .filter(|e| {
            let c = part.curve(e.curve).unwrap();
            let p = c.point(e.interval[0]);
            // The crossings at (0, 0) and (0.5, 0.5), not the seams or the
            // block's own edges.
            ryukei::math::hypot(p.x, p.y) < 1e-8
                || ryukei::math::hypot(p.x - 0.5 * MM, p.y - 0.5 * MM) < 1e-8
        })
        .map(|e| e.name)
        .collect();
    assert_eq!(crossings.len(), 2);
    for edge in crossings {
        let d = 0.1 * MM;
        for kind in [
            BlendKind::Fillet { radius: d },
            BlendKind::Chamfer(Chamfer::Equal { distance: d }),
        ] {
            let b = blended(&part, &[EdgeBlend { edge, kind }]);
            assert_eq!(check(&b), [], "{kind:?}");
        }
    }
}
