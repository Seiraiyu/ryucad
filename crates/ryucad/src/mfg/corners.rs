//! A body's inner corners (ryumfg 1.B): its inner edges, sharp or rounded,
//! where three of them meet, and those that run round an opening right
//! through. A tool leaves its own radius along the inner edge it moves
//! beside, so each corner is told by the edges a tool could come along.

use crate::doc::id::Id;
use crate::error::Result;
use crate::holes::Row;
use crate::mfg::facts::{At, array, wall};
use crate::mfg::rings::Rings;
use crate::mfg::walls::{self, Kind, Wall};
use rayon::prelude::*;
use ryukei::geom::{Curve, Frame, Plane, Point3, Surface, UnitVector3, Vector3};
use ryukei::intersect::face_box;
use ryukei::interval::Interval;
use ryukei::measure::{BendRefusal, EdgeBend, edge_bend};
use ryukei::name::OpKey;
use ryukei::project::section_with;
use ryukei::tol::LINEAR_RESOLUTION;
use ryukei::topo::{Body, EdgeId, FaceId, FinId, Sense, VertexId};
use ryumfg::{Access, Corner, Corners, Holes, Passed, Spared, Unsure, Way};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

/// How far from a sharp edge's walls a tool with no width is held to run,
/// metres: past a file's rounding, and thinner than any gap a cutter fits.
const ASIDE: f64 = 2e-5;

/// Two directions along one line differ by no more than this.
const ALONG: f64 = 1e-9;

/// A straight inner edge: sharp, or rounded by a cylinder.
struct Inner {
    /// 0 for a sharp one.
    radius: f64,
    faces: Vec<FaceId>,
    edges: Vec<EdgeId>,
    /// The faces beside it.
    beside: BTreeSet<FaceId>,
    axis: UnitVector3,
    /// On the line a tool's middle runs along.
    on: Point3,
    /// From its middle on that line to the wall itself.
    wall: Vector3,
    /// Along the axis, from the model's origin.
    span: [f64; 2],
    /// How far off its edges may be.
    loose: f64,
    /// Its corners at either end.
    ends: [BTreeSet<VertexId>; 2],
}

impl Inner {
    fn along(&self, p: Point3) -> f64 {
        (p - Point3::ORIGIN).dot(self.axis.get())
    }

    /// The point at `h` along the axis on the tool's line.
    fn at(&self, h: f64) -> Point3 {
        self.on + self.axis.get() * (h - self.along(self.on))
    }

    /// Whether `o` is a piece of the same inner edge, on one line.
    fn runs_on(&self, o: &Inner) -> bool {
        let (u, d) = (self.axis.get(), o.on - self.on);
        (self.radius - o.radius).abs() <= walls::SAME
            && u.cross(o.axis.get()).length() <= ALONG
            && (d - u * d.dot(u)).length() <= walls::SAME
            && self.wall.dot(o.wall) > 0.0
    }
}

/// Where along a corner's line a tool has to reach, from and to, for its
/// pieces `spans`, and whether that is from each of its two ends. One that
/// gets in at `both` cuts some pieces from either side, and never has to
/// cross the air between the two lots: of the ways to share them out, the
/// one that needs the shortest reach. From one end it reaches the far end of
/// the last piece it cuts, over any air before it. Air is more than `least`.
fn reach(mut spans: Vec<[f64; 2]>, both: bool, least: f64) -> ([f64; 2], bool) {
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let lo = spans.first().map_or(0.0, |s| s[0]);
    let hi = spans.iter().map(|s| s[1]).fold(lo, f64::max);
    let mut best = ([lo, hi], false);
    let mut end = lo;
    for s in spans.iter().filter(|_| both) {
        if s[0] - end > least {
            let (near, far) = ([lo, end], [s[0], hi]);
            let longer = if near[1] - near[0] >= far[1] - far[0] {
                near
            } else {
                far
            };
            if longer[1] - longer[0] < best.0[1] - best.0[0] {
                best = (longer, true);
            }
        }
        end = end.max(s[1]);
    }
    best
}

/// Vertices joined into the places inner edges end at.
#[derive(Default)]
struct Joined(BTreeMap<VertexId, VertexId>);

impl Joined {
    fn root(&self, mut v: VertexId) -> VertexId {
        while let Some(&up) = self.0.get(&v).filter(|up| **up != v) {
            v = up;
        }
        v
    }

    fn join(&mut self, a: VertexId, b: VertexId) {
        let (a, b) = (self.root(a), self.root(b));
        self.0.insert(a.max(b), a.min(b));
    }
}

