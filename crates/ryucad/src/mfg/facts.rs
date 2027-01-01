//! What the hole rules are told of a part, measured on its finished
//! bodies. A hole feature's depth is from where it was placed, and a
//! later cut may have taken its top away, so its wall is measured as it
//! is left. A round hole no feature made (an import's, a sketched
//! circle's) is found by its wall: inward cylinders on one axis that go
//! all the way round.

use crate::doc::id::Id;
use crate::error::Result;
use crate::holes::Row;
use crate::mfg::walls::{self, Fitted, Kind, Ring, Round, SAME, Wall};
use crate::rebuild::Built;
use crate::session::Session;
use crate::solid::Solids;
use rayon::prelude::*;
use ryu_session::job::Job;
use ryukei::geom::{Box3, Curve, Line, Point2, Point3, Rigid, Surface, UnitVector3, Vector3};
use ryukei::intersect::{
    CurveHit, Inclusion, Place, Side, curve_surface, face_box, point_in_body, point_in_face,
};
use ryukei::interval::Interval;
use ryukei::measure::{Entity, ExtentOptions, MeshTree, extent_with};
use ryukei::mesh::{BodyMesh, MeshParams, tessellate_faces_with};
use ryukei::tol::LINEAR_RESOLUTION;
use ryukei::topo::{BodyKind, FaceId, FinId, Sense, VertexId};
use ryukei::work::Work;
use ryumfg::{Facts, Hole, Holes, Passed, Plain, Thread, Unsure};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, OnceLock};

/// The holes of `part`, as [`measure`] finds them.
pub fn holes(s: &mut Session, part: &Id) -> Result<Holes> {
    Ok(measure(s, part, None)?.holes)
}

/// What the rules read of `part` as `s` has it (a session at the revision
/// asked), its gaps those narrower than `slot`, metres, if given. It stops
/// when the request is cancelled.
pub fn measure(s: &mut Session, part: &Id, slot: Option<f64>) -> Result<Facts> {
    let job = s.job().clone();
    let listed = crate::holes::list(s, part, None)?;
    let p = s.project().part(part)?.clone();
    let solids = Solids::of(&p);
    let result = s.rebuilt(part)?.clone();
    let founders = crate::field::founders(&p);
    let mut out = Facts::default();
    let whole = |reason: String, features: Vec<String>| Unsure {
        reason,
        features,
        members: Vec::new(),
        at: None,
        whole: true,
    };
    for (f, _) in crate::field::bodies(&founders, &result) {
        let why = "field bodies aren't judged".to_owned();
        out.holes.unsure.push(whole(why, vec![f.to_string()]));
    }
    let shown = result.shown(&solids);
    if shown.is_empty() && founders.is_empty() {
        out.holes
            .unsure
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
            out.holes.unsure.push(whole(why, features));
            continue;
        }
        let b = built.expect("checked above");
        if b.body.kind() == BodyKind::Sheet {
            let why = "a sheet body has no inside, so its holes aren't judged".to_owned();
            out.holes
                .unsure
                .push(whole(why, vec![solid.solid.to_string()]));
            continue;
        }
        let rows: Vec<&Row> = listed
            .rows
            .iter()
            .filter(|r| r.solid == *solid.solid)
            .collect();
        let body = At::new(b, &job, format!("{part}/{}", solid.solid));
        let key = key(&body, &rows, slot);
        let own = match s.caches().mfg().get(&key) {
            Some(kept) => kept,
            None => {
                let own = Arc::new(body.facts(&rows, solid.solid, slot)?);
                // What gave up on a cancel told nothing that may be kept.
                job.check()?;
                s.caches_mut().mfg_mut().keep(key, own.clone());
                own
            }
        };
        out.join(Facts::clone(&own));
    }
    Ok(out)
}

/// What one solid's facts are made from: the body bit for bit with its
/// names, the features they are of, the hole rows on it, and how wide a
/// gap is asked for.
fn key(body: &At, rows: &[&Row], slot: Option<f64>) -> String {
    let mut h = blake3::Hasher::new();
    let mut add = |t: &str| {
        h.update(&(t.len() as u64).to_le_bytes());
        h.update(t.as_bytes());
    };
    add(&body.b.hash);
    add(&body.prefix);
    add(&format!("{:?}", slot.map(f64::to_bits)));
    for (name, from) in body.b.origins.iter() {
        add(name);
        add(from
            .get("feature")
            .and_then(|f| f.as_str())
            .unwrap_or_default());
    }
    for r in rows {
        add(&r.reference);
        add(r.feature.as_str());
        add(&format!("{:?}", (&r.faces, r.position, r.axis, r.depth)));
        add(&format!("{:?}", r.sizes));
    }
    h.finalize().to_hex().to_string()
}

/// How many solids' facts a session keeps.
const KEPT: usize = 1024;

