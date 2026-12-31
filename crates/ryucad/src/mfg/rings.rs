//! Whether an outline of a body cut across goes round open space or round
//! the body itself (ryumfg 1.B), without cutting it: from where its edges
//! cross the plane, joined up face by face. Where that isn't certain it
//! says nothing, and the body is cut ([`super::corners`]).

use ryukei::geom::{Curve, Frame, Plane, Point2, Point3, Surface, Vector3};
use ryukei::intersect::{CurveHit, Place, Side, curve_surface, point_in_face};
use ryukei::tol::LINEAR_RESOLUTION;
use ryukei::topo::{Body, EdgeId, FaceId, FinId, Sense};
use std::collections::BTreeMap;
use std::f64::consts::TAU;

/// What is nearer than this, metres, is too near to tell apart.
const NEAR: f64 = 1e-6;

/// An edge's end nearer the plane than this and its tolerance may be on
/// either side of it.
const ON: f64 = 1e-7;

/// How many times a curved arc is halved to see how it bulges.
const HALVED: u32 = 4;

/// A face whose normal is nearer the plane's than this says nothing of
/// which side of the outline the body is on: the sine of the angle.
const LEANING: f64 = 1e-3;

/// How little an outline turns from one step along it to the next, as the
/// cosine.
const STRAIGHT: f64 = 0.97;

/// How many steps a piece is followed for.
const STEPS: usize = 2000;

/// Where an edge crosses the plane, as its `n`th place along it.
type Node = (EdgeId, usize);

/// One fin's side of a crossing: how a face's outline comes to it.
type End = (FinId, usize);

/// A body and a plane across it.
pub(super) struct Rings<'a> {
    body: &'a Body,
    on: Point3,
    u: Vector3,
    plane: Option<Surface>,
    /// Each edge's crossings, once asked; none when they can't be told.
    crossings: BTreeMap<EdgeId, Option<Vec<Point3>>>,
    /// Each face's arcs, by their ends.
    arcs: BTreeMap<FaceId, Option<Vec<Arc>>>,
}

/// A face's piece of an outline, with points along it from one end to the
/// other.
#[derive(Clone)]
struct Arc {
    ends: [End; 2],
    points: Vec<Point3>,
}

impl<'a> Rings<'a> {
    /// The plane through `on` square to `u`, a unit direction.
    pub(super) fn new(body: &'a Body, on: Point3, u: Vector3) -> Self {
        let least = match u.x.abs() < 0.9 {
            true => Vector3::new(1.0, 0.0, 0.0),
            false => Vector3::new(0.0, 1.0, 0.0),
        };
        let frame = Frame::new(on, u, least).ok();
        Self {
            body,
            on,
            u,
            plane: frame.map(|f| Surface::Plane(Plane::new(f))),
            crossings: BTreeMap::new(),
            arcs: BTreeMap::new(),
        }
    }

    /// Whether the outline through `edge` near `p` goes round open space.
    pub(super) fn round_edge(&mut self, edge: EdgeId, p: Point3, loose: f64) -> Option<bool> {
        let at = self.crossing(edge)?;
        let n = (0..at.len()).min_by(|a, b| at[*a].distance(p).total_cmp(&at[*b].distance(p)))?;
        if at[n].distance(p) > loose + 1e-6 {
            return None;
        }
        self.ring((edge, n))
    }

    /// Whether the outline through one of `faces` at `p` does.
    pub(super) fn round_face(&mut self, faces: &[FaceId], p: Point3) -> Option<bool> {
        for &f in faces {
            let surface = self.body.surface(self.body.face(f)?.surface)?;
            let on = surface.project(p);
            let (u, v) = on.param;
            let here = point_in_face(self.body, f, Point2::new(u, v));
            if on.distance > 1e-6 { why("faceoff".into()); }
            if on.distance > 1e-6 || !matches!(here, Ok(Place::Inside)) {
                continue;
            }
            let [arc] = &self.arcs(f)?[..] else {
                why("facearcs".into());
                return None;
            };
            let (fin, n) = arc.ends[0];
            return self.ring((self.body.fin(fin)?.edge, n));
        }
        None
    }