/// What ends at one such place.
#[derive(Default)]
struct Meet {
    /// Straight inner edges, by their whole run.
    straight: BTreeSet<usize>,
    /// Curved ones, and curved walls, that go on from it.
    curved: BTreeSet<Curved>,
    /// Edges whose bend can't be told.
    open: usize,
    vertices: BTreeSet<VertexId>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Curved {
    Edge(EdgeId),
    Face(FaceId),
}

/// What a solid's holes and corners took of its faces.
#[derive(Default)]
pub(super) struct Seen {
    /// Its holes' own.
    pub hole: BTreeSet<FaceId>,
    /// Those that may be a hole's.
    pub unsure: BTreeSet<FaceId>,
    /// Those that round a straight inner edge.
    pub round: BTreeSet<FaceId>,
}

impl At<'_> {
    /// The inner corners of this solid, whose hole rows are `rows` and
    /// whose holes are `holes`.
    pub(super) fn corners(
        &self,
        rows: &[&Row],
        holes: &Holes,
        solid: &Id,
        out: &mut Corners,
    ) -> Result<Seen> {
        let body = &self.b.body;
        let name = |f: FaceId| body.face(f).map(|f| f.name.to_string()).unwrap_or_default();
        // The holes' own walls, and every other wall that curves inwards.
        let mut drilled: BTreeSet<String> = rows
            .iter()
            .flat_map(|r| r.faces.values().flatten())
            .map(|n| format!("{}/{n}", self.prefix))
            .collect();
        drilled.extend(holes.holes.iter().flat_map(|h| h.members.iter().cloned()));
        let doubted: BTreeSet<&String> = holes.unsure.iter().flat_map(|u| &u.members).collect();
        let hollow: BTreeMap<&str, Passed> = holes
            .passed
            .iter()
            .filter(|(_, why)| !matches!(why, Passed::Feature | Passed::Flat))
            .map(|(n, why)| (n.as_str(), *why))
            .collect();
        let (mut seen, mut inward) = (Seen::default(), BTreeSet::new());
        for f in body.faces() {
            let n = format!("{}/{}", self.prefix, name(f));
            if drilled.contains(&n) {
                seen.hole.insert(f);
            } else if doubted.contains(&n) {
                seen.unsure.insert(f);
            } else if hollow.contains_key(n.as_str()) {
                inward.insert(f);
            }
        }
        for &f in seen.hole.union(&seen.unsure) {
            out.spared
                .push((format!("{}/{}", self.prefix, name(f)), Spared::Hole));
        }
        self.job.check()?;
        let edges: Vec<EdgeId> = body.edges().collect();
        let bends: BTreeMap<EdgeId, std::result::Result<EdgeBend, BendRefusal>> = edges
            .par_iter()
            .map(|&e| (e, edge_bend(body, e)))
            .collect::<Vec<_>>()
            .into_iter()
            .collect();
        self.job.check()?;

        let mut inner = self.rounded(&inward, &bends);
        let round: BTreeSet<FaceId> = inner.iter().flat_map(|i| i.faces.iter().copied()).collect();
        // Curved inner edges, and those that can't be told, by their ends.
        let (mut bent, mut open) = (Vec::new(), Vec::new());
        for (&e, bend) in &bends {
            let faces = sides(body, e);
            if faces
                .iter()
                .any(|f| seen.hole.contains(f) || seen.unsure.contains(f))
            {
                continue;
            }
            match bend {
                Ok(EdgeBend::Concave) => match self.sharp(e) {
                    Some(i) => inner.push(i),
                    None => bent.push(e),
                },
                Err(BendRefusal::Changes | BendRefusal::Uncertain | BendRefusal::NoPcurve) => {
                    open.push(e);
                }
                _ => {}
            }
        }

        // The places they end at.
        let mut joined = Joined::default();
        for v in inner.iter().flat_map(|i| &i.ends) {
            let mut v = v.iter();
            if let Some(&first) = v.next() {
                v.for_each(|&o| joined.join(first, o));
            }
        }
        let run = self.runs(&inner);
        let mut meets: BTreeMap<VertexId, Meet> = BTreeMap::new();
        for (k, i) in inner.iter().enumerate() {
            for v in i.ends.iter().flatten() {
                let m = meets.entry(joined.root(*v)).or_default();
                m.straight.insert(run[k]);
                m.vertices.insert(*v);
            }
        }
        // One that both starts and ends there is the corner's own.
        let mut leave = |ends: Vec<VertexId>, what: Option<Curved>| {
            let roots: BTreeSet<VertexId> = ends.into_iter().map(|v| joined.root(v)).collect();
            if roots.len() > 1 {
                for r in roots {
                    if let Some(m) = meets.get_mut(&r) {
                        match what {
                            Some(c) => _ = m.curved.insert(c),
                            None => m.open += 1,
                        }
                    }
                }
            }
        };
        let ends = |e: EdgeId| body.edge(e).map_or(Vec::new(), |e| vec![e.start, e.end]);
        for &e in &bent {
            leave(ends(e), Some(Curved::Edge(e)));
        }
        for &e in &open {
            leave(ends(e), None);
        }
        for &f in inward.difference(&round) {
            let side: Vec<EdgeId> = around(body, f).collect();
            let roots: Vec<[VertexId; 2]> = side
                .iter()
                .filter_map(|e| body.edge(*e))
                .map(|e| [joined.root(e.start), joined.root(e.end)])
                .collect();
            let all: BTreeSet<VertexId> = roots.iter().flatten().copied().collect();
            // It goes on from a place it has a whole side in.
            for [a, b] in roots {
                if a == b
                    && all.len() > 1
                    && let Some(m) = meets.get_mut(&a)
                {
                    m.curved.insert(Curved::Face(f));
                }
            }
        }

        let whole = |k: usize| -> Vec<&Inner> {
            inner
                .iter()
                .zip(&run)
                .filter(|(_, r)| **r == k)
                .map(|(i, _)| i)
                .collect()
        };
        let far = self.far();
        if !inner.is_empty() {
            self.skin();
        }
        let mut judged: BTreeSet<usize> = BTreeSet::new();
        let ways: Vec<Vec<Way>> = meets
            .values()
            .collect::<Vec<_>>()
            .into_par_iter()
            .map(|m| {
                let at = |k: &usize| self.way(&whole(*k), &m.vertices, solid, far);
                match m.straight.len() + m.curved.len() + m.open {
                    0..3 => Vec::new(),
                    _ if self.job.check().is_err() => Vec::new(),
                    _ => m.straight.iter().map(at).collect(),
                }
            })
            .collect();
        self.job.check()?;
        for (m, ways) in meets.values().zip(ways) {
            let n = m.straight.len() + m.curved.len();
            if n + m.open < 3 {
                continue;
            }
            judged.extend(&m.straight);
            if n < 3 {
                let why = "how an edge at an inner corner bends can't be told";
                out.unsure.push(doubt(ways, why));
                continue;
            }
            out.corners.push(Corner { ways });
        }

        // Those round an opening right through.
        let left: BTreeSet<usize> = run
            .iter()
            .copied()
            .filter(|k| !judged.contains(k))
            .collect();
        let left: Vec<(usize, Vec<&Inner>)> = left.into_iter().map(|k| (k, whole(k))).collect();
        let all: Vec<&Inner> = left.iter().flat_map(|(_, p)| p).copied().collect();
        let rings = self.openings(&left, &all, far)?;
        for ((_, pieces), ring) in left.iter().zip(rings) {
            let way = || self.way(pieces, &BTreeSet::new(), solid, far);
            if ring == Some(true) {
                out.corners.push(Corner { ways: vec![way()] });
            } else if ring.is_none() {
                let why = "whether an opening goes all round an inner edge can't be told";
                out.unsure.push(doubt(vec![way()], why));
            } else {
                out.spared
                    .extend(way().members.into_iter().map(|n| (n, Spared::Aside)));
            }
        }
        for &f in inward.difference(&round) {
            out.spared
                .push((format!("{}/{}", self.prefix, name(f)), Spared::Curved));
        }
        seen.round = round;
        Ok(seen)
    }