/// Solids' facts already measured, by [`key`]: never stale, the oldest let
/// go first.
#[derive(Clone, Debug, Default)]
pub struct Cache {
    found: BTreeMap<String, Arc<Facts>>,
    order: VecDeque<String>,
    made: u64,
}

impl Cache {
    pub fn len(&self) -> usize {
        self.found.len()
    }

    pub fn is_empty(&self) -> bool {
        self.found.is_empty()
    }

    /// How many solids were measured, kept still or not.
    pub fn made(&self) -> u64 {
        self.made
    }

    fn get(&self, key: &str) -> Option<Arc<Facts>> {
        self.found.get(key).cloned()
    }

    fn keep(&mut self, key: String, facts: Arc<Facts>) {
        self.made += 1;
        if self.found.insert(key.clone(), facts).is_none() {
            self.order.push_back(key);
        }
        while self.found.len() > KEPT {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            self.found.remove(&old);
        }
    }
}

/// One solid.
pub(super) struct At<'a> {
    pub b: &'a Built,
    pub job: &'a Job,
    /// Its faces' references begin with it.
    pub prefix: String,
    /// Its faces' boxes, once a line is held against them.
    boxes: OnceLock<Vec<(FaceId, Box3)>>,
    /// Its mesh, once a line is looked along; none when it is too large.
    skin: OnceLock<Option<Skin>>,
    /// Its free-form faces' mesh, once they are looked at.
    pub(super) free: OnceLock<BodyMesh>,
    /// The most one search for how near two faces come may spend.
    pub(super) nearest: u64,
}

/// Room for rounding in which triangles a line comes near, metres: as much
/// as [`meets`] leaves.
const NEAR: f64 = 1e-7;

/// A solid's mesh, to tell which faces a line comes near.
pub(super) struct Skin {
    tree: MeshTree,
    /// Each triangle, and its face.
    triangles: Vec<[Point3; 3]>,
    of: Vec<FaceId>,
    /// How far a face may be from its triangles.
    off: f64,
    /// The faces that don't mesh.
    rest: BTreeSet<FaceId>,
    /// Across the whole of it.
    size: f64,
}

impl Skin {
    /// Every face the line from `a` to `b` may touch, and between which
    /// distances along it: the others, and the rest of the line, certainly
    /// aren't near each other. A face is within `off` of its triangles, so
    /// the line is as near one of them wherever it touches the face.
    fn near(&self, a: Point3, b: Point3) -> BTreeMap<FaceId, [f64; 2]> {
        let d = b - a;
        let length = d.length();
        let steps = (32.0 * length / self.size).ceil().clamp(1.0, 256.0) as u32;
        let along = |n: u32| f64::from(n) / f64::from(steps);
        let mut out: BTreeMap<FaceId, [f64; 2]> =
            self.rest.iter().map(|f| (*f, [0.0, length])).collect();
        // Along the line, not in the boxes round its steps: a slanting one's
        // holds far more triangles than it comes near (#2775).
        for t in self.tree.along(a, b, self.off + NEAR) {
            let (lo, hi) = around(&self.triangles[t as usize], self.off);
            let Some([from, to]) = beside(&Box3::new(lo, hi), a, b) else {
                continue;
            };
            // The steps it is beside, and one more each way for rounding.
            let step = |x: f64| (x * f64::from(steps)).floor() as u32;
            for n in step(from).saturating_sub(1)..(step(to) + 2).min(steps) {
                if self.passes(t as usize, a + d * along(n), a + d * along(n + 1)) {
                    let [from, to] = [n.saturating_sub(1), (n + 2).min(steps)].map(along);
                    let (from, to) = (from * length, to * length);
                    let part = out.entry(self.of[t as usize]).or_insert([from, to]);
                    *part = [part[0].min(from), part[1].max(to)];
                }
            }
        }
        out
    }

    /// Whether the line between two places, one on each of `faces`, goes
    /// through some triangle on its way, `last` first: only by the mesh, so
    /// not certain either way.
    pub(super) fn struck(
        &self,
        [p, q]: [Point3; 2],
        faces: [FaceId; 2],
        last: &mut Option<u32>,
    ) -> bool {
        let d = q - p;
        let length = d.length();
        // Near its ends it may be behind the mesh of the faces it is on.
        let ends = (4.0 * self.off / length).min(0.25);
        let through = |t: u32| {
            let [x, y, z] = self.triangles[t as usize];
            let n = (y - x).cross(z - x);
            let six = |a: Point3, b: Point3| (a - p).cross(b - p).dot(d);
            let around = [six(x, y), six(y, z), six(z, x)];
            let (from, to) = (n.dot(p - x), n.dot(q - x));
            let at = from / (from - to);
            let near = match faces.contains(&self.of[t as usize]) {
                true => ends,
                false => 0.0,
            };
            (from > 0.0) != (to > 0.0)
                && near < at
                && at < 1.0 - near
                && (around.iter().all(|s| *s >= 0.0) || around.iter().all(|s| *s <= 0.0))
        };
        if last.is_some_and(through) {
            return true;
        }
        let steps = (32.0 * length / self.size).ceil().clamp(1.0, 256.0) as u32;
        let along = |n: u32| p + (q - p) * (f64::from(n) / f64::from(steps));
        let mut hits = Vec::new();
        for n in 0..steps {
            let (lo, hi) = around(&[along(n), along(n + 1)], 0.0);
            self.tree.in_box(lo, hi, &mut hits);
            if let Some(t) = hits.iter().copied().find(|t| through(*t)) {
                *last = Some(t);
                return true;
            }
        }
        false
    }

