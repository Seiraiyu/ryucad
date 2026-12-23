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

/// #1782's plate, 40 × 20 × 5 mm with R3 corners drawn in the sketch: its
/// top edges filleted past half the corners' radius (each corner a band
/// of a spindle torus), up to just below it, against Pappus and the
/// issue's two values (3937.0259 mm³ at r = 1, SOLIDWORKS's 3865.1935 at
/// r = 2); at the corners' own radius refused, naming a corner arc.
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
    for r in [1.0, 1.4, 1.5, 2.0, 2.9, 2.99, 2.998] {
        let blends: Vec<EdgeBlend> = top.iter().map(|&e| fillet(e, r * MM)).collect();
        let got = volume(&blended(&b, &blends), 1e-6) / (MM * MM * MM);
        near(
            got,
            rounded_prism_filleted(w, l, big, h, r),
            chord_bound(r, 120.0),
        );
    }
    let blends: Vec<EdgeBlend> = top.iter().map(|&e| fillet(e, big * MM)).collect();
    let err = refused(blend(K, &b, &blends));
    assert!(
        matches!(err, BlendError::RadiusTooLarge { edge } if top.contains(&edge)),
        "{err:?}"
    );
}

/// #1782's second case: a 20 mm cube with R3 on one vertical edge, then
/// the top edge chain that runs round it (line, R3 arc, line) filleted
/// past half the arc's radius.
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
    for r in [1.0, 2.0, 2.99] {
        let (area, d) = corner(r);
        // The issue's value at r = 1 is 7953.139 mm³.
        let want = 8000.0 - area3 * 20.0 - area * (34.0 + PI / 2.0 * (3.0 - d));
        let blends: Vec<EdgeBlend> = chain.iter().map(|&e| fillet(e, r * MM)).collect();
        let got = volume(&blended(&b, &blends), 1e-6) / (MM * MM * MM);
        near(got, want, chord_bound(r, 40.0));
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
/// 30 mm, 22 mm high: the opening's two bottom edges, each filleted `r`.
fn pedestal_feet(w: f64, r: f64) -> (Body, Body) {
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
    let b = boolean(OpKey(4), BooleanOp::Subtract, &outer, &tools)
        .unwrap()
        .0;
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

/// The fuzz target's runs (`blend_bytes::run_case`), every corner, notch
/// and size over two notch keys: a rounded prism notched just past its
/// corner arcs' tangent vertices, its notch's foot blended across them or
/// not. Every blend that stays on the notch's side (below its 0.6 height)
/// and inside the corner arc builds, checks clean and meshes.
///
/// A fillet whose rail runs onto the corner arc (larger than δ), ending
/// across its cylinder, can cost about 10.8M units (9.6 s) in
/// `crossing_beside` to certify clear, against under 2M for every other
/// case (#1840). Here those cases are built and meshed but not checked,
/// and counted; one per corner is checked in full.
/// [`notched_prisms_checked_under_a_budget`] checks them all.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: full.yml runs it in release"
)]
fn notched_prisms_end_across_their_runs() {
    let (built, checked, unchecked) = run_cases(false);
    eprintln!(
        "run cases: {built} built, {checked} checked, {} of #1840's class left unchecked",
        unchecked.len()
    );
    assert_eq!(unchecked.len(), RUN_SLOW_CLASS, "{unchecked:?}");
    assert!(checked > 0);
    // #1840's class checked in full, one per corner: the 2δ fillet at
    // δ 0.02 (10.8M units at big 0.3).
    for g in 0..3u8 {
        let slow = [0, g, 0, 0, 0, 3, 0, 1, 0, 1];
        let case = ryukei_testkit::blend_bytes::run_case(&slow).expect("a body");
        let (r, _) = blend(K, &case.body, &case.blends).unwrap();
        assert_eq!(check_intersections(&r), [], "{slow:?}");
    }
}

/// [`notched_prisms_end_across_their_runs`]'s cases with #1840's class
/// checked too, each under [`RUN_CHECK_BUDGET`]: only that class may pass
/// it, at most [`RUN_UNCHECKED`] cases. About 15 minutes (893 s on an
/// Apple M4): the budget is noticed only after `crossing_beside` returns.
#[test]
#[ignore = "15 minutes: #1840's checks, run by hand (ryukei 32.C Task 9)"]
fn notched_prisms_checked_under_a_budget() {
    let (built, checked, unchecked) = run_cases(true);
    eprintln!(
        "run cases: {built} built, {checked} checked, {} unchecked past the budget (#1840): \
         {unchecked:?}",
        unchecked.len()
    );
    assert!(unchecked.len() <= RUN_UNCHECKED, "{unchecked:?}");
    assert!(checked > 0);
}