    /// How far a line has to go to leave the body for certain.
    fn far(&self) -> f64 {
        let body = &self.b.body;
        let all = body
            .faces()
            .map(|f| face_box(body, f))
            .reduce(|a, b| a.union(&b));
        all.map_or(0.0, |b| 2.0 * (b.max() - b.min()).length() + 1e-3)
    }

    /// The straight rounded inner edges among `inward`: cylinders of half a
    /// turn or less that run on smoothly into the wall on either side.
    fn rounded(
        &self,
        inward: &BTreeSet<FaceId>,
        bends: &BTreeMap<EdgeId, std::result::Result<EdgeBend, BendRefusal>>,
    ) -> Vec<Inner> {
        let body = &self.b.body;
        let cylinders: Vec<Wall> = inward
            .iter()
            .filter_map(|&f| {
                let face = body.face(f)?;
                // A cylinder is known without its span.
                match walls::kind(body.surface(face.surface)?, face.sense, || 0.0) {
                    Kind::Wall(r) if r.plain => Some(wall(f, face.name.to_string(), r)),
                    _ => None,
                }
            })
            .collect();
        let round = |g: Vec<Wall>| {
            let on = &g[0];
            let faces: Vec<FaceId> = g.iter().map(|w| w.face).collect();
            let t = self.trace(&faces, on);
            if t.closed || walls::past_half(&t.arcs, 4.0 * walls::SAME / on.radius) {
                return None;
            }
            // The arc's middle, then each edge's angle from it.
            let ([x, y], u) = (on.across(), on.axis.get());
            let turn = |a: f64| {
                let (sin, cos) = ryukei::math::sin_cos(a);
                x * cos + y * sin
            };
            let out: Vec<Vector3> = t.arcs.iter().flatten().map(|a| turn(*a)).collect();
            let sum = t
                .arcs
                .iter()
                .fold(Vector3::ZERO, |s, [a, b]| s + turn((a + b) / 2.0));
            let middle = sum.normalize()?.get();
            let left = u.cross(middle);
            let angle = |d: Vector3| ryukei::math::atan2(d.dot(left), d.dot(middle));
            let lo = out.iter().map(|d| angle(*d)).fold(f64::INFINITY, f64::min);
            let hi = out
                .iter()
                .map(|d| angle(*d))
                .fold(f64::NEG_INFINITY, f64::max);
            let mut one = Inner {
                radius: on.radius,
                faces: faces.clone(),
                edges: Vec::new(),
                beside: BTreeSet::new(),
                axis: on.axis,
                on: on.origin,
                wall: middle * on.radius,
                span: t.along,
                loose: 0.0,
                ends: Default::default(),
            };
            let halfway = (t.along[0] + t.along[1]) / 2.0;
            let mut smooth = [false; 2];
            for &f in &faces {
                for fin in body.face_loops(f).flat_map(|l| body.loop_fins(l)) {
                    let e = body.fin(fin)?.edge;
                    let edge = body.edge(e)?;
                    let others: Vec<FaceId> =
                        sides(body, e).into_iter().filter(|g| *g != f).collect();
                    if others.iter().all(|g| faces.contains(g)) {
                        continue;
                    }
                    one.loose = one.loose.max(edge.tolerance.get());
                    let p = [edge.start, edge.end].map(|v| body.vertex(v).map(|v| v.point));
                    let [a, b] = [p[0]?, p[1]?];
                    let level = |p: Point3| {
                        let d = p - on.origin;
                        angle(d - u * d.dot(u))
                    };
                    let slack = (edge.tolerance.get() + 1e-7) / on.radius + 1e-9;
                    let side = [lo, hi].iter().position(|k| {
                        (level(a) - k).abs() <= slack
                            && (level(b) - k).abs() <= slack
                            && (on.along(a) - on.along(b)).abs() > slack * on.radius
                    });
                    if let Some(k) = side {
                        if bends.get(&e) != Some(&Ok(EdgeBend::Smooth)) {
                            return None;
                        }
                        smooth[k] = true;
                        one.beside.extend(others);
                        continue;
                    }
                    let up = usize::from((on.along(a) + on.along(b)) / 2.0 > halfway);
                    one.ends[up].extend([edge.start, edge.end]);
                }
            }
            smooth.iter().all(|s| *s).then_some(one)
        };
        self.touching(cylinders)
            .into_iter()
            .filter_map(round)
            .collect()
    }

