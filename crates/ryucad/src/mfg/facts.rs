//! What the hole rules are told of a part, measured on its finished
//! bodies. A hole feature's depth is from where it was placed, and a
//! later cut may have taken its top away, so its wall is measured as it
//! is left. A round hole no feature made (an import's, a sketched
//! circle's) is found by its wall: inward cylinders on one axis that go
//! all the way round.

use crate::doc::id::Id;
use crate::error::Result;
use crate::holes::Row;
use crate::rebuild::Built;
use crate::session::Session;
use crate::solid::Solids;
use ryu_session::job::Job;
use ryukei::geom::{Curve, Point3, Rigid, Surface, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::interval::Interval;
use ryukei::measure::{Entity, ExtentOptions, extent_with};
use ryukei::tol::LINEAR_RESOLUTION;
use ryukei::topo::{BodyKind, FaceId, FinId, Sense, VertexId};
use ryukei::work::Work;
use ryumfg::{Hole, Holes, Plain, Thread, Unsure};
use std::collections::{BTreeMap, BTreeSet};

/// How far apart two walls of one hole may lie, in place and in radius,
/// metres: a file's rounding, far below any drill's.
const SAME: f64 = 1e-7;

/// The most two such walls' unit axes may differ.
const ALONG: f64 = 1e-9;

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

/// An inward cylinder face.
struct Wall {
    face: FaceId,
    name: String,
    origin: Point3,
    axis: UnitVector3,
    radius: f64,
}

/// Walls that touch, on one axis.
struct Bore {
    walls: Vec<Wall>,
    /// Along its first wall's axis, from the model's origin.
    span: [Interval; 2],
}

impl Wall {
    /// How far along its axis `p` is.
    fn along(&self, p: Point3) -> f64 {
        (p - Point3::ORIGIN).dot(self.axis.get())
    }

    /// The point of its axis that `t` along it is.
    fn at(&self, t: f64) -> Point3 {
        self.origin + self.axis.get() * (t - self.along(self.origin))
    }

    fn coaxial(&self, o: &Wall) -> bool {
        let (d, u) = (o.origin - self.origin, self.axis.get());
        (self.radius - o.radius).abs() <= SAME
            && u.cross(o.axis.get()).length() <= ALONG
            && (d - u * d.dot(u)).length() <= SAME
    }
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
        for walls in self.touching(&taken) {
            self.job.check()?;
            let faces: Vec<FaceId> = walls.iter().map(|w| w.face).collect();
            let unsure = |why: &str| Unsure {
                reason: why.into(),
                features: self.features(&walls, solid),
                members: self.names(&walls),
                at: Some(array(walls[0].at(walls[0].along(self.middle(&faces))))),
                whole: false,
            };
            match self.round(&faces, &walls[0]) {
                Round::Closed => {}
                // Half a turn or less is a rounded corner, or a slot's end.
                Round::Open(turn) => {
                    let slack = 4.0 * SAME / walls[0].radius;
                    if turn > core::f64::consts::PI + slack {
                        out.unsure.push(unsure(
                            "a round wall is cut open along its length, so it may be a hole or not",
                        ));
                    }
                    continue;
                }
            }
            match self.span(&faces, walls[0].axis)? {
                Some(span) => bores.push(Bore { walls, span }),
                None => out.unsure.push(unsure("its wall can't be measured")),
            }
        }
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

    /// Inward cylinder faces not in `taken`, joined where they touch on
    /// one axis, in the body's face order.
    fn touching(&self, taken: &BTreeSet<&str>) -> Vec<Vec<Wall>> {
        let body = &self.b.body;
        let mut left: BTreeMap<usize, Wall> = BTreeMap::new();
        let mut index: BTreeMap<FaceId, usize> = BTreeMap::new();
        for (i, f) in body.faces().enumerate() {
            let face = body.face(f).expect("a face of the body");
            let name = face.name.to_string();
            // A cylinder's own normal points away from its axis: a face
            // of the same sense is a stud.
            if face.sense == Sense::Forward || taken.contains(name.as_str()) {
                continue;
            }
            let surface = body.surface(face.surface);
            let (Some(Surface::Cylinder(k)), Some(frame)) =
                (surface, surface.and_then(Surface::frame))
            else {
                continue;
            };
            index.insert(f, i);
            left.insert(
                i,
                Wall {
                    face: f,
                    name,
                    origin: frame.origin(),
                    axis: frame.z(),
                    radius: k.radius(),
                },
            );
        }
        let mut out = Vec::new();
        while let Some((_, first)) = left.pop_first() {
            let mut group = vec![first];
            let mut next = 0;
            while next < group.len() {
                for f in crate::holes::neighbours(body, group[next].face) {
                    let Some(i) = index.get(&f) else { continue };
                    if left.get(i).is_some_and(|w| group[0].coaxial(w)) {
                        group.extend(left.remove(i));
                    }
                }
                next += 1;
            }
            out.push(group);
        }
        out
    }

    /// Whether `faces`, on the cylinder of `on`, go all the way round: a
    /// circuit of their outline does. Else how far round they go.
    fn round(&self, faces: &[FaceId], on: &Wall) -> Round {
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
        let mut open: f64 = 0.0;
        while let Some(mut fins) = outline.first_entry() {
            let mut next = fins.get_mut().pop();
            if fins.get().is_empty() {
                fins.remove();
            }
            let (mut t, mut lo, mut hi) = (0.0, 0.0f64, 0.0f64);
            while let Some(fin) = next {
                for d in self.swept(fin, on) {
                    t += d;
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
            if t.abs() > core::f64::consts::PI {
                return Round::Closed;
            }
            open = open.max(hi - lo);
        }
        Round::Open(open)
    }

    /// The turns about `on`'s axis a fin's edge makes, step by step. Every
    /// step is far below half a turn, so their sum is the whole angle.
    fn swept(&self, fin: FinId, on: &Wall) -> Vec<f64> {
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
        let u = on.axis.get();
        let from = |i: usize| -> Vector3 {
            let k = if sense == Sense::Forward { i } else { n - i };
            let d = curve.point(t0 + (t1 - t0) * (k as f64 / n as f64)) - on.origin;
            d - u * d.dot(u)
        };
        (0..n)
            .map(|i| {
                let (a, b) = (from(i), from(i + 1));
                ryukei::math::atan2(a.cross(b).dot(u), a.dot(b))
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

enum Round {
    Closed,
    /// Radians, the most any circuit of the outline spans.
    Open(f64),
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
