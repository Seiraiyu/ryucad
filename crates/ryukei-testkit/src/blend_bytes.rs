//! Blends from bytes, for the `blend` fuzz target and for replaying what
//! it has found: a body (a primitive, a sweep or a boolean's result, as
//! [`crate::boolean_bytes`] and [`crate::sweep_bytes`] make them), one to
//! three of its edges (mostly meeting at a vertex, so that corners come
//! up), and a fillet or a chamfer in one of its three forms, sized on a
//! coarse grid of fractions of the body's size.

use crate::boolean_bytes::{boolean_case, solid};
use crate::euler_script::Bytes;
use crate::sweep_bytes::sweep;
use ryukei::blend::{BlendKind, Chamfer, EdgeBlend};
use ryukei::boolean::boolean;
use ryukei::name::OpKey;
use ryukei::topo::{Body, EdgeId};

/// A blend to try: the body and its edges' blends.
pub struct BlendCase {
    pub body: Body,
    pub blends: Vec<EdgeBlend>,
}

/// The body from the first byte's choice and as many bytes as the second
/// gives, or `None` when they give none.
pub fn body(data: &[u8]) -> Option<(Body, &[u8])> {
    let (&kind, rest) = data.split_first()?;
    let (&len, rest) = rest.split_first()?;
    let n = usize::from(len).min(rest.len());
    let (bytes, rest) = rest.split_at(n);
    let body = match kind % 3 {
        0 => solid(&mut Bytes::new(bytes))?,
        1 => sweep(bytes)?.0,
        _ => {
            let case = boolean_case(bytes)?;
            boolean(OpKey(9), case.op, &case.target, &case.tools())
                .ok()?
                .0
        }
    };
    Some((body, rest))
}

/// A blend from bytes, or `None` when they give no body or no edge.
pub fn blend_case(data: &[u8]) -> Option<BlendCase> {
    let (body, rest) = body(data)?;
    let mut b = Bytes::new(rest);
    let all: Vec<EdgeId> = body.edges().collect();
    let first = *all.get(b.pick(all.len().max(1)))?;
    let ends = |e: EdgeId| {
        let x = body.edge(e).expect("a live edge");
        [x.start, x.end]
    };
    // More edges: most often at one of the first's vertices.
    let mut picked = vec![first];
    for _ in 0..b.pick(3) {
        let at = ends(first)[b.pick(2)];
        let near: Vec<EdgeId> = all
            .iter()
            .copied()
            .filter(|&e| !picked.contains(&e) && (b.pick(4) == 0 || ends(e).contains(&at)))
            .collect();
        if let Some(&e) = near.get(b.pick(near.len().max(1))) {
            picked.push(e);
        }
    }
    let size = {
        let bx = body
            .faces()
            .map(|f| ryukei::intersect::face_box(&body, f))
            .reduce(|a, c| a.union(&c))?;
        let d = bx.max() - bx.min();
        d.x.min(d.y).min(d.z).max(0.1) * [0.02, 0.05, 0.1, 0.2, 0.3][b.pick(5)]
    };
    let face_of = |e: EdgeId, k: usize| {
        let fin = body.edge_fins(e).nth(k).expect("two fins");
        let face = body
            .loop_(body.fin(fin).expect("a fin").loop_)
            .expect("a loop")
            .face;
        body.face(face).expect("a face").name
    };
    let kind = |b: &mut Bytes, e: EdgeId| match b.pick(4) {
        0 => BlendKind::Chamfer(Chamfer::Equal { distance: size }),
        1 => BlendKind::Chamfer(Chamfer::Distances {
            first: size,
            second: size * [0.5, 0.75][b.pick(2)],
            first_face: face_of(e, b.pick(2)),
        }),
        2 => BlendKind::Chamfer(Chamfer::DistanceAngle {
            distance: size,
            angle: [0.3, 0.6, 0.9][b.pick(3)],
            face: face_of(e, b.pick(2)),
        }),
        _ => BlendKind::Fillet { radius: size },
    };
    // One kind for all, most often (a chamfer naming a face of the first
    // edge being equal on the others); each its own otherwise.
    let shared = kind(&mut b, first);
    let others = match shared {
        BlendKind::Chamfer(Chamfer::Distances { .. } | Chamfer::DistanceAngle { .. }) => {
            BlendKind::Chamfer(Chamfer::Equal { distance: size })
        }
        k => k,
    };
    let each = b.pick(4) == 0;
    let blends = picked
        .iter()
        .enumerate()
        .map(|(i, &e)| EdgeBlend {
            edge: body.edge(e).expect("a live edge").name,
            kind: match (each, i) {
                (true, _) => kind(&mut b, e),
                (false, 0) => shared,
                (false, _) => others,
            },
        })
        .collect();
    Some(BlendCase { body, blends })
}