    /// Whether the line from `p` to `q` may come within `off` of triangle
    /// `t`: not when it stays to one side of it, or misses the box round it.
    fn passes(&self, t: usize, p: Point3, q: Point3) -> bool {
        let c = self.triangles[t];
        let (lo, hi) = around(&c, self.off);
        if !meets(&Box3::new(lo, hi), p, q) {
            return false;
        }
        let Some(n) = (c[1] - c[0]).cross(c[2] - c[0]).normalize() else {
            return true;
        };
        let above = |p: Point3| (p - c[0]).dot(n.get());
        let [x, y] = [above(p), above(q)];
        // A sliver's own normal may be off by rounding: it rules nothing out.
        let slack = 0.01 * self.off;
        let off = self.off + slack;
        let sliver = above(c[1]).abs().max(above(c[2]).abs()) > slack;
        sliver || x.abs() <= off || y.abs() <= off || (x > 0.0) != (y > 0.0)
    }
}

/// The box round `points`, grown by `by`.
fn around(points: &[Point3], by: f64) -> (Point3, Point3) {
    let of = |f: fn(f64, f64) -> f64, from: f64, by: f64| {
        let all = |x: fn(&Point3) -> f64| points.iter().map(x).fold(from, f) + by;
        Point3::new(all(|p| p.x), all(|p| p.y), all(|p| p.z))
    };
    (
        of(f64::min, f64::INFINITY, -by),
        of(f64::max, f64::NEG_INFINITY, by),
    )
}

/// A mesh's chord, metres.
pub(super) const CHORD: f64 = 1e-4;

/// How far its normal may turn across one triangle, radians.
pub(super) const TURN: f64 = 0.1;

/// A wall no rule alone takes for a hole's, or proves isn't one.
struct Loose {
    face: FaceId,
    name: String,
    why: Passed,
    /// Points of it with its outward normals there.
    seen: Vec<(Point3, Vector3)>,
}

/// Walls that touch, on one axis.
struct Bore {
    walls: Vec<Wall>,
    /// Along its first wall's axis, from the model's origin.
    span: [Interval; 2],
}

impl<'a> At<'a> {
    pub(super) fn new(b: &'a Built, job: &'a Job, prefix: String) -> Self {
        At {
            b,
            job,
            prefix,
            boxes: OnceLock::new(),
            skin: OnceLock::new(),
            free: OnceLock::new(),
            nearest: super::gaps::NEAREST,
        }
    }
}