    /// The concave edge `e` as a sharp inner edge, when it is straight.
    fn sharp(&self, e: EdgeId) -> Option<Inner> {
        let body = &self.b.body;
        let edge = body.edge(e)?;
        let fins: Vec<FinId> = body.edge_fins(e).collect();
        let points = self.points(fins[0]);
        let [a, b] = [edge.start, edge.end].map(|v| body.vertex(v).map(|v| v.point));
        let (a, b) = (a?, b?);
        let axis = (b - a).normalize()?;
        let u = axis.get();
        let off = |p: &Point3| {
            let d = *p - a;
            (d - u * d.dot(u)).length()
        };
        let straight = matches!(body.curve(edge.curve)?, Curve::Line(_))
            || points.iter().all(|p| off(p) <= walls::SAME);
        if !straight {
            return None;
        }
        // Away from both walls.
        let t = (edge.interval[0] + edge.interval[1]) / 2.0;
        let mut away = Vector3::ZERO;
        for f in &fins {
            let face = body.face(body.loop_(body.fin(*f)?.loop_)?.face)?;
            let uv = body.fin_uv(*f, t)?;
            let n = body.surface(face.surface)?.normal(uv.x, uv.y)?.get();
            away += if face.sense == Sense::Forward { n } else { -n };
        }
        let away = (away - u * away.dot(u)).normalize()?.get() * ASIDE;
        let along = |p: Point3| (p - Point3::ORIGIN).dot(u);
        Some(Inner {
            radius: 0.0,
            faces: Vec::new(),
            edges: vec![e],
            beside: sides(body, e).into_iter().collect(),
            axis,
            on: a + away,
            wall: -away,
            span: [along(a), along(b)],
            loose: edge.tolerance.get(),
            ends: [BTreeSet::from([edge.start]), BTreeSet::from([edge.end])],
        })
    }

    /// Which whole run each piece of `inner` is part of: pieces on one line
    /// with nothing in the way between them are one, cut by a step.
    fn runs(&self, inner: &[Inner]) -> Vec<usize> {
        let mut run: Vec<usize> = (0..inner.len()).collect();
        for k in 0..inner.len() {
            for o in 0..k {
                if run[o] == run[k] || !inner[o].runs_on(&inner[k]) {
                    continue;
                }
                let middle = |i: &Inner| i.at((i.span[0] + i.span[1]) / 2.0);
                let to = middle(&inner[k]);
                let to = inner[o].at(inner[o].along(to));
                if self.sight(middle(&inner[o]), to) == Some(true) {
                    let (a, b) = (run[o].min(run[k]), run[o].max(run[k]));
                    run.iter_mut().filter(|r| **r == b).for_each(|r| *r = a);
                }
            }
        }
        run
    }