/// [`blend_case`] on the body with every curve and surface its exact NURBS
/// form ([`crate::nurbs::convert_body`]): the same blends on spline faces,
/// which their analytic forms' results describe. `None` likewise, or
/// where the body can't be converted.
pub fn spline_case(data: &[u8]) -> Option<BlendCase> {
    let mut case = blend_case(data)?;
    crate::nurbs::convert_body(&mut case.body).ok()?;
    Some(case)
}

/// A fillet past half a circle's radius (#1782): a cylinder's or a
/// frustum's rims, one of them or both, filleted at a fraction from half
/// to just below the smaller picked rim's radius, so each is a band of a
/// spindle (or horn) torus. `None` where the bytes give no body.
pub fn band_case(data: &[u8]) -> Option<BlendCase> {
    use ryukei::geom::{Curve, Rigid};
    let mut b = Bytes::new(data);
    let r = [0.5, 0.8, 1.0, 1.5][b.pick(4)];
    let h = r * [2.5, 3.0, 4.0][b.pick(3)];
    let key = OpKey(3);
    let body = if b.pick(2) == 0 {
        ryukei::primitive::cylinder(key, r, h, &Rigid::IDENTITY)
            .ok()?
            .0
    } else {
        let top = r * [0.6, 0.8][b.pick(2)];
        ryukei::primitive::frustum(key, r, top, h, &Rigid::IDENTITY)
            .ok()?
            .0
    };
    let rims: Vec<EdgeId> = body.edges().collect();
    let picked = if b.pick(2) == 0 {
        rims
    } else {
        vec![*rims.get(b.pick(rims.len()))?]
    };
    let radius_of = |e: EdgeId| match body.curve(body.edge(e)?.curve)? {
        Curve::Circle(c) => Some(c.radius()),
        _ => None,
    };
    let least = picked
        .iter()
        .map(|&e| radius_of(e))
        .collect::<Option<Vec<f64>>>()?
        .into_iter()
        .fold(f64::INFINITY, f64::min);
    let radius = least * [0.5, 0.55, 0.7, 0.9, 0.99][b.pick(5)];
    let blends = picked
        .iter()
        .map(|&e| EdgeBlend {
            edge: body.edge(e).expect("a live edge").name,
            kind: BlendKind::Fillet { radius },
        })
        .collect();
    Some(BlendCase { body, blends })
}

/// A fillet at its arcs' own radius (ryukei 38.C, #1826), where the ball
/// stands still at each corner: a rounded prism's top rim, or the floor of
/// a pocket of the same shape, 9 nm or less off the corners' radius. The
/// straight runs go down to a thousandth of the radius, and the wall down
/// to less than the fillet's height (a refusal). `None` where the bytes
/// give no body.
pub fn still_case(data: &[u8]) -> Option<BlendCase> {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey};
    use ryukei::geom::{Rigid, Vector3};
    let mut b = Bytes::new(data);
    let q = [1.0, 0.25, 3e-3][b.pick(3)];
    let run = |b: &mut Bytes| q * [1.0, 0.1, 1e-3, 5.0][b.pick(4)];
    let (w, l) = (2.0 * q + run(&mut b), 2.0 * q + run(&mut b));
    let h = q * [2.0, 1.001, 1.0, 0.8][b.pick(4)];
    let pocket = b.pick(2) == 1;
    let radius = q + [0.0, 9e-9, -9e-9][b.pick(3)];
    let prism = crate::prisms::rounded_prism(OpKey(3), w, l, h, q, false)?;
    let (body, z) = if pocket {
        let under = Rigid::translation(Vector3::new(-q, -q, -q));
        let block = ryukei::primitive::block(OpKey(4), w + 2.0 * q, l + 2.0 * q, h + q, &under)
            .ok()?
            .0;
        let tool = Tool {
            key: ToolKey(1),
            body: &prism,
            place: Rigid::IDENTITY,
        };
        let cut = boolean(OpKey(5), BooleanOp::Subtract, &block, &[tool])
            .ok()?
            .0;
        (cut, 0.0)
    } else {
        (prism, h)
    };
    let blends = body
        .edges()
        .filter_map(|e| body.edge(e))
        .filter(|e| {
            [e.start, e.end].iter().all(|&v| {
                body.vertex(v)
                    .is_some_and(|v| (v.point.z - z).abs() < 1e-6 * q)
            })
        })
        .map(|e| EdgeBlend {
            edge: e.name,
            kind: BlendKind::Fillet { radius },
        })
        .collect();
    Some(BlendCase { body, blends })
}