/// The run cases, over two notch keys: how many built, how many were
/// checked clean, and those of #1840's class (a fillet larger than δ)
/// left unchecked, every case if `all`, under [`RUN_CHECK_BUDGET`] (and
/// past it), or else without a check.
#[allow(clippy::needless_range_loop)] // the indices are the case's bytes
fn run_cases(all: bool) -> (usize, usize, Vec<[u8; 10]>) {
    use ryukei_testkit::blend_bytes::run_case;
    let bigs = [0.3, 0.5, 0.8];
    let deltas = [0.02, 0.05, 0.1, 0.2];
    let times = [0.5, 0.9, 1.1, 2.0, 5.0];
    let (mut built, mut checked, mut unchecked) = (0, 0, Vec::new());
    for g in 0..bigs.len() {
        for d in 0..deltas.len() {
            for t in 0..times.len() {
                for key in 0..2u8 {
                    for kind in 0..2u8 {
                        let bytes = [0, g as u8, 0, d as u8, 0, t as u8, 0, key, 0, kind];
                        let case = run_case(&bytes).expect("a body");
                        let size = deltas[d] * times[t];
                        let inside = size < 0.5 && size < bigs[g];
                        let slow = kind == 1 && size > deltas[d];
                        match blend(K, &case.body, &case.blends) {
                            Ok((r, _)) => {
                                assert_eq!(check(&r), [], "{bytes:?}");
                                if slow && !all {
                                    unchecked.push(bytes);
                                } else {
                                    let work = ryukei::work::Work::unlimited()
                                        .with_budget(RUN_CHECK_BUDGET);
                                    match ryukei::check::check_intersections_with(&r, &work) {
                                        Ok(faults) => {
                                            assert_eq!(faults, [], "{bytes:?}");
                                            checked += 1;
                                        }
                                        Err(Error::BudgetExceeded { .. }) => {
                                            assert!(slow, "{bytes:?} past the budget, not #1840's");
                                            unchecked.push(bytes);
                                        }
                                        Err(e) => panic!("{bytes:?}: {e:?}"),
                                    }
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
    (built, checked, unchecked)
}

/// The run cases' budget for a self-intersection check: above the most a
/// case outside #1840's class spends (1.8M units).
const RUN_CHECK_BUDGET: u64 = 1 << 21;

/// How many run cases may pass that budget: #1840's, 44 when counted.
const RUN_UNCHECKED: usize = 44;

/// How many run cases are #1840's class (a fillet larger than δ) and
/// build: 64 when counted.
const RUN_SLOW_CLASS: usize = 64;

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
    assert!(refused.len() <= GUSSET_REFUSED, "{refused:?}");
}

/// How many of [`gussets_cap_their_trims`]'s 120 filleted loops may stay
/// `Uncertain`.
const GUSSET_REFUSED: usize = 2;

// ---- ryukei 33 repros (scratch, not committed) ----

fn pedestal(w: f64) -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let outer = arc_prism(&squircle(45.5, 200.0, 19.25, None), 38.0);
    let bore = arc_prism(&squircle(38.5, 193.0, 11.26, None), 35.0);
    let opening = primitive::block(OpKey(3), w * MM, 30.0 * MM, 23.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools = [
        Tool { key: ToolKey(1), body: &bore, place: Rigid::translation(Vector3::new(0.0, 0.0, -MM)) },
        Tool { key: ToolKey(2), body: &opening, place: Rigid::translation(Vector3::new(-w / 2.0 * MM, 30.0 * MM, -MM)) },
    ];
    boolean(OpKey(4), BooleanOp::Subtract, &outer, &tools).unwrap().0
}

fn face_names(b: &Body) -> std::collections::BTreeSet<Name> {
    b.faces().map(|f| b.face(f).unwrap().name).collect()
}

#[test]
fn repro_1836_delete_feet() {
    for (w, r) in [(50.0, 2.2), (50.0, 2.5), (50.0, 3.0)] {
        let (b, f) = pedestal_feet(w, r);
        let new: Vec<Name> = face_names(&f).difference(&face_names(&b)).copied().collect();
        eprintln!("1836 w={w} r={r}: {} new faces", new.len());
        let spec = ryukei::tweak::blends::DeleteBlends { max_size: None, faces: new.clone(), options: Default::default() };
        match ryukei::tweak::blends::delete_blends(OpKey(9), &f, &spec) {
            Ok(_) => eprintln!("1836 w={w} r={r}: delete OK"),
            Err(e) => eprintln!("1836 w={w} r={r}: delete ERR {e:?}"),
        }
        let sizes: Vec<_> = new.iter().map(|&n| (n, BlendKind::Fillet { radius: 1.5 * MM })).collect();
        match ryukei::tweak::blends::resize_blends(OpKey(9), &f, &sizes) {
            Ok(_) => eprintln!("1836 w={w} r={r}: resize OK"),
            Err(e) => eprintln!("1836 w={w} r={r}: resize ERR {e:?}"),
        }
    }
}

#[test]
fn repro_1835_rim_and_feet() {
    for (w, feet, both) in [(46.0, 2.0, 0), (46.0, 2.0, 1), (46.0, 2.0, 2), (46.0, 1.5, 0), (46.0, 3.0, 0), (46.0, 3.0, 1), (46.0, 3.0, 2)] {
        let b = pedestal(w);
        let id = Rigid::IDENTITY;
        let foot = |p: [f64; 3], q: [f64; 3]| at(p[0].abs(), w / 2.0 * MM) && at(q[0].abs(), w / 2.0 * MM) && at(p[2], 0.0) && at(q[2], 0.0);
        let r_out = |p: [f64; 3]| p[0].abs().max(p[1].abs()) > 39.0 * MM;
        let mut blends = vec![];
        for e in edges_where(&b, &id, |p, q| foot(p, q)) { blends.push(fillet(e, feet * MM)); }
        for e in edges_where(&b, &id, |p, q| at(p[2], 0.0) && at(q[2], 0.0) && !foot(p, q) && match both { 0 => !r_out(p) && !r_out(q), 1 => r_out(p) && r_out(q), _ => true }) { blends.push(fillet(e, 1.0 * MM)); }
        eprintln!("1835 w={w} feet={feet} both={both}: {} edges", blends.len());
        match blend(K, &b, &blends) {
            Ok((r, _)) => eprintln!("1835 w={w} feet={feet} both={both}: OK check={:?}", check(&r).len()),
            Err(e) => eprintln!("1835 w={w} feet={feet} both={both}: ERR {e:?}"),
        }
    }
}

#[test]
fn repro_1844_top_corners() {
    let w = 50.0;
    let b = pedestal(w);
    let id = Rigid::IDENTITY;
    let on = |p: [f64; 3]| (at(p[0].abs(), w / 2.0 * MM)) && (at(p[2], 0.0) || at(p[2], 22.0 * MM));
    let along_y = |p: [f64; 3], q: [f64; 3]| at(p[0], q[0]) && at(p[2], q[2]);
    let opening = edges_where(&b, &id, |p, q| on(p) && on(q) && !along_y(p, q));
    eprintln!("1844 opening edges {}", opening.len());
    let top = edges_where(&b, &id, |p, q| at(p[2], 38.0 * MM) && at(q[2], 38.0 * MM));
    for (label, set) in [("opening", opening.clone()), ("opening+top", [opening.clone(), top.clone()].concat())] {
        let blends: Vec<_> = set.iter().map(|&e| fillet(e, 1.0 * MM)).collect();
        match blend(K, &b, &blends) {
            Ok((r, _)) => eprintln!("1844 {label}: OK check={:?}", check(&r).len()),
            Err(e) => eprintln!("1844 {label}: ERR {e:?}"),
        }
    }
}

#[test]
fn repro_1840_check_time() {
    let case = ryukei_testkit::blend_bytes::run_case(&[0, 0, 0, 0, 0, 3, 0, 7, 0, 1]).unwrap();
    let (r, _) = blend(OpKey(1), &case.body, &case.blends).unwrap();
    let t = std::time::Instant::now();
    let f = check_intersections(&r);
    eprintln!("1840: check_intersections {:?} faults={}", t.elapsed(), f.len());
}

#[test]
fn repro_1882_gusset() {
    let case = ryukei_testkit::blend_bytes::gusset_case(&[0, 1, 0, 0, 0, 3, 0, 1, 0, 1]).unwrap();
    match blend(K, &case.body, &case.blends) {
        Ok(_) => eprintln!("1882: OK"),
        Err(e) => eprintln!("1882: ERR {e:?}"),
    }
}

#[test]
fn repro_1844_flat_wall() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    // A 91 x 91 x 38 slab with a 50 x 30 x 23 opening cut through its +y wall (7 mm thick).
    let outer = primitive::block(OpKey(1), 91.0 * MM, 91.0 * MM, 38.0 * MM, &Rigid::translation(Vector3::new(-45.5 * MM, -45.5 * MM, 0.0))).unwrap().0;
    let bore = primitive::block(OpKey(2), 77.0 * MM, 77.0 * MM, 35.0 * MM, &Rigid::IDENTITY).unwrap().0;
    let opening = primitive::block(OpKey(3), 50.0 * MM, 30.0 * MM, 23.0 * MM, &Rigid::IDENTITY).unwrap().0;
    let tools = [
        Tool { key: ToolKey(1), body: &bore, place: Rigid::translation(Vector3::new(-38.5 * MM, -38.5 * MM, -MM)) },
        Tool { key: ToolKey(2), body: &opening, place: Rigid::translation(Vector3::new(-25.0 * MM, 30.0 * MM, -MM)) },
    ];
    let b = boolean(OpKey(4), BooleanOp::Subtract, &outer, &tools).unwrap().0;
    let id = Rigid::IDENTITY;
    let w = 50.0;
    let on = |p: [f64; 3]| (at(p[0].abs(), w / 2.0 * MM)) && (at(p[2], 0.0) || at(p[2], 22.0 * MM));
    let along_y = |p: [f64; 3], q: [f64; 3]| at(p[0], q[0]) && at(p[2], q[2]);
    let opening = edges_where(&b, &id, |p, q| on(p) && on(q) && !along_y(p, q));
    let blends: Vec<_> = opening.iter().map(|&e| fillet(e, 1.0 * MM)).collect();
    eprintln!("1844flat {} edges", blends.len());
    match blend(K, &b, &blends) {
        Ok((r, _)) => eprintln!("1844flat: OK check={:?}", check(&r).len()),
        Err(e) => eprintln!("1844flat: ERR {e:?}"),
    }
}

#[test]
fn zz_1844_which() {
    let w = 50.0;
    let b = pedestal(w);
    let id = Rigid::IDENTITY;
    let on = |p: [f64; 3]| (at(p[0].abs(), w / 2.0 * MM)) && (at(p[2], 0.0) || at(p[2], 22.0 * MM));
    let along_y = |p: [f64; 3], q: [f64; 3]| at(p[0], q[0]) && at(p[2], q[2]);
    for e in b.edges() {
        let x = b.edge(e).unwrap();
        let [p, q] = [x.start, x.end].map(|v| { let p = b.vertex(v).unwrap().point; [p.x / MM, p.y / MM, p.z / MM] });
        let pm = [p[0] * MM, p[1] * MM, p[2] * MM]; let qm = [q[0] * MM, q[1] * MM, q[2] * MM];
        if on(pm) && on(qm) && !along_y(pm, qm) {
            eprintln!("W edge {} {:?} {p:.2?} -> {q:.2?}", x.name, b.curve(x.curve).map(|c| format!("{c:?}").chars().take(30).collect::<String>()));
        }
    }
    for f in b.faces() {
        let x = b.face(f).unwrap();
        if format!("{}", x.name).starts_with("931a") { eprintln!("W face {} {}", x.name, format!("{:?}", b.surface(x.surface)).chars().take(120).collect::<String>()); }
    }
    let opening = edges_where(&b, &id, |p, q| on(p) && on(q) && !along_y(p, q));
    let side = |n: &Name, s: f64| { let e = b.edges().find(|&e| b.edge(e).unwrap().name == *n).unwrap(); let x = b.edge(e).unwrap(); let p = b.vertex(x.start).unwrap().point; let q = b.vertex(x.end).unwrap().point; (p.x * s > 0.0 || q.x * s > 0.0) && !(at(p.z, 0.0) && at(q.z, 0.0)) };
    let right: Vec<Name> = opening.iter().filter(|n| side(n, 1.0)).copied().collect();
    let uprights: Vec<Name> = opening.iter().filter(|n| { let e = b.edges().find(|&e| b.edge(e).unwrap().name == **n).unwrap(); let x = b.edge(e).unwrap(); let p = b.vertex(x.start).unwrap().point; let q = b.vertex(x.end).unwrap().point; !at(p.z, q.z) }).copied().collect();
    for (label, set) in [("right corner", right)] { let _ = &uprights;
        let blends: Vec<_> = set.iter().map(|&e| fillet(e, 1.0 * MM)).collect();
        eprintln!("W {label}: {} edges: {:?}", set.len(), blend(K, &b, &blends).err());
    }
    for &e in &opening[..0] {
        eprintln!("W single {e}: {:?}", blend(K, &b, &[fillet(e, 1.0 * MM)]).err());
    }
}

#[test]
fn zz_1844_single() {
    let w = 50.0;
    let b = pedestal(w);
    let id = Rigid::IDENTITY;
    let on = |p: [f64; 3]| (at(p[0].abs(), w / 2.0 * MM)) && (at(p[2], 0.0) || at(p[2], 22.0 * MM));
    let along_y = |p: [f64; 3], q: [f64; 3]| at(p[0], q[0]) && at(p[2], q[2]);
    let opening = edges_where(&b, &id, |p, q| on(p) && on(q) && !along_y(p, q));
    for &e in &opening {
        let r = blend(K, &b, &[fillet(e, 1.0 * MM)]);
        eprintln!("S single {e}: {:?}", r.as_ref().map(|(x, _)| check(x).len()).map_err(|e| format!("{e:?}")));
    }
    let blends: Vec<_> = opening.iter().map(|&e| fillet(e, 1.0 * MM)).collect();
    let r = blend(K, &b, &blends);
    eprintln!("S all: {:?}", r.as_ref().map(|(x, _)| check(x).len()).map_err(|e| format!("{e:?}")));
}

#[test]
fn zz_1844_measure() {
    let w = 50.0;
    let b = pedestal(w);
    let id = Rigid::IDENTITY;
    let on = |p: [f64; 3]| (at(p[0].abs(), w / 2.0 * MM)) && (at(p[2], 0.0) || at(p[2], 22.0 * MM));
    let along_y = |p: [f64; 3], q: [f64; 3]| at(p[0], q[0]) && at(p[2], q[2]);
    let opening = edges_where(&b, &id, |p, q| on(p) && on(q) && !along_y(p, q));
    let chord = 2e-5;
    let t = std::time::Instant::now();
    let v0 = volume(&b, chord);
    let mut singles = 0.0;
    for &e in &opening {
        let (r, _) = blend(K, &b, &[fillet(e, 1.0 * MM)]).unwrap();
        let d = v0 - volume(&r, chord);
        eprintln!("M single {e}: removed {:.6} mm3", d * 1e9);
        singles += d;
    }
    let blends: Vec<_> = opening.iter().map(|&e| fillet(e, 1.0 * MM)).collect();
    let (r, _) = blend(K, &b, &blends).unwrap();
    let ci = check_intersections(&r);
    let all = v0 - volume(&r, chord);
    eprintln!("M all: removed {:.6} mm3, singles sum {:.6}, diff {:.6} mm3, check_intersections {:?}, {:?}", all * 1e9, singles * 1e9, (singles - all) * 1e9, ci.len(), t.elapsed());
}

#[test]
fn zz_1844_unequal() {
    let w = 50.0;
    let b = pedestal(w);
    let id = Rigid::IDENTITY;
    let on = |p: [f64; 3]| (at(p[0].abs(), w / 2.0 * MM)) && (at(p[2], 0.0) || at(p[2], 22.0 * MM));
    let along_y = |p: [f64; 3], q: [f64; 3]| at(p[0], q[0]) && at(p[2], q[2]);
    let opening = edges_where(&b, &id, |p, q| on(p) && on(q) && !along_y(p, q));
    let upright = |n: &Name| { let e = b.edges().find(|&e| b.edge(e).unwrap().name == *n).unwrap(); let x = b.edge(e).unwrap(); !at(b.vertex(x.start).unwrap().point.z, b.vertex(x.end).unwrap().point.z) };
    for (ru, ra) in [(0.5, 1.0), (1.0, 0.5), (0.5, 0.5), (2.0, 1.0)] {
        let blends: Vec<_> = opening.iter().map(|e| fillet(*e, if upright(e) { ru } else { ra } * MM)).collect();
        let r = blend(K, &b, &blends);
        eprintln!("U {ru}/{ra}: {:?}", r.as_ref().map(|(x, _)| (check(x).len(), check_intersections(x).len())).map_err(|e| format!("{e:?}")));
    }
}