    /// Whether the outline through `start` goes round open space.
    fn ring(&mut self, start: Node) -> Option<bool> {
        let first = self.body.edge_fins(start.0).next()?;
        let mut from: End = (first, start.1);
        // Twice the area walked round, how far, and which side the body is
        // on: 1 for the left.
        let (mut area, mut far, mut left) = (0.0, 0.0, None);
        for _ in 0..100_000 {
            let face = self.face_of(from.0)?;
            let arc = self.arcs(face)?.iter().find(|a| a.ends.contains(&from))?;
            let arc = arc.clone();
            let (mut points, to) = match arc.ends[0] == from {
                true => (arc.points, arc.ends[1]),
                false => (arc.points, arc.ends[0]),
            };
            if arc.ends[0] != from {
                points.reverse();
            }
            for w in points.windows(2) {
                area += (w[0] - self.on).cross(w[1] - self.on).dot(self.u);
                far += w[0].distance(w[1]);
            }
            // Where the body is, by the face's own normal.
            let k = points.len() / 2;
            let (a, b) = (points[k - 1], points[k]);
            if a.distance(b) > NEAR
                && let Some(n) = self.outward(face, a + (b - a) * 0.5)
            {
                let across = self.u.cross(n).dot(b - a) / a.distance(b);
                let side = across > 0.0;
                if across.abs() > LEANING {
                    if left.is_some_and(|l| l != side) {
                        why("side".into());
                        return None;
                    }
                    left = Some(side);
                }
            }
            // On over that edge, into the face beyond.
            let edge = self.body.fin(to.0)?.edge;
            let fins: Vec<FinId> = self.body.edge_fins(edge).collect();
            let [p, q] = fins[..] else {
                return None;
            };
            from = (if to.0 == p { q } else { p }, to.1);
            if from == (first, start.1) {
                if area.abs() <= far * NEAR {
                    return None;
                }
                return Some((area > 0.0) != left?);
            }
        }
        None
    }

    fn face_of(&self, fin: FinId) -> Option<FaceId> {
        Some(self.body.loop_(self.body.fin(fin)?.loop_)?.face)
    }

    /// Face `f`'s outward normal at its surface's point nearest `p`.
    fn outward(&self, f: FaceId, p: Point3) -> Option<Vector3> {
        let face = self.body.face(f)?;
        let surface = self.body.surface(face.surface)?;
        let (u, v) = surface.project(p).param;
        let n = surface.normal(u, v)?.get();
        Some(match face.sense {
            Sense::Forward => n,
            Sense::Reversed => -n,
        })
    }

    /// Where edge `e` crosses the plane, in order along it.
    fn crossing(&mut self, e: EdgeId) -> Option<Vec<Point3>> {
        if let Some(had) = self.crossings.get(&e) {
            return had.clone();
        }
        let made = self.cross(e);
        if made.is_none() { why(format!("edge {}", self.body.edge(e).and_then(|x| self.body.curve(x.curve)).map_or(String::new(), |c| format!("{c:?}").chars().take(6).collect()))); }
        self.crossings.insert(e, made.clone());
        made
    }