    /// One inner edge, all its pieces, as a way into the corner whose
    /// vertices are `at`.
    fn way(&self, pieces: &[&Inner], at: &BTreeSet<VertexId>, solid: &Id, far: f64) -> Way {
        let body = &self.b.body;
        let on = pieces[0];
        // Every piece's span along the first one's axis, and a floor's
        // fillet, which is part of the depth.
        let mut spans: Vec<[f64; 2]> = pieces
            .iter()
            .map(|i| {
                let [a, b] = i.span.map(|h| on.along(i.at(h)));
                [a.min(b), a.max(b)]
            })
            .collect();
        for h in at.iter().filter_map(|v| body.vertex(*v)) {
            let h = on.along(h.point);
            let off = |s: &[f64; 2]| (s[0] - h).max(h - s[1]);
            let nearest = spans.iter_mut().min_by(|a, b| off(a).total_cmp(&off(b)));
            if let Some(s) = nearest {
                *s = [s[0].min(h), s[1].max(h)];
            }
        }
        let middle = on.at((on.span[0] + on.span[1]) / 2.0);
        let u = on.axis.get();
        let sights = [1.0, -1.0].map(|s| self.sight(middle, middle + u * (s * far)));
        let access = match sights {
            s if s.contains(&Some(true)) => Access::Open,
            [Some(false), Some(false)] => Access::Closed,
            _ => Access::Unsure,
        };
        let loose = pieces.iter().map(|i| i.loose).fold(0.0, f64::max);
        let loose = 2.0
            * if loose > LINEAR_RESOLUTION {
                loose
            } else {
                0.0
            };
        let both = sights == [Some(true); 2];
        let (reach, each_side) = reach(spans, both, walls::SAME + loose);
        let depth = Interval::point(reach[1]) - Interval::point(reach[0]);
        let depth = depth + Interval::point(-loose).hull(Interval::point(loose));
        let mut members = BTreeSet::new();
        let mut faces: BTreeSet<FaceId> = BTreeSet::new();
        for i in pieces {
            faces.extend(i.faces.iter().chain(&i.beside));
            let named = i.faces.iter().filter_map(|f| body.face(*f)).map(|f| f.name);
            let named = named.chain(i.edges.iter().filter_map(|e| body.edge(*e)).map(|e| e.name));
            members.extend(named.map(|n| format!("{}/{n}", self.prefix)));
        }
        Way {
            features: self.whose(faces, solid),
            members: members.into_iter().collect(),
            at: array(middle + on.wall),
            radius: Interval::point(on.radius),
            depth: depth.max(Interval::point(0.0)),
            each_side,
            access,
        }
    }

