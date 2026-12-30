//! What the hole rules are told of a part, measured on its finished
//! bodies. A hole feature's depth is from where it was placed, and a
//! later cut may have taken its top away, so its wall is measured as it
//! is left. A round hole no feature made (an import's, a sketched
//! circle's) is found by its wall: inward cylinders on one axis that go
//! all the way round.

use crate::doc::id::Id;
use crate::error::Result;
use crate::holes::Row;
use crate::mfg::walls::{self, Fitted, Kind, SAME, Wall};
use crate::rebuild::Built;
use crate::session::Session;
use crate::solid::Solids;
use ryu_session::job::Job;
use ryukei::geom::{Curve, Point3, Rigid, Surface, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::interval::Interval;
use ryukei::measure::{Entity, ExtentOptions, extent_with};
use ryukei::mesh::MeshParams;
use ryukei::tol::LINEAR_RESOLUTION;
use ryukei::topo::{BodyKind, FaceId, FinId, Sense, VertexId};
use ryukei::work::Work;
use ryumfg::{Hole, Holes, Passed, Plain, Thread, Unsure};
use std::collections::{BTreeMap, BTreeSet};

/// The holes of `part` as `s` has it (a session at the revision asked).
/// It stops when the request is cancelled.
pub fn holes(s: &mut Session, part: &Id) -> Result<Holes> {
    let job = s.job().clone();
    let listed = crate::holes::list(s, part, None)?;
    let p = s.project().part(part)?.clone();
    let solids = Solids::of(&p);
    let result = s.rebuilt(part)?.clone();
    let founders = crate::field::founders(&p);
    let mut out = Holes::default();
    let whole = |reason: String, features: Vec<String>| Unsure {
        reason,
        features,
        members: Vec::new(),
        at: None,
        whole: true,
    };
    for (f, _) in crate::field::bodies(&founders, &result) {
        let why = "field bodies aren't judged".to_owned();
        out.unsure.push(whole(why, vec![f.to_string()]));
    }
    let shown = result.shown(&solids);
    if shown.is_empty() && founders.is_empty() {
        out.unsure
            .push(whole("the part has no solid".into(), Vec::new()));
    }
    for solid in shown {
        job.check()?;
        // Half a part is never judged.
        let failing = crate::missing::of_solid(s, part, solid.solid)?;
        let built = solid.state.map(|(_, b)| b);
        if !failing.is_empty() || built.is_none() {
            let mut features: Vec<String> = failing
                .iter()
                .map(|((p, _, f), _)| match f {
                    Some(f) if p == part => f.to_string(),
                    Some(f) => format!("{p}/{f}"),
                    None => p.to_string(),
                })
                .collect();
            features.dedup();
            let why = match features.as_slice() {
                [] => format!("{} didn't build", solid.solid),
                [one] => format!("feature {one} failed, so {} isn't whole", solid.solid),
                _ => format!(
                    "features {} failed, so {} isn't whole",
                    features.join(", "),
                    solid.solid
                ),
            };
            out.unsure.push(whole(why, features));
            continue;
        }
        let b = built.expect("checked above");
        if b.body.kind() == BodyKind::Sheet {
            let why = "a sheet body has no inside, so its holes aren't judged".to_owned();
            out.unsure.push(whole(why, vec![solid.solid.to_string()]));
            continue;
        }
        let rows: Vec<&Row> = listed
            .rows
            .iter()
            .filter(|r| r.solid == *solid.solid)
            .collect();
        let body = At {
            b,
            job: &job,
            prefix: format!("{part}/{}", solid.solid),
        };
        body.featured(&rows, &mut out)?;
        body.found(&rows, solid.solid, &mut out)?;
    }
    Ok(out)
}

/// One solid.
struct At<'a> {
    b: &'a Built,
    job: &'a Job,
    /// Its faces' references begin with it.
    prefix: String,
}

/// Walls that touch, on one axis.
struct Bore {
    walls: Vec<Wall>,
    /// Along its first wall's axis, from the model's origin.
    span: [Interval; 2],
}