/// An upright elliptic prism (ryukei 34.A, #1835): semi-axes `a` along x
/// and `b` along y (`a >= b`), from z = 0 to `h`, extruded from one
/// ellipse segment and placed by `place`. Its rims' least curvature
/// radius is b²/a, at the ends of the major axis. `None` where the sizes
/// give no profile.
pub fn elliptic_prism(a: f64, b: f64, h: f64, place: &ryukei::geom::Rigid) -> Option<Body> {
    use ryukei::geom::{Curve2, Ellipse2, Frame, Frame2, Point2, Point3, Vector2, Vector3};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let f = Frame2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0), true).ok()?;
    let curve = Curve2::Ellipse2(Ellipse2::new(f, a, b).ok()?);
    let z = Vector3::new(0.0, 0.0, 1.0);
    let frame = Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).ok()?;
    let profile = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![Segment {
                key: SegmentKey(10),
                curve,
                t0: 0.0,
                t1: core::f64::consts::TAU,
            }],
        }],
    })
    .ok()?;
    extrude(OpKey(2), &profile, z, 0.0, h)
        .ok()?
        .0
        .transformed(place)
        .ok()
}

/// A fillet past half a non-circular edge's curvature (ryukei 34.A,
/// #1835): an upright elliptic prism's top rim or both rims, filleted at
/// 0.5 to 0.95 of their least curvature radius b²/a, each a pipe banded
/// between its feet, past about 0.93 a typed refusal. `None` where the
/// bytes give no body.
pub fn pipe_band_case(data: &[u8]) -> Option<BlendCase> {
    use ryukei::geom::{Curve, Rigid};
    let mut b = Bytes::new(data);
    let a = [1.0, 1.5, 2.0][b.pick(3)];
    let minor = a * [0.4, 0.5, 0.65, 0.8][b.pick(4)];
    let h = a * [0.5, 1.0][b.pick(2)];
    let body = elliptic_prism(a, minor, h, &Rigid::IDENTITY)?;
    let rims: Vec<EdgeId> = body
        .edges()
        .filter(|&e| {
            matches!(
                body.curve(body.edge(e).unwrap().curve),
                Some(Curve::Ellipse(_))
            )
        })
        .collect();
    if rims.is_empty() {
        return None;
    }
    let picked = if b.pick(2) == 0 {
        rims
    } else {
        vec![*rims.get(b.pick(rims.len()))?]
    };
    let radius = minor * minor / a * [0.5, 0.6, 0.75, 0.9, 0.95][b.pick(5)];
    let blends = picked
        .iter()
        .map(|&e| EdgeBlend {
            edge: body.edge(e).expect("a live edge").name,
            kind: BlendKind::Fillet { radius },
        })
        .collect();
    Some(BlendCase { body, blends })
}