    fn cross(&self, e: EdgeId) -> Option<Vec<Point3>> {
        let edge = self.body.edge(e)?;
        let ends = [edge.start, edge.end].map(|v| self.body.vertex(v).map(|v| v.point));
        let [a, b] = [ends[0]?, ends[1]?].map(|p| (p - self.on).dot(self.u));
        if a.abs().min(b.abs()) <= ON + edge.tolerance.get() {
            why(format!("vertex tol {:e}", if edge.tolerance.get() > 1e-7 { 1.0 } else { 0.0 }));
            eprintln!("PROBE vertex ends {a:e} {b:e} long {:e} tol {:e}", ends[0].unwrap().distance(ends[1].unwrap()), edge.tolerance.get());
            return None;
        }
        let curve = self.body.curve(edge.curve)?;
        if let Curve::Line(_) = curve {
            let [p, q] = [ends[0]?, ends[1]?];
            return Some(match (a > 0.0) == (b > 0.0) {
                true => Vec::new(),
                false => vec![p + (q - p) * (a / (a - b))],
            });
        }
        let hits = curve_surface(
            curve,
            edge.interval,
            self.plane.as_ref()?,
            LINEAR_RESOLUTION,
        );
        let clean = |h: CurveHit| match h {
            CurveHit::Point {
                point,
                before,
                after,
                ..
            } if before != after && before != Side::Beyond && after != Side::Beyond => Some(point),
            _ => None,
        };
        hits.ok()?.into_iter().map(clean).collect()
    }

    /// The pieces of the outline on face `f`.
    fn arcs(&mut self, f: FaceId) -> Option<&Vec<Arc>> {
        if !self.arcs.contains_key(&f) {
            let made = self.join(f);
            if made.is_none() { why(format!("face {}", self.body.face(f).and_then(|x| self.body.surface(x.surface)).map_or(String::new(), |c| format!("{c:?}").chars().take(6).collect()))); }
            self.arcs.insert(f, made);
        }
        self.arcs.get(&f)?.as_ref()
    }

    fn join(&mut self, f: FaceId) -> Option<Vec<Arc>> {
        let body = self.body;
        let mut at: Vec<(End, Point3)> = Vec::new();
        for fin in body.face_loops(f).flat_map(|l| body.loop_fins(l)) {
            let crossings = self.crossing(body.fin(fin)?.edge)?;
            at.extend(
                crossings
                    .into_iter()
                    .enumerate()
                    .map(|(n, p)| ((fin, n), p)),
            );
        }
        let surface = body.surface(body.face(f)?.surface)?;
        let chord = |a: &(End, Point3), b: &(End, Point3)| Arc {
            ends: [a.0, b.0],
            points: vec![a.1, b.1],
        };
        if let Surface::Plane(p) = surface {
            // In order along a line, in and out by turns.
            let way = p.frame().z().get().cross(self.u).normalize()?.get();
            let along = |x: &(End, Point3)| (x.1 - self.on).dot(way);
            at.sort_by(|a, b| along(a).total_cmp(&along(b)));
            let apart = at.windows(2).all(|w| along(&w[1]) - along(&w[0]) > NEAR);
            let (pairs, rest) = at.as_chunks::<2>();
            return (apart && rest.is_empty())
                .then(|| pairs.iter().map(|[a, b]| chord(a, b)).collect());
        }
        if at.is_empty() {
            return Some(Vec::new());
        }
        let made = self.round(f, surface, &mut at);
        let made = made.or_else(|| self.bulge(f, surface, &at));
        made.or_else(|| self.follow(f, surface, &at))
    }