impl At<'_> {
    /// Each hole its features made, on the wall that is left of it.
    fn featured(&self, rows: &[&Row], out: &mut Holes) -> Result<()> {
        let faces: BTreeMap<String, FaceId> = self
            .b
            .body
            .faces()
            .filter_map(|f| Some((self.b.body.face(f)?.name.to_string(), f)))
            .collect();
        for r in rows {
            self.job.check()?;
            let (features, members) = (vec![r.feature.to_string()], vec![r.reference.clone()]);
            let walls: Vec<FaceId> = ["wall", "drill_wall"]
                .iter()
                .filter_map(|s| r.faces.get(*s))
                .flatten()
                .filter_map(|n| faces.get(n).copied())
                .collect();
            let axis = r.axis.normalize();
            let span = match axis {
                Some(a) if !walls.is_empty() => self.span(&walls, a)?,
                _ => None,
            };
            let (Some(axis), Some([lo, hi])) = (axis, span) else {
                let why = match walls.is_empty() {
                    true => "none of the drilled wall is left",
                    false => "its wall can't be measured",
                };
                out.unsure.push(Unsure {
                    reason: why.into(),
                    features,
                    members,
                    at: Some(array(r.position)),
                    whole: false,
                });
                continue;
            };
            let mouth = (r.position - Point3::ORIGIN).dot(axis.get());
            let on = |t: f64| r.position + axis.get() * (t - mouth);
            let thread = match &r.sizes.thread {
                None => Thread::None,
                Some(t) => match (&t.major, t.taper) {
                    (Some(major), None) => {
                        // To its depth, or the whole wall; never past it.
                        let end = r.depth.2.map_or(f64::INFINITY, |d| mouth + d);
                        let to = if end < hi.lo() {
                            Interval::point(end)
                        } else {
                            hi
                        };
                        // Just past the drill's point: material is a
                        // bottom.
                        let point = match r.depth {
                            (shoulder, tip, _) if tip.is_finite() => tip - shoulder,
                            _ => 0.0,
                        };
                        let past = on(hi.hi() + point.max(0.0) + 1e-5);
                        Thread::Known {
                            nominal: Interval::point(major.si),
                            length: positive(to - lo),
                            plain: match point_in_body(&self.b.body, past) {
                                Ok(Inclusion::Outside) => Plain::Through,
                                Ok(Inclusion::Inside) => Plain::Below(positive(hi - to)),
                                _ => Plain::Unsure,
                            },
                        }
                    }
                    _ => Thread::NotCovered,
                },
            };
            out.holes.push(Hole {
                features,
                members,
                at: array(on(mid(lo))),
                diameter: Interval::point(r.sizes.drill.si),
                depth: positive(hi - lo),
                doubt: None,
                thread,
            });
        }
        Ok(())
    }

    /// The round holes no feature of `rows` made.
    fn found(&self, rows: &[&Row], solid: &Id, out: &mut Holes) -> Result<()> {
        let taken: BTreeSet<&str> = rows
            .iter()
            .flat_map(|r| r.faces.values().flatten())
            .map(String::as_str)
            .collect();
        let mut bores = Vec::new();
        let mut open = Vec::new();
        for walls in self.touching(self.candidates(&taken, solid, out)?) {
            self.job.check()?;
            let faces: Vec<FaceId> = walls.iter().map(|w| w.face).collect();
            if !(walls[0].plain && self.trace(&faces, &walls[0]).closed) {
                open.push(walls);
                continue;
            }
            match self.span(&faces, walls[0].axis)? {
                Some(span) => bores.push(Bore { walls, span }),
                None => out
                    .unsure
                    .push(self.unsure(&walls, solid, "its wall can't be measured")),
            }
        }
        self.opened(open, &bores, solid, out)?;
        for (i, b) in bores.iter().enumerate() {
            let [lo, hi] = b.span;
            let own = positive(hi - lo);
            let reach = self.reach(&bores, i);
            out.holes.push(Hole {
                features: self.features(&b.walls, solid),
                members: self.names(&b.walls),
                at: array(b.walls[0].at(mid(lo))),
                diameter: Interval::point(2.0 * b.walls[0].radius),
                depth: own.hull(reach),
                doubt: (reach.hi() > own.hi() + LINEAR_RESOLUTION).then_some(
                    "holes of one size line up with a gap between them: they may be one drilling or several",
                ),
                thread: Thread::Unknown,
            });
        }
        Ok(())
    }

    /// `walls` as something that can't be judged.
    fn unsure(&self, walls: &[Wall], solid: &Id, why: &str) -> Unsure {
        let faces: Vec<FaceId> = walls.iter().map(|w| w.face).collect();
        Unsure {
            reason: why.into(),
            features: self.features(walls, solid),
            members: self.names(walls),
            at: Some(array(walls[0].at(walls[0].along(self.middle(&faces))))),
            whole: false,
        }
    }

    /// The walls that don't go right round alone. Those on one axis are
    /// taken together: a bore cut open on two sides is two arcs, each less
    /// than half a turn. What fits in half a turn is a corner or a slot's
    /// end; the rest may be a hole.
    fn opened(
        &self,
        groups: Vec<Vec<Wall>>,
        bores: &[Bore],
        solid: &Id,
        out: &mut Holes,
    ) -> Result<()> {
        let mut left: Vec<Option<Vec<Wall>>> = groups.into_iter().map(Some).collect();
        for i in 0..left.len() {
            self.job.check()?;
            let Some(first) = left[i].take() else {
                continue;
            };
            let mut line = vec![first];
            let mut next = 0;
            while next < line.len() {
                for o in &mut left[i + 1..] {
                    if o.as_ref().is_some_and(|o| line[next][0].aligned(&o[0])) {
                        line.extend(o.take());
                    }
                }
                next += 1;
            }
            let beside = |l: &[Vec<Wall>]| {
                l.iter()
                    .any(|g| g[0].plain && bores.iter().any(|b| b.walls[0].coaxial(&g[0])))
            };
            if self.past_half(&line) || beside(&line) {
                let (curved, rest): (Vec<_>, Vec<_>) =
                    line.into_iter().partition(|g| self.blocked(g));
                for g in curved {
                    out.passed
                        .extend(self.names(&g).into_iter().map(|n| (n, Passed::Curved)));
                }
                line = rest;
                if self.past_half(&line) || beside(&line) {
                    let why = match line.iter().all(|g| g[0].plain) {
                        true => {
                            "a round wall is cut open along its length, so it may be a hole or not"
                        }
                        false => "a tapered or free-form wall may be a hole's, and isn't measured",
                    };
                    let walls: Vec<Wall> = line.into_iter().flatten().collect();
                    out.unsure.push(self.unsure(&walls, solid, why));
                    continue;
                }
            }
            for g in line {
                out.passed
                    .extend(self.names(&g).into_iter().map(|n| (n, Passed::HalfTurn)));
            }
        }
        Ok(())
    }

    /// Whether `line`, walls on one axis, don't fit in half a turn about
    /// it.
    fn past_half(&self, line: &[Vec<Wall>]) -> bool {
        let Some(on) = line.first().map(|g| &g[0]) else {
            return false;
        };
        let mut arcs = Vec::new();
        for g in line {
            let faces: Vec<FaceId> = g.iter().map(|w| w.face).collect();
            let t = self.trace(&faces, on);
            if t.closed {
                return true;
            }
            arcs.extend(t.arcs);
        }
        let slack = match line.iter().all(|g| g[0].plain) {
            true => 4.0 * SAME / on.radius,
            false => 1e-2,
        };
        walls::past_half(&arcs, slack)
    }

    /// Whether there is material between a plain wall and its axis
    /// wherever it is looked at: it is a curved slot's side, not a hole's.
    fn blocked(&self, group: &[Wall]) -> bool {
        let on = &group[0];
        if !on.plain {
            return false;
        }
        let faces: Vec<FaceId> = group.iter().map(|w| w.face).collect();
        let t = self.trace(&faces, on);
        let ([x, y], [lo, hi]) = (on.across(), t.along);
        let inside = |h: f64, d: Vector3, r: f64| {
            let p = on.at(h) + d * r;
            matches!(point_in_body(&self.b.body, p), Ok(Inclusion::Inside))
        };
        let mut seen = false;
        for [a, b] in t.arcs {
            for (i, j) in (1..8).flat_map(|i| (1..8).map(move |j| (i, j))) {
                let part = |a: f64, b: f64, n: i32| a + (b - a) * f64::from(n) / 8.0;
                let (sin, cos) = ryukei::math::sin_cos(part(a, b, i));
                let (h, d, r) = (part(lo, hi, j), x * cos + y * sin, on.radius);
                // Only where the wall itself is.
                if inside(h, d, r * 0.999) || !inside(h, d, r * 1.001) {
                    continue;
                }
                seen = true;
                if ![0.9, 0.7, 0.5, 0.3, 0.1]
                    .iter()
                    .any(|k| inside(h, d, r * k))
                {
                    return false;
                }
            }
        }
        seen
    }

    /// The inward curved faces that may be holes' walls, in the body's face
    /// order; why each other one isn't goes to `out`.
    fn candidates(&self, taken: &BTreeSet<&str>, solid: &Id, out: &mut Holes) -> Result<Vec<Wall>> {
        let body = &self.b.body;
        let mut walls = Vec::new();
        let mut free: Vec<(FaceId, String)> = Vec::new();
        let mut put = |face, name: String, k: Kind, out: &mut Holes| match k {
            Kind::Outward | Kind::Free => {}
            Kind::Passed(why) => out.passed.push((format!("{}/{name}", self.prefix), why)),
            Kind::Wall(origin, axis, radius, plain) => walls.push(Wall {
                face,
                name,
                origin,
                axis,
                radius,
                plain,
            }),
        };
        for f in body.faces() {
            let face = body.face(f).expect("a face of the body");
            let name = face.name.to_string();
            let surface = body.surface(face.surface).expect("a face has a surface");
            match walls::kind(surface, face.sense) {
                Kind::Outward => {}
                _ if taken.contains(name.as_str()) => {
                    put(f, name, Kind::Passed(Passed::Feature), out);
                }
                Kind::Free => free.push((f, name)),
                k => put(f, name, k, out),
            }
        }
        if !free.is_empty() {
            let seen = self.sampled()?;
            for (f, name) in free {
                let wall = |name| Wall {
                    face: f,
                    name,
                    origin: self.middle(&[f]),
                    axis: UnitVector3::Z,
                    radius: 0.0,
                    plain: false,
                };
                let why = match seen.get(&f).map(|s| walls::fitted(s)) {
                    Some(Fitted::Is(k)) => {
                        put(f, name, k, out);
                        continue;
                    }
                    Some(Fitted::Odd) => {
                        "a free-form wall goes most of the way round, so it may be a hole's"
                    }
                    None => "a free-form wall can't be measured, so it may be a hole's",
                };
                out.unsure.push(self.unsure(&[wall(name)], solid, why));
            }
        }
        // Fitted ones came last.
        walls.sort_by_key(|w| w.face);
        Ok(walls)
    }

    /// Points on each face with its outward normals there, from a coarse
    /// mesh; a face it can't mesh is left out.
    fn sampled(&self) -> Result<BTreeMap<FaceId, Vec<(Point3, Vector3)>>> {
        let body = &self.b.body;
        let work = crate::work::work(self.job);
        let mesh = match ryukei::mesh::tessellate_with(body, &MeshParams::new(1e-4, 0.1), &work) {
            Ok(m) => m,
            Err(e) => match crate::work::stopped(&e, self.job) {
                Some(e) => return Err(e),
                None => return Ok(BTreeMap::new()),
            },
        };
        let points = |r: &std::ops::Range<u32>| {
            mesh.corners[r.start as usize..r.end as usize]
                .iter()
                .map(|c| (mesh.positions[c.position as usize], c.normal.get()))
                .collect()
        };
        Ok(mesh
            .faces
            .iter()
            .map(|f| (f.face, points(&f.corners)))
            .collect())
    }

    /// `walls`, joined where cylinders touch on one axis.
    fn touching(&self, walls: Vec<Wall>) -> Vec<Vec<Wall>> {
        let index: BTreeMap<FaceId, usize> =
            walls.iter().enumerate().map(|(i, w)| (w.face, i)).collect();
        let mut left: BTreeMap<usize, Wall> = walls.into_iter().enumerate().collect();
        let mut out = Vec::new();
        while let Some((_, first)) = left.pop_first() {
            let mut group = vec![first];
            let mut next = 0;
            while next < group.len() && group[0].plain {
                for f in crate::holes::neighbours(&self.b.body, group[next].face) {
                    let Some(i) = index.get(&f) else { continue };
                    if left.get(i).is_some_and(|w| w.plain && group[0].coaxial(w)) {
                        group.extend(left.remove(i));
                    }
                }
                next += 1;
            }
            out.push(group);
        }
        out
    }

    /// How `faces` go round `on`'s axis: all the way when a circuit of
    /// their outline does.
    fn trace(&self, faces: &[FaceId], on: &Wall) -> Trace {
        let body = &self.b.body;
        let own: BTreeSet<FaceId> = faces.iter().copied().collect();
        let of = |fin: FinId| {
            body.fin(fin)
                .and_then(|x| body.loop_(x.loop_))
                .map(|l| l.face)
        };
        // The outline: edges with another face on their other side.
        let mut outline: BTreeMap<VertexId, Vec<FinId>> = BTreeMap::new();
        for &f in faces {
            for fin in body.face_loops(f).flat_map(|l| body.loop_fins(l)) {
                let inner = body.fin(fin).is_some_and(|x| {
                    body.edge_fins(x.edge)
                        .all(|g| of(g).is_some_and(|g| own.contains(&g)))
                });
                if let (false, Some(v)) = (inner, body.fin_start(fin)) {
                    outline.entry(v).or_default().push(fin);
                }
            }
        }
        let mut out = Trace {
            closed: false,
            arcs: Vec::new(),
            along: [f64::INFINITY, f64::NEG_INFINITY],
        };
        let ([x, y], u) = (on.across(), on.axis.get());
        while let Some(mut fins) = outline.first_entry() {
            let mut next = fins.get_mut().pop();
            if fins.get().is_empty() {
                fins.remove();
            }
            let (mut from, mut t, mut lo, mut hi) = (None, 0.0, 0.0f64, 0.0f64);
            while let Some(fin) = next {
                let points = self.points(fin);
                for p in &points {
                    let h = on.along(*p);
                    out.along = [out.along[0].min(h), out.along[1].max(h)];
                }
                let round: Vec<Vector3> = points
                    .iter()
                    .map(|p| {
                        let d = *p - on.origin;
                        d - u * d.dot(u)
                    })
                    .collect();
                if let (None, Some(d)) = (from, round.first()) {
                    from = Some(ryukei::math::atan2(d.dot(y), d.dot(x)));
                }
                // Every step is far below half a turn, so their sum is the
                // whole angle.
                for d in round.windows(2) {
                    t += ryukei::math::atan2(d[0].cross(d[1]).dot(u), d[0].dot(d[1]));
                    lo = lo.min(t);
                    hi = hi.max(t);
                }
                next = body.fin_end(fin).and_then(|v| {
                    let left = outline.get_mut(&v)?;
                    let fin = left.pop();
                    if left.is_empty() {
                        outline.remove(&v);
                    }
                    fin
                });
            }
            out.closed |= t.abs() > core::f64::consts::PI;
            if let Some(from) = from {
                out.arcs.push([from + lo, from + hi]);
            }
        }
        out
    }

    /// Points along a fin's edge, its way: a line's ends, or 65.
    fn points(&self, fin: FinId) -> Vec<Point3> {
        let body = &self.b.body;
        let Some((sense, edge)) = body
            .fin(fin)
            .and_then(|x| Some((x.sense, body.edge(x.edge)?)))
        else {
            return Vec::new();
        };
        let Some(curve) = body.curve(edge.curve) else {
            return Vec::new();
        };
        let n = if matches!(curve, Curve::Line(_)) {
            1
        } else {
            64
        };
        let [t0, t1] = edge.interval;
        (0..=n)
            .map(|i| {
                let k = if sense == Sense::Forward { i } else { n - i };
                curve.point(t0 + (t1 - t0) * (k as f64 / n as f64))
            })
            .collect()
    }

    /// Where `faces` begin and end along `axis`, from the model's origin,
    /// with their edges' tolerances; none when it can't be measured.
    fn span(&self, faces: &[FaceId], axis: UnitVector3) -> Result<Option<[Interval; 2]>> {
        let body = &self.b.body;
        let work = crate::work::work(self.job);
        if let Some(ends) = self.ends(faces, axis, &work) {
            return Ok(Some(ends));
        }
        let mut out: Option<[Interval; 2]> = None;
        for &f in faces {
            let at = (body, Entity::Face(f), &Rigid::IDENTITY);
            let e = match extent_with(at, axis, &ExtentOptions::default(), &work) {
                Ok(e) => e,
                Err(e) => match crate::work::stopped(&e, self.job) {
                    Some(e) => return Err(e),
                    None => return Ok(None),
                },
            };
            let loose = body
                .face_loops(f)
                .flat_map(|l| body.loop_fins(l))
                .filter_map(|x| Some(body.edge(body.fin(x)?.edge)?.tolerance.get()))
                .filter(|t| *t > LINEAR_RESOLUTION)
                .fold(0.0, f64::max);
            let within = |v: ryukei::measure::Value| {
                let r = v.bound() + loose;
                Interval::point(v.value()) + Interval::point(-r).hull(Interval::point(r))
            };
            let (lo, hi) = (within(e.min), within(e.max));
            out = Some(match out {
                None => [lo, hi],
                Some([a, b]) => [a.min(lo), b.max(hi)],
            });
        }
        Ok(out)
    }

    /// Where a cylinder's `faces` begin and end along its `axis` when edges
    /// with closed forms decide it. Their extremes lie on their edges, so
    /// a curve another cut left in the middle (it may part the wall in
    /// two), known only within a bound, says nothing of them once a box
    /// around it lies between. None when such a curve may reach an end.
    fn ends(&self, faces: &[FaceId], axis: UnitVector3, work: &Work) -> Option<[Interval; 2]> {
        let body = &self.b.body;
        for &f in faces {
            if !matches!(body.surface(body.face(f)?.surface)?, Surface::Cylinder(_)) {
                return None;
            }
        }
        let closed = ExtentOptions {
            closed_only: true,
            ..ExtentOptions::default()
        };
        let mut ends: Option<[Interval; 2]> = None;
        let mut between: Vec<Interval> = Vec::new();
        let fins = faces
            .iter()
            .flat_map(|f| body.face_loops(*f))
            .flat_map(|l| body.loop_fins(l));
        for fin in fins {
            let id = body.fin(fin)?.edge;
            let edge = body.edge(id)?;
            let t = edge.tolerance.get();
            let loose = if t > LINEAR_RESOLUTION { t } else { 0.0 };
            let at = (body, Entity::Edge(id), &Rigid::IDENTITY);
            if let Ok(e) = extent_with(at, axis, &closed, work) {
                let within = |v: ryukei::measure::Value| {
                    let r = v.bound() + loose;
                    Interval::point(v.value()) + Interval::point(-r).hull(Interval::point(r))
                };
                let (lo, hi) = (within(e.min), within(e.max));
                ends = Some(match ends {
                    None => [lo, hi],
                    Some([a, b]) => [a.min(lo), b.max(hi)],
                });
                continue;
            }
            let around = body.curve(edge.curve)?.bounds(edge.interval);
            let (a, b, u) = (around.min(), around.max(), axis.get());
            let along = [(a.x, b.x, u.x), (a.y, b.y, u.y), (a.z, b.z, u.z)]
                .into_iter()
                .map(|(lo, hi, u)| {
                    Interval::point(lo).hull(Interval::point(hi)) * Interval::point(u)
                })
                .fold(Interval::point(0.0), |s, x| s + x);
            between.push(along + Interval::point(-t).hull(Interval::point(t)));
        }
        let [lo, hi] = ends?;
        between
            .iter()
            .all(|x| x.lo() > lo.hi() && x.hi() < hi.lo())
            .then_some([lo, hi])
    }

    /// How deep a drill making `bores[i]` would have gone, had it made
    /// every bore of its size that lines up with nothing in between.
    fn reach(&self, bores: &[Bore], i: usize) -> Interval {
        let on = &bores[i].walls[0];
        // Each along this one's axis, whichever way its own points.
        let mut line: Vec<[Interval; 2]> = bores
            .iter()
            .filter(|b| on.coaxial(&b.walls[0]))
            .map(|b| match b.walls[0].axis.get().dot(on.axis.get()) > 0.0 {
                true => b.span,
                false => [-b.span[1], -b.span[0]],
            })
            .collect();
        line.sort_by(|a, b| a[0].lo().total_cmp(&b[0].lo()));
        let me = bores[i].span;
        let k = line.iter().position(|s| *s == me).unwrap_or(0);
        let open = |a: [Interval; 2], b: [Interval; 2]| {
            let (from, to) = (mid(a[1]), mid(b[0]));
            (1..10).all(|n| {
                let p = on.at(from + (to - from) * (f64::from(n) / 10.0));
                !matches!(point_in_body(&self.b.body, p), Ok(Inclusion::Inside))
            })
        };
        let (mut first, mut last) = (k, k);
        while first > 0 && open(line[first - 1], line[first]) {
            first -= 1;
        }
        while last + 1 < line.len() && open(line[last], line[last + 1]) {
            last += 1;
        }
        positive(line[last][1] - line[first][0])
    }

    fn names(&self, walls: &[Wall]) -> Vec<String> {
        walls
            .iter()
            .map(|w| format!("{}/{}", self.prefix, w.name))
            .collect()
    }

    /// The features whose faces they are; the solid's founder for one
    /// with no origin.
    fn features(&self, walls: &[Wall], solid: &Id) -> Vec<String> {
        let of = |w: &Wall| {
            let f = self.b.origins.get(&w.name)?.get("feature")?.as_str()?;
            Some(f.to_owned())
        };
        let all: BTreeSet<String> = walls
            .iter()
            .map(|w| of(w).unwrap_or_else(|| solid.to_string()))
            .collect();
        all.into_iter().collect()
    }

    /// The middle of the faces' corners.
    fn middle(&self, faces: &[FaceId]) -> Point3 {
        let body = &self.b.body;
        let points: Vec<Point3> = faces
            .iter()
            .flat_map(|f| body.face_loops(*f))
            .flat_map(|l| body.loop_fins(l))
            .filter_map(|x| Some(body.vertex(body.fin_start(x)?)?.point))
            .collect();
        let sum = points
            .iter()
            .fold(Vector3::ZERO, |s, p| s + (*p - Point3::ORIGIN));
        Point3::ORIGIN + sum * (1.0 / points.len().max(1) as f64)
    }
}

/// How some faces lie round an axis.
struct Trace {
    closed: bool,
    /// Radians from the axis's first direction across, one a circuit of
    /// the outline.
    arcs: Vec<[f64; 2]>,
    /// From the lowest to the highest of the outline.
    along: [f64; 2],
}

fn array(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// A length can't be below zero, whatever its bounds.
fn positive(x: Interval) -> Interval {
    x.max(Interval::point(0.0))
}

fn mid(x: Interval) -> f64 {
    (x.lo() + x.hi()) / 2.0
}