/// Edges kinked within a blend's reach (ryukei 32.B, #1786): a 2 × 1
/// prism whose long side bends by a small angle halfway along it (from
/// 1e-9 to 1e-4 rad, what a sketch's points written short leave), its top
/// edges filleted or chamfered at a size from 0.01 to 0.3, all of them or
/// only the kinked pair. Some kinks are within what the size takes as
/// tangent (size times kink within the touch tolerance), some aren't and
/// are refused. `None` where the bytes give no body.
pub fn kink_case(data: &[u8]) -> Option<BlendCase> {
    use ryukei::geom::{Curve2, Frame, Line2, Point2, Point3, Vector3};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let mut b = Bytes::new(data);
    let kink = [1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4][b.pick(6)];
    let size = [0.01, 0.05, 0.1, 0.3][b.pick(4)];
    let h = [0.5, 1.0][b.pick(2)];
    let p = Point2::new;
    let pts = [
        p(0.0, 0.0),
        p(1.0, 0.0),
        p(2.0, kink),
        p(2.0, 1.0),
        p(0.0, 1.0),
    ];
    let segments = (0..pts.len())
        .map(|i| {
            let (a, c) = (pts[i], pts[(i + 1) % pts.len()]);
            Some(Segment {
                key: SegmentKey(i as u128 + 1),
                curve: Curve2::Line2(Line2::through(a, c).ok()?),
                t0: 0.0,
                t1: a.distance(c),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let z = Vector3::new(0.0, 0.0, 1.0);
    let frame = Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).ok()?;
    let profile = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .ok()?;
    let body = extrude(OpKey(3), &profile, z, 0.0, h).ok()?.0;
    let only_kinked = b.pick(2) == 1;
    let top: Vec<EdgeId> = body
        .edges()
        .filter(|&e| {
            let Some(x) = body.edge(e) else {
                return false;
            };
            let ends = [x.start, x.end].map(|v| body.vertex(v).map(|v| v.point));
            ends.iter()
                .all(|q| q.is_some_and(|q| (q.z - h).abs() < 1e-9))
                && (!only_kinked || ends.iter().all(|q| q.is_some_and(|q| q.y < 0.5)))
        })
        .collect();
    let kind = match b.pick(3) {
        0 => BlendKind::Chamfer(Chamfer::Equal { distance: size }),
        _ => BlendKind::Fillet { radius: size },
    };
    let blends = top
        .iter()
        .map(|&e| EdgeBlend {
            edge: body.edge(e).expect("a live edge").name,
            kind,
        })
        .collect();
    Some(BlendCase { body, blends })
}

/// Ends across a smooth run (ryukei 32.C, #1786): a 4 × 3 prism 1 tall
/// with its corners rounded `big` (0.3 to 0.8), notched from below past
/// x = big + δ (δ from 0.02 to 0.2) and 0.6 high, right through in y, its
/// notch's bottom edge filleted or chamfered at a size that ends on each
/// wall's straight run or runs on past its tangent vertex onto the corner
/// arc's rim (up to five times δ). The notch's key varies which face the
/// chain rails on first. `None` where the bytes give no body.
pub fn run_case(data: &[u8]) -> Option<BlendCase> {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey};
    use ryukei::geom::{
        Circle2, Curve2, Frame, Frame2, Line2, Point2, Point3, Rigid, Vector2, Vector3,
    };
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    use std::f64::consts::FRAC_PI_2;
    let mut b = Bytes::new(data);
    let big = [0.3, 0.5, 0.8][b.pick(3)];
    let delta = [0.02, 0.05, 0.1, 0.2][b.pick(4)];
    let size = delta * [0.5, 0.9, 1.1, 2.0, 5.0][b.pick(5)];
    let key = 3 + b.pick(8) as u128;
    let (w, l, h) = (4.0, 3.0, 1.0);
    let p = Point2::new;
    let line = |k: u128, a: Point2, c: Point2| {
        Some(Segment {
            key: SegmentKey(k),
            curve: Curve2::Line2(Line2::through(a, c).ok()?),
            t0: 0.0,
            t1: a.distance(c),
        })
    };
    let arc = |k: u128, x: f64, y: f64, t0: f64| {
        Some(Segment {
            key: SegmentKey(k),
            curve: Curve2::Circle2(
                Circle2::new(
                    Frame2::new(p(x, y), Vector2::new(1.0, 0.0), true).ok()?,
                    big,
                )
                .ok()?,
            ),
            t0,
            t1: t0 + FRAC_PI_2,
        })
    };
    let (a, c) = (w - big, l - big);
    let segments = vec![
        line(11, p(big, 0.0), p(a, 0.0))?,
        arc(12, a, big, -FRAC_PI_2)?,
        line(13, p(w, big), p(w, c))?,
        arc(14, a, c, 0.0)?,
        line(15, p(a, l), p(big, l))?,
        arc(16, big, c, FRAC_PI_2)?,
        line(17, p(0.0, c), p(0.0, big))?,
        arc(18, big, big, 2.0 * FRAC_PI_2)?,
    ];
    let z = Vector3::new(0.0, 0.0, 1.0);
    let frame = Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).ok()?;
    let profile = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .ok()?;
    let prism = extrude(OpKey(2), &profile, z, 0.0, h).ok()?.0;
    let x0 = big + delta;
    let notch = ryukei::primitive::block(OpKey(key), w, l + 0.2, 0.7, &Rigid::IDENTITY)
        .ok()?
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &notch,
        place: Rigid::translation(Vector3::new(x0, -0.1, -0.1)),
    };
    let body = boolean(OpKey(1), BooleanOp::Subtract, &prism, &[tool])
        .ok()?
        .0;
    let near = |u: f64, v: f64| (u - v).abs() < 1e-9;
    let edge = body.edges().find(|&e| {
        body.edge(e).is_some_and(|x| {
            [x.start, x.end].iter().all(|&v| {
                body.vertex(v)
                    .is_some_and(|q| near(q.point.x, x0) && near(q.point.z, 0.0))
            })
        })
    })?;
    let kind = match b.pick(3) {
        0 => BlendKind::Chamfer(Chamfer::Equal { distance: size }),
        _ => BlendKind::Fillet { radius: size },
    };
    let blends = vec![EdgeBlend {
        edge: body.edge(edge)?.name,
        kind,
    }];
    Some(BlendCase { body, blends })
}