    /// The pieces round an axis square to the plane: in and out by turns, as
    /// along a line, but which it starts with has to be asked.
    fn round(&self, f: FaceId, surface: &Surface, at: &mut [(End, Point3)]) -> Option<Vec<Arc>> {
        let body = self.body;
        let frame = match surface {
            Surface::Cylinder(_) | Surface::Cone(_) => surface.frame()?,
            _ => return None,
        };
        if at.len() < 2 || frame.z().get().cross(self.u).length() > 1e-9 {
            return None;
        }
        let z = frame.z().get();
        let o = frame.origin();
        let middle = o + z * ((self.on - o).dot(self.u) / z.dot(self.u));
        let (x, y) = (frame.x().get(), self.u.cross(frame.x().get()));
        let turn = |p: Point3| {
            let d = p - middle;
            ryukei::math::atan2(d.dot(y), d.dot(x)).rem_euclid(TAU)
        };
        let r = (at[0].1 - middle).length();
        at.sort_by(|a, b| turn(a.1).total_cmp(&turn(b.1)));
        let n = at.len();
        let sweep = |k: usize| {
            let by = turn(at[(k + 1) % n].1) - turn(at[k].1);
            if k + 1 == n { by + TAU } else { by }
        };
        if n % 2 != 0 || (0..n).any(|k| sweep(k) * r <= NEAR) {
            return None;
        }
        let point = |k: usize, s: f64| {
            let a = turn(at[k].1) + sweep(k) * s;
            let (sin, cos) = ryukei::math::sin_cos(a);
            middle + (x * cos + y * sin) * r
        };
        let on = |k: usize| {
            let (u, v) = surface.project(point(k, 0.5)).param;
            match point_in_face(body, f, Point2::new(u, v)) {
                Ok(Place::Inside) => Some(true),
                Ok(Place::Outside) => Some(false),
                _ => None,
            }
        };
        let first = usize::from(!on(0)?);
        if on(first) != Some(true) || on((first + 1) % n) != Some(false) {
            return None;
        }
        let arc = |k: usize| {
            let next = (k + 1) % n;
            let between = (1..32).map(|i| point(k, f64::from(i) / 32.0));
            let points = [at[k].1].into_iter().chain(between).chain([at[next].1]);
            Arc {
                ends: [at[k].0, at[next].0],
                points: points.collect(),
            }
        };
        Some((first..n).step_by(2).map(arc).collect())
    }

    /// The only piece, between the only two crossings, when it bulges no
    /// more than its chord shows.
    fn bulge(&self, f: FaceId, surface: &Surface, at: &[(End, Point3)]) -> Option<Vec<Arc>> {
        let [a, b] = at else {
            return None;
        };
        let mut points = vec![a.1, b.1];
        for _ in 0..HALVED {
            let mut next = vec![points[0]];
            for w in points.windows(2) {
                let mid = w[0] + (w[1] - w[0]) * 0.5;
                let on = self.onto(f, surface, mid)?;
                if on.distance(mid) > 0.5 * w[0].distance(w[1]) {
                    return None;
                }
                next.push(on);
                next.push(w[1]);
            }
            points = next;
        }
        Some(vec![Arc {
            ends: [a.0, b.0],
            points,
        }])
    }

    /// The pieces followed across any face, step by step, from one crossing
    /// to the next. Each has to end at a crossing whose own way in points
    /// back along it, and no crossing is two pieces' end.
    fn follow(&self, f: FaceId, surface: &Surface, at: &[(End, Point3)]) -> Option<Vec<Arc>> {
        let close = |(k, a): (usize, &(End, Point3))| {
            at[..k].iter().any(|b| a.1.distance(b.1) <= 10.0 * NEAR)
        };
        if !at.len().is_multiple_of(2) || at.iter().enumerate().any(close) {
            return None;
        }
        let inward: Option<Vec<Vector3>> =
            at.iter().map(|a| self.inward(f, surface, a.1)).collect();
        let inward = inward?;
        let mut used = vec![false; at.len()];
        let mut out = Vec::new();
        for k in 0..at.len() {
            if used[k] {
                continue;
            }
            used[k] = true;
            let (mut p, mut way) = (at[k].1, inward[k]);
            let mut points = vec![p];
            let mut step = 1e-5;
            let end = loop {
                if points.len() > STEPS || step < NEAR {
                    return None;
                }
                let ends = |j: &usize| {
                    let d = at[*j].1 - p;
                    let l = d.length();
                    *j != k && l <= 2.0 * step && way.dot(d) >= STRAIGHT * l
                };
                let near = (0..at.len()).filter(ends);
                let from = |j: &usize| at[*j].1.distance(p);
                if let Some(j) = near.min_by(|a, b| from(a).total_cmp(&from(b)))
                    && inward[j].dot(way) <= -STRAIGHT
                {
                    break j;
                }
                let on = self.onto(f, surface, p + way * step);
                let next = on.and_then(|q| Some((q, self.along(f, q, way)?)));
                match next {
                    Some((q, w))
                        if w.dot(way) >= STRAIGHT && way.dot(q - p) >= STRAIGHT * p.distance(q) =>
                    {
                        points.push(q);
                        (p, way) = (q, w);
                        step *= 1.5;
                    }
                    _ => step /= 2.0,
                }
            };
            if std::mem::replace(&mut used[end], true) {
                return None;
            }
            points.push(at[end].1);
            out.push(Arc {
                ends: [at[k].0, at[end].0],
                points,
            });
        }
        Some(out)
    }