    /// The heights at which no line sideways leaves the body, of the few
    /// asked: a closed ring of walls may go round `i` there.
    fn shut<'h>(&self, i: &Inner, far: f64, levels: impl Iterator<Item = &'h f64>) -> Vec<f64> {
        let u = i.axis.get();
        let side = i.wall.normalize().map_or(Vector3::ZERO, |w| w.get());
        let up = u.cross(side);
        let escapes = |from: Point3| {
            // Straight away from the wall first, then to either side.
            (0..24).any(|n| {
                let turn = f64::from(if n % 2 == 0 { n / 2 } else { -(n + 1) / 2 });
                let (sin, cos) = ryukei::math::sin_cos(TAU * (0.5 + (turn + 0.31) / 24.0));
                self.sight(from, from + (side * cos + up * sin) * far) == Some(true)
            })
        };
        let shut = levels.filter(|h| !escapes(i.at(**h)));
        shut.copied().collect()
    }

    /// For each run, whether a closed ring of walls goes round one of its
    /// pieces, `all` in turn, at any height. None when that can't be told.
    /// The first heights are asked at first, and more only of the runs that
    /// are still open.
    fn openings(
        &self,
        runs: &[(usize, Vec<&Inner>)],
        all: &[&Inner],
        far: f64,
    ) -> Result<Vec<Option<bool>>> {
        let mut out = vec![Some(false); runs.len()];
        let of: Vec<usize> = (runs.iter().enumerate())
            .flat_map(|(r, (_, p))| p.iter().map(move |_| r))
            .collect();
        let looks = self.levels(all);
        let (mut cuts, mut dear) = (Vec::new(), false);
        let most = looks.iter().map(|l| l.at.len()).max().unwrap_or(0);
        let mut from = 0;
        while from < most {
            let to = from.max(FIRST) * 2;
            let shut: Vec<Vec<f64>> = all
                .par_iter()
                .zip(&looks)
                .zip(&of)
                .map(|((i, l), r)| {
                    let next = l.at.iter().skip(from).take(to - from);
                    match out[*r] == Some(true) || self.job.check().is_err() {
                        true => Vec::new(),
                        false => self.shut(i, far, next),
                    }
                })
                .collect();
            self.job.check()?;
            self.enclosed(runs, &shut, &mut out, &mut cuts, &mut dear)?;
            from = to;
        }
        for (l, r) in looks.iter().zip(of) {
            if !l.whole && out[r] == Some(false) {
                out[r] = None;
            }
        }
        Ok(out)
    }

    /// The heights along `u` at which an outline of the body cut across it
    /// can open, close, part or join: its corners', and where its edges and
    /// round faces turn back. In order.
    fn turns(&self, u: Vector3) -> Vec<f64> {
        let body = &self.b.body;
        let along = |p: Point3| (p - Point3::ORIGIN).dot(u);
        let mut out: Vec<f64> = (body.vertices())
            .filter_map(|v| body.vertex(v))
            .map(|v| along(v.point))
            .collect();
        for e in body.edges().filter_map(|e| body.edge(e)) {
            let Some(curve) = body.curve(e.curve) else {
                continue;
            };
            let [a, b] = e.interval;
            match curve {
                Curve::Line(_) => {}
                Curve::Circle(_) | Curve::Ellipse(_) => {
                    // The two places it turns at, half a turn apart.
                    let [x, y] = [0.0, TAU / 4.0].map(|t| along(curve.eval(t).point));
                    let o =
                        (along(curve.eval(0.0).point) + along(curve.eval(TAU / 2.0).point)) / 2.0;
                    let t = ryukei::math::atan2(y - o, x - o);
                    for t in [t, t + TAU / 2.0] {
                        let t = a + (t - a).rem_euclid(TAU);
                        if t < b {
                            out.push(along(curve.eval(t).point));
                        }
                    }
                }
                _ => {
                    let at = |k: f64| along(curve.eval(a + (b - a) * k / STEPS).point);
                    let mut k = 1.0;
                    while k < STEPS {
                        let [p, q, r] = [k - 1.0, k, k + 1.0].map(at);
                        if (q - p) * (r - q) <= 0.0 {
                            out.push(q);
                        }
                        k += 1.0;
                    }
                }
            }
        }
        for f in body.faces().filter_map(|f| body.face(f)) {
            let Some(surface) = body.surface(f.surface) else {
                continue;
            };
            let Some(frame) = surface.frame() else {
                continue;
            };
            let (o, z) = (along(frame.origin()), frame.z().get().dot(u).abs());
            let level = (1.0 - z * z).max(0.0).sqrt();
            let offs = match surface {
                Surface::Cylinder(c) if z < ALONG => vec![c.radius()],
                Surface::Sphere(s) => vec![s.radius()],
                Surface::Torus(t) => {
                    let (big, small) = (t.major() * level, t.minor());
                    vec![big + small, big - small]
                }
                _ => continue,
            };
            out.extend(offs.into_iter().flat_map(|d| [o - d, o + d]));
        }
        out.sort_by(f64::total_cmp);
        out
    }

    /// The heights to look along each of `inner` at: one between every two
    /// at which the outline can change, the widest apart first. So what one
    /// look tells holds up to the next. Edges that run alike share them.
    fn levels(&self, inner: &[&Inner]) -> Vec<Looks> {
        let mut out = vec![Looks::default(); inner.len()];
        let mut left: Vec<usize> = (0..inner.len()).collect();
        while let Some(&first) = left.first() {
            let u = inner[first].axis.get();
            let (own, rest): (Vec<usize>, _) = left
                .into_iter()
                .partition(|k| u.cross(inner[*k].axis.get()).length() <= ALONG);
            left = rest;
            let turns = self.turns(u);
            for k in own {
                // Along the first one's axis, whichever way this one points.
                let sign = inner[k].axis.get().dot(u).signum();
                let [a, b] = inner[k].span.map(|h| sign * h);
                let (lo, hi) = (a.min(b), a.max(b));
                let from = turns.partition_point(|t| *t <= lo);
                let within = turns[from..].iter().copied().take_while(|t| *t < hi);
                let mut last = lo;
                let mut spaces: Vec<(f64, f64)> = Vec::new();
                for t in within.chain([hi]) {
                    if t - last > THIN {
                        spaces.push((t - last, (t + last) / 2.0));
                    }
                    last = t;
                }
                spaces.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.total_cmp(&b.1)));
                out[k] = Looks {
                    whole: (1..=LOOKS).contains(&spaces.len()),
                    at: spaces.iter().take(LOOKS).map(|s| sign * s.1).collect(),
                };
            }
        }
        out
    }

    /// For each run, whether a closed ring of walls goes round one of its
    /// pieces at one of the heights in `shut`, which has each piece's in
    /// turn: an opening it is a corner of, into `out`. The body is cut
    /// there, and the piece is on an inner loop or not.
    fn enclosed(
        &self,
        runs: &[(usize, Vec<&Inner>)],
        shut: &[Vec<f64>],
        out: &mut [Option<bool>],
        cuts: &mut Vec<Cut>,
        dear: &mut bool,
    ) -> Result<()> {
        // Each piece with its run.
        let pieces: Vec<(usize, &Inner)> = runs
            .iter()
            .enumerate()
            .flat_map(|(r, (_, p))| p.iter().map(move |i| (r, *i)))
            .collect();
        for n in 0..shut.iter().map(Vec::len).max().unwrap_or(0) {
            self.job.check()?;
            let here: Vec<(usize, &Inner, Point3)> = pieces
                .iter()
                .zip(shut)
                .filter(|((r, _), _)| out[*r] != Some(true))
                .filter_map(|((r, i), s)| Some((*r, *i, i.at(*s.get(n)?))))
                .collect();
            // By plane, traced from its edges where that is certain.
            let mut planes: Vec<(Cut, Vec<usize>)> = Vec::new();
            for (k, (_, i, p)) in here.iter().enumerate() {
                match planes.iter_mut().find(|(c, _)| c.holds(i.axis, *p)) {
                    Some((_, own)) => own.push(k),
                    None => planes.push((Cut::at(i.axis, *p), vec![k])),
                }
            }
            let traced: Vec<(usize, Option<bool>)> = planes
                .par_iter()
                .flat_map_iter(|(c, own)| {
                    let mut rings = Rings::new(&self.b.body, c.on, c.axis.get());
                    let mut one = |k: usize| {
                        let (_, i, p) = here[k];
                        let ring = match (self.job.check(), i.edges.first()) {
                            (Err(_), _) => None,
                            (_, Some(e)) => rings.round_edge(*e, p + i.wall, i.loose),
                            (_, None) => rings.round_face(&i.faces, p + i.wall),
                        };
                        (k, ring)
                    };
                    own.iter().map(|k| one(*k)).collect::<Vec<_>>()
                })
                .collect();
            self.job.check()?;
            // The rest by cutting the body, which is dear.
            let mut told: Vec<Option<bool>> = vec![None; here.len()];
            for (k, ring) in traced {
                told[k] = ring;
                let (r, i, p) = here[k];
                if ring == Some(true) {
                    out[r] = Some(true);
                } else if ring.is_none() && !cuts.iter().any(|c| c.holds(i.axis, p)) {
                    cuts.push(Cut::at(i.axis, p));
                }
            }
            let wanted = |c: &Cut| {
                let asks = |(k, (r, i, p)): (usize, &(usize, &Inner, Point3))| {
                    told[k].is_none() && out[*r] != Some(true) && c.holds(i.axis, *p)
                };
                !c.tried && here.iter().enumerate().any(asks)
            };
            // One first: a body that is too dear to cut there is too dear
            // to cut anywhere.
            if !*dear && let Some(c) = cuts.iter_mut().find(|c| wanted(c)) {
                *dear = self.cut(c)?;
            }
            if !*dear {
                let made: Result<Vec<bool>> = cuts
                    .par_iter_mut()
                    .map(|c| if wanted(c) { self.cut(c) } else { Ok(false) })
                    .collect();
                *dear = made?.contains(&true);
            }
            for (k, (r, i, p)) in here.into_iter().enumerate() {
                if out[r] == Some(true) {
                    continue;
                }
                let ring = told[k].or_else(|| {
                    let cut = cuts.iter().find(|c| c.holds(i.axis, p));
                    cut.and_then(|c| c.inner(p + i.wall))
                });
                match ring {
                    Some(true) => out[r] = Some(true),
                    None if out[r] == Some(false) => out[r] = None,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// `out` made, if it can be, and whether it took too much; an error only
    /// when the job is over.
    fn cut(&self, out: &mut Cut) -> Result<bool> {
        let work = crate::work::work(self.job).with_budget(CUT);
        match out.make(&self.b.body, &work) {
            Ok(()) => Ok(false),
            Err(e) => match crate::work::stopped(&e, self.job) {
                Some(e) => Err(e),
                None => Ok(work.spent() > CUT),
            },
        }
    }
}

/// What one cut may spend, in the kernel's units of work: seconds. After one
/// that is dearer the body isn't cut again, and what the trace left untold
/// stays so.
const CUT: u64 = 1 << 16;

/// A loop's curves, each with points along it.
type Curves = Vec<(Curve, Vec<Point3>)>;

/// The body cut across an axis.
pub(super) struct Cut {
    axis: UnitVector3,
    on: Point3,
    at: f64,
    /// Whether it was made, or couldn't be.
    tried: bool,
    /// Each loop of the faces the cut made, and whether it is round a hole
    /// in one: it runs the other way. None when it couldn't be cut.
    loops: Option<Vec<(bool, Curves)>>,
}

impl Cut {
    /// The one through `p` square to `axis`, not made yet.
    pub(super) fn at(axis: UnitVector3, p: Point3) -> Cut {
        Cut {
            axis,
            on: p,
            at: (p - Point3::ORIGIN).dot(axis.get()),
            tried: false,
            loops: None,
        }
    }

    /// Cuts `body`. It is tried once: an error leaves no loops.
    pub(super) fn make(
        &mut self,
        body: &Body,
        work: &ryukei::work::Work,
    ) -> std::result::Result<(), ryukei::Error> {
        self.tried = true;
        let u = self.axis.get();
        let least = match u.x.abs() < 0.9 {
            true => Vector3::new(1.0, 0.0, 0.0),
            false => Vector3::new(0.0, 1.0, 0.0),
        };
        let plane = Plane::new(Frame::new(self.on, u, least)?);
        let s = section_with(OpKey(0x6d66_6700), body, &plane, work)?;
        let mut loops = Vec::new();
        for l in s.faces.iter().flat_map(|f| s.body.face_loops(*f)) {
            let mut turn = Vector3::ZERO;
            let mut curves = Vec::new();
            let mut last: Option<Point3> = None;
            for fin in s.body.loop_fins(l) {
                let Some((sense, edge)) = s
                    .body
                    .fin(fin)
                    .and_then(|x| Some((x.sense, s.body.edge(x.edge)?)))
                else {
                    continue;
                };
                let Some(curve) = s.body.curve(edge.curve) else {
                    continue;
                };
                let [t0, t1] = edge.interval;
                let points: Vec<Point3> = (0..=32)
                    .map(|i| {
                        let i = if sense == Sense::Forward { i } else { 32 - i };
                        curve.point(t0 + (t1 - t0) * f64::from(i) / 32.0)
                    })
                    .collect();
                for q in &points {
                    if let Some(l) = last {
                        turn += (l - self.on).cross(*q - self.on);
                    }
                    last = Some(*q);
                }
                curves.push((curve.clone(), points));
            }
            loops.push((turn.dot(u) < 0.0, curves));
        }
        self.loops = Some(loops);
        Ok(())
    }

    fn holds(&self, axis: UnitVector3, p: Point3) -> bool {
        self.axis.get().cross(axis.get()).length() <= ALONG
            && ((p - Point3::ORIGIN).dot(self.axis.get()) - self.at).abs() <= LINEAR_RESOLUTION
    }

    /// Whether `p`, on the body's skin, is on a loop round a hole.
    pub(super) fn inner(&self, p: Point3) -> Option<bool> {
        let near = |(c, points): &(Curve, Vec<Point3>)| {
            // Between two of the points, and on the curve itself.
            let between = points
                .windows(2)
                .any(|w| w[0].distance(p) + w[1].distance(p) <= 1.01 * w[0].distance(w[1]) + 1e-6);
            between && c.project(p).distance <= 1e-6
        };
        let mut on = self
            .loops
            .as_ref()?
            .iter()
            .filter(|(_, l)| l.iter().any(near));
        let first = on.next()?.0;
        on.all(|l| l.0 == first).then_some(first)
    }
}

/// How many heights are asked at first, half of what the first round asks.
const FIRST: usize = 2;

/// The most heights one edge is looked along at. What more would tell isn't
/// known, and is said to be so.
const LOOKS: usize = 256;

/// Heights nearer than this, metres, are taken for one. Corners of an
/// imported part that should be level are often no farther apart, and asking
/// at each such slice left 482 edges of the Switchwire untold, against 14. A
/// slice thinner than this is passed over when the edge has a thicker one:
/// walls that close for less are missed. An edge that has none can't be told.
const THIN: f64 = 4e-7;

/// How many steps a free-form edge is looked along in for where it turns.
const STEPS: f64 = 64.0;

/// Where to look along an inner edge.
#[derive(Clone, Default)]
struct Looks {
    at: Vec<f64>,
    /// Whether they are all there are.
    whole: bool,
}

/// A corner nobody can judge, for `why`.
fn doubt(ways: Vec<Way>, why: &str) -> Unsure {
    let all = |of: fn(&Way) -> &Vec<String>| {
        let all: BTreeSet<String> = ways.iter().flat_map(|w| of(w).iter().cloned()).collect();
        all.into_iter().collect()
    };
    Unsure {
        reason: why.into(),
        features: all(|w| &w.features),
        members: all(|w| &w.members),
        at: ways.first().map(|w| w.at),
        whole: false,
    }
}

/// The faces an edge lies between.
fn sides(body: &Body, e: EdgeId) -> Vec<FaceId> {
    body.edge_fins(e)
        .filter_map(|f| Some(body.loop_(body.fin(f)?.loop_)?.face))
        .collect()
}

/// A face's edges.
fn around(body: &Body, f: FaceId) -> impl Iterator<Item = EdgeId> + '_ {
    body.face_loops(f)
        .flat_map(|l| body.loop_fins(l))
        .filter_map(|x| Some(body.fin(x)?.edge))
}