/// Capped trims (ryukei 32.D, #1816): a 6 × 4 × 0.5 plate, a 0.5 thick
/// upright along its left edge, and between them a 0.6 thick triangle
/// with its tip angle on a grid from 20° to 70° (legs `4 cos α` and
/// `4 sin α`), and of its six concave edges the closed loop, or one long
/// edge and the tip edge it meets, filleted or chamfered: the long edges
/// at 0.05 to 0.2, the tips at 0.025 to 0.25. `None` where the bytes give
/// no body.
pub fn gusset_case(data: &[u8]) -> Option<BlendCase> {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey};
    use ryukei::geom::{Curve2, Frame, Line2, Point2, Point3, Rigid, Vector3};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let mut b = Bytes::new(data);
    let alpha = [20.0, 30.0, 41.2, 45.0, 55.0, 70.0][b.pick(6)] * core::f64::consts::PI / 180.0;
    let long = [0.05, 0.1, 0.15, 0.2][b.pick(4)];
    let tip = [0.025, 0.05, 0.1, 0.2, 0.25][b.pick(5)];
    let whole = b.pick(3) != 0;
    let chamfer = b.pick(4) == 0;
    let (a, c) = (
        4.0 * ryukei::math::cos(alpha),
        4.0 * ryukei::math::sin(alpha),
    );
    let p = Point2::new;
    let line = |k: u128, u: Point2, v: Point2| {
        Some(Segment {
            key: SegmentKey(k),
            curve: Curve2::Line2(Line2::through(u, v).ok()?),
            t0: 0.0,
            t1: u.distance(v),
        })
    };
    let frame = Frame::new(
        Point3::new(0.0, 1.7, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .ok()?;
    let (x, z) = (0.5 + a, 0.5 + c);
    let profile = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, p(0.5, 0.5), p(x, 0.5))?,
                line(12, p(x, 0.5), p(0.5, z))?,
                line(13, p(0.5, z), p(0.5, 0.5))?,
            ],
        }],
    })
    .ok()?;
    let rib = extrude(OpKey(5), &profile, Vector3::new(0.0, 1.0, 0.0), 0.0, 0.6)
        .ok()?
        .0;
    let plate = ryukei::primitive::block(OpKey(1), 6.0, 4.0, 0.5, &Rigid::IDENTITY)
        .ok()?
        .0;
    let upright = ryukei::primitive::block(OpKey(2), 0.5, 4.0, 5.5, &Rigid::IDENTITY)
        .ok()?
        .0;
    let tools = [
        Tool {
            key: ToolKey(1),
            body: &upright,
            place: Rigid::translation(Vector3::new(0.0, 0.0, 0.5)),
        },
        Tool {
            key: ToolKey(2),
            body: &rib,
            place: Rigid::IDENTITY,
        },
    ];
    let body = boolean(OpKey(6), BooleanOp::Unite, &plate, &tools).ok()?.0;
    let near = |u: f64, v: f64| (u - v).abs() < 1e-9;
    let side = |y: f64| (1.7 - 1e-9..=2.3 + 1e-9).contains(&y);
    let mut blends = Vec::new();
    for e in body.edges() {
        let ed = body.edge(e)?;
        let [u, v] = [ed.start, ed.end].map(|w| body.vertex(w).map(|q| q.point));
        let (u, v) = (u?, v?);
        if !(side(u.y) && side(v.y)) {
            continue;
        }
        let plate = near(u.z, 0.5) && near(v.z, 0.5);
        let upright = near(u.x, 0.5) && near(v.x, 0.5);
        let is_long = (plate || upright) && near(u.y, v.y) && u.distance(v) > 0.1;
        let is_tip =
            (plate && near(u.x, x) && near(v.x, x)) || (upright && near(u.z, z) && near(v.z, z));
        // Without the whole loop: the long edge on the plate at y = 1.7,
        // and the plate's tip.
        let picked = whole || (plate && (is_tip || near(u.y, 1.7)));
        if !(picked && (is_long || is_tip)) {
            continue;
        }
        let size = if is_long { long } else { tip };
        let kind = if chamfer {
            BlendKind::Chamfer(Chamfer::Equal { distance: size })
        } else {
            BlendKind::Fillet { radius: size }
        };
        blends.push(EdgeBlend {
            edge: ed.name,
            kind,
        });
    }
    (blends.len() == if whole { 6 } else { 2 }).then_some(BlendCase { body, blends })
}