    /// The way the plane runs along face `f` at `p`, nearest to `like`.
    fn along(&self, f: FaceId, p: Point3, like: Vector3) -> Option<Vector3> {
        let across = self.u.cross(self.outward(f, p)?);
        if across.length() <= LEANING {
            return None;
        }
        let way = across.normalize()?.get();
        Some(if way.dot(like) < 0.0 { -way } else { way })
    }

    /// The way into face `f` along the plane from `p` on its outline.
    fn inward(&self, f: FaceId, surface: &Surface, p: Point3) -> Option<Vector3> {
        let way = self.along(f, p, self.u)?;
        let inside = |w: Vector3| {
            let (u, v) = surface.project(p + w).param;
            match point_in_face(self.body, f, Point2::new(u, v)) {
                Ok(Place::Inside) => Some(true),
                Ok(Place::Outside) => Some(false),
                _ => None,
            }
        };
        [1e-5, 5e-5, 2e-4]
            .into_iter()
            .find_map(|h| match [inside(way * h), inside(way * -h)] {
                [Some(true), Some(false)] => Some(way),
                [Some(false), Some(true)] => Some(-way),
                _ => None,
            })
    }

    /// The point of face `f` in the plane near `p`, itself in the plane.
    fn onto(&self, f: FaceId, surface: &Surface, mut p: Point3) -> Option<Point3> {
        for _ in 0..40 {
            let on = surface.project(p);
            let (u, v) = on.param;
            if on.distance <= 0.1 * NEAR {
                let here = point_in_face(self.body, f, Point2::new(u, v));
                return matches!(here, Ok(Place::Inside | Place::OnEdge(_))).then_some(p);
            }
            // Straight at the surface as it lies there, in the plane: along
            // its normal alone, a surface that nearly lies in the plane
            // takes thousands of steps.
            let n = surface.normal(u, v)?.get();
            let flat = n - self.u * n.dot(self.u);
            let long = flat.dot(flat);
            if long <= LEANING * LEANING {
                return None;
            }
            p = p - flat * ((p - on.point).dot(n) / long);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mfg::corners::Cut;
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::Rigid;
    use ryukei::intersect::face_box;
    use ryukei::name::OpKey;
    use ryukei::primitive::{block, frustum};
    use ryukei::work::Work;
    use ryukei_testkit::Lcg;
    use ryukei_testkit::boolean_bytes::{Case, boolean_case, general_case};
    use ryukei_testkit::sweep_bytes::sweep;

    /// A plate with openings through it that lean, one square and one coned.
    fn plate(g: &mut Lcg) -> Option<Body> {
        let still = Rigid::IDENTITY;
        let (plate, _) = block(OpKey(1), 0.04, 0.03, 0.01, &still).ok()?;
        let (w, d) = (g.next_f64(2e-3, 9e-3), g.next_f64(2e-3, 9e-3));
        let (square, _) = block(OpKey(2), w, d, 0.05, &still).ok()?;
        let (coned, _) = frustum(OpKey(3), 1e-3, w, 0.05, &still).ok()?;
        let mut at = |x: f64| {
            let way = Vector3::new(g.next_f64(-1.0, 1.0), g.next_f64(-1.0, 1.0), 0.1);
            let lean = Rigid::rotation(way.normalize().unwrap(), g.next_f64(0.0, 0.3));
            Rigid::translation(Vector3::new(x, 0.012, -0.02)).then_after(&lean)
        };
        let tools = [(&square, 0.008), (&coned, 0.028)].map(|(body, x)| (body, at(x)));
        let tools: Vec<Tool> = (1u128..)
            .zip(tools)
            .map(|(k, (body, place))| Tool {
                key: ToolKey(k),
                body,
                place,
            })
            .collect();
        Some(
            boolean(OpKey(9), BooleanOp::Subtract, &plate, &tools)
                .ok()?
                .0,
        )
    }

    /// What the trace says of every edge that crosses planes across seeded
    /// bodies, against the body really cut there: never the other thing.
    fn held(seeds: std::ops::Range<u64>) -> [usize; 3] {
        let mut counts = [0; 3];
        for seed in seeds {
            let mut g = Lcg::new(0x72_0000 + seed);
            let bytes: Vec<u8> = (0..256).map(|_| (g.next_u64() >> 24) as u8).collect();
            let made = |c: Case| Some(boolean(OpKey(9), c.op, &c.target, &c.tools()).ok()?.0);
            let body = match seed % 4 {
                0 => boolean_case(&bytes).and_then(made),
                1 => general_case(&bytes).and_then(made),
                2 => plate(&mut g),
                _ => sweep(&bytes).map(|(b, _)| b),
            };
            let Some(body) = body.filter(|b| b.faces().count() > 3) else {
                continue;
            };
            let all = body.faces().map(|f| face_box(&body, f));
            let all = all.reduce(|a, b| a.union(&b)).unwrap();
            for k in 0..3 {
                let [x, y, z] = [0; 3].map(|_| g.next_f64(0.0, 1.0));
                let d = all.max() - all.min();
                let on = all.min() + Vector3::new(d.x * x, d.y * y, d.z * z);
                let way = match k {
                    0 => Vector3::new(0.0, 0.0, 1.0),
                    1 => Vector3::new(1.0, 0.0, 0.0),
                    _ => Vector3::new(x - 0.5, y - 0.5, z),
                };
                let axis = way.normalize().unwrap();
                let mut rings = Rings::new(&body, on, axis.get());
                let mut cut = Cut::at(axis, on);
                let _ = cut.make(&body, &Work::unlimited());
                for e in body.edges() {
                    let loose = body.edge(e).unwrap().tolerance.get();
                    for p in rings.crossing(e).unwrap_or_default() {
                        match (rings.round_edge(e, p, loose), cut.inner(p)) {
                            (Some(a), Some(b)) => {
                                assert_eq!(a, b, "seed {seed}, plane {k}, at {p:?}");
                                counts[usize::from(a)] += 1;
                            }
                            (None, Some(_)) => counts[2] += 1,
                            _ => {}
                        }
                    }
                }
            }
        }
        counts
    }

    /// The trace answers for nearly every edge, and always as the cut does.
    #[test]
    fn the_trace_says_what_the_cut_says() {
        let seeds = if cfg!(debug_assertions) { 60 } else { 1200 };
        use rayon::prelude::*;
        let each: Vec<[usize; 3]> = (0..seeds / 20)
            .into_par_iter()
            .map(|k| held(k * 20..(k + 1) * 20))
            .collect();
        let sum = |i: usize| each.iter().map(|c| c[i]).sum::<usize>();
        let [out, round, unsure] = [sum(0), sum(1), sum(2)];
        println!("out {out}, round open space {round}, not said {unsure}");
        assert!(out > 100 && round > 10, "{out} {round}");
        assert!(4 * unsure < out + round, "{unsure} of {out} and {round}");
    }
}

pub(super) static WHY: std::sync::Mutex<BTreeMap<String, usize>> = std::sync::Mutex::new(BTreeMap::new());
pub(super) fn why(s: String) { *WHY.lock().unwrap().entry(s).or_default() += 1; }