impl At<'_> {
    /// All the rules read of this solid.
    fn facts(&self, rows: &[&Row], solid: &Id, slot: Option<f64>) -> Result<Facts> {
        let mut out = Facts::default();
        self.featured(rows, &mut out.holes)?;
        self.found(rows, solid, &mut out.holes)?;
        let seen = self.corners(rows, &out.holes, solid, &mut out.corners)?;
        if let Some(limit) = slot {
            self.gaps(limit, &seen, solid, &mut out.gaps)?;
        }
        Ok(out)
    }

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
        let mut loose = Vec::new();
        let groups = self.touching(self.candidates(&taken, solid, &mut loose, out)?);
        // Whether each is a bore, and how long that is: apart from the
        // others', and most of the work.
        let measured: Result<Vec<_>> = groups
            .par_iter()
            .map(|walls| {
                self.job.check()?;
                let faces: Vec<FaceId> = walls.iter().map(|w| w.face).collect();
                let bore = walls[0].plain && self.trace(&faces, &walls[0]).closed;
                bore.then(|| self.span(&faces, walls[0].axis)).transpose()
            })
            .collect();
        for (walls, span) in groups.into_iter().zip(measured?) {
            match span {
                None => open.push(walls),
                Some(Some(span)) => bores.push(Bore { walls, span }),
                Some(None) => {
                    out.unsure
                        .push(self.unsure(&walls, solid, "its wall can't be measured"))
                }
            }
        }
        self.opened(open, &bores, solid, &mut loose, out)?;
        self.rings(loose, solid, out)?;
        let reaches: Vec<Interval> = (0..bores.len())
            .into_par_iter()
            .map(|i| self.reach(&bores, i))
            .collect();
        for (b, reach) in bores.iter().zip(reaches) {
            let [lo, hi] = b.span;
            let own = positive(hi - lo);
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
    pub(super) fn unsure(&self, walls: &[Wall], solid: &Id, why: &str) -> Unsure {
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
        loose: &mut Vec<Loose>,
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
            if self.past_half(&line) && self.recess(&line) {
                *out.counted.entry(Passed::Recess).or_default() += 1;
                for g in line {
                    out.passed
                        .extend(self.names(&g).into_iter().map(|n| (n, Passed::Recess)));
                }
                continue;
            }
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
            for w in line.into_iter().flatten() {
                loose.push(Loose {
                    face: w.face,
                    seen: self.places(&w),
                    name: w.name,
                    why: Passed::HalfTurn,
                });
            }
        }
        Ok(())
    }

    /// Points of a wall that is straight along its axis, with its outward
    /// normals there: where it was sampled, or on its outline.
    fn places(&self, w: &Wall) -> Vec<(Point3, Vector3)> {
        if !w.seen.is_empty() {
            let at = |s: &walls::Seen| (w.origin + s.way * s.off, s.normal);
            return w.seen.iter().map(at).collect();
        }
        let to = |p: Point3| {
            let d = w.at(w.along(p)) - p;
            Some((p, d.normalize()?.get()))
        };
        self.outline(&[w.face]).into_iter().filter_map(to).collect()
    }

    /// Points on the edges of `faces`.
    fn outline(&self, faces: &[FaceId]) -> Vec<Point3> {
        let body = &self.b.body;
        faces
            .iter()
            .flat_map(|f| body.face_loops(*f))
            .flat_map(|l| body.loop_fins(l))
            .flat_map(|x| self.points(x))
            .collect()
    }

    /// No more than how far across `face` is; no end to one with no edges.
    fn across(&self, face: FaceId) -> f64 {
        let points = self.outline(&[face]);
        let Some(first) = points.first() else {
            return f64::INFINITY;
        };
        points
            .iter()
            .map(|p| (*p - *first).length())
            .fold(0.0, f64::max)
    }

    /// The walls no rule alone settles, taken with those they touch: a
    /// bore that isn't quite round may be one free-form face, or several,
    /// or arcs of cylinders on different axes. A deep one that goes round
    /// may be a hole; the rest are counted, unless they are as good as
    /// flat.
    fn rings(&self, loose: Vec<Loose>, solid: &Id, out: &mut Holes) -> Result<()> {
        let index: BTreeMap<FaceId, usize> =
            loose.iter().enumerate().map(|(i, l)| (l.face, i)).collect();
        let axes: Vec<Vector3> = loose.iter().map(|l| walls::axis(&l.seen)).collect();
        let mut left: Vec<Option<Loose>> = loose.into_iter().map(Some).collect();
        // Those that turn say which way an opening runs.
        let flat = |l: &Option<Loose>| l.as_ref().is_some_and(|l| l.why == Passed::Flat);
        let mut order: Vec<usize> = (0..left.len()).collect();
        order.sort_by_key(|i| flat(&left[*i]));
        for i in order {
            self.job.check()?;
            let Some(first) = left[i].take() else {
                continue;
            };
            let mut group = vec![first];
            let mut next = 0;
            while next < group.len() {
                for f in crate::holes::neighbours(&self.b.body, group[next].face) {
                    let Some(k) = index.get(&f) else { continue };
                    let along = |l: &Loose| l.seen.iter().all(|(_, n)| n.dot(axes[i]).abs() < 0.5);
                    if left[*k].as_ref().is_some_and(along) {
                        group.extend(left[*k].take());
                    }
                }
                next += 1;
            }
            let faces: Vec<FaceId> = group.iter().map(|l| l.face).collect();
            let seen: Vec<(Point3, Vector3)> =
                group.iter().flat_map(|l| &l.seen).copied().collect();
            let has = |w| group.iter().any(|l| l.why == w);
            let why = match walls::ring(&seen, &self.outline(&faces)) {
                Ring::Outward => continue,
                Ring::Deep(axis) => {
                    let round = || Round {
                        origin: self.middle(&faces),
                        axis,
                        radius: 0.0,
                        plain: false,
                        seen: Vec::new(),
                    };
                    let walls: Vec<Wall> = group
                        .into_iter()
                        .map(|l| wall(l.face, l.name, round()))
                        .collect();
                    let why = "a deep opening is nearly round, but on no one circle, so it may be a hole or not";
                    out.unsure.push(self.unsure(&walls, solid, why));
                    continue;
                }
                _ if has(Passed::Bent) => Passed::Bent,
                Ring::Open => Passed::NotRound,
                Ring::Part if group.iter().all(|l| l.why == Passed::Flat) => Passed::Flat,
                Ring::Part => Passed::HalfTurn,
            };
            if why.said().is_some() {
                *out.counted.entry(why).or_default() += 1;
            }
            let names = group.into_iter().map(|l| l.name);
            out.passed
                .extend(names.map(|n| (format!("{}/{n}", self.prefix), why)));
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
            // A fitted wall goes as far round as its normals do: a slot's
            // end that runs on into its sides is half a turn.
            let ([x, y], fitted) = (on.across(), g.iter().flat_map(|w| &w.seen));
            let turned: Vec<[f64; 2]> = fitted
                .map(|s| ryukei::math::atan2(-s.normal.dot(y), -s.normal.dot(x)))
                .map(|a| [a, a])
                .collect();
            arcs.extend(if turned.is_empty() { t.arcs } else { turned });
        }
        let slack = match line.iter().all(|g| g[0].plain) {
            true => 4.0 * SAME / on.radius,
            false => 0.05,
        };
        walls::past_half(&arcs, slack)
    }

    /// Whether there is material between most of a wall and its axis,
    /// proven where the line between them crosses the body's faces: it is
    /// a curved slot's side, not a hole's. A direction whose line can't be
    /// settled counts as clear of material.
    fn blocked(&self, group: &[Wall]) -> bool {
        let on = &group[0];
        let faces: Vec<FaceId> = group.iter().map(|w| w.face).collect();
        let t = self.trace(&faces, on);
        let ([x, y], [lo, hi]) = (on.across(), t.along);
        let part = |a: f64, b: f64, n: i32| a + (b - a) * f64::from(n) / 8.0;
        let rays: Vec<(Vector3, f64)> = match on.plain {
            true => t
                .arcs
                .iter()
                .flat_map(|[a, b]| (1..8).map(|i| part(*a, *b, i)))
                .map(|a| {
                    let (sin, cos) = ryukei::math::sin_cos(a);
                    (x * cos + y * sin, on.radius)
                })
                .collect(),
            false => {
                // One each thirty degrees that were seen.
                let mut turns = BTreeMap::new();
                for s in group.iter().flat_map(|w| &w.seen) {
                    let a = ryukei::math::atan2(s.way.dot(y), s.way.dot(x));
                    turns
                        .entry((a * 6.0 / core::f64::consts::PI) as i32)
                        .or_insert((s.way, s.off));
                }
                turns.into_values().collect()
            }
        };
        // The faces themselves are asked: whether the body is solid on one
        // side and open on the other takes all of its faces, each time.
        let body = &self.b.body;
        let wall = |p: Point3, r: f64| {
            faces.iter().any(|&f| {
                let surface = body.face(f).and_then(|x| body.surface(x.surface));
                surface.is_some_and(|s| {
                    let on = s.project(p);
                    let (u, v) = on.param;
                    on.distance <= r * 1e-3
                        && !matches!(
                            point_in_face(body, f, Point2::new(u, v)),
                            Ok(Place::Outside) | Err(_)
                        )
                })
            })
        };
        let (mut seen, mut free) = (0, 0);
        for (d, r) in rays {
            // Only at the heights where the wall itself is.
            let mut here = [2, 4, 6]
                .into_iter()
                .map(|j| on.at(part(lo, hi, j)))
                .filter(|p| wall(*p + d * r, r))
                .peekable();
            if here.peek().is_some() {
                seen += 1;
                free += i32::from(here.any(|p| !self.crossed(p, p + d * (r * 0.999))));
            }
        }
        seen > 0 && 2 * free < seen
    }

    /// Whether the line from `a` to `b` certainly crosses the body's skin.
    fn crossed(&self, a: Point3, b: Point3) -> bool {
        self.sight(a, b) == Some(false)
    }

    /// Whether the line from `a`, in the open, to `b` certainly meets
    /// nothing of the body; `Some(false)` when it certainly crosses its
    /// skin.
    pub(super) fn sight(&self, a: Point3, b: Point3) -> Option<bool> {
        let body = &self.b.body;
        let (way, length) = ((b - a).normalize()?, (b - a).length());
        let line = Line::new(a, way.get()).map(Curve::Line).ok()?;
        let boxes = self.boxes.get_or_init(|| {
            let edges = |f| body.face_loops(f).flat_map(|l| body.loop_fins(l)).count();
            let mut all: Vec<_> = body.faces().map(|f| (f, face_box(body, f))).collect();
            // A plain face with few edges is soon asked, and may settle it.
            let free = |f: FaceId| {
                let surface = body.face(f).and_then(|x| body.surface(x.surface));
                match surface {
                    Some(Surface::Plane(_)) => 0,
                    Some(Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_)) => 1,
                    Some(Surface::Torus(_)) => 2,
                    _ => 3,
                }
            };
            all.sort_by_cached_key(|(f, _)| (free(*f), edges(*f), *f));
            all
        });
        // Exactly, but only of those the line comes near.
        let near = self.skin().map(|s| s.near(a, b));
        let near = |f: &FaceId| match &near {
            Some(n) => n.get(f).copied(),
            None => Some([0.0, length]),
        };
        let mut clear = Some(true);
        for (f, x) in boxes {
            let Some(part) = near(f).filter(|_| meets(x, a, b)) else {
                continue;
            };
            // Whoever asked looks at the job before believing it.
            if self.job.check().is_err() {
                return None;
            }
            let surface = body.surface(body.face(*f)?.surface)?;
            let Ok(hits) = curve_surface(&line, part, surface, LINEAR_RESOLUTION) else {
                clear = None;
                continue;
            };
            for h in hits {
                // Along the surface: beside the face, for all that is asked.
                let CurveHit::Point {
                    point,
                    before,
                    after,
                    ..
                } = h
                else {
                    clear = None;
                    continue;
                };
                let (u, v) = surface.project(point).param;
                match point_in_face(body, *f, Point2::new(u, v)) {
                    Ok(Place::Outside) => {}
                    Ok(Place::Inside)
                        if before != after && before != Side::Beyond && after != Side::Beyond =>
                    {
                        return Some(false);
                    }
                    _ => clear = None,
                }
            }
        }
        clear
    }

    /// Whether `line` is one whole round pocket of free-form walls with a
    /// flat floor, shallower than it is wide.
    fn recess(&self, line: &[Vec<Wall>]) -> bool {
        let body = &self.b.body;
        let walls: Vec<&Wall> = line.iter().flatten().collect();
        let faces: Vec<FaceId> = walls.iter().map(|w| w.face).collect();
        let t = self.trace(&faces, walls[0]);
        let deep = t.along[1] - t.along[0];
        let narrow = walls
            .iter()
            .map(|w| 2.0 * w.radius)
            .fold(f64::INFINITY, f64::min);
        if walls.iter().any(|w| w.plain) || !t.closed || deep >= narrow {
            return false;
        }
        // One end of it, the whole way round, is one flat face looking at
        // the other.
        let u = walls[0].axis.get();
        [(t.along[0], 1.0), (t.along[1], -1.0)]
            .into_iter()
            .any(|(end, up)| {
                let near = |p: &Point3| (walls[0].along(*p) - end).abs() <= 1e-6;
                let mut floors = BTreeSet::new();
                let mut round: Vec<FinId> = Vec::new();
                for &f in &faces {
                    for fin in body.face_loops(f).flat_map(|l| body.loop_fins(l)) {
                        let points = self.points(fin);
                        if points.is_empty() || !points.iter().all(near) {
                            continue;
                        }
                        round.push(fin);
                        let others = body
                            .fin(fin)
                            .into_iter()
                            .flat_map(|x| body.edge_fins(x.edge));
                        floors.extend(
                            others
                                .filter_map(|g| Some(body.loop_(body.fin(g)?.loop_)?.face))
                                .filter(|g| !faces.contains(g)),
                        );
                    }
                }
                // A file may write a plane as a free-form surface: it is held to
                // the same at its middle and all round.
                let flat = |f: &FaceId| {
                    let face = body.face(*f)?;
                    let surface = body.surface(face.surface)?;
                    let way = if face.sense == Sense::Forward {
                        up
                    } else {
                        -up
                    };
                    let level = |p: Point3| {
                        let on = surface.project(p);
                        let (a, b) = on.param;
                        let n = surface.normal(a, b);
                        on.distance <= 1e-6 && n.is_some_and(|n| n.get().dot(u) * way > 1.0 - 1e-6)
                    };
                    let rim = round
                        .iter()
                        .filter_map(|x| self.points(*x).first().copied());
                    Some(level(walls[0].at(end)) && rim.into_iter().all(level))
                };
                // The edges at that end join up into a circuit.
                let mut ends: BTreeMap<VertexId, i32> = BTreeMap::new();
                for fin in &round {
                    for v in [body.fin_start(*fin), body.fin_end(*fin)]
                        .into_iter()
                        .flatten()
                    {
                        *ends.entry(v).or_default() += 1;
                    }
                }
                floors.len() == 1
                    && floors.iter().all(|f| flat(f) == Some(true))
                    && ends.values().all(|n| n % 2 == 0)
            })
    }

    /// The inward curved faces that may be holes' walls, in the body's face
    /// order; why each other one isn't goes to `out`, and those that alone
    /// aren't a hole's wall to `loose`.
    fn candidates(
        &self,
        taken: &BTreeSet<&str>,
        solid: &Id,
        loose: &mut Vec<Loose>,
        out: &mut Holes,
    ) -> Result<Vec<Wall>> {
        let body = &self.b.body;
        let mut walls = Vec::new();
        let mut free: Vec<(FaceId, String)> = Vec::new();
        let mut put = |face, name: String, k: Kind, out: &mut Holes| match k {
            Kind::Outward | Kind::Free => {}
            Kind::Passed(why) => out.passed.push((format!("{}/{name}", self.prefix), why)),
            Kind::Wall(r) => walls.push(wall(face, name, r)),
        };
        for f in body.faces() {
            let face = body.face(f).expect("a face of the body");
            let name = face.name.to_string();
            let surface = body.surface(face.surface).expect("a face has a surface");
            match walls::kind(surface, face.sense, || self.across(f)) {
                Kind::Outward => {}
                _ if taken.contains(name.as_str()) => {
                    put(f, name, Kind::Passed(Passed::Feature), out);
                }
                Kind::Free => free.push((f, name)),
                k => put(f, name, k, out),
            }
        }
        if !free.is_empty() {
            let faces: Vec<FaceId> = free.iter().map(|(f, _)| *f).collect();
            let mut seen = self.sampled(&faces)?;
            for (f, name) in free {
                let why = match seen.get(&f).map(|s| walls::fitted(s)) {
                    Some(Fitted::Is(Kind::Passed(why))) => {
                        let seen = seen.remove(&f).unwrap_or_default();
                        loose.push(Loose {
                            face: f,
                            name,
                            why,
                            seen,
                        });
                        continue;
                    }
                    Some(Fitted::Is(k)) => {
                        put(f, name, k, out);
                        continue;
                    }
                    Some(Fitted::Partly(r)) => {
                        let w = [wall(f, name, r)];
                        if self.blocked(&w) {
                            let k = Kind::Passed(Passed::Curved);
                            let [w] = w;
                            put(f, w.name, k, out);
                        } else {
                            let why = "part of a free-form wall is round, so it may be a hole's";
                            out.unsure.push(self.unsure(&w, solid, why));
                        }
                        continue;
                    }
                    None => "a free-form wall can't be measured, so it may be a hole's",
                };
                let r = Round {
                    origin: self.middle(&[f]),
                    axis: UnitVector3::Z,
                    radius: 0.0,
                    plain: false,
                    seen: Vec::new(),
                };
                out.unsure
                    .push(self.unsure(&[wall(f, name, r)], solid, why));
            }
        }
        // Fitted ones came last.
        walls.sort_by_key(|w| w.face);
        Ok(walls)
    }

    /// Points on each of `free`, free-form faces, with its outward normals
    /// there, from a coarse mesh; a face it can't mesh is left out.
    fn sampled(&self, free: &[FaceId]) -> Result<BTreeMap<FaceId, Vec<(Point3, Vector3)>>> {
        let Some(mesh) = self.meshed(free)? else {
            return Ok(BTreeMap::new());
        };
        let mesh = self.free.get_or_init(|| mesh);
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

    /// The whole solid as a mesh to look along lines with.
    ///
    /// Made before a parallel loop that looks along lines, and never inside
    /// the lock: meshing shares the loop's threads, and one that waits on the
    /// lock for work stolen from its own loop waits for ever.
    pub(super) fn skin(&self) -> Option<&Skin> {
        if let Some(had) = self.skin.get() {
            return had.as_ref();
        }
        let make = || {
            let body = &self.b.body;
            // The free-form ones are meshed already.
            let free = self.free.get();
            let had: BTreeSet<FaceId> = free
                .into_iter()
                .flat_map(|m| {
                    let faults = m.faults.iter().map(|x| x.face);
                    m.faces.iter().map(|x| x.face).chain(faults)
                })
                .collect();
            let rest: Vec<FaceId> = body.faces().filter(|f| !had.contains(f)).collect();
            // One cut short says nothing: the job's next check stops it.
            let rest = self.meshed(&rest).ok()??;
            let loose = body
                .edges()
                .filter_map(|e| Some(body.edge(e)?.tolerance.get()));
            let loose = loose.fold(0.0, f64::max);
            let (mut of, mut triangles) = (Vec::new(), Vec::new());
            for mesh in free.into_iter().chain([&rest]) {
                let own = |t: &[u32; 3]| {
                    t.map(|c| mesh.positions[mesh.corners[c as usize].position as usize])
                };
                for f in &mesh.faces {
                    let range = f.triangles.start as usize..f.triangles.end as usize;
                    of.extend(range.clone().map(|_| f.face));
                    triangles.extend(mesh.triangles[range].iter().map(own));
                }
            }
            let tree = MeshTree::new(triangles.clone());
            let (lo, hi) = tree.bounds()?;
            Some(Skin {
                tree,
                triangles,
                of,
                off: CHORD + 2.0 * loose + LINEAR_RESOLUTION,
                rest: free
                    .into_iter()
                    .chain([&rest])
                    .flat_map(|m| m.faults.iter().map(|x| x.face))
                    .collect(),
                size: (hi - lo).length().max(CHORD),
            })
        };
        let made = make();
        self.skin.get_or_init(|| made).as_ref()
    }

    /// `faces`, in order, as a mesh; none when they are too many triangles.
    pub(super) fn meshed(&self, faces: &[FaceId]) -> Result<Option<BodyMesh>> {
        let params = MeshParams::new(CHORD, TURN);
        let work = crate::work::work(self.job);
        match tessellate_faces_with(&self.b.body, faces, &params, &work) {
            Ok(m) => Ok(Some(m)),
            Err(e) => match crate::work::stopped(&e, self.job) {
                Some(e) => Err(e),
                None => Ok(None),
            },
        }
    }

    /// `walls`, joined where they touch on one axis.
    pub(super) fn touching(&self, walls: Vec<Wall>) -> Vec<Vec<Wall>> {
        let index: BTreeMap<FaceId, usize> =
            walls.iter().enumerate().map(|(i, w)| (w.face, i)).collect();
        let mut left: BTreeMap<usize, Wall> = walls.into_iter().enumerate().collect();
        let mut out = Vec::new();
        while let Some((_, first)) = left.pop_first() {
            let mut group = vec![first];
            let mut next = 0;
            while next < group.len() {
                for f in crate::holes::neighbours(&self.b.body, group[next].face) {
                    let Some(i) = index.get(&f) else { continue };
                    if left.get(i).is_some_and(|w| group[0].joins(w)) {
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
    pub(super) fn trace(&self, faces: &[FaceId], on: &Wall) -> Trace {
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
    pub(super) fn points(&self, fin: FinId) -> Vec<Point3> {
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

    pub(super) fn names(&self, walls: &[Wall]) -> Vec<String> {
        walls
            .iter()
            .map(|w| format!("{}/{}", self.prefix, w.name))
            .collect()
    }

    /// The features whose faces they are; the solid's founder for one
    /// with no origin.
    pub(super) fn features(&self, walls: &[Wall], solid: &Id) -> Vec<String> {
        self.whose(walls.iter().map(|w| w.face), solid)
    }

    /// [`At::features`] of any faces.
    pub(super) fn whose(&self, faces: impl IntoIterator<Item = FaceId>, solid: &Id) -> Vec<String> {
        let of = |f: FaceId| {
            let name = self.b.body.face(f)?.name.to_string();
            let f = self.b.origins.get(&name)?.get("feature")?.as_str()?;
            Some(f.to_owned())
        };
        let all: BTreeSet<String> = faces
            .into_iter()
            .map(|f| of(f).unwrap_or_else(|| solid.to_string()))
            .collect();
        all.into_iter().collect()
    }

    /// The faces' references.
    pub(super) fn faces_named(&self, faces: impl IntoIterator<Item = FaceId>) -> Vec<String> {
        let name = |f: FaceId| Some(format!("{}/{}", self.prefix, self.b.body.face(f)?.name));
        faces.into_iter().filter_map(name).collect()
    }

    /// The middle of the faces' corners.
    pub(super) fn middle(&self, faces: &[FaceId]) -> Point3 {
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

/// Whether the line from `a` to `b` may come into `x`, a little over.
fn meets(x: &Box3, a: Point3, b: Point3) -> bool {
    beside(x, a, b).is_some()
}

/// Between which parts of the line from `a` to `b`, from 0 to 1, it is in
/// box `x`; none when it isn't.
fn beside(x: &Box3, a: Point3, b: Point3) -> Option<[f64; 2]> {
    let (lo, hi) = (x.min(), x.max());
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for (a, b, lo, hi) in [
        (a.x, b.x, lo.x, hi.x),
        (a.y, b.y, lo.y, hi.y),
        (a.z, b.z, lo.z, hi.z),
    ] {
        let (lo, hi, d) = (lo - NEAR, hi + NEAR, b - a);
        // Along the slab, or as good as.
        if d.abs() < 1e-7 {
            if a.max(b) < lo || a.min(b) > hi {
                return None;
            }
            continue;
        }
        let (s, t) = ((lo - a) / d, (hi - a) / d);
        from = from.max(s.min(t));
        to = to.min(s.max(t));
    }
    // Room for rounding.
    (from <= to + 1e-9).then_some([from, to.max(from)])
}

pub(super) fn wall(face: FaceId, name: String, r: Round) -> Wall {
    Wall {
        face,
        name,
        origin: r.origin,
        axis: r.axis,
        radius: r.radius,
        plain: r.plain,
        seen: r.seen,
    }
}

/// How some faces lie round an axis.
pub(super) struct Trace {
    pub closed: bool,
    /// Radians from the axis's first direction across, one a circuit of
    /// the outline.
    pub arcs: Vec<[f64; 2]>,
    /// From the lowest to the highest of the outline.
    pub along: [f64; 2],
}

pub(super) fn array(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// A length can't be below zero, whatever its bounds.
fn positive(x: Interval) -> Interval {
    x.max(Interval::point(0.0))
}

fn mid(x: Interval) -> f64 {
    (x.lo() + x.hi()) / 2.0
}
